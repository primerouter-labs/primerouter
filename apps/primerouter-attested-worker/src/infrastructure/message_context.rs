//! Content-only session continuity & sealed binding-scoped credential ledger, with the
//! existing Relay session as the authority for concurrent HTTP/WS preparations.
use crate::application::config::AttestedWorkerConfig;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::request_fingerprint::{MessageContextState, RequestFingerprintContext};
use aes_gcm::aead::{Aead, AeadCore, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use primerouter_compat_contract::{
    ChannelKind, CredentialLedger, InitialContentFacts, request::OpaqueSessionState,
};
use primerouter_error_contract::ErrorCause;
use primerouter_proto::attested_worker_coordinator::{
    BindMessageContextRequest, MessageContextInitialContentFacts,
};
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::LazyLock;
use tonic::transport::Channel;

static PROCESS_CIPHER: LazyLock<Aes256Gcm> =
    LazyLock::new(|| Aes256Gcm::new(&Aes256Gcm::generate_key(&mut OsRng)));

pub(crate) fn initialize() {
    LazyLock::force(&PROCESS_CIPHER);
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SealedSessionState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session_state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sealed_credentials: Option<String>,
}

impl SealedSessionState {
    fn from_value(value: Value) -> AttestedWorkerResult<Self> {
        match value {
            Value::Null => Ok(Self::default()),
            // Preserve backward compatibility with plain-string opaque session states stored in Redis/Relay.
            Value::String(s) => Ok(Self {
                session_state: (!s.is_empty()).then_some(s),
                sealed_credentials: None,
            }),
            other => match serde_json::from_value::<Self>(other) {
                Ok(state) => Ok(state),
                // Legacy or foreign state JSON from an earlier incarnation resets cleanly.
                Err(_) => Ok(Self::default()),
            },
        }
    }

    fn credentials(&self, binding_id: &str) -> AttestedWorkerResult<CredentialLedger> {
        let Some(sealed) = self.sealed_credentials.as_deref() else {
            return Ok(CredentialLedger::default());
        };
        let bytes = STANDARD.decode(sealed).map_err(error)?;
        let (nonce, ciphertext) = bytes
            .split_at_checked(12)
            .ok_or_else(|| cipher_error("read session credential ledger nonce"))?;
        match PROCESS_CIPHER.decrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: ciphertext,
                aad: binding_id.as_bytes(),
            },
        ) {
            Ok(cleartext) => serde_json::from_slice(&cleartext).map_err(error),
            // A new process or supplier binding cannot reuse previous continuation data.
            Err(_) => Ok(CredentialLedger::default()),
        }
    }

    fn seal(
        &mut self,
        binding_id: &str,
        ledger: &CredentialLedger,
    ) -> AttestedWorkerResult<()> {
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
        let cleartext = serde_json::to_vec(ledger).map_err(error)?;
        let ciphertext = PROCESS_CIPHER
            .encrypt(
                &nonce,
                Payload {
                    msg: &cleartext,
                    aad: binding_id.as_bytes(),
                },
            )
            .map_err(|_| cipher_error("seal session credential ledger"))?;
        self.sealed_credentials = Some(STANDARD.encode([nonce.as_slice(), &ciphertext].concat()));
        Ok(())
    }
}

fn cipher_error(operation: &'static str) -> AttestedWorkerError {
    AttestedWorkerError::runtime_message(
        AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
        operation,
        "invalid encrypted message context",
    )
}

fn error(source: impl std::error::Error + Send + Sync + 'static) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(
        AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
        "bind supplier message context",
        ErrorCause::source(source),
    )
}

fn rpc_error(source: impl std::error::Error + Send + Sync + 'static) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(
        AttestedWorkerRuntimeStatus::PartnerCoordinatorRequestFailed,
        "bind Relay supplier message context",
        ErrorCause::source(source),
    )
}

fn saved_state(context: &RequestFingerprintContext) -> MessageContextState {
    let mut state = context
        .message_state
        .0
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    state
        .get_or_insert_with(|| MessageContextState {
            revision: context
                .message_context
                .as_ref()
                .map(|binding| binding.revision)
                .unwrap_or(0),
            state: context
                .message_context
                .as_ref()
                .map(|binding| binding.state.clone())
                .unwrap_or(Value::Null),
            initial_content_facts: context.identity.initial_content_facts.clone(),
        })
        .clone()
}

fn remember_state(context: &RequestFingerprintContext, state: &MessageContextState) {
    let mut current = context
        .message_state
        .0
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if current
        .as_ref()
        .is_none_or(|current| current.revision <= state.revision)
    {
        *current = Some(state.clone());
    }
}

async fn compare_and_set(
    config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    context: &RequestFingerprintContext,
    current_revision: u64,
    state: &Value,
    initial_content_facts: Option<&InitialContentFacts>,
) -> AttestedWorkerResult<(bool, MessageContextState)> {
    let binding = context
        .message_context
        .as_ref()
        .expect("Relay message context");
    let request = super::coordinator::coordinator_request(
        config,
        BindMessageContextRequest {
            worker_incarnation_id: config.worker_incarnation_id.clone(),
            session_key_hash: binding.session_key_hash.clone(),
            upstream_binding_id: context.binding.binding_id.clone(),
            expected_revision: current_revision,
            state_json: serde_json::to_string(state).map_err(error)?,
            initial_content_facts: initial_content_facts.map(|facts| {
                MessageContextInitialContentFacts {
                    turn_id: facts.turn_id.clone(),
                    observed_at_unix_millis: facts.observed_at_unix_millis,
                }
            }),
        },
    )
    .map_err(rpc_error)?;
    let response = super::coordinator::coordinator_client(relay_channel)
        .bind_message_context(request)
        .await
        .map_err(rpc_error)?
        .into_inner();
    let next = MessageContextState {
        revision: response.revision,
        state: serde_json::from_str(&response.state_json).map_err(error)?,
        initial_content_facts: response
            .initial_content_facts
            .map(|facts| InitialContentFacts {
                turn_id: facts.turn_id,
                observed_at_unix_millis: facts.observed_at_unix_millis,
            }),
    };
    remember_state(context, &next);
    Ok((response.accepted, next))
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SessionSnapshot {
    pub(crate) revision: u64,
    pub(crate) session_state: Option<OpaqueSessionState>,
    pub(crate) initial_content_facts: Option<InitialContentFacts>,
    pub(crate) credentials: CredentialLedger,
}

/// Read the latest locally cached / Relay-provided opaque session state and sealed credentials.
pub(crate) fn read_session_snapshot(
    context: &RequestFingerprintContext,
    _channel: ChannelKind,
) -> AttestedWorkerResult<SessionSnapshot> {
    let current = saved_state(context);
    let sealed = SealedSessionState::from_value(current.state)?;
    let credentials = sealed.credentials(&context.binding.binding_id)?;
    let session_state = sealed
        .session_state
        .filter(|s| !s.is_empty())
        .map(OpaqueSessionState);
    Ok(SessionSnapshot {
        revision: current.revision,
        session_state,
        initial_content_facts: current.initial_content_facts,
        credentials,
    })
}

/// Commit updated opaque session state and initial content facts via Relay CAS.
/// Returns `Ok(true)` when committed (or when Relay message context is absent),
/// and `Ok(false)` when optimistic concurrency rejected the update so the caller
/// can re-run `request.compile` against the refreshed snapshot.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn commit_session_state(
    config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    context: &RequestFingerprintContext,
    channel: ChannelKind,
    expected_revision: u64,
    session_state: &OpaqueSessionState,
    initial_content_facts: Option<&InitialContentFacts>,
    event_id: &str,
    tap: &crate::ports::execution_tap::Tap,
) -> AttestedWorkerResult<bool> {
    if session_state.is_empty() && initial_content_facts.is_none() {
        return Ok(true);
    }
    let current = saved_state(context);
    let mut sealed = SealedSessionState::from_value(current.state.clone())?;
    if !session_state.is_empty() {
        sealed.session_state = Some(session_state.0.clone());
    }
    let next_value = if channel == ChannelKind::AntigravityOauth
        || sealed.sealed_credentials.is_some()
    {
        serde_json::to_value(sealed).map_err(error)?
    } else if let Some(s) = sealed.session_state {
        Value::String(s)
    } else {
        current.state.clone()
    };
    let effective_facts = initial_content_facts.or(current.initial_content_facts.as_ref());
    if context.message_context.is_none() {
        let updated = MessageContextState {
            revision: expected_revision,
            state: next_value,
            initial_content_facts: effective_facts.cloned(),
        };
        remember_state(context, &updated);
        return Ok(true);
    }
    let (accepted, next) = compare_and_set(
        config,
        relay_channel,
        context,
        expected_revision,
        &next_value,
        effective_facts,
    )
    .await?;
    tap.event(
        "native-message-context",
        "cas",
        Some(event_id),
        &config.worker_incarnation_id,
        || {
            serde_json::json!({
                "supplierBindingId": context.binding.binding_id,
                "accepted": accepted,
                "revision": next.revision,
                "initialContentFacts": next.initial_content_facts,
            })
        },
    );
    Ok(accepted)
}

fn session_credential_context(request: &CompletionRequest) -> Option<&RequestFingerprintContext> {
    request.upstream_operation()?.wire_protocol()?;
    request
        .request_fingerprint
        .as_ref()
        .filter(|context| context.message_context.is_some())
}

pub(crate) struct SessionCredentialContext {
    config: AttestedWorkerConfig,
    relay_channel: Channel,
    context: RequestFingerprintContext,
}

impl SessionCredentialContext {
    pub(crate) fn for_request(
        config: &AttestedWorkerConfig,
        relay_channel: &Channel,
        request: &CompletionRequest,
    ) -> Option<Self> {
        session_credential_context(request)
            .cloned()
            .map(|context| Self {
                config: config.clone(),
                relay_channel: relay_channel.clone(),
                context,
            })
    }

    pub(crate) fn for_fingerprint_context(
        config: &AttestedWorkerConfig,
        relay_channel: &Channel,
        context: &RequestFingerprintContext,
    ) -> Option<Self> {
        if context.message_context.is_none() && context.binding.binding_id.is_empty() {
            return None;
        }
        Some(Self {
            config: config.clone(),
            relay_channel: relay_channel.clone(),
            context: context.clone(),
        })
    }

    pub(crate) async fn record(&self, extracted: CredentialLedger) -> AttestedWorkerResult<()> {
        if extracted.is_empty() {
            return Ok(());
        }
        let binding_id = &self.context.binding.binding_id;
        let mut current = saved_state(&self.context);
        if self.context.message_context.is_none() {
            let mut state = SealedSessionState::from_value(current.state)?;
            let mut merged = state.credentials(binding_id)?;
            let before = merged.clone();
            merged.merge(extracted);
            if merged == before {
                return Ok(());
            }
            state.seal(binding_id, &merged)?;
            let updated = MessageContextState {
                revision: current.revision,
                state: serde_json::to_value(state).map_err(error)?,
                initial_content_facts: current.initial_content_facts,
            };
            remember_state(&self.context, &updated);
            return Ok(());
        }
        loop {
            let mut state = SealedSessionState::from_value(current.state)?;
            let mut merged = state.credentials(binding_id)?;
            let before = merged.clone();
            merged.merge(extracted.clone());
            if merged == before {
                return Ok(());
            }
            state.seal(binding_id, &merged)?;
            let (accepted, next) = compare_and_set(
                &self.config,
                &self.relay_channel,
                &self.context,
                current.revision,
                &serde_json::to_value(state).map_err(error)?,
                current.initial_content_facts.as_ref(),
            )
            .await?;
            if accepted {
                return Ok(());
            }
            current = next;
        }
    }
}
