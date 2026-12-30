//! Local `127.0.0.1` HTTP `CONNECT` egress proxy bridge for the isolated CPA sidecar.
//!
//! Each CPA credential receives a unique per-credential `http://<auth_id>:<nonce>@127.0.0.1:<port>`
//! proxy URL. Incoming `CONNECT` tunnels authenticate `(auth_id, nonce)`, enforce the upstream
//! host allowlist, open the outbound connection across the credential's configured
//! `PartnerAccountEgressSource` (`AttestedWorker`, `Proxy`, `PartnerClient`, `PartnerProxy`),
//! record `NetworkContext` / `connection` telemetry, and relay raw encrypted TLS frames so CPA
//! performs TLS inside the TEE and Partner Client never sees plaintext.

use crate::application::config::AttestedWorkerConfig;
use crate::application::observation;
use crate::domain::cpa::is_allowed_cpa_upstream_host;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::upstream_route::AttestedWorkerUpstreamRouteMode;
use crate::infrastructure::connection_metrics::ConnectionMetrics;
use crate::infrastructure::cpa::uds_client::HyperIo;
use crate::infrastructure::network_route::NetworkContext;
use crate::infrastructure::partner_upstream::{PartnerProxyTarget, PartnerUpstreamStream};
use crate::infrastructure::proxy_transport::{connect_proxy_endpoint, connect_proxy_over_stream};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use http_body_util::Empty;
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use rand::RngCore;
use rand::rngs::OsRng;
use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tonic::transport::Channel;

#[derive(Clone)]
struct RegisteredProxyCredential {
    nonce: String,
    credential: StoredPartnerCredential,
}

trait AsyncReadWrite: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + ?Sized> AsyncReadWrite for T {}
type BoxedTunnelStream = Pin<Box<dyn AsyncReadWrite>>;

pub(crate) struct CpaEgressProxyBridge {
    port: u16,
    credentials: Arc<RwLock<HashMap<String, RegisteredProxyCredential>>>,
    _accept_task: tokio::task::JoinHandle<()>,
}

impl CpaEgressProxyBridge {
    pub(crate) async fn start(
        config: AttestedWorkerConfig,
        relay_channel: Channel,
    ) -> AttestedWorkerResult<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::InternalGrpcServerOpenFailed,
                "bind CPA local egress CONNECT bridge",
                error,
            )
        })?;
        let port = listener
            .local_addr()
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::InternalGrpcServerOpenFailed,
                    "read CPA egress bridge local port",
                    error,
                )
            })?
            .port();
        let credentials = Arc::new(RwLock::new(HashMap::new()));
        let bridge_creds = credentials.clone();
        let accept_task = tokio::spawn(async move {
            loop {
                let Ok((socket, _peer)) = listener.accept().await else {
                    break;
                };
                let creds = bridge_creds.clone();
                let cfg = config.clone();
                let ch = relay_channel.clone();
                tokio::spawn(async move {
                    let service = service_fn(move |req| {
                        handle_connect_request(req, creds.clone(), cfg.clone(), ch.clone())
                    });
                    if let Err(error) = hyper::server::conn::http1::Builder::new()
                        .preserve_header_case(true)
                        .serve_connection(HyperIo::new(socket), service)
                        .with_upgrades()
                        .await
                    {
                        tracing::debug!(
                            stage = "cpa.egress_bridge",
                            error = %error,
                            "CPA local egress proxy connection closed"
                        );
                    }
                });
            }
        });
        tracing::info!(
            name: "worker.observation",
            target: observation::TARGET,
            observation = "runtime",
            stage = "cpa.egress_bridge",
            state = "listening",
            port = u64::from(port),
            "CPA local HTTP CONNECT egress bridge started"
        );
        Ok(Self {
            port,
            credentials,
            _accept_task: accept_task,
        })
    }

    pub(crate) fn proxy_url_for(&self, credential: &StoredPartnerCredential) -> String {
        self.register_proxy(credential.binding_id(), credential)
    }

    pub(crate) fn register_proxy(
        &self,
        auth_id: &str,
        credential: &StoredPartnerCredential,
    ) -> String {
        let mut guard = self
            .credentials
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let nonce = guard
            .get(auth_id)
            .map(|existing| existing.nonce.clone())
            .unwrap_or_else(random_hex_nonce);
        guard.insert(
            auth_id.to_owned(),
            RegisteredProxyCredential {
                nonce: nonce.clone(),
                credential: credential.clone(),
            },
        );
        format!("http://{auth_id}:{nonce}@127.0.0.1:{}", self.port)
    }

    pub(crate) fn remove(&self, auth_id: &str) {
        self.credentials
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(auth_id);
    }

    pub(crate) fn retain_only(&self, valid_auth_ids: &std::collections::HashSet<String>) {
        self.credentials
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|auth_id, _| valid_auth_ids.contains(auth_id));
    }
}

async fn handle_connect_request(
    req: Request<Incoming>,
    credentials: Arc<RwLock<HashMap<String, RegisteredProxyCredential>>>,
    config: AttestedWorkerConfig,
    relay_channel: Channel,
) -> Result<Response<Empty<Bytes>>, hyper::Error> {
    if req.method() != Method::CONNECT {
        return Ok(status_response(StatusCode::METHOD_NOT_ALLOWED));
    }
    let Some((auth_id, nonce)) = parse_proxy_basic_auth(&req) else {
        return Ok(Response::builder()
            .status(StatusCode::PROXY_AUTHENTICATION_REQUIRED)
            .header("proxy-authenticate", "Basic realm=\"primerouter-cpa-egress\"")
            .body(Empty::new())
            .expect("valid 407 response"));
    };
    let entry = credentials
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&auth_id)
        .filter(|entry| constant_time_eq(entry.nonce.as_bytes(), nonce.as_bytes()))
        .cloned();
    let Some(entry) = entry else {
        return Ok(Response::builder()
            .status(StatusCode::PROXY_AUTHENTICATION_REQUIRED)
            .header("proxy-authenticate", "Basic realm=\"primerouter-cpa-egress\"")
            .body(Empty::new())
            .expect("valid 407 response"));
    };
    let Some(authority) = req.uri().authority() else {
        return Ok(status_response(StatusCode::BAD_REQUEST));
    };
    let host = authority
        .host()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    let port = authority.port_u16().unwrap_or(443);
    if !is_allowed_cpa_upstream_host(
        &host,
        port,
        entry.credential.allowed_upstream_domains(),
        entry.credential.allowed_upstream_domains_exact(),
    ) {
        tracing::warn!(
            name: "worker.observation",
            target: observation::TARGET,
            observation = "connection",
            stage = "cpa.egress_bridge",
            state = "rejected_host",
            target_host = host.as_str(),
            target_port = u64::from(port),
            channel_code = entry.credential.channel_code.as_str(),
            "Rejected CPA outbound target host outside allowlist"
        );
        return Ok(status_response(StatusCode::FORBIDDEN));
    }

    let upstream = match open_egress_tunnel(&config, &relay_channel, &entry.credential, &host, port)
        .await
    {
        Ok(stream) => stream,
        Err(error) => {
            tracing::warn!(
                name: "worker.observation",
                target: observation::TARGET,
                observation = "connection",
                stage = "cpa.egress_bridge",
                state = "connect_failed",
                target_host = host.as_str(),
                target_port = u64::from(port),
                channel_code = entry.credential.channel_code.as_str(),
                error_code = error.error_code(),
                "CPA egress tunnel connect failed"
            );
            return Ok(status_response(StatusCode::BAD_GATEWAY));
        }
    };

    tokio::spawn(async move {
        match hyper::upgrade::on(req).await {
            Ok(upgraded) => {
                let mut client_io = UpgradedTokioIo(upgraded);
                let mut upstream_io = upstream;
                if let Err(error) = tokio::io::copy_bidirectional(&mut client_io, &mut upstream_io)
                    .await
                {
                    tracing::debug!(
                        stage = "cpa.egress_bridge",
                        target_host = host.as_str(),
                        error = %error,
                        "CPA egress tunnel ended"
                    );
                }
                let _ = upstream_io.shutdown().await;
            }
            Err(error) => {
                tracing::debug!(
                    stage = "cpa.egress_bridge",
                    error = %error,
                    "CPA CONNECT upgrade failed"
                );
            }
        }
    });

    Ok(Response::builder()
        .status(StatusCode::OK)
        .body(Empty::new())
        .expect("valid 200 CONNECT response"))
}

async fn open_egress_tunnel(
    config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    credential: &StoredPartnerCredential,
    host: &str,
    port: u16,
) -> AttestedWorkerResult<BoxedTunnelStream> {
    credential.validate_egress_route(&credential.upstream_route)?;
    let effective_proxy = credential.effective_proxy()?;
    let network = NetworkContext::new(
        config,
        relay_channel,
        credential,
        &credential.upstream_route,
        "",
    )?;
    let url = format!("https://{host}:{port}");
    let attempt = network
        .begin(&url, primerouter_core::relay::NetworkTransportKind::Http)
        .await?;
    let diagnostics = ConnectionMetrics::new(
        host,
        port,
        effective_proxy.map(|proxy| proxy.proxy_id.as_str()),
    );
    let timeout = Duration::from_secs(30);
    tracing::info!(
        name: "worker.observation",
        target: observation::TARGET,
        observation = "connection",
        stage = "cpa.egress_bridge",
        state = "connecting",
        egress_source = credential.credential_payload().egress_source.wire_value(),
        route_mode = ?credential.upstream_route.mode,
        proxy_id = effective_proxy.map(|proxy| proxy.proxy_id.as_str()),
        target_host = host,
        target_port = u64::from(port),
        channel_code = credential.channel_code.as_str(),
        "Opening CPA CONNECT egress tunnel"
    );

    let result: AttestedWorkerResult<BoxedTunnelStream> = async {
        match (effective_proxy, credential.upstream_route.mode.clone()) {
            (Some(proxy), AttestedWorkerUpstreamRouteMode::Partner) => {
                let stream = PartnerUpstreamStream::open_measured(
                    config,
                    relay_channel,
                    &credential.upstream_route,
                    host,
                    port,
                    Some(PartnerProxyTarget {
                        proxy_id: Some(&proxy.proxy_id),
                        credential_registration_id: credential.credential_registration_id(),
                        runtime_config_revision: credential.runtime_config_revision(),
                    }),
                    diagnostics.clone(),
                )
                .await
                .map_err(|error| error.into_partner_upstream_error(&credential.llm_provider_id))?;
                Ok(Box::pin(stream) as BoxedTunnelStream)
            }
            (None, AttestedWorkerUpstreamRouteMode::Partner) => {
                let stream = PartnerUpstreamStream::open_measured(
                    config,
                    relay_channel,
                    &credential.upstream_route,
                    host,
                    port,
                    Some(PartnerProxyTarget {
                        proxy_id: None,
                        credential_registration_id: credential.credential_registration_id(),
                        runtime_config_revision: credential.runtime_config_revision(),
                    }),
                    diagnostics.clone(),
                )
                .await
                .map_err(|error| error.into_partner_upstream_error(&credential.llm_provider_id))?;
                Ok(Box::pin(stream) as BoxedTunnelStream)
            }
            (Some(proxy), AttestedWorkerUpstreamRouteMode::AttestedWorker) => {
                let target_host = if !config.upstream.allow_private_addresses {
                    let addrs = primerouter_transport::ssrf::resolve_and_validate_public_host_port(
                        host, port,
                    )
                    .await
                    .map_err(|error| {
                        AttestedWorkerError::upstream_transport(&credential.llm_provider_id, error)
                    })?;
                    addrs.first().map(|addr| addr.ip().to_string())
                } else {
                    None
                };
                let (endpoint, elapsed) = connect_proxy_endpoint(
                    proxy,
                    timeout,
                    config.upstream.allow_private_addresses,
                )
                .await
                .map_err(|error| {
                    AttestedWorkerError::proxy_unavailable(&proxy.display_name, error)
                })?;
                diagnostics.proxy_connected(elapsed);
                let stream = connect_proxy_over_stream(
                    proxy,
                    target_host.as_deref().unwrap_or(host),
                    port,
                    endpoint,
                    timeout,
                )
                .await
                .map_err(|error| {
                    AttestedWorkerError::proxy_unavailable(&proxy.display_name, error)
                })?;
                Ok(Box::pin(stream) as BoxedTunnelStream)
            }
            (None, AttestedWorkerUpstreamRouteMode::AttestedWorker) => {
                let stream = if !config.upstream.allow_private_addresses {
                    let addrs = primerouter_transport::ssrf::resolve_and_validate_public_host_port(
                        host, port,
                    )
                    .await
                    .map_err(|error| {
                        AttestedWorkerError::upstream_transport(&credential.llm_provider_id, error)
                    })?;
                    primerouter_transport::ssrf::connect_validated_tcp(&addrs, timeout)
                        .await
                        .map_err(|error| {
                            AttestedWorkerError::upstream_transport(
                                &credential.llm_provider_id,
                                error,
                            )
                        })?
                } else {
                    let target = if host.contains(':') {
                        format!("[{host}]:{port}")
                    } else {
                        format!("{host}:{port}")
                    };
                    tokio::time::timeout(timeout, TcpStream::connect(target))
                        .await
                        .map_err(|error| {
                            AttestedWorkerError::runtime(
                                AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                                "connect direct CPA upstream TCP socket",
                                error,
                            )
                        })?
                        .map_err(|error| {
                            AttestedWorkerError::runtime(
                                AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                                "connect direct CPA upstream TCP socket",
                                error,
                            )
                        })?
                };
                Ok(Box::pin(stream) as BoxedTunnelStream)
            }
        }
    }
    .await;

    match &result {
        Ok(_) => {
            attempt.finish(
                primerouter_core::relay::NetworkTransportOutcome::Success,
                true,
                crate::infrastructure::network_route::NetworkAttemptPhase::CpaEgressBridge,
                None,
            );
            attempt.flush().await;
        }
        Err(error) => {
            attempt.finish(
                primerouter_core::relay::NetworkTransportOutcome::NetworkFailure,
                false,
                crate::infrastructure::network_route::NetworkAttemptPhase::CpaEgressBridge,
                Some(error),
            );
            attempt.flush().await;
        }
    }
    result
}

fn parse_proxy_basic_auth(req: &Request<Incoming>) -> Option<(String, String)> {
    let header = req
        .headers()
        .get(hyper::header::PROXY_AUTHORIZATION)?
        .to_str()
        .ok()?;
    let encoded = header
        .strip_prefix("Basic ")
        .or_else(|| header.strip_prefix("basic "))?
        .trim();
    let decoded = STANDARD.decode(encoded).ok()?;
    let decoded = String::from_utf8(decoded).ok()?;
    let (auth_id, nonce) = decoded.split_once(':')?;
    if auth_id.is_empty() || nonce.is_empty() {
        return None;
    }
    Some((auth_id.to_string(), nonce.to_string()))
}

fn status_response(status: StatusCode) -> Response<Empty<Bytes>> {
    Response::builder()
        .status(status)
        .body(Empty::new())
        .expect("valid status response")
}

fn random_hex_nonce() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

struct UpgradedTokioIo(hyper::upgrade::Upgraded);

impl AsyncRead for UpgradedTokioIo {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let mut hbuf = hyper::rt::ReadBuf::uninit(unsafe { buf.unfilled_mut() });
        match hyper::rt::Read::poll_read(Pin::new(&mut self.0), cx, hbuf.unfilled()) {
            std::task::Poll::Ready(Ok(())) => {
                let len = hbuf.filled().len();
                unsafe { buf.assume_init(len) };
                buf.advance(len);
                std::task::Poll::Ready(Ok(()))
            }
            other => other,
        }
    }
}

impl AsyncWrite for UpgradedTokioIo {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        hyper::rt::Write::poll_write(Pin::new(&mut self.0), cx, buf)
    }

    fn poll_flush(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        hyper::rt::Write::poll_flush(Pin::new(&mut self.0), cx)
    }

    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        hyper::rt::Write::poll_shutdown(Pin::new(&mut self.0), cx)
    }
}
