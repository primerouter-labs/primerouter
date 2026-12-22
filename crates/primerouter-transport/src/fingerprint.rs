pub(crate) mod h2_pool;

use crate::error::{TransportError, TransportErrorCode, TransportResult};
use crate::http::async_client::{
    AsyncHttpRequest, AsyncHttpStreamingResponse, ConnectorHttpError, HttpProtocol,
    build_hyper_request, send_http1_stream_over_stream, timeout_future,
};
use crate::http::raw_http1::{PooledRawHttp1SendError, ReuseCallback};
use crate::tls::{TlsIo, TransportFingerprint, client_config_for_fingerprint};
use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

pub(crate) async fn send_fingerprinted_https_stream_with_connector<S, E, F, Fut>(
    request: AsyncHttpRequest,
    parsed: reqwest::Url,
    timeout: Duration,
    mut connect: F,
) -> Result<AsyncHttpStreamingResponse, ConnectorHttpError<E>>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<S, E>>,
{
    let (host, _port) = https_host_and_port(&parsed).map_err(ConnectorHttpError::Transport)?;
    let profile = request.transport_profile_value();
    let pool_key = FingerprintedPoolKey::for_request(&parsed, &request)
        .map_err(ConnectorHttpError::Transport)?;

    if profile.force_http1() && profile.uses_raw_http1() {
        if let Some(stream) = pool_key
            .as_ref()
            .and_then(take_fingerprinted_http1_connection)
        {
            let on_reusable = reuse_callback(pool_key.clone());
            match crate::http::raw_http1::send_raw_http1_stream_over_pooled_stream(
                stream,
                request.clone(),
                &parsed,
                &host,
                timeout,
                on_reusable,
            )
            .await
            {
                Ok(response) => return Ok(response),
                Err(PooledRawHttp1SendError::StaleBeforeResponse(error)) => {
                    // RFC 9112 §9.8: reused idle keep-alive socket closed before any response bytes;
                    // redial once on a fresh routed or direct connection.
                    tracing::info!(
                        host = %host,
                        error_code = error.code().as_str(),
                        error = %error,
                        "reused fingerprinted HTTP/1 connection closed before response; redialing fresh connection"
                    );
                }
                Err(PooledRawHttp1SendError::Fatal(error)) => {
                    return Err(ConnectorHttpError::Transport(error));
                }
            }
        }
        request.restart_connection_timing();
        let raw_stream = connect().await.map_err(ConnectorHttpError::Connect)?;
        let tls_stream = connect_fingerprinted_tls_boxed(raw_stream, &host, &profile, timeout)
            .await
            .map_err(ConnectorHttpError::Transport)?;
        request.mark_tls_complete();
        let on_reusable = reuse_callback(pool_key);
        return crate::http::raw_http1::send_raw_http1_stream_over_stream_with_reuse(
            tls_stream,
            request,
            &parsed,
            &host,
            timeout,
            on_reusable,
        )
        .await
        .map_err(ConnectorHttpError::Transport);
    }

    if !profile.force_http1()
        && let Some(key) = pool_key.as_ref()
        && let Some((entry_id, sender)) = h2_pool::get(key)
    {
        match h2_pool::send_over_pooled_http2(
            key,
            entry_id,
            sender,
            request.clone(),
            &parsed,
            &host,
            timeout,
        )
        .await
        {
            Ok(response) => return Ok(response),
            Err(h2_pool::PooledHttp2SendError::StaleBeforeSend(error)) => {
                tracing::info!(
                    host = %host,
                    error_code = error.code().as_str(),
                    error = %error,
                    "reused fingerprinted HTTP/2 connection closed before send; redialing fresh connection"
                );
            }
            Err(h2_pool::PooledHttp2SendError::Fatal(error)) => {
                return Err(ConnectorHttpError::Transport(error));
            }
        }
    } else if profile.uses_raw_http1()
        && let Some(stream) = pool_key
            .as_ref()
            .and_then(take_fingerprinted_http1_connection)
    {
        let on_reusable = reuse_callback(pool_key.clone());
        match crate::http::raw_http1::send_raw_http1_stream_over_pooled_stream(
            stream,
            request.clone(),
            &parsed,
            &host,
            timeout,
            on_reusable,
        )
        .await
        {
            Ok(response) => return Ok(response),
            Err(PooledRawHttp1SendError::StaleBeforeResponse(error)) => {
                tracing::info!(
                    host = %host,
                    error_code = error.code().as_str(),
                    error = %error,
                    "reused fingerprinted HTTP/1 fallback connection closed before response; redialing fresh connection"
                );
            }
            Err(PooledRawHttp1SendError::Fatal(error)) => {
                return Err(ConnectorHttpError::Transport(error));
            }
        }
    }

    request.restart_connection_timing();
    let raw_stream = connect().await.map_err(ConnectorHttpError::Connect)?;
    if profile.uses_btls() {
        let tls = connect_btls_tls(raw_stream, &host, &profile, timeout)
            .await
            .map_err(ConnectorHttpError::Transport)?;
        request.mark_tls_complete();
        let protocol = if tls.ssl().selected_alpn_protocol() == Some(b"h2") {
            HttpProtocol::Http2
        } else {
            HttpProtocol::Http1
        };
        return send_over_fresh_tls_stream(
            tls, protocol, request, &parsed, &host, timeout, &profile, pool_key,
        )
        .await
        .map_err(ConnectorHttpError::Transport);
    }
    let tls = connect_rustls_tls(raw_stream, &host, &profile, timeout)
        .await
        .map_err(ConnectorHttpError::Transport)?;
    request.mark_tls_complete();
    let protocol = match tls.get_ref().1.alpn_protocol() {
        Some(b"h2") => HttpProtocol::Http2,
        _ => HttpProtocol::Http1,
    };
    send_over_fresh_tls_stream(
        tls, protocol, request, &parsed, &host, timeout, &profile, pool_key,
    )
    .await
    .map_err(ConnectorHttpError::Transport)
}

#[allow(clippy::too_many_arguments)]
async fn send_over_fresh_tls_stream<S>(
    tls: S,
    protocol: HttpProtocol,
    request: AsyncHttpRequest,
    parsed: &reqwest::Url,
    host: &str,
    timeout: Duration,
    profile: &TransportFingerprint,
    pool_key: Option<FingerprintedPoolKey>,
) -> TransportResult<AsyncHttpStreamingResponse>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    if protocol == HttpProtocol::Http1 && profile.uses_raw_http1() {
        let boxed: FingerprintedHttp1Connection = Box::new(tls);
        let on_reusable = reuse_callback(pool_key);
        return crate::http::raw_http1::send_raw_http1_stream_over_stream_with_reuse(
            boxed,
            request,
            parsed,
            host,
            timeout,
            on_reusable,
        )
        .await;
    }
    match protocol {
        HttpProtocol::Http1 => {
            let hyper_request = build_hyper_request(request, parsed, host, HttpProtocol::Http1)?;
            send_http1_stream_over_stream(tls, hyper_request, timeout).await
        }
        HttpProtocol::Http2 => {
            h2_pool::handshake_and_send_http2_stream(
                tls, request, parsed, host, timeout, profile, pool_key,
            )
            .await
        }
    }
}

async fn connect_fingerprinted_tls_boxed<S>(
    stream: S,
    host: &str,
    profile: &TransportFingerprint,
    timeout: Duration,
) -> TransportResult<FingerprintedHttp1Connection>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    if profile.uses_btls() {
        let tls = connect_btls_tls(stream, host, profile, timeout).await?;
        return Ok(Box::new(tls));
    }
    let tls = connect_rustls_tls(stream, host, profile, timeout).await?;
    Ok(Box::new(tls))
}

async fn connect_rustls_tls<S>(
    stream: S,
    host: &str,
    profile: &TransportFingerprint,
    timeout: Duration,
) -> TransportResult<tokio_rustls::client::TlsStream<S>>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let server_name =
        rustls_pki_types::ServerName::try_from(host.to_string()).map_err(|error| {
            crate::observation::failure("transport.fingerprint", &error);
            TransportError::with_source(
                TransportErrorCode::TlsServerNameInvalid,
                "fingerprinted TLS server name is invalid",
                error,
            )
        })?;
    timeout_future(
        timeout,
        TransportErrorCode::FingerprintTlsHandshakeTimedOut,
        "fingerprinted rustls handshake timed out",
        TlsConnector::from(client_config_for_fingerprint(profile)).connect(server_name, stream),
    )
    .await?
    .map_err(|error| {
        crate::observation::failure("transport.fingerprint", &error);
        TransportError::io(
            TransportErrorCode::FingerprintTlsHandshakeFailed,
            "fingerprinted rustls handshake failed",
            error,
        )
    })
}

fn https_host_and_port(parsed: &reqwest::Url) -> TransportResult<(String, u16)> {
    if parsed.scheme() != "https" {
        return Err(TransportError::new(
            TransportErrorCode::FingerprintHttpsSchemeRequired,
            "fingerprinted HTTPS transport requires https URL",
        ));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| {
            TransportError::new(
                TransportErrorCode::FingerprintUrlHostMissing,
                "fingerprinted HTTPS URL is missing host",
            )
        })?
        .to_string();
    let port = parsed.port_or_known_default().ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::FingerprintUrlPortMissing,
            "fingerprinted HTTPS URL is missing port",
        )
    })?;
    Ok((host, port))
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct FingerprintedPoolKey {
    pub(crate) profile: TransportFingerprint,
    partition: String,
    host: String,
    port: u16,
    dns_override_addrs: Vec<SocketAddr>,
}

impl FingerprintedPoolKey {
    fn for_request(
        parsed: &reqwest::Url,
        request: &AsyncHttpRequest,
    ) -> TransportResult<Option<Self>> {
        let profile = request.transport_profile_value();
        if !profile.uses_partitioned_pool() {
            return Ok(None);
        }
        let Some(partition) = request
            .fingerprint_pool_partition_value()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return Ok(None);
        };
        let (host, port) = https_host_and_port(parsed)?;
        Ok(Some(Self {
            profile,
            partition: partition.to_string(),
            dns_override_addrs: dns_override_addrs_for_host(request.dns_overrides(), &host),
            host: host.to_ascii_lowercase(),
            port,
        }))
    }
}

fn dns_override_addrs_for_host(
    dns_overrides: &[(String, Vec<SocketAddr>)],
    host: &str,
) -> Vec<SocketAddr> {
    dns_overrides
        .iter()
        .find(|(domain, _addrs)| domain.eq_ignore_ascii_case(host))
        .map(|(_domain, addrs)| addrs.clone())
        .unwrap_or_default()
}

type FingerprintedHttp1Connection = Box<dyn TlsIo>;

struct IdleFingerprintedHttp1Connection {
    _resource: crate::observation::ResourceGuard,
    stream: FingerprintedHttp1Connection,
    last_used: Instant,
}

#[derive(Default)]
struct FingerprintedHttp1Pool {
    idle: HashMap<FingerprintedPoolKey, Vec<IdleFingerprintedHttp1Connection>>,
}

impl FingerprintedHttp1Pool {
    fn take(&mut self, key: &FingerprintedPoolKey) -> Option<FingerprintedHttp1Connection> {
        self.prune_expired();
        self.idle
            .get_mut(key)
            .and_then(Vec::pop)
            .map(|entry| entry.stream)
    }

    fn put(&mut self, key: FingerprintedPoolKey, stream: FingerprintedHttp1Connection) {
        self.prune_expired();
        let pool = key.profile.pool.clone();
        let entries = self.idle.entry(key).or_default();
        let max_idle_per_key = pool
            .as_ref()
            .map(|config| config.max_idle_per_key)
            .unwrap_or(1)
            .max(1);
        if entries.len() >= max_idle_per_key {
            entries.remove(0);
        }
        entries.push(IdleFingerprintedHttp1Connection {
            _resource: crate::observation::ResourceGuard::new("transport_http1_idle_connections"),
            stream,
            last_used: Instant::now(),
        });
        self.evict_over_limit(pool.as_ref().map(|config| config.max_entries).unwrap_or(1));
    }

    fn prune_expired(&mut self) {
        self.idle.retain(|key, entries| {
            let idle_timeout = key
                .profile
                .pool
                .as_ref()
                .map(|config| Duration::from_secs(config.idle_timeout_seconds))
                .unwrap_or_default();
            entries.retain(|entry| entry.last_used.elapsed() < idle_timeout);
            !entries.is_empty()
        });
    }

    fn evict_over_limit(&mut self, max_entries: usize) {
        while self.total_idle() > max_entries.max(1) {
            let Some((key, index)) = self.oldest_idle_entry() else {
                break;
            };
            let mut remove_key = false;
            if let Some(entries) = self.idle.get_mut(&key) {
                entries.remove(index);
                remove_key = entries.is_empty();
            }
            if remove_key {
                self.idle.remove(&key);
            }
        }
    }

    fn total_idle(&self) -> usize {
        self.idle.values().map(Vec::len).sum()
    }

    fn oldest_idle_entry(&self) -> Option<(FingerprintedPoolKey, usize)> {
        let mut oldest: Option<(FingerprintedPoolKey, usize, Instant)> = None;
        for (key, entries) in &self.idle {
            for (index, entry) in entries.iter().enumerate() {
                if oldest
                    .as_ref()
                    .is_none_or(|(_key, _index, instant)| entry.last_used < *instant)
                {
                    oldest = Some((key.clone(), index, entry.last_used));
                }
            }
        }
        oldest.map(|(key, index, _instant)| (key, index))
    }
}

fn fingerprinted_http1_pool() -> &'static Mutex<FingerprintedHttp1Pool> {
    static POOL: OnceLock<Mutex<FingerprintedHttp1Pool>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(FingerprintedHttp1Pool::default()))
}

fn take_fingerprinted_http1_connection(
    key: &FingerprintedPoolKey,
) -> Option<FingerprintedHttp1Connection> {
    fingerprinted_http1_pool().lock().ok()?.take(key)
}

fn put_fingerprinted_http1_connection(
    key: FingerprintedPoolKey,
    stream: FingerprintedHttp1Connection,
) {
    if let Ok(mut pool) = fingerprinted_http1_pool().lock() {
        pool.put(key, stream);
    }
}

fn reuse_callback(
    key: Option<FingerprintedPoolKey>,
) -> Option<ReuseCallback<FingerprintedHttp1Connection>> {
    key.map(|key| {
        Box::new(move |stream| put_fingerprinted_http1_connection(key, stream))
            as ReuseCallback<FingerprintedHttp1Connection>
    })
}

pub(crate) async fn connect_https_tcp(
    parsed: &reqwest::Url,
    dns_overrides: &[(String, Vec<SocketAddr>)],
    timeout: Duration,
) -> TransportResult<TcpStream> {
    if parsed.scheme() != "https" {
        return Err(TransportError::new(
            TransportErrorCode::FingerprintHttpsSchemeRequired,
            "fingerprinted HTTP/1 transport requires https URL",
        ));
    }
    let host = parsed.host_str().ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::FingerprintUrlHostMissing,
            "fingerprinted HTTP/1 URL is missing host",
        )
    })?;
    let port = parsed.port_or_known_default().ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::FingerprintUrlPortMissing,
            "fingerprinted HTTP/1 URL is missing port",
        )
    })?;
    let normalized_host = host.trim_start_matches('[').trim_end_matches(']');
    if let Some((_domain, addrs)) = dns_overrides.iter().find(|(domain, _addrs)| {
        domain
            .trim_start_matches('[')
            .trim_end_matches(']')
            .eq_ignore_ascii_case(normalized_host)
    }) {
        return timeout_future(
            timeout,
            TransportErrorCode::FingerprintTcpConnectTimedOut,
            "fingerprinted TCP connection timed out",
            TcpStream::connect(addrs.as_slice()),
        )
        .await?
        .map_err(|error| {
            crate::observation::failure("transport.fingerprint", &error);
            TransportError::io(
                TransportErrorCode::TcpConnectFailed,
                "connect fingerprinted TCP DNS override",
                error,
            )
        });
    }
    timeout_future(
        timeout,
        TransportErrorCode::FingerprintTcpConnectTimedOut,
        "fingerprinted TCP connection timed out",
        TcpStream::connect((host, port)),
    )
    .await?
    .map_err(|error| {
        crate::observation::failure("transport.fingerprint", &error);
        TransportError::io(
            TransportErrorCode::TcpConnectFailed,
            "connect fingerprinted TCP target",
            error,
        )
    })
}

pub(crate) async fn connect_btls_tls<S>(
    stream: S,
    host: &str,
    profile: &TransportFingerprint,
    timeout: Duration,
) -> TransportResult<tokio_btls::SslStream<S>>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    connect_btls_tls_with_roots(stream, host, profile, timeout, &[]).await
}

pub(crate) async fn connect_btls_tls_with_roots<S>(
    stream: S,
    host: &str,
    profile: &TransportFingerprint,
    timeout: Duration,
    additional_roots: &[Vec<u8>],
) -> TransportResult<tokio_btls::SslStream<S>>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let connector = btls_connector(profile, additional_roots)?;
    let mut ssl = connector
        .configure()
        .map_err(|error| {
            crate::observation::failure("transport.fingerprint", &error);
            TransportError::with_source(
                TransportErrorCode::FingerprintTlsConfigureFailed,
                "configure fingerprinted TLS connector",
                error,
            )
        })?
        .into_ssl(host)
        .map_err(|error| {
            crate::observation::failure("transport.fingerprint", &error);
            TransportError::with_source(
                TransportErrorCode::FingerprintTlsHostConfigurationFailed,
                "configure fingerprinted TLS host",
                error,
            )
        })?;
    configure_btls_ssl(&mut ssl, profile)?;
    let mut tls = tokio_btls::SslStream::new(ssl, stream).map_err(|error| {
        crate::observation::failure("transport.fingerprint", &error);
        TransportError::with_source(
            TransportErrorCode::FingerprintTlsStreamCreateFailed,
            "create fingerprinted TLS stream",
            error,
        )
    })?;
    timeout_future(
        timeout,
        TransportErrorCode::FingerprintTlsHandshakeTimedOut,
        "fingerprinted BTLS handshake timed out",
        std::pin::Pin::new(&mut tls).connect(),
    )
    .await?
    .map_err(|error| {
        crate::observation::failure("transport.fingerprint", &error);
        TransportError::with_source(
            TransportErrorCode::FingerprintTlsHandshakeFailed,
            "fingerprinted BTLS handshake failed",
            error,
        )
    })?;
    Ok(tls)
}

#[derive(Clone, Eq, Hash, PartialEq)]
struct BtlsConnectorCacheKey {
    fingerprint: crate::tls::BtlsFingerprint,
    additional_roots: Vec<Vec<u8>>,
}

const MAX_CACHED_BTLS_CONNECTORS: usize = 64;

fn btls_connector(
    profile: &TransportFingerprint,
    additional_roots: &[Vec<u8>],
) -> TransportResult<btls::ssl::SslConnector> {
    static CACHE: OnceLock<Mutex<HashMap<BtlsConnectorCacheKey, btls::ssl::SslConnector>>> =
        OnceLock::new();
    let config = profile.tls.btls.as_ref().ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::FingerprintTlsProfileUnsupported,
            "btls transport configuration is missing",
        )
    })?;
    let key = BtlsConnectorCacheKey {
        fingerprint: config.clone(),
        additional_roots: additional_roots.to_vec(),
    };
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(cached) = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .cloned()
    {
        return Ok(cached);
    }
    let connector = build_btls_connector(config, additional_roots)?;
    let mut guard = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(existing) = guard.get(&key).cloned() {
        return Ok(existing);
    }
    if guard.len() >= MAX_CACHED_BTLS_CONNECTORS {
        guard.clear();
    }
    guard.insert(key, connector.clone());
    Ok(connector)
}

fn build_btls_connector(
    config: &crate::tls::BtlsFingerprint,
    additional_roots: &[Vec<u8>],
) -> TransportResult<btls::ssl::SslConnector> {
    let mut builder =
        btls::ssl::SslConnector::builder(btls::ssl::SslMethod::tls()).map_err(|error| {
            crate::observation::failure("transport.fingerprint", &error);
            TransportError::with_source(
                TransportErrorCode::FingerprintTlsConnectorBuilderFailed,
                "build fingerprinted TLS connector",
                error,
            )
        })?;
    builder
        .set_min_proto_version(Some(btls_version(config.minimum_version)?))
        .map_err(|error| {
            crate::observation::failure("transport.fingerprint", &error);
            TransportError::with_source(
                TransportErrorCode::FingerprintTlsMinimumVersionSetFailed,
                "set fingerprinted TLS minimum version",
                error,
            )
        })?;
    builder
        .set_max_proto_version(Some(btls_version(config.maximum_version)?))
        .map_err(|error| {
            crate::observation::failure("transport.fingerprint", &error);
            TransportError::with_source(
                TransportErrorCode::FingerprintTlsMaximumVersionSetFailed,
                "set fingerprinted TLS maximum version",
                error,
            )
        })?;
    if config.ocsp_stapling {
        builder.enable_ocsp_stapling();
    }
    if config.signed_cert_timestamps {
        builder.enable_signed_cert_timestamps();
    }
    builder.set_grease_enabled(config.grease_enabled);
    if config.brotli_certificate_compression {
        builder
            .add_certificate_compression_algorithm(BrotliCertificateDecoder)
            .map_err(|error| {
                crate::observation::failure("transport.fingerprint", &error);
                TransportError::with_source(
                    TransportErrorCode::FingerprintTlsProfileUnsupported,
                    "enable Brotli certificate compression",
                    error,
                )
            })?;
    }
    builder.set_permute_extensions(config.permute_extensions);
    builder.set_curves_list(&config.curves).map_err(|error| {
        crate::observation::failure("transport.fingerprint", &error);
        TransportError::with_source(
            TransportErrorCode::FingerprintTlsCurvesSetFailed,
            "set fingerprinted TLS curves",
            error,
        )
    })?;
    builder
        .set_sigalgs_list(&config.signature_algorithms)
        .map_err(|error| {
            crate::observation::failure("transport.fingerprint", &error);
            TransportError::with_source(
                TransportErrorCode::FingerprintTlsSignatureAlgorithmsSetFailed,
                "set fingerprinted TLS signature algorithms",
                error,
            )
        })?;
    builder.set_preserve_tls13_cipher_list(config.preserve_tls13_cipher_list);
    if config.send_renegotiation_scsv {
        // SSL_MODE_SEND_RENEGOTIATION_SCSV in the retained native CLI patch.
        builder.set_mode(btls::ssl::SslMode::from_bits_retain(0x00001000));
    }
    if config.tls13_ciphers_after_tls12 {
        // SSL_MODE_TLS13_CIPHERS_AFTER_TLS12 in primerouter-go-tls.patch.
        builder.set_mode(btls::ssl::SslMode::from_bits_retain(0x00002000));
    }
    if config.send_sigalgs_cert {
        // SSL_MODE_SEND_SIGALGS_CERT in primerouter-go-tls.patch.
        builder.set_mode(btls::ssl::SslMode::from_bits_retain(0x00004000));
    }
    if config.omit_session_ticket {
        builder.set_options(btls::ssl::SslOptions::NO_TICKET);
    }
    if config.omit_psk_key_exchange_modes {
        builder.set_options(btls::ssl::SslOptions::NO_PSK_DHE_KE);
    }
    builder
        .set_cipher_list(&config.cipher_list)
        .map_err(|error| {
            crate::observation::failure("transport.fingerprint", &error);
            TransportError::with_source(
                TransportErrorCode::FingerprintTlsCipherListSetFailed,
                "set fingerprinted TLS cipher list",
                error,
            )
        })?;
    let extension_order = config
        .extension_order
        .iter()
        .copied()
        .map(btls::ssl::ExtensionType::from)
        .collect::<Vec<_>>();
    builder
        .set_extension_permutation(&extension_order)
        .map_err(|error| {
            crate::observation::failure("transport.fingerprint", &error);
            TransportError::with_source(
                TransportErrorCode::FingerprintTlsExtensionPermutationSetFailed,
                "set fingerprinted TLS extension permutation",
                error,
            )
        })?;
    for der in additional_roots {
        let certificate = btls::x509::X509::from_der(der).map_err(|error| {
            TransportError::with_source(
                TransportErrorCode::FingerprintTlsConfigureFailed,
                "decode additional TLS trust root",
                error,
            )
        })?;
        builder
            .cert_store_mut()
            .add_cert(certificate)
            .map_err(|error| {
                TransportError::with_source(
                    TransportErrorCode::FingerprintTlsConfigureFailed,
                    "add additional TLS trust root",
                    error,
                )
            })?;
    }
    Ok(builder.build())
}

fn configure_btls_ssl(
    ssl: &mut btls::ssl::Ssl,
    profile: &TransportFingerprint,
) -> TransportResult<()> {
    let config = profile.tls.btls.as_ref().ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::FingerprintTlsProfileUnsupported,
            "btls transport configuration is missing",
        )
    })?;
    let key_shares = config
        .key_shares
        .iter()
        .copied()
        .map(btls_key_share)
        .collect::<TransportResult<Vec<_>>>()?;
    ssl.set_client_key_shares(&key_shares).map_err(|error| {
        crate::observation::failure("transport.fingerprint", &error);
        TransportError::with_source(
            TransportErrorCode::FingerprintTlsKeySharesSetFailed,
            "set fingerprinted TLS key shares",
            error,
        )
    })?;
    ssl.set_enable_ech_grease(config.ech_grease);
    if config.application_settings_h2 {
        ssl.set_alps_use_new_codepoint(true);
        ssl.add_application_settings(b"h2").map_err(|error| {
            crate::observation::failure("transport.fingerprint", &error);
            TransportError::with_source(
                TransportErrorCode::FingerprintTlsProfileUnsupported,
                "enable HTTP/2 application settings",
                error,
            )
        })?;
    }
    if !profile.tls.alpn.is_empty() {
        let encoded = encode_alpn(&profile.tls.alpn)?;
        ssl.set_alpn_protos(&encoded).map_err(|error| {
            crate::observation::failure("transport.fingerprint", &error);
            TransportError::with_source(
                TransportErrorCode::FingerprintTlsAlpnSetFailed,
                "set fingerprinted TLS ALPN",
                error,
            )
        })?;
    }
    Ok(())
}

struct BrotliCertificateDecoder;

impl btls::ssl::CertificateCompressor for BrotliCertificateDecoder {
    const ALGORITHM: btls::ssl::CertificateCompressionAlgorithm =
        btls::ssl::CertificateCompressionAlgorithm::BROTLI;
    const CAN_COMPRESS: bool = false;
    const CAN_DECOMPRESS: bool = true;
    fn decompress<W: std::io::Write>(&self, input: &[u8], output: &mut W) -> std::io::Result<()> {
        brotli::BrotliDecompress(&mut std::io::Cursor::new(input), output)
    }
}

fn btls_version(value: u16) -> TransportResult<btls::ssl::SslVersion> {
    value.try_into().map_err(|_| {
        TransportError::new(
            TransportErrorCode::FingerprintTlsProfileUnsupported,
            "configured TLS version is unsupported",
        )
    })
}

fn btls_key_share(value: u16) -> TransportResult<btls::ssl::KeyShare> {
    match value {
        23 => Ok(btls::ssl::KeyShare::P256),
        24 => Ok(btls::ssl::KeyShare::P384),
        25 => Ok(btls::ssl::KeyShare::P521),
        29 => Ok(btls::ssl::KeyShare::X25519),
        4588 => Ok(btls::ssl::KeyShare::X25519_MLKEM768),
        _ => Err(TransportError::new(
            TransportErrorCode::FingerprintTlsProfileUnsupported,
            "configured TLS key share is unsupported",
        )),
    }
}

fn encode_alpn(protocols: &[Vec<u8>]) -> TransportResult<Vec<u8>> {
    let mut encoded = Vec::new();
    for protocol in protocols {
        let length = u8::try_from(protocol.len()).map_err(|_| {
            TransportError::new(
                TransportErrorCode::FingerprintTlsProfileUnsupported,
                "configured ALPN protocol is too long",
            )
        })?;
        if length == 0 {
            return Err(TransportError::new(
                TransportErrorCode::FingerprintTlsProfileUnsupported,
                "configured ALPN protocol is empty",
            ));
        }
        encoded.push(length);
        encoded.extend_from_slice(protocol);
    }
    Ok(encoded)
}
