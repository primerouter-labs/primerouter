//! TLS and HTTP transport fingerprint configuration.

mod stream;
pub use stream::{TlsConnection, TlsIo, connect_tls_over_stream};

use rustls::{ClientConfig, RootCertStore};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

/// Shared timing from caller-supplied connection start to verified upstream TLS.
///
/// Create a fresh observer before opening TCP, proxy, or Partner streams. Plaintext
/// connections and pool reuse without a new TLS handshake leave it unset.
#[derive(Clone, Debug)]
pub struct ConnectionTimingObserver {
    state: Arc<ConnectionTimingState>,
}

#[derive(Debug)]
struct ConnectionTimingState {
    started_at: Mutex<Instant>,
    elapsed_millis: OnceLock<u64>,
}

impl ConnectionTimingObserver {
    pub fn new(started_at: Instant) -> Self {
        Self {
            state: Arc::new(ConnectionTimingState {
                started_at: Mutex::new(started_at),
                elapsed_millis: OnceLock::new(),
            }),
        }
    }

    pub fn elapsed_millis(&self) -> Option<u64> {
        self.state.elapsed_millis.get().copied()
    }

    pub(crate) fn restart(&self, started_at: Instant) {
        if self.state.elapsed_millis.get().is_none() {
            *self
                .state
                .started_at
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = started_at;
        }
    }

    pub(crate) fn mark_tls_complete(&self) {
        let started_at = *self
            .state
            .started_at
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let elapsed = started_at.elapsed().as_millis();
        if self
            .state
            .elapsed_millis
            .set(elapsed.min(u64::MAX as u128) as u64)
            .is_ok()
        {
            tracing::info!(name: "worker.observation", target: crate::observation::TARGET, observation = "connection_ready",
                stage = "transport.connect_tls", duration_seconds = started_at.elapsed().as_secs_f64());
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct TransportFingerprint {
    pub identity: String,
    pub protocol: TransportProtocol,
    pub tls: TlsFingerprint,
    pub http1: Option<Http1Fingerprint>,
    pub http2: Option<Http2Fingerprint>,
    pub websocket: Option<WebSocketFingerprint>,
    pub pool: Option<TransportPoolFingerprint>,
}

impl Default for TransportFingerprint {
    fn default() -> Self {
        Self {
            identity: "default".to_string(),
            protocol: TransportProtocol::Negotiated,
            tls: TlsFingerprint::default(),
            http1: None,
            http2: None,
            websocket: None,
            pool: None,
        }
    }
}

impl TransportFingerprint {
    pub fn force_http1(&self) -> bool {
        self.protocol == TransportProtocol::Http1
    }

    pub fn uses_raw_http1(&self) -> bool {
        self.http1.is_some()
    }

    pub fn uses_btls(&self) -> bool {
        self.tls.backend == TlsBackend::Btls
    }

    pub fn uses_partitioned_pool(&self) -> bool {
        self.pool.as_ref().is_some_and(|pool| pool.enabled)
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TransportProtocol {
    Negotiated,
    Http1,
    Http2,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct TlsFingerprint {
    pub backend: TlsBackend,
    pub alpn: Vec<Vec<u8>>,
    pub btls: Option<BtlsFingerprint>,
}

impl Default for TlsFingerprint {
    fn default() -> Self {
        Self {
            backend: TlsBackend::Ring,
            alpn: vec![b"h2".to_vec(), b"http/1.1".to_vec()],
            btls: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TlsBackend {
    Ring,
    AwsLc,
    Btls,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct BtlsFingerprint {
    pub minimum_version: u16,
    pub maximum_version: u16,
    pub ocsp_stapling: bool,
    pub signed_cert_timestamps: bool,
    pub grease_enabled: bool,
    pub permute_extensions: bool,
    pub preserve_tls13_cipher_list: bool,
    pub send_renegotiation_scsv: bool,
    pub tls13_ciphers_after_tls12: bool,
    pub send_sigalgs_cert: bool,
    pub omit_session_ticket: bool,
    pub omit_psk_key_exchange_modes: bool,
    pub curves: String,
    pub signature_algorithms: String,
    pub cipher_list: String,
    pub extension_order: Vec<u16>,
    pub key_shares: Vec<u16>,
    pub ech_grease: bool,
    pub application_settings_h2: bool,
    pub brotli_certificate_compression: bool,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Http1Fingerprint {
    pub header_order: Vec<WireHeader>,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct WireHeader {
    pub lookup: String,
    pub wire: String,
    pub source: WireHeaderSource,
    pub default_value: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum WireHeaderSource {
    Request,
    Host,
    KeepAlive,
    ContentLength,
}

#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub struct Http2Fingerprint {
    pub adaptive_window: bool,
    pub initial_stream_window_size: Option<u32>,
    pub initial_connection_window_size: Option<u32>,
    pub max_frame_size: Option<u32>,
    pub max_header_list_size: Option<u32>,
    pub pseudo_header_order: Vec<String>,
    /// Ordinary Header order applied after host values and encoded body framing.
    pub header_order: Vec<WireHeader>,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct WebSocketFingerprint {
    pub header_order: Vec<WireHeader>,
    pub mandatory_headers: WebSocketMandatoryHeaders,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct WebSocketMandatoryHeaders {
    pub host: String,
    pub connection: String,
    pub upgrade: String,
    pub version: String,
    pub key: String,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct TransportPoolFingerprint {
    pub enabled: bool,
    pub idle_timeout_seconds: u64,
    pub max_entries: usize,
    pub max_idle_per_key: usize,
}

pub(crate) fn shared_root_cert_store() -> Arc<RootCertStore> {
    static ROOTS: OnceLock<Arc<RootCertStore>> = OnceLock::new();
    Arc::clone(ROOTS.get_or_init(|| {
        Arc::new(RootCertStore::from_iter(
            webpki_roots::TLS_SERVER_ROOTS.iter().cloned(),
        ))
    }))
}

#[derive(Clone, Eq, Hash, PartialEq)]
struct RustlsClientConfigKey {
    use_aws_lc: bool,
    alpn: Vec<Vec<u8>>,
}

const MAX_CACHED_RUSTLS_CLIENT_CONFIGS: usize = 64;

pub fn default_client_config() -> Arc<ClientConfig> {
    client_config_for_fingerprint(&TransportFingerprint::default())
}

pub fn client_config_for_fingerprint(fingerprint: &TransportFingerprint) -> Arc<ClientConfig> {
    static CACHE: OnceLock<Mutex<std::collections::HashMap<RustlsClientConfigKey, Arc<ClientConfig>>>> =
        OnceLock::new();
    let key = RustlsClientConfigKey {
        use_aws_lc: fingerprint.tls.backend == TlsBackend::AwsLc,
        alpn: fingerprint.tls.alpn.clone(),
    };
    let cache = CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    if let Some(cached) = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .cloned()
    {
        return cached;
    }
    let config = config_with_roots(fingerprint, shared_root_cert_store());
    let mut guard = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(existing) = guard.get(&key).cloned() {
        return existing;
    }
    if guard.len() >= MAX_CACHED_RUSTLS_CLIENT_CONFIGS {
        guard.clear();
    }
    guard.insert(key, Arc::clone(&config));
    config
}

fn config_with_roots(
    fingerprint: &TransportFingerprint,
    roots: impl Into<Arc<RootCertStore>>,
) -> Arc<ClientConfig> {
    let provider = match fingerprint.tls.backend {
        TlsBackend::AwsLc => rustls::crypto::aws_lc_rs::default_provider(),
        TlsBackend::Ring | TlsBackend::Btls => rustls::crypto::ring::default_provider(),
    };
    Arc::new({
        let mut config = ClientConfig::builder_with_provider(provider.into())
            .with_safe_default_protocol_versions()
            .expect("rustls safe default protocol versions must be supported")
            .with_root_certificates(roots)
            .with_no_client_auth();
        config.alpn_protocols = fingerprint.tls.alpn.clone();
        config
    })
}
