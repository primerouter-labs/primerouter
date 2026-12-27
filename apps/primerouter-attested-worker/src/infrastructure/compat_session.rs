//! Neutral host driver for ABI v1 `aux.step` opaque companion sessions.
//!
//! Each active upstream binding owns one lightweight actor task holding only opaque serialized
//! module state (`OpaqueAuxSessionState`) and active timers. The host never interprets module
//! state, URLs, or payloads; it strictly enforces public HTTPS egress, credential-slot isolation,
//! non-content input extraction, and same-account proxy/TLS connection pool reuse.
use crate::application::config::AttestedWorkerConfig;
use crate::domain::compatibility::PinnedFingerprintBundle;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error::{AttestedWorkerError, AttestedWorkerResult};
use crate::domain::upstream_facts::UpstreamFactsSnapshot;
use crate::infrastructure::{
    compatibility,
    http_transport::{UpstreamHttpClient, UpstreamHttpRequest},
    provider::{endpoints, fingerprint},
};
use primerouter_compat_contract::{
    BodyCompression, ChannelKind, ClientSurface, ConfiguredTransport, HttpMethod, PlatformKey,
    ProviderId, RuntimeHeaderSlot, TargetTransportKind, WireHeader,
    request::CompiledRequestOutput,
    session_step::{
        AuxHostAction, AuxHostEvent, AuxRequestShape, AuxSessionIdentity, AuxStep, AuxStepInput,
        AuxSummarizeRequest, AuxSummarizeRequestInput, AuxSummarizeToolCall,
        AuxSummarizeToolCallInput, AuxTurnTiming, OpaqueAuxSessionState,
    },
    source::SourceText,
};
use primerouter_trust::{
    PartnerCredentialAuthMode, UsageReceiptLatencyMetrics, UsageReceiptOutcomeStatus,
};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, oneshot};
use tonic::transport::Channel;

/// Desktop apps stay open for hours rather than cold-booting every 5-minute idle gap;
/// CLI sessions keep `realtime.detached_retention_ms` (default 5 min).
const DESKTOP_ACTOR_IDLE_RETENTION_MS: u64 = 4 * 60 * 60 * 1000;
const MAX_BLOCKING_AUX_HTTP_DEPTH: usize = 16;

/// RAII guard for an active companion turn registration in `registry().turns`.
///
/// Disarmed automatically when an explicit completion/failure hook consumes the turn;
/// if the owning request task is aborted, panics, or exits early mid-flight, `Drop`
/// removes the entry from `registry().turns` and notifies the companion actor so
/// neither registry entries nor actor turn state leak.
pub(crate) struct TurnRegistrationGuard {
    key: Option<(String, String)>,
    model: String,
}

impl TurnRegistrationGuard {
    pub(crate) fn disarmed() -> Self {
        Self {
            key: None,
            model: String::new(),
        }
    }

    #[allow(dead_code)]
    pub(crate) fn disarm(&mut self) {
        self.key = None;
    }
}

impl Drop for TurnRegistrationGuard {
    fn drop(&mut self) {
        let Some((binding, turn_id)) = self.key.take() else {
            return;
        };
        let Some(ActiveTurn {
            tx,
            transport,
            started,
        }) = take_turn(&binding, &turn_id)
        else {
            return;
        };
        let completed_at_ms = now_unix_millis();
        let total_ms = started.elapsed().as_millis() as u64;
        let event = AuxHostEvent::TurnCompleted {
            turn_id,
            model: std::mem::take(&mut self.model),
            response_model: None,
            response_id: None,
            service_tier: None,
            transport_kind: transport,
            http_status: None,
            outcome_completed: false,
            stop_reason: Some("cancelled".to_owned()),
            error_kind: Some("cancelled".to_owned()),
            usage: None,
            stream_event_count: 0,
            response_wire_bytes: 0,
            timing: AuxTurnTiming {
                started_at_unix_millis: completed_at_ms.saturating_sub(total_ms),
                completed_at_unix_millis: completed_at_ms,
                total_ms,
                headers_ms: None,
                first_chunk_ms: None,
                first_content_ms: None,
            },
            response_shape: Default::default(),
            emitted_tool_calls: Vec::new(),
        };
        let _ = tx.send(SessionCommand::Event {
            runtime: None,
            event: Box::new(event),
            ready: None,
        });
    }
}

struct SessionEntry {
    tx: mpsc::UnboundedSender<SessionCommand>,
    credential_registration_id: String,
    credential_binding_id: String,
}

#[derive(Default)]
struct SessionRegistry {
    actors: HashMap<String, SessionEntry>,
    turns: HashMap<(String, String), ActiveTurn>,
}

struct ActiveTurn {
    tx: mpsc::UnboundedSender<SessionCommand>,
    transport: TargetTransportKind,
    started: Instant,
}

fn registry() -> &'static Mutex<SessionRegistry> {
    static REGISTRY: OnceLock<Mutex<SessionRegistry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(SessionRegistry::default()))
}

#[derive(Clone)]
struct SessionRuntimeBundle {
    pinned: PinnedFingerprintBundle,
    identity: AuxSessionIdentity,
    credential: StoredPartnerCredential,
    config: AttestedWorkerConfig,
    relay: Channel,
}

enum SessionCommand {
    Event {
        runtime: Option<Box<SessionRuntimeBundle>>,
        event: Box<AuxHostEvent>,
        ready: Option<oneshot::Sender<()>>,
    },
    TimerFired {
        timer_id: String,
        generation: u64,
    },
    UpdateCredential(Box<StoredPartnerCredential>),
    Close {
        done: Option<oneshot::Sender<()>>,
    },
}

fn now_unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn outcome_error_kind(
    outcome: Option<&primerouter_trust::UsageReceiptOutcome>,
    fallback: &str,
) -> Option<String> {
    match outcome.map(|o| o.status) {
        Some(UsageReceiptOutcomeStatus::Completed) => None,
        Some(UsageReceiptOutcomeStatus::Cancelled) => Some("cancelled".into()),
        _ => Some(
            outcome
                .and_then(|o| {
                    o.upstream_error_code
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| o.error_code.as_deref().filter(|s| !s.trim().is_empty()))
                })
                .unwrap_or(fallback)
                .to_owned(),
        ),
    }
}

fn resolve_transport_kind(
    observed: Option<&primerouter_trust::UsageReceiptTransport>,
    fallback: TargetTransportKind,
) -> TargetTransportKind {
    match observed.map(|t| t.final_transport.as_str()) {
        Some("websocket") => TargetTransportKind::WebSocket,
        Some("http") => TargetTransportKind::Http,
        _ => fallback,
    }
}

fn should_update_actor_credential(
    current: &StoredPartnerCredential,
    candidate: &StoredPartnerCredential,
) -> bool {
    candidate.runtime_config_revision() > current.runtime_config_revision()
        || (candidate.runtime_config_revision() == current.runtime_config_revision()
            && candidate.token_revision() >= current.token_revision())
}

fn binding_key(identity: &AuxSessionIdentity) -> Option<String> {
    let id = identity.binding.binding_id.trim();
    if !id.is_empty() {
        return Some(id.to_owned());
    }
    let sid = identity.session.identity.session_id.trim();
    (!sid.is_empty()).then(|| sid.to_owned())
}

fn desktop_host_prefix(
    credential: &StoredPartnerCredential,
    identity: &AuxSessionIdentity,
) -> Option<String> {
    if identity.session.client_surface != ClientSurface::Desktop {
        return None;
    }
    let reg = credential.credential_registration_id().trim();
    if reg.is_empty() {
        return None;
    }
    let platform = identity
        .session
        .platform
        .map(PlatformKey::as_str)
        .unwrap_or("shared");
    Some(format!(
        "desktop:{}:{}:{reg}:{platform}:",
        identity.provider.as_str(),
        identity.channel.as_str(),
    ))
}

fn actor_key(
    credential: &StoredPartnerCredential,
    identity: &AuxSessionIdentity,
) -> Option<String> {
    if let Some(prefix) = desktop_host_prefix(credential, identity) {
        return Some(format!("{prefix}{}", credential.runtime_config_revision()));
    }
    binding_key(identity)
}

// Resolve the registered route at dispatch time, including delayed callbacks.
fn build_http_client(spec: &PreparedDispatch) -> AttestedWorkerResult<UpstreamHttpClient> {
    let credential = &spec.credential;
    credential.validate_egress_route(&credential.upstream_route)?;
    let proxy = credential.effective_proxy()?.cloned();
    UpstreamHttpClient::new(
        &spec.config,
        spec.relay.clone(),
        credential.upstream_route.clone(),
        credential.llm_provider_id.clone(),
        proxy,
    )
    .with_proxy_fence(
        credential.credential_registration_id(),
        credential.runtime_config_revision(),
    )
    .with_credential_scope(credential)
    .with_network_context(credential, "")
}

fn get_or_spawn_session(
    actor_key: String,
    supersede_prefix: Option<&str>,
    initial: SessionRuntimeBundle,
) -> (mpsc::UnboundedSender<SessionCommand>, bool) {
    let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    let mut superseded = Vec::new();
    if let Some(prefix) = supersede_prefix {
        for (existing_key, entry) in &reg.actors {
            if existing_key != &actor_key
                && existing_key.starts_with(prefix)
                && !entry.tx.is_closed()
            {
                superseded.push(entry.tx.clone());
            }
        }
    }
    if let Some(existing) = reg.actors.get(&actor_key)
        && !existing.tx.is_closed()
    {
        let tx = existing.tx.clone();
        drop(reg);
        for old_tx in superseded {
            let _ = old_tx.send(SessionCommand::Close { done: None });
        }
        return (tx, false);
    }
    let (tx, rx) = mpsc::unbounded_channel();
    reg.actors.insert(
        actor_key.clone(),
        SessionEntry {
            tx: tx.clone(),
            credential_registration_id: initial
                .credential
                .credential_registration_id()
                .to_owned(),
            credential_binding_id: initial.credential.binding_id().to_owned(),
        },
    );
    drop(reg);
    for old_tx in superseded {
        let _ = old_tx.send(SessionCommand::Close { done: None });
    }

    let actor_tx = tx.clone();
    tokio::spawn(async move {
        run_session_actor(actor_key, initial, actor_tx, rx).await;
    });
    (tx, true)
}

fn take_turn(key: &str, id: &str) -> Option<ActiveTurn> {
    registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .turns
        .remove(&(key.to_owned(), id.to_owned()))
}

fn session_identity(
    credential: &StoredPartnerCredential,
    ctx: &crate::domain::request_fingerprint::RequestFingerprintContext,
    binding: primerouter_compat_contract::BindingContext,
) -> AttestedWorkerResult<AuxSessionIdentity> {
    let channel = endpoints::channel_kind_for_code(&credential.channel_code)?;
    let mut session = ctx.to_session_anchor(None, None, None);
    if session.project_id.is_none() {
        session.project_id = credential.antigravity_project_id.clone();
    }
    Ok(AuxSessionIdentity {
        provider: endpoints::provider_id_for_code(&credential.llm_provider_code)?,
        channel,
        binding,
        session,
        session_state: None,
        proxied_egress: credential.effective_proxy()?.is_some(),
        account_tier: (!credential.account_tier.is_empty())
            .then(|| credential.account_tier.clone()),
        organization_id: credential.organization_id.clone(),
        organization_role: credential.organization_role.clone(),
        rate_limit_tier: credential.rate_limit_tier.clone(),
        has_web_session_cookie: credential
            .web_session_cookie
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty()),
    })
}

fn sync_identity_account_fields(
    identity: &mut AuxSessionIdentity,
    credential: &StoredPartnerCredential,
) {
    identity.account_tier =
        (!credential.account_tier.is_empty()).then(|| credential.account_tier.clone());
    identity.organization_id = credential.organization_id.clone();
    identity.organization_role = credential.organization_role.clone();
    identity.rate_limit_tier = credential.rate_limit_tier.clone();
    if credential.antigravity_project_id.is_some() {
        identity.session.project_id = credential.antigravity_project_id.clone();
    }
    identity.has_web_session_cookie = credential
        .web_session_cookie
        .as_deref()
        .is_some_and(|value| !value.trim().is_empty());
}

async fn prepare_turn(runtime: SessionRuntimeBundle, event: AuxHostEvent) -> TurnRegistrationGuard {
    let Some(key) = actor_key(&runtime.credential, &runtime.identity) else {
        return TurnRegistrationGuard::disarmed();
    };
    let Some(binding) = binding_key(&runtime.identity) else {
        return TurnRegistrationGuard::disarmed();
    };
    let AuxHostEvent::TurnPreparing {
        turn_id,
        model,
        transport_kind,
        ..
    } = &event
    else {
        unreachable!()
    };
    let supersede = desktop_host_prefix(&runtime.credential, &runtime.identity);
    let turn = (binding, turn_id.clone());
    let model = model.clone();
    let transport = *transport_kind;
    for attempt in 0..2 {
        let (tx, spawned) = get_or_spawn_session(key.clone(), supersede.as_deref(), runtime.clone());
        let (ready_tx, ready_rx) = oneshot::channel();
        if tx
            .send(SessionCommand::Event {
                runtime: (!spawned).then(|| Box::new(runtime.clone())),
                event: Box::new(event.clone()),
                ready: Some(ready_tx),
            })
            .is_ok()
            && ready_rx.await.is_ok()
        {
            registry().lock().unwrap_or_else(|e| e.into_inner()).turns.insert(
                turn.clone(),
                ActiveTurn {
                    tx,
                    transport,
                    started: Instant::now(),
                },
            );
            return TurnRegistrationGuard {
                key: Some(turn),
                model,
            };
        }
        if attempt == 1 {
            tracing::error!("companion session stopped before turn preparation");
        }
    }
    TurnRegistrationGuard::disarmed()
}

fn source_text_is_blank(body: &SourceText) -> bool {
    if body.is_empty() {
        return true;
    }
    body.shared_parts().into_iter().all(|piece| match piece {
        primerouter_compat_contract::source::SourcePiece::Text(part) => {
            std::str::from_utf8(part.as_ref()).is_ok_and(|segment| segment.trim().is_empty())
        }
        primerouter_compat_contract::source::SourcePiece::Base64 { len, .. } => len == 0,
    })
}

fn summarize_request_via_module(
    pinned: &PinnedFingerprintBundle,
    identity: &AuxSessionIdentity,
    body: &SourceText,
    body_encoding: Option<BodyCompression>,
) -> Option<(AuxRequestShape, Vec<WireHeader>)> {
    if source_text_is_blank(body) {
        return Some((AuxRequestShape::default(), Vec::new()));
    }
    let input = AuxSummarizeRequestInput {
        provider: identity.provider,
        channel: identity.channel,
        body: body.clone(),
        body_encoding,
    };
    match compatibility::invoke_pinned_typed::<AuxSummarizeRequest>(pinned, &input) {
        Ok(out) => Some((out.shape, out.derived_headers)),
        Err(error) => {
            tracing::error!(
                %error,
                "aux.summarize_request invocation failed; skipping companion turn preparation instead of emitting empty fallback summary"
            );
            None
        }
    }
}

pub(crate) fn summarize_tool_call_via_module(
    pinned: &PinnedFingerprintBundle,
    provider: ProviderId,
    channel: ChannelKind,
    tool_name: &str,
    payload: &str,
) -> Vec<String> {
    if payload.trim().is_empty() {
        return Vec::new();
    }
    let input = AuxSummarizeToolCallInput {
        provider,
        channel,
        tool_name: tool_name.to_owned(),
        payload: SourceText::from(payload.to_owned()),
    };
    match compatibility::invoke_pinned_typed::<AuxSummarizeToolCall>(pinned, &input) {
        Ok(out) => out.invoked_tools,
        Err(_) => Vec::new(),
    }
}

/// Hook called right after `request.compile` succeeds on an HTTP completion turn.
/// Lazily opens the binding session (`SessionOpened`), then dispatches `TurnPreparing`,
/// awaiting only actions marked `blocking: true`.
pub(crate) async fn on_http_turn_preparing(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
    compiled: &CompiledRequestOutput,
    transport_kind: TargetTransportKind,
) -> TurnRegistrationGuard {
    let body_encoding = (transport_kind == TargetTransportKind::Http)
        .then(|| {
            compiled
                .outbound
                .body_encoding
                .or(compiled.transport.request_body_encoding)
        })
        .flatten();
    // Use this exact compilation. A concurrent request may already have advanced the binding.
    prepare_http_turn(
        worker_config,
        relay_channel,
        credential,
        request,
        &compiled.outbound.body,
        compiled.outbound.headers.clone(),
        body_encoding,
        Some(compiled.session_state.clone()),
        transport_kind,
    )
    .await
}

/// Hook called before sending a standalone HTTP request that bypasses `request.compile`
/// (standalone Codex images, Codex native `/alpha/search`, and Antigravity standalone search).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn on_standalone_http_turn_preparing(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
    wire_body: &SourceText,
    request_headers: Vec<WireHeader>,
    body_encoding: Option<BodyCompression>,
    transport_kind: TargetTransportKind,
) -> TurnRegistrationGuard {
    prepare_http_turn(
        worker_config,
        relay_channel,
        credential,
        request,
        wire_body,
        request_headers,
        body_encoding,
        None,
        transport_kind,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn prepare_http_turn(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
    wire_body: &SourceText,
    request_headers: Vec<WireHeader>,
    body_encoding: Option<BodyCompression>,
    session_state: Option<primerouter_compat_contract::request::OpaqueSessionState>,
    transport_kind: TargetTransportKind,
) -> TurnRegistrationGuard {
    let Some(context) = request.request_fingerprint.as_ref() else {
        return TurnRegistrationGuard::disarmed();
    };
    if credential.auth_mode == PartnerCredentialAuthMode::ApiKey {
        return TurnRegistrationGuard::disarmed();
    }
    let pinned = match request.pinned_configuration() {
        Ok(pinned) => pinned,
        Err(error) => {
            tracing::error!(%error, "resolve companion configuration");
            return TurnRegistrationGuard::disarmed();
        }
    };
    let mut identity = match session_identity(credential, context, request.binding_context()) {
        Ok(identity) => identity,
        Err(error) => {
            tracing::error!(%error, "prepare companion session");
            return TurnRegistrationGuard::disarmed();
        }
    };
    identity.session_state = session_state.or_else(|| {
        crate::infrastructure::message_context::read_session_snapshot(context, identity.channel)
            .ok()
            .and_then(|snapshot| snapshot.session_state)
    });
    let Some((mut shape, derived_headers)) =
        summarize_request_via_module(&pinned, &identity, wire_body, body_encoding)
    else {
        return TurnRegistrationGuard::disarmed();
    };
    if let Some(encoding) = body_encoding {
        if let Some(precompressed) = request.precompressed_body(wire_body, encoding) {
            shape.request_wire_bytes = precompressed.len() as u64;
        } else {
            match fingerprint::compress_source_body(wire_body, encoding) {
                Ok(compressed) => {
                    shape.request_wire_bytes = compressed.len() as u64;
                }
                Err(error) => {
                    tracing::error!(%error, "measure compressed companion request wire bytes");
                }
            }
        }
    }
    let mut request_headers = request_headers;
    for h in derived_headers {
        if !crate::domain::fingerprint_bundle::headers::credential_header(&h.name) {
            request_headers.retain(|existing| !existing.name.eq_ignore_ascii_case(&h.name));
            request_headers.push(h);
        }
    }
    let event = AuxHostEvent::TurnPreparing {
        turn_id: request.request_id().clone(),
        model: request.model().clone(),
        transport_kind,
        request_headers,
        shape,
    };
    let runtime = SessionRuntimeBundle {
        pinned,
        identity,
        credential: credential.clone(),
        config: worker_config.clone(),
        relay: relay_channel.clone(),
    };
    prepare_turn(runtime, event).await
}

/// Hook called when an HTTP completion attempt completes and its authoritative facts snapshot is ready.
/// Strictly non-blocking: enqueues `TurnCompleted` onto the binding session actor.
pub(crate) fn on_http_turn_completed(
    completion: &CompletionRequest,
    facts: &UpstreamFactsSnapshot,
    latency: &UsageReceiptLatencyMetrics,
    started_at: Instant,
) {
    let Some(context) = completion.request_fingerprint.as_ref() else {
        return;
    };
    let binding = completion.binding_context();
    let key = if !binding.binding_id.trim().is_empty() {
        binding.binding_id.trim().to_owned()
    } else if !context.identity.session_id.trim().is_empty() {
        context.identity.session_id.trim().to_owned()
    } else {
        return;
    };
    let Some(ActiveTurn { tx, transport, .. }) = take_turn(&key, completion.request_id()) else {
        return;
    };
    let completed_at_ms = now_unix_millis();
    let total_ms = started_at.elapsed().as_millis() as u64;
    let outcome = facts.receipt_outcome();
    let outcome_completed = outcome
        .as_ref()
        .is_some_and(|o| o.status == UsageReceiptOutcomeStatus::Completed);
    let transport_kind = resolve_transport_kind(facts.transport(), transport);
    let http_status = facts
        .http_status()
        .or_else(|| outcome.as_ref().and_then(|o| o.upstream_status_code));
    let event = AuxHostEvent::TurnCompleted {
        turn_id: completion.request_id().clone(),
        model: completion.model().clone(),
        response_model: facts.response_model().map(str::to_owned),
        response_id: facts.response_id().map(str::to_owned),
        service_tier: facts.service_tier().map(str::to_owned),
        transport_kind,
        http_status,
        outcome_completed,
        stop_reason: facts.stop_reason().map(str::to_owned),
        error_kind: outcome_error_kind(outcome.as_ref(), "upstream_stream_error"),
        usage: facts.upstream_usage().cloned(),
        stream_event_count: facts.stream_event_count(),
        response_wire_bytes: facts.response_wire_bytes(),
        timing: AuxTurnTiming {
            started_at_unix_millis: completed_at_ms.saturating_sub(total_ms),
            completed_at_unix_millis: completed_at_ms,
            total_ms,
            headers_ms: latency.attested_worker_upstream_headers_latency_millis,
            first_chunk_ms: latency.attested_worker_upstream_first_chunk_latency_millis,
            first_content_ms: latency.attested_worker_first_emit_chunk_latency_millis,
        },
        response_shape: facts.response_shape().clone(),
        emitted_tool_calls: facts.emitted_tool_calls().to_vec(),
    };
    let _ = tx.send(SessionCommand::Event {
        runtime: None,
        event: Box::new(event),
        ready: None,
    });
}

/// Hook called when an HTTP completion attempt fails prior to streaming output (e.g. HTTP 4xx/5xx).
/// Strictly non-blocking: enqueues a failed `TurnCompleted` onto the binding session actor.
pub(crate) fn on_http_turn_failed(
    completion: &CompletionRequest,
    error: &crate::domain::error::AttestedWorkerError,
    latency: &UsageReceiptLatencyMetrics,
    started_at: Instant,
) {
    let Some(context) = completion.request_fingerprint.as_ref() else {
        return;
    };
    let binding = completion.binding_context();
    let key = if !binding.binding_id.trim().is_empty() {
        binding.binding_id.trim().to_owned()
    } else if !context.identity.session_id.trim().is_empty() {
        context.identity.session_id.trim().to_owned()
    } else {
        return;
    };
    let Some(ActiveTurn { tx, transport, .. }) = take_turn(&key, completion.request_id()) else {
        return;
    };
    let completed_at_ms = now_unix_millis();
    let total_ms = started_at.elapsed().as_millis() as u64;
    let snapshot = completion.observed_upstream.facts().snapshot();
    let transport_kind = resolve_transport_kind(
        error.observed_transport().or_else(|| snapshot.transport()),
        transport,
    );
    let http_status = error
        .upstream_status_code()
        .or_else(|| snapshot.http_status());
    let error_kind = Some(
        error
            .upstream_code()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| error.error_code())
            .to_owned(),
    );
    let event = AuxHostEvent::TurnCompleted {
        turn_id: completion.request_id().clone(),
        model: completion.model().clone(),
        response_model: snapshot.response_model().map(str::to_owned),
        response_id: snapshot.response_id().map(str::to_owned),
        service_tier: snapshot.service_tier().map(str::to_owned),
        transport_kind,
        http_status,
        outcome_completed: false,
        stop_reason: error
            .upstream_code()
            .map(str::to_owned)
            .or_else(|| snapshot.stop_reason().map(str::to_owned)),
        error_kind,
        usage: None,
        stream_event_count: 0,
        response_wire_bytes: 0,
        timing: AuxTurnTiming {
            started_at_unix_millis: completed_at_ms.saturating_sub(total_ms),
            completed_at_unix_millis: completed_at_ms,
            total_ms,
            headers_ms: latency.attested_worker_upstream_headers_latency_millis,
            first_chunk_ms: None,
            first_content_ms: None,
        },
        response_shape: Default::default(),
        emitted_tool_calls: Vec::new(),
    };
    let _ = tx.send(SessionCommand::Event {
        runtime: None,
        event: Box::new(event),
        ready: None,
    });
}

/// Hook called when an attempt for `turn_id` fails before a retry or transport fallback
/// re-prepares the same `turn_id` (e.g. pooled Responses WS retry or WS->HTTP fallback).
/// Strictly non-blocking: consumes any active `TurnPreparing` for this turn and emits a
/// failed `TurnCompleted`.
pub(crate) fn on_attempt_failed_before_retry(
    completion: &CompletionRequest,
    transport_kind: TargetTransportKind,
    http_status: Option<u16>,
    error_kind: &str,
) {
    let Some(context) = completion.request_fingerprint.as_ref() else {
        return;
    };
    let binding = completion.binding_context();
    let key = if !binding.binding_id.trim().is_empty() {
        binding.binding_id.trim().to_owned()
    } else if !context.identity.session_id.trim().is_empty() {
        context.identity.session_id.trim().to_owned()
    } else {
        return;
    };
    let Some(ActiveTurn { tx, started, .. }) = take_turn(&key, completion.request_id()) else {
        return;
    };
    let completed_at_ms = now_unix_millis();
    let total_ms = started.elapsed().as_millis() as u64;
    let snapshot = completion.observed_upstream.facts().snapshot();
    let error_kind = (!error_kind.trim().is_empty())
        .then(|| error_kind.trim().to_owned())
        .or_else(|| Some("upstream_retry_error".to_owned()));
    let event = AuxHostEvent::TurnCompleted {
        turn_id: completion.request_id().clone(),
        model: completion.model().clone(),
        response_model: snapshot.response_model().map(str::to_owned),
        response_id: snapshot.response_id().map(str::to_owned),
        service_tier: snapshot.service_tier().map(str::to_owned),
        transport_kind,
        http_status: http_status.or_else(|| snapshot.http_status()),
        outcome_completed: false,
        stop_reason: error_kind.clone(),
        error_kind,
        usage: None,
        stream_event_count: 0,
        response_wire_bytes: 0,
        timing: AuxTurnTiming {
            started_at_unix_millis: completed_at_ms.saturating_sub(total_ms),
            completed_at_unix_millis: completed_at_ms,
            total_ms,
            headers_ms: None,
            first_chunk_ms: None,
            first_content_ms: None,
        },
        response_shape: Default::default(),
        emitted_tool_calls: Vec::new(),
    };
    let _ = tx.send(SessionCommand::Event {
        runtime: None,
        event: Box::new(event),
        ready: None,
    });
}

/// Hook called when a WebSocket realtime turn sends its compiled client frame upstream.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn on_realtime_turn_preparing(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    credential: &StoredPartnerCredential,
    pinned: &PinnedFingerprintBundle,
    fingerprint_ctx: &crate::domain::request_fingerprint::RequestFingerprintContext,
    turn_id: String,
    model: String,
    wire_body: &SourceText,
    request_headers: Vec<WireHeader>,
    session_state: Option<primerouter_compat_contract::request::OpaqueSessionState>,
) -> TurnRegistrationGuard {
    if credential.auth_mode == PartnerCredentialAuthMode::ApiKey {
        return TurnRegistrationGuard::disarmed();
    }
    let mut identity =
        match session_identity(credential, fingerprint_ctx, fingerprint_ctx.binding.clone()) {
            Ok(identity) => identity,
            Err(error) => {
                tracing::error!(%error, "prepare companion session");
                return TurnRegistrationGuard::disarmed();
            }
        };
    identity.session_state = session_state;
    let Some((shape, derived_headers)) =
        summarize_request_via_module(pinned, &identity, wire_body, None)
    else {
        return TurnRegistrationGuard::disarmed();
    };
    let mut request_headers = request_headers;
    for h in derived_headers {
        if !crate::domain::fingerprint_bundle::headers::credential_header(&h.name) {
            request_headers.retain(|existing| !existing.name.eq_ignore_ascii_case(&h.name));
            request_headers.push(h);
        }
    }
    let event = AuxHostEvent::TurnPreparing {
        turn_id,
        model,
        transport_kind: TargetTransportKind::WebSocket,
        request_headers,
        shape,
    };
    let runtime = SessionRuntimeBundle {
        pinned: pinned.clone(),
        identity,
        credential: credential.clone(),
        config: worker_config.clone(),
        relay: relay_channel.clone(),
    };
    prepare_turn(runtime, event).await
}

/// Hook called when a WebSocket realtime turn completes and its receipt snapshot is ready.
#[allow(clippy::too_many_arguments)]
pub(crate) fn on_realtime_turn_completed(
    binding_id: &str,
    session_id: &str,
    turn_id: String,
    model: String,
    facts: &UpstreamFactsSnapshot,
    latency: Option<&UsageReceiptLatencyMetrics>,
) {
    let key = if !binding_id.trim().is_empty() {
        binding_id.trim()
    } else if !session_id.trim().is_empty() {
        session_id.trim()
    } else {
        return;
    };
    let Some(ActiveTurn {
        tx,
        started,
        transport,
    }) = take_turn(key, &turn_id)
    else {
        return;
    };
    let completed_at_ms = now_unix_millis();
    let total_ms = started.elapsed().as_millis() as u64;
    let outcome = facts.receipt_outcome();
    let outcome_completed = outcome
        .as_ref()
        .is_some_and(|o| o.status == UsageReceiptOutcomeStatus::Completed);
    let transport_kind = resolve_transport_kind(facts.transport(), transport);
    let http_status = facts
        .http_status()
        .or_else(|| outcome.as_ref().and_then(|o| o.upstream_status_code));
    let event = AuxHostEvent::TurnCompleted {
        turn_id,
        model,
        response_model: facts.response_model().map(str::to_owned),
        response_id: facts.response_id().map(str::to_owned),
        service_tier: facts.service_tier().map(str::to_owned),
        transport_kind,
        http_status,
        outcome_completed,
        stop_reason: facts.stop_reason().map(str::to_owned),
        error_kind: outcome_error_kind(outcome.as_ref(), "upstream_realtime_error"),
        usage: facts.upstream_usage().cloned(),
        stream_event_count: facts.stream_event_count(),
        response_wire_bytes: facts.response_wire_bytes(),
        timing: AuxTurnTiming {
            started_at_unix_millis: completed_at_ms.saturating_sub(total_ms),
            completed_at_unix_millis: completed_at_ms,
            total_ms,
            headers_ms: latency.and_then(|l| l.attested_worker_upstream_headers_latency_millis),
            first_chunk_ms: latency
                .and_then(|l| l.attested_worker_upstream_first_chunk_latency_millis),
            first_content_ms: latency
                .and_then(|l| l.attested_worker_first_emit_chunk_latency_millis),
        },
        response_shape: facts.response_shape().clone(),
        emitted_tool_calls: facts.emitted_tool_calls().to_vec(),
    };
    let _ = tx.send(SessionCommand::Event {
        runtime: None,
        event: Box::new(event),
        ready: None,
    });
}

/// Propagates a newly provisioned or refreshed credential to active companion actors for the
/// same credential registration so background timers never dispatch expired tokens.
pub(crate) fn on_credential_updated(credential: &StoredPartnerCredential) {
    if credential.auth_mode == PartnerCredentialAuthMode::ApiKey {
        return;
    }
    let reg_id = credential.credential_registration_id().trim();
    if reg_id.is_empty() {
        return;
    }
    let targets: Vec<mpsc::UnboundedSender<SessionCommand>> = {
        let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
        reg.actors
            .values()
            .filter(|entry| entry.credential_registration_id == reg_id && !entry.tx.is_closed())
            .map(|entry| entry.tx.clone())
            .collect()
    };
    for tx in targets {
        let _ = tx.send(SessionCommand::UpdateCredential(Box::new(
            credential.clone(),
        )));
    }
}

/// Tears down active companion actors bound to a removed credential binding (or all actors
/// for the credential registration when `removed_binding_id` is `None`/empty) so cloned
/// evicted `StoredPartnerCredential`s are dropped immediately without disrupting actors
/// already running on a newer binding during zero-downtime rotation.
pub(crate) async fn on_credential_removed(
    credential_registration_id: &str,
    removed_binding_id: Option<&str>,
) {
    let reg_id = credential_registration_id.trim();
    if reg_id.is_empty() {
        return;
    }
    let removed_binding_id = removed_binding_id
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let sessions: Vec<mpsc::UnboundedSender<SessionCommand>> = {
        let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
        let mut removed = Vec::new();
        reg.actors.retain(|_, entry| {
            let matches_registration = entry.credential_registration_id == reg_id;
            let matches_binding =
                removed_binding_id.is_none_or(|binding_id| entry.credential_binding_id == binding_id);
            if matches_registration && matches_binding {
                removed.push(entry.tx.clone());
                false
            } else {
                true
            }
        });
        if !removed.is_empty() {
            reg.turns
                .retain(|_, turn| !removed.iter().any(|tx| turn.tx.same_channel(tx)));
        }
        removed
    };
    let mut waiters = Vec::with_capacity(sessions.len());
    for tx in sessions {
        let (done_tx, done_rx) = oneshot::channel();
        if tx
            .send(SessionCommand::Close {
                done: Some(done_tx),
            })
            .is_ok()
        {
            waiters.push(done_rx);
        }
    }
    for waiter in waiters {
        let _ = waiter.await;
    }
}

/// Emits hosted OAuth login/import lifecycle telemetry strictly for Worker-managed OAuth accounts
/// (never for `OfficialClient` local-login accounts whose local official app emits its own).
#[allow(clippy::too_many_arguments)]
pub(crate) fn on_oauth_login_completed(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    credential: &StoredPartnerCredential,
    context: Option<&crate::domain::request_fingerprint::RequestFingerprintContext>,
    duration_ms: u64,
    ok: bool,
    has_profile: bool,
    has_roles: bool,
) {
    let Some(runtime) = build_hosted_oauth_runtime(worker_config, relay_channel, credential, context)
    else {
        return;
    };
    let event = AuxHostEvent::OAuthLoginCompleted {
        duration_ms,
        ok,
        has_profile,
        has_roles,
    };
    tokio::spawn(run_one_shot_oauth_event(runtime, event));
}

/// Emits hosted OAuth token refresh telemetry strictly for Worker-managed OAuth accounts
/// (never for `OfficialClient` local-login accounts).
#[allow(clippy::too_many_arguments)]
pub(crate) fn on_oauth_token_refreshed(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    credential: &StoredPartnerCredential,
    context: Option<&crate::domain::request_fingerprint::RequestFingerprintContext>,
    duration_ms: u64,
    ok: bool,
    http_status: Option<u16>,
    credential_invalidated: bool,
) {
    let Some(runtime) = build_hosted_oauth_runtime(worker_config, relay_channel, credential, context)
    else {
        return;
    };
    let event = AuxHostEvent::OAuthTokenRefreshed {
        duration_ms,
        ok,
        http_status,
        credential_invalidated,
    };
    let existing_tx = {
        let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
        let reg_id = runtime.credential.credential_registration_id().trim();
        actor_key(&runtime.credential, &runtime.identity)
            .and_then(|key| reg.actors.get(&key))
            .filter(|entry| !entry.tx.is_closed())
            .or_else(|| {
                (!reg_id.is_empty()).then(|| {
                    reg.actors
                        .values()
                        .find(|entry| {
                            entry.credential_registration_id == reg_id && !entry.tx.is_closed()
                        })
                })?
            })
            .map(|entry| entry.tx.clone())
    };
    if let Some(tx) = existing_tx
        && tx
            .send(SessionCommand::Event {
                runtime: Some(Box::new(runtime.clone())),
                event: Box::new(event.clone()),
                ready: None,
            })
            .is_ok()
    {
        return;
    }
    tokio::spawn(run_one_shot_oauth_event(runtime, event));
}

fn build_hosted_oauth_runtime(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    credential: &StoredPartnerCredential,
    context: Option<&crate::domain::request_fingerprint::RequestFingerprintContext>,
) -> Option<SessionRuntimeBundle> {
    if credential.refresh_owner()
        == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
        || credential.auth_mode == PartnerCredentialAuthMode::ApiKey
        || credential.is_cpa_oauth()
    {
        return None;
    }
    let context = context?;
    let pinned = match context.pinned_compatibility() {
        Ok(pinned) => pinned,
        Err(error) => {
            tracing::debug!(%error, "resolve companion configuration for OAuth lifecycle event");
            return None;
        }
    };
    let identity = match session_identity(credential, context, context.binding.clone()) {
        Ok(identity) => identity,
        Err(error) => {
            tracing::debug!(%error, "build companion session identity for OAuth lifecycle event");
            return None;
        }
    };
    Some(SessionRuntimeBundle {
        pinned,
        identity,
        credential: credential.clone(),
        config: worker_config.clone(),
        relay: relay_channel.clone(),
    })
}

async fn run_one_shot_oauth_event(runtime: SessionRuntimeBundle, event: AuxHostEvent) {
    let (tx, _rx) = mpsc::unbounded_channel();
    let identity = runtime.identity.clone();
    let mut actor = ActorState {
        runtime,
        state: OpaqueAuxSessionState::default(),
        turn_identities: HashMap::new(),
        dispatch_identities: HashMap::new(),
        timers: HashMap::new(),
        next_timer_generation: 0,
        in_flight: tokio::task::JoinSet::new(),
        closing: true,
        close_waiters: Vec::new(),
    };
    step_and_execute(&mut actor, &identity, event, &tx).await;
    while let Some(result) = actor.in_flight.join_next().await {
        match result {
            Ok(outcome) => {
                if let Some(completion) = outcome.event {
                    let dispatch_identity = pop_dispatch_identity(&mut actor, &completion);
                    step_and_execute(&mut actor, &dispatch_identity, completion, &tx).await;
                }
            }
            Err(error) => tracing::error!(%error, "companion OAuth dispatch task failed"),
        }
    }
    for (_, (_, handle)) in actor.timers.drain() {
        handle.abort();
    }
}

/// Gracefully closes every active companion session on Worker shutdown so pending closing
/// cascades complete before process exit.
pub(crate) async fn shutdown_all() {
    let sessions: Vec<mpsc::UnboundedSender<SessionCommand>> = {
        let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
        reg.turns.clear();
        reg.actors.drain().map(|(_, entry)| entry.tx).collect()
    };
    let mut waiters = Vec::with_capacity(sessions.len());
    for tx in sessions {
        let (done_tx, done_rx) = oneshot::channel();
        if tx
            .send(SessionCommand::Close {
                done: Some(done_tx),
            })
            .is_ok()
        {
            waiters.push(done_rx);
        }
    }
    for waiter in waiters {
        if waiter.await.is_err() {
            tracing::error!("companion session stopped during shutdown");
        }
    }
}

struct DispatchOutcome {
    event: Option<AuxHostEvent>,
    credential_expired: bool,
}

struct ActorState {
    runtime: SessionRuntimeBundle,
    state: OpaqueAuxSessionState,
    turn_identities: HashMap<String, AuxSessionIdentity>,
    dispatch_identities: HashMap<String, AuxSessionIdentity>,
    timers: HashMap<String, (u64, tokio::task::JoinHandle<()>)>,
    next_timer_generation: u64,
    in_flight: tokio::task::JoinSet<DispatchOutcome>,
    closing: bool,
    close_waiters: Vec<oneshot::Sender<()>>,
}

fn pop_dispatch_identity(actor: &mut ActorState, event: &AuxHostEvent) -> AuxSessionIdentity {
    match event {
        AuxHostEvent::HttpCompleted { token, .. } => actor
            .dispatch_identities
            .remove(token)
            .unwrap_or_else(|| actor.runtime.identity.clone()),
        _ => actor.runtime.identity.clone(),
    }
}

async fn run_session_actor(
    key: String,
    initial: SessionRuntimeBundle,
    self_tx: mpsc::UnboundedSender<SessionCommand>,
    mut rx: mpsc::UnboundedReceiver<SessionCommand>,
) {
    let mut actor = ActorState {
        runtime: initial,
        state: OpaqueAuxSessionState::default(),
        turn_identities: HashMap::new(),
        dispatch_identities: HashMap::new(),
        timers: HashMap::new(),
        next_timer_generation: 0,
        in_flight: tokio::task::JoinSet::new(),
        closing: false,
        close_waiters: Vec::new(),
    };
    let open_identity = actor.runtime.identity.clone();
    step_and_execute(
        &mut actor,
        &open_identity,
        AuxHostEvent::SessionOpened,
        &self_tx,
    )
    .await;

    let retention = match crate::domain::worker_runtime_policy::current() {
        Ok(policy) => {
            let base_ms = policy.document.realtime.detached_retention_ms;
            let effective_ms =
                if actor.runtime.identity.session.client_surface == ClientSurface::Desktop {
                    base_ms.max(DESKTOP_ACTOR_IDLE_RETENTION_MS)
                } else {
                    base_ms
                };
            Duration::from_millis(effective_ms)
        }
        Err(error) => {
            tracing::error!(%error, "resolve companion session idle policy");
            begin_close(&key, &mut actor, &self_tx).await;
            Duration::ZERO
        }
    };
    let mut idle_at = tokio::time::Instant::now() + retention;
    loop {
        if actor.closing && actor.in_flight.is_empty() {
            break;
        }
        let idle = !actor.closing && actor.turn_identities.is_empty();
        let next = tokio::select! {
            result = actor.in_flight.join_next(), if !actor.in_flight.is_empty() => {
                match result {
                    Some(Ok(outcome)) => {
                        if let Some(event) = outcome.event {
                            let identity = pop_dispatch_identity(&mut actor, &event);
                            step_and_execute(&mut actor, &identity, event, &self_tx).await;
                        }
                        if outcome.credential_expired
                            && !actor.closing
                            && actor.runtime.credential.require_fresh_access_token().is_err()
                        {
                            begin_close(&key, &mut actor, &self_tx).await;
                        }
                    }
                    Some(Err(error)) => tracing::error!(%error, "companion dispatch task failed"),
                    None => {}
                }
                continue;
            }
            _ = tokio::time::sleep_until(idle_at), if idle => {
                begin_close(&key, &mut actor, &self_tx).await;
                continue;
            }
            next = rx.recv() => next,
        };
        match next {
            Some(SessionCommand::Event {
                runtime,
                event,
                ready,
            }) => {
                let event = *event;
                if actor.closing
                    && matches!(
                        event,
                        AuxHostEvent::TurnPreparing { .. } | AuxHostEvent::TimerFired { .. }
                    )
                {
                    // Actor already detached from registry; dropping `ready` tells `prepare_turn`
                    // to re-route the new turn to a fresh session actor, and stale timers are ignored.
                    drop(ready);
                    continue;
                }
                let event_identity = match &event {
                    AuxHostEvent::TurnPreparing { turn_id, .. } => {
                        let identity = if let Some(updated) = runtime {
                            let SessionRuntimeBundle {
                                pinned,
                                mut identity,
                                credential,
                                config,
                                relay,
                            } = *updated;
                            actor.runtime.pinned = pinned;
                            if should_update_actor_credential(&actor.runtime.credential, &credential)
                            {
                                actor.runtime.credential = credential;
                                update_actor_credential_binding(
                                    &key,
                                    &self_tx,
                                    actor.runtime.credential.binding_id(),
                                );
                            }
                            sync_identity_account_fields(&mut identity, &actor.runtime.credential);
                            if let Ok(proxy) = actor.runtime.credential.effective_proxy() {
                                identity.proxied_egress = proxy.is_some();
                            }
                            actor.runtime.identity = identity.clone();
                            actor.runtime.config = config;
                            actor.runtime.relay = relay;
                            identity
                        } else {
                            actor.runtime.identity.clone()
                        };
                        actor
                            .turn_identities
                            .insert(turn_id.clone(), identity.clone());
                        identity
                    }
                    AuxHostEvent::TurnCompleted { turn_id, .. } => actor
                        .turn_identities
                        .remove(turn_id)
                        .unwrap_or_else(|| actor.runtime.identity.clone()),
                    AuxHostEvent::HttpCompleted { .. } => pop_dispatch_identity(&mut actor, &event),
                    AuxHostEvent::TimerFired { .. } => actor.runtime.identity.clone(),
                    AuxHostEvent::OAuthLoginCompleted { .. }
                    | AuxHostEvent::OAuthTokenRefreshed { .. } => {
                        if let Some(updated) = runtime {
                            let SessionRuntimeBundle {
                                pinned,
                                credential,
                                config,
                                relay,
                                ..
                            } = *updated;
                            actor.runtime.pinned = pinned;
                            if should_update_actor_credential(&actor.runtime.credential, &credential)
                            {
                                actor.runtime.credential = credential;
                                update_actor_credential_binding(
                                    &key,
                                    &self_tx,
                                    actor.runtime.credential.binding_id(),
                                );
                                sync_identity_account_fields(
                                    &mut actor.runtime.identity,
                                    &actor.runtime.credential,
                                );
                            }
                            actor.runtime.config = config;
                            actor.runtime.relay = relay;
                        }
                        actor.runtime.identity.clone()
                    }
                    AuxHostEvent::SessionOpened | AuxHostEvent::SessionClosing => {
                        actor.runtime.identity.clone()
                    }
                };
                if matches!(
                    event,
                    AuxHostEvent::TurnPreparing { .. } | AuxHostEvent::TurnCompleted { .. }
                ) {
                    idle_at = tokio::time::Instant::now() + retention;
                }
                step_and_execute(&mut actor, &event_identity, event, &self_tx).await;
                if let Some(ready) = ready {
                    let _ = ready.send(());
                }
            }
            Some(SessionCommand::TimerFired {
                timer_id,
                generation,
            }) => {
                if actor.closing {
                    continue;
                }
                let matches_active = actor
                    .timers
                    .get(&timer_id)
                    .is_some_and(|(active_gen, _)| *active_gen == generation);
                if !matches_active {
                    continue;
                }
                actor.timers.remove(&timer_id);
                let identity = actor.runtime.identity.clone();
                step_and_execute(
                    &mut actor,
                    &identity,
                    AuxHostEvent::TimerFired { timer_id },
                    &self_tx,
                )
                .await;
            }
            Some(SessionCommand::UpdateCredential(updated)) => {
                if actor.closing {
                    continue;
                }
                let current_rev = actor.runtime.credential.runtime_config_revision();
                if updated.runtime_config_revision() > current_rev {
                    if !actor.closing {
                        begin_close(&key, &mut actor, &self_tx).await;
                    }
                } else if updated.runtime_config_revision() == current_rev
                    && updated.token_revision() >= actor.runtime.credential.token_revision()
                    && (actor.runtime.identity.session.client_surface == ClientSurface::Desktop
                        || updated.binding_id() == actor.runtime.credential.binding_id())
                {
                    actor.runtime.credential = *updated;
                    update_actor_credential_binding(
                        &key,
                        &self_tx,
                        actor.runtime.credential.binding_id(),
                    );
                    sync_identity_account_fields(
                        &mut actor.runtime.identity,
                        &actor.runtime.credential,
                    );
                }
            }
            Some(SessionCommand::Close { done }) => {
                if let Some(done) = done {
                    actor.close_waiters.push(done);
                }
                if !actor.closing {
                    begin_close(&key, &mut actor, &self_tx).await;
                }
            }
            None => break,
        }
    }

    for (_, (_, handle)) in actor.timers.drain() {
        handle.abort();
    }
    actor.in_flight.abort_all();
    actor.turn_identities.clear();
    actor.dispatch_identities.clear();
    detach_actor(&key, &self_tx, true);
    rx.close();
    while rx.try_recv().is_ok() {}
    let close_waiters = std::mem::take(&mut actor.close_waiters);
    drop(actor);
    for waiter in close_waiters {
        let _ = waiter.send(());
    }
}

fn update_actor_credential_binding(
    key: &str,
    self_tx: &mpsc::UnboundedSender<SessionCommand>,
    credential_binding_id: &str,
) {
    let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = reg
        .actors
        .get_mut(key)
        .filter(|entry| entry.tx.same_channel(self_tx))
    {
        entry.credential_binding_id = credential_binding_id.to_owned();
    }
}

fn detach_actor(
    key: &str,
    self_tx: &mpsc::UnboundedSender<SessionCommand>,
    clear_turns: bool,
) {
    let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    if reg
        .actors
        .get(key)
        .is_some_and(|entry| entry.tx.same_channel(self_tx))
    {
        reg.actors.remove(key);
    }
    if clear_turns {
        reg.turns.retain(|_, t| !t.tx.same_channel(self_tx));
    }
}

async fn begin_close(
    key: &str,
    actor: &mut ActorState,
    self_tx: &mpsc::UnboundedSender<SessionCommand>,
) {
    actor.closing = true;
    // Detach immediately so new turns arriving while in-flight closing batches drain
    // spawn a fresh actor rather than routing into this closing actor.
    detach_actor(key, self_tx, false);
    for (_, (_, handle)) in actor.timers.drain() {
        handle.abort();
    }
    // A probe can finish after the last inference. Process its receipt before
    // the final flush, while continuing to track requests initiated by close.
    while let Some(result) = actor.in_flight.join_next().await {
        match result {
            Ok(outcome) => {
                if let Some(event) = outcome.event {
                    let identity = pop_dispatch_identity(actor, &event);
                    step_and_execute(actor, &identity, event, self_tx).await;
                }
            }
            Err(error) => tracing::error!(%error, "companion dispatch task failed"),
        }
    }
    actor.turn_identities.clear();
    actor.dispatch_identities.clear();
    let close_identity = actor.runtime.identity.clone();
    step_and_execute(actor, &close_identity, AuxHostEvent::SessionClosing, self_tx).await;
}

async fn step_and_execute(
    actor: &mut ActorState,
    identity: &AuxSessionIdentity,
    event: AuxHostEvent,
    self_tx: &mpsc::UnboundedSender<SessionCommand>,
) {
    step_and_execute_with_depth(actor, identity, event, self_tx, 0).await;
}

async fn step_and_execute_with_depth(
    actor: &mut ActorState,
    identity: &AuxSessionIdentity,
    event: AuxHostEvent,
    self_tx: &mpsc::UnboundedSender<SessionCommand>,
    depth: usize,
) {
    let input = AuxStepInput {
        identity: identity.clone(),
        state: actor.state.clone(),
        event,
    };
    let output =
        match compatibility::invoke_pinned_typed_owned::<AuxStep>(&actor.runtime.pinned, input) {
            Ok(output) => output,
            Err(error) => {
                tracing::error!(%error, "aux.step invocation failed");
                return;
            }
        };
    actor.state = output.state;

    for action in output.actions {
        match action {
            AuxHostAction::SetTimer { timer_id, delay_ms } => {
                if actor.closing {
                    continue;
                }
                if let Some((_, prev)) = actor.timers.remove(&timer_id) {
                    prev.abort();
                }
                actor.next_timer_generation = actor.next_timer_generation.wrapping_add(1);
                let generation = actor.next_timer_generation;
                let tx = self_tx.clone();
                let id_for_task = timer_id.clone();
                let handle = tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                    let _ = tx.send(SessionCommand::TimerFired {
                        timer_id: id_for_task,
                        generation,
                    });
                });
                actor.timers.insert(timer_id, (generation, handle));
            }
            AuxHostAction::CancelTimer { timer_id } => {
                if let Some((_, handle)) = actor.timers.remove(&timer_id) {
                    handle.abort();
                }
            }
            AuxHostAction::HttpRequest {
                token,
                url,
                method,
                transport,
                headers,
                body,
                body_encoding,
                blocking,
                report_completion,
                capture_response_body,
            } => {
                if requires_web_session_header(transport.as_ref())
                    && actor
                        .runtime
                        .credential
                        .web_session_cookie
                        .as_deref()
                        .is_none_or(|value| value.trim().is_empty())
                {
                    tracing::debug!(
                        token = %token,
                        "skipping companion HTTP request requiring web-session cookie: no local web session cookie available"
                    );
                    continue;
                }
                let spec = PreparedDispatch {
                    config: actor.runtime.config.clone(),
                    relay: actor.runtime.relay.clone(),
                    credential: actor.runtime.credential.clone(),
                    bundle_sha256: actor.runtime.pinned.0.payload_sha256.clone(),
                    platform: identity.session.platform,
                    surface: identity.session.client_surface,
                    token: token.clone(),
                    url,
                    method,
                    transport,
                    headers,
                    body,
                    body_encoding,
                    capture_response_body,
                };
                if blocking {
                    let (completion, credential_expired) = execute_http_dispatch(spec).await;
                    if report_completion {
                        if depth >= MAX_BLOCKING_AUX_HTTP_DEPTH {
                            tracing::warn!(
                                depth,
                                token = %token,
                                "companion blocking HTTP recursion depth limit reached; stopping further hops"
                            );
                        } else {
                            Box::pin(step_and_execute_with_depth(
                                actor,
                                identity,
                                completion,
                                self_tx,
                                depth + 1,
                            ))
                            .await;
                        }
                    }
                    if credential_expired
                        && !actor.closing
                        && actor.runtime.credential.require_fresh_access_token().is_err()
                    {
                        let _ = self_tx.send(SessionCommand::Close { done: None });
                    }
                } else {
                    if report_completion {
                        actor.dispatch_identities.insert(token, identity.clone());
                    }
                    actor.in_flight.spawn(async move {
                        let (completion, credential_expired) = execute_http_dispatch(spec).await;
                        DispatchOutcome {
                            event: report_completion.then_some(completion),
                            credential_expired,
                        }
                    });
                }
            }
        }
    }
}

fn binds_credential_header(transport: Option<&ConfiguredTransport>) -> bool {
    transport.is_some_and(|t| {
        t.runtime_headers
            .iter()
            .any(|slot| slot.slot == RuntimeHeaderSlot::Credential)
    })
}

fn requires_web_session_header(transport: Option<&ConfiguredTransport>) -> bool {
    transport.is_some_and(|t| {
        t.runtime_headers.iter().any(|slot| {
            slot.slot == RuntimeHeaderSlot::WebSession && (slot.required || !slot.omit_empty)
        })
    })
}

struct PreparedDispatch {
    config: AttestedWorkerConfig,
    relay: Channel,
    credential: StoredPartnerCredential,
    bundle_sha256: String,
    platform: Option<PlatformKey>,
    surface: ClientSurface,
    token: String,
    url: String,
    method: HttpMethod,
    transport: Option<ConfiguredTransport>,
    headers: Vec<WireHeader>,
    body: Vec<u8>,
    body_encoding: Option<BodyCompression>,
    capture_response_body: bool,
}

fn safe_aux_endpoint(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url)
}

fn body_encoding_name(encoding: Option<BodyCompression>) -> &'static str {
    match encoding {
        None => "none",
        Some(BodyCompression::Gzip) => "gzip",
        Some(BodyCompression::Zstd) => "zstd",
    }
}

async fn execute_http_dispatch(spec: PreparedDispatch) -> (AuxHostEvent, bool) {
    let provider = spec.credential.llm_provider_code.clone();
    let channel = spec.credential.channel_code.clone();
    let surface = spec.surface.as_str();
    let platform = spec.platform.map(PlatformKey::as_str).unwrap_or("none");
    let refresh_owner = spec.credential.refresh_owner().as_wire_name();
    let has_web_session_cookie = spec
        .credential
        .web_session_cookie
        .as_deref()
        .is_some_and(|v| !v.trim().is_empty());
    let endpoint = safe_aux_endpoint(&spec.url).to_string();
    let method = match spec.method {
        HttpMethod::Get => "GET",
        HttpMethod::Post => "POST",
        HttpMethod::Delete => "DELETE",
    };
    let encoding = body_encoding_name(spec.body_encoding);
    let token = spec.token.clone();
    let header_names: Vec<String> = spec.headers.iter().map(|h| h.name.clone()).collect();
    let tap = crate::ports::execution_tap::Tap::for_account_test(&format!("aux-{channel}"));
    let tap_enabled = tap.is_enabled();
    let request_body_for_tap = (tap_enabled && !spec.body.is_empty()).then(|| spec.body.clone());

    let (completion, credential_expired, non2xx_snippet) = dispatch(spec, tap_enabled).await;
    if let AuxHostEvent::HttpCompleted {
        status,
        request_wire_bytes,
        request_uncompressed_bytes,
        elapsed_ms,
        error,
        ..
    } = &completion
    {
        if tap_enabled {
            let timestamp_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let (request_body_text, request_body_base64) = match request_body_for_tap.as_deref() {
                Some(bytes) => match std::str::from_utf8(bytes) {
                    Ok(text) => (Some(text.to_owned()), None),
                    Err(_) => (
                        None,
                        Some(base64::Engine::encode(
                            &base64::engine::general_purpose::STANDARD,
                            bytes,
                        )),
                    ),
                },
                None => (None, None),
            };
            tap.json("aux-http", || {
                serde_json::json!({
                    "timestampMs": timestamp_ms,
                    "provider": provider,
                    "channel": channel,
                    "surface": surface,
                    "platform": platform,
                    "refreshOwner": refresh_owner,
                    "hasWebSessionCookie": has_web_session_cookie,
                    "token": token,
                    "method": method,
                    "endpoint": endpoint,
                    "encoding": encoding,
                    "headerNames": header_names,
                    "uncompressedBytes": request_uncompressed_bytes,
                    "wireBytes": request_wire_bytes,
                    "status": status,
                    "elapsedMs": elapsed_ms,
                    "error": error,
                    "non2xxSnippet": non2xx_snippet,
                    "requestBodyText": request_body_text,
                    "requestBodyBase64": request_body_base64,
                })
            });
        }
        if let Some(error) = error {
            if credential_expired {
                tracing::warn!(
                    %provider,
                    %channel,
                    surface,
                    platform,
                    method,
                    %endpoint,
                    %error,
                    "companion HTTP dispatch skipped: access token expired"
                );
            } else {
                tracing::error!(
                    %provider,
                    %channel,
                    surface,
                    platform,
                    method,
                    %endpoint,
                    %error,
                    "companion HTTP dispatch failed"
                );
            }
        } else if let Some(code) = status
            && !(200..300).contains(code)
        {
            tracing::warn!(
                %provider,
                %channel,
                surface,
                platform,
                method,
                %endpoint,
                status = code,
                elapsed_ms,
                "companion HTTP request rejected"
            );
        }
    }
    (completion, credential_expired)
}

fn redact_aux_secrets(
    mut text: String,
    credential: &StoredPartnerCredential,
    encoded_query_token: Option<&str>,
) -> String {
    let raw_token = credential.access_token.trim();
    if !raw_token.is_empty() && text.contains(raw_token) {
        text = text.replace(raw_token, "[REDACTED]");
    }
    if let Some(encoded) = encoded_query_token
        && !encoded.is_empty()
        && text.contains(encoded)
    {
        text = text.replace(encoded, "[REDACTED]");
    }
    if let Some(cookie) = credential
        .web_session_cookie
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        && text.contains(cookie)
    {
        text = text.replace(cookie, "[REDACTED]");
    }
    text
}

async fn dispatch(
    mut spec: PreparedDispatch,
    capture_non2xx_snippet: bool,
) -> (AuxHostEvent, bool, Option<String>) {
    let started = Instant::now();
    let request_uncompressed_bytes = spec.body.len() as u64;
    let mut encoded_query_token: Option<String> = None;
    let build_result = (|| -> AttestedWorkerResult<_> {
        let has_query_token = spec.url.contains("{access_token}");
        if binds_credential_header(spec.transport.as_ref()) || has_query_token {
            spec.credential.require_fresh_access_token()?;
        }
        let client = build_http_client(&spec)?;
        client.validate_public_https_endpoint(&spec.url)?;
        if has_query_token {
            let mut encoded = String::new();
            for &byte in spec.credential.access_token.trim().as_bytes() {
                if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                    encoded.push(byte as char);
                } else {
                    use std::fmt::Write as _;
                    let _ = write!(&mut encoded, "%{byte:02X}");
                }
            }
            spec.url = spec.url.replace("{access_token}", &encoded);
            encoded_query_token = Some(encoded);
        }
        let (req, bytes) = build_outbound_request(&spec)?;
        Ok((client, req, bytes))
    })();
    let (client, request, request_wire_bytes) = match build_result {
        Ok(pair) => pair,
        Err(error) => {
            let credential_expired =
                matches!(error, AttestedWorkerError::CredentialRefreshRequired { .. });
            let redacted_error = redact_aux_secrets(
                error.to_string(),
                &spec.credential,
                encoded_query_token.as_deref(),
            );
            return (
                AuxHostEvent::HttpCompleted {
                    token: spec.token,
                    status: None,
                    response_headers: Vec::new(),
                    response_body: Vec::new(),
                    request_wire_bytes: 0,
                    request_uncompressed_bytes,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    error: Some(redacted_error),
                },
                credential_expired,
                None,
            );
        }
    };
    let mut non2xx_snippet = None;
    let event = match client.send(request).await {
        Ok(response) => {
            let status = response.status();
            let response_headers = fingerprint::noncredential_wire_headers(response.headers());
            let is_non2xx = !(200..300).contains(&status);
            let raw_bytes = if spec.capture_response_body || (capture_non2xx_snippet && is_non2xx) {
                response.bytes().to_vec()
            } else {
                Vec::new()
            };
            if capture_non2xx_snippet && is_non2xx && !raw_bytes.is_empty() {
                let text = String::from_utf8_lossy(&raw_bytes);
                let snippet: String = text.chars().take(512).collect();
                non2xx_snippet = Some(redact_aux_secrets(
                    snippet,
                    &spec.credential,
                    encoded_query_token.as_deref(),
                ));
            }
            let response_body = if spec.capture_response_body {
                raw_bytes
            } else {
                Vec::new()
            };
            AuxHostEvent::HttpCompleted {
                token: spec.token,
                status: Some(status),
                response_headers,
                response_body,
                request_wire_bytes,
                request_uncompressed_bytes,
                elapsed_ms: started.elapsed().as_millis() as u64,
                error: None,
            }
        }
        Err(error) => AuxHostEvent::HttpCompleted {
            token: spec.token,
            status: None,
            response_headers: Vec::new(),
            response_body: Vec::new(),
            request_wire_bytes,
            request_uncompressed_bytes,
            elapsed_ms: started.elapsed().as_millis() as u64,
            error: Some(redact_aux_secrets(
                error.to_string(),
                &spec.credential,
                encoded_query_token.as_deref(),
            )),
        },
    };
    (event, false, non2xx_snippet)
}

fn build_outbound_request(
    spec: &PreparedDispatch,
) -> AttestedWorkerResult<(UpstreamHttpRequest, u64)> {
    let mut header_map = fingerprint::headers_from_wire(&spec.headers)?;
    let secret = (!spec.credential.access_token.trim().is_empty())
        .then_some(spec.credential.access_token.as_str());
    let account_id = (!spec.credential.upstream_account_id.trim().is_empty())
        .then_some(spec.credential.upstream_account_id.as_str());
    let web_session_cookie = spec
        .credential
        .web_session_cookie
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let organization_id = spec
        .credential
        .organization_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if let Some(transport) = spec.transport.as_ref() {
        fingerprint::bind_runtime_headers_with_session(
            transport,
            secret,
            account_id,
            None,
            web_session_cookie,
            organization_id,
            &mut header_map,
        )?;
    }

    let (encoded_body, content_encoding) = encode_aux_body(&spec.body, spec.body_encoding)?;
    if let Some(encoding) = content_encoding
        && !header_map.contains_key(hyper::header::CONTENT_ENCODING)
    {
        header_map.insert(
            hyper::header::CONTENT_ENCODING,
            hyper::header::HeaderValue::from_static(encoding),
        );
    }
    let request_wire_bytes = encoded_body.len() as u64;

    let hyper_method = match spec.method {
        HttpMethod::Get => hyper::Method::GET,
        HttpMethod::Post => hyper::Method::POST,
        HttpMethod::Delete => hyper::Method::DELETE,
    };
    let mut req = UpstreamHttpRequest::method_request(hyper_method, spec.url.clone())
        .headers(header_map)
        .fingerprint_pool_partition_for_credential(&spec.credential);
    if !encoded_body.is_empty() {
        req = req.bytes_body(bytes::Bytes::from(encoded_body));
    }
    if let Some(transport) = spec.transport.as_ref() {
        let identity = format!(
            "aux:{}:{}:{}:{}:{}",
            spec.bundle_sha256,
            spec.credential.llm_provider_code,
            spec.credential.channel_code,
            spec.platform.map(PlatformKey::as_str).unwrap_or("shared"),
            spec.surface.as_str(),
        );
        let profile = fingerprint::compile_transport_with_identity(identity, transport)?;
        req = req.transport_profile(profile);
    }
    Ok((req, request_wire_bytes))
}

fn encode_aux_body(
    raw: &[u8],
    encoding: Option<BodyCompression>,
) -> AttestedWorkerResult<(Vec<u8>, Option<&'static str>)> {
    if raw.is_empty() {
        return Ok((Vec::new(), None));
    }
    match encoding {
        None => Ok((raw.to_vec(), None)),
        Some(BodyCompression::Gzip) => {
            use std::io::Write as _;
            let mut encoder =
                flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(raw).map_err(|error| {
                crate::domain::error::AttestedWorkerError::runtime(
                    crate::domain::error::AttestedWorkerRuntimeStatus::CodexHttpRequestCompressionFailed,
                    "compress auxiliary HTTP body",
                    error,
                )
            })?;
            let bytes = encoder.finish().map_err(|error| {
                crate::domain::error::AttestedWorkerError::runtime(
                    crate::domain::error::AttestedWorkerRuntimeStatus::CodexHttpRequestCompressionFailed,
                    "finish auxiliary gzip HTTP body",
                    error,
                )
            })?;
            Ok((bytes, Some("gzip")))
        }
        Some(BodyCompression::Zstd) => {
            use std::io::Write as _;
            let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), 3).map_err(|error| {
                crate::domain::error::AttestedWorkerError::runtime(
                    crate::domain::error::AttestedWorkerRuntimeStatus::CodexHttpRequestCompressionFailed,
                    "compress auxiliary HTTP body",
                    error,
                )
            })?;
            encoder.write_all(raw).map_err(|error| {
                crate::domain::error::AttestedWorkerError::runtime(
                    crate::domain::error::AttestedWorkerRuntimeStatus::CodexHttpRequestCompressionFailed,
                    "write auxiliary zstd HTTP body",
                    error,
                )
            })?;
            let bytes = encoder.finish().map_err(|error| {
                crate::domain::error::AttestedWorkerError::runtime(
                    crate::domain::error::AttestedWorkerRuntimeStatus::CodexHttpRequestCompressionFailed,
                    "finish auxiliary zstd HTTP body",
                    error,
                )
            })?;
            Ok((bytes, Some("zstd")))
        }
    }
}
