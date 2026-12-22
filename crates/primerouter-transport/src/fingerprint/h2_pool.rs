use super::FingerprintedPoolKey;
use crate::error::{TransportError, TransportErrorCode, TransportResult};
use crate::http::async_client::{
    AsyncHttpRequest, AsyncHttpStreamingResponse, HttpProtocol, RequestBody, build_hyper_request,
    handshake_http2_stream, send_http2_request_on_sender, streaming_response_from_hyper,
    timeout_future,
};
use crate::observation;
use crate::tls::TransportFingerprint;
use hyper::client::conn::http2;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tracing::Instrument;

pub(crate) enum PooledHttp2SendError {
    /// A pooled HTTP/2 connection closed before the request was handed off to the wire.
    /// Safe to redial once on a fresh connection.
    StaleBeforeSend(TransportError),
    Fatal(TransportError),
}

struct PooledHttp2Entry {
    id: u64,
    _resource: observation::ResourceGuard,
    sender: http2::SendRequest<RequestBody>,
    last_used: Instant,
}

#[derive(Default)]
struct FingerprintedHttp2Pool {
    entries: HashMap<FingerprintedPoolKey, PooledHttp2Entry>,
}

impl FingerprintedHttp2Pool {
    fn get(
        &mut self,
        key: &FingerprintedPoolKey,
    ) -> Option<(u64, http2::SendRequest<RequestBody>)> {
        self.prune_expired();
        let entry = self.entries.get_mut(key)?;
        if entry.sender.is_closed() {
            self.entries.remove(key);
            return None;
        }
        entry.last_used = Instant::now();
        Some((entry.id, entry.sender.clone()))
    }

    fn put(&mut self, key: FingerprintedPoolKey, id: u64, sender: http2::SendRequest<RequestBody>) {
        if sender.is_closed() {
            return;
        }
        self.prune_expired();
        let max_entries = key
            .profile
            .pool
            .as_ref()
            .map(|config| config.max_entries)
            .unwrap_or(1);
        self.entries.insert(
            key,
            PooledHttp2Entry {
                id,
                _resource: observation::ResourceGuard::new("transport_http2_connections"),
                sender,
                last_used: Instant::now(),
            },
        );
        self.evict_over_limit(max_entries);
    }

    fn evict_if_matching(&mut self, key: &FingerprintedPoolKey, id: u64) {
        if self.entries.get(key).is_some_and(|entry| entry.id == id) {
            self.entries.remove(key);
        }
    }

    fn prune_expired(&mut self) {
        self.entries.retain(|key, entry| {
            let idle_timeout = key
                .profile
                .pool
                .as_ref()
                .map(|config| Duration::from_secs(config.idle_timeout_seconds))
                .unwrap_or_default();
            !entry.sender.is_closed() && entry.last_used.elapsed() < idle_timeout
        });
    }

    fn evict_over_limit(&mut self, max_entries: usize) {
        while self.entries.len() > max_entries.max(1) {
            let Some(oldest_key) = self.oldest_key() else {
                break;
            };
            self.entries.remove(&oldest_key);
        }
    }

    fn oldest_key(&self) -> Option<FingerprintedPoolKey> {
        self.entries
            .iter()
            .min_by_key(|(_key, entry)| entry.last_used)
            .map(|(key, _entry)| key.clone())
    }
}

fn fingerprinted_http2_pool() -> &'static Mutex<FingerprintedHttp2Pool> {
    static POOL: OnceLock<Mutex<FingerprintedHttp2Pool>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(FingerprintedHttp2Pool::default()))
}

fn next_entry_id() -> u64 {
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn get(key: &FingerprintedPoolKey) -> Option<(u64, http2::SendRequest<RequestBody>)> {
    fingerprinted_http2_pool().lock().ok()?.get(key)
}

fn put(key: FingerprintedPoolKey, id: u64, sender: http2::SendRequest<RequestBody>) {
    if let Ok(mut pool) = fingerprinted_http2_pool().lock() {
        pool.put(key, id, sender);
    }
}

fn evict_if_matching(key: &FingerprintedPoolKey, id: u64) {
    if let Ok(mut pool) = fingerprinted_http2_pool().lock() {
        pool.evict_if_matching(key, id);
    }
}

pub(crate) async fn send_over_pooled_http2(
    key: &FingerprintedPoolKey,
    entry_id: u64,
    mut sender: http2::SendRequest<RequestBody>,
    request: AsyncHttpRequest,
    parsed: &reqwest::Url,
    host: &str,
    timeout: Duration,
) -> Result<AsyncHttpStreamingResponse, PooledHttp2SendError> {
    match timeout_future(
        timeout,
        TransportErrorCode::Http2RequestTimedOut,
        "pooled HTTP/2 connection readiness timed out",
        sender.ready(),
    )
    .await
    {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            evict_if_matching(key, entry_id);
            return Err(PooledHttp2SendError::StaleBeforeSend(
                TransportError::hyper(
                    TransportErrorCode::Http2RequestSendFailed,
                    "pooled HTTP/2 connection closed before send",
                    error,
                ),
            ));
        }
        Err(timeout_error) => {
            if sender.is_closed() {
                evict_if_matching(key, entry_id);
            }
            return Err(PooledHttp2SendError::Fatal(timeout_error));
        }
    }
    let hyper_request = build_hyper_request(request, parsed, host, HttpProtocol::Http2)
        .map_err(PooledHttp2SendError::Fatal)?;
    let method = hyper_request.method().clone();
    let mut unsent_on_error = false;
    let response = observation::observe("transport.http2.headers", async {
        let send_result = timeout_future(
            timeout,
            TransportErrorCode::Http2RequestTimedOut,
            "HTTP/2 request timed out",
            sender.try_send_request(hyper_request),
        )
        .await;
        match send_result {
            Ok(Ok(response)) => Ok(response),
            Ok(Err(try_error)) => {
                let unsent = try_error.message().is_some() || try_error.error().is_closed();
                if sender.is_closed() || unsent || try_error.error().is_canceled() {
                    evict_if_matching(key, entry_id);
                }
                unsent_on_error = unsent;
                Err(TransportError::hyper(
                    TransportErrorCode::Http2RequestSendFailed,
                    "send streaming HTTP/2 request",
                    try_error.into_error(),
                ))
            }
            Err(timeout_error) => {
                if sender.is_closed() {
                    evict_if_matching(key, entry_id);
                }
                Err(timeout_error)
            }
        }
    })
    .await;
    match response {
        Ok(response) => streaming_response_from_hyper(
            response,
            &method,
            TransportErrorCode::HttpResponseStreamReadFailed,
        )
        .map_err(PooledHttp2SendError::Fatal),
        Err(error) if unsent_on_error => Err(PooledHttp2SendError::StaleBeforeSend(error)),
        Err(error) => Err(PooledHttp2SendError::Fatal(error)),
    }
}

pub(crate) async fn handshake_and_send_http2_stream<S>(
    stream: S,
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
    let hyper_request = build_hyper_request(request, parsed, host, HttpProtocol::Http2)?;
    let method = hyper_request.method().clone();
    let (mut sender, connection) = handshake_http2_stream(stream, timeout, profile).await?;
    if let Some(key) = pool_key {
        let entry_id = next_entry_id();
        // Insert before spawning the connection driver so driver-exit eviction can
        // never race ahead of insertion.
        put(key.clone(), entry_id, sender.clone());
        let evict_key = key.clone();
        // Do not attach the pooled connection driver to the first request's span.
        tokio::spawn(async move {
            let _ = observation::observe("transport.http2.connection", connection).await;
            evict_if_matching(&evict_key, entry_id);
        });
        let response = send_http2_request_on_sender(
            &mut sender,
            hyper_request,
            timeout,
            "send streaming HTTP/2 request",
        )
        .await;
        match response {
            Ok(response) => streaming_response_from_hyper(
                response,
                &method,
                TransportErrorCode::HttpResponseStreamReadFailed,
            ),
            Err(error) => {
                if sender.is_closed() {
                    evict_if_matching(&key, entry_id);
                }
                Err(error)
            }
        }
    } else {
        tokio::spawn(
            async move {
                let _ = observation::observe("transport.http2.connection", connection).await;
            }
            .in_current_span(),
        );
        let response = send_http2_request_on_sender(
            &mut sender,
            hyper_request,
            timeout,
            "send streaming HTTP/2 request",
        )
        .await?;
        streaming_response_from_hyper(
            response,
            &method,
            TransportErrorCode::HttpResponseStreamReadFailed,
        )
    }
}
