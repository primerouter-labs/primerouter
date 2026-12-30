use primerouter_compat_contract::{
    AntigravitySearchApiProvider, BindingContext, BindingMode, ClientSurface, ConnectionAnchor,
    InitialContentFacts, ObservationClock, OsEnvironment, PlatformKey, RequestEvent,
    ReviewerContextFacts, SessionAnchor, SupplierIdentityFacts, protocol::ServiceTier,
};
use primerouter_error_contract::ErrorCause;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RequestFingerprintContext {
    #[serde(skip)]
    bundle: OnceLock<crate::domain::compatibility::PinnedFingerprintBundle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) execution: Option<crate::domain::api_key_execution::ApiKeyExecutionConfig>,
    /// Authenticated Relay binding provenance, independent of supplier content.
    #[serde(default)]
    pub(crate) binding: BindingContext,
    #[serde(default)]
    pub(crate) client_surface: ClientSurface,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) platform: Option<PlatformKey>,
    #[serde(default)]
    pub(crate) os_env: OsEnvironment,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) virtual_cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) opaque_vendor_context: Option<Value>,
    #[serde(default)]
    pub(crate) identity: SupplierIdentityFacts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) observation: Option<ObservationClock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) fallback_timezone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) antigravity_project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) message_context: Option<RelayMessageContext>,
    #[serde(skip)]
    pub(crate) message_state: SharedMessageContextState,
    #[serde(skip)]
    pub(crate) observed_platforms: Option<FingerprintPlatformSnapshot>,
    pub(crate) schema_version: u32,
    pub(crate) provider: String,
    #[serde(default)]
    pub(crate) input_policy: Option<InputRequestPolicy>,
    #[serde(default)]
    pub(crate) image_model_permissions: Option<Vec<ImageModelPermission>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RelayMessageContext {
    pub(crate) session_key_hash: String,
    pub(crate) revision: u64,
    pub(crate) state: Value,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct MessageContextState {
    pub(crate) revision: u64,
    pub(crate) state: Value,
    pub(crate) initial_content_facts: Option<InitialContentFacts>,
}

/// The existing supplier context owns one opaque identity ledger. New WS
/// executions share this handle while retaining separate outbound observations.
#[derive(Debug, Clone, Default)]
pub(crate) struct SharedMessageContextState(
    pub(crate) Arc<std::sync::Mutex<Option<MessageContextState>>>,
);

impl PartialEq for SharedMessageContextState {
    fn eq(&self, other: &Self) -> bool {
        let left = self
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        let right = other
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        left == right
    }
}
impl Eq for SharedMessageContextState {}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
pub(crate) struct ImageModelPermission {
    pub(crate) model: String,
    pub(crate) size: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct FingerprintPlatformSnapshot {
    pub(crate) http: Option<String>,
    pub(crate) websocket: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InputRequestPolicy {
    pub(crate) max_input_tokens: Option<u64>,
    #[serde(default)]
    pub(crate) allow_context_1m_selection: bool,
    pub(crate) allow_context_1m_beta: bool,
    pub(crate) allow_usage_credits: bool,
}

/// Wire DTO matching Relay's `RequestFingerprintContextService` JSON format.
/// Parsed ONCE at Worker ingress into typed ABI v1 structs; legacy key-value maps never cross WASM.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelayRequestFingerprintDto {
    schema_version: u32,
    provider: String,
    #[serde(default)]
    execution: Option<crate::domain::api_key_execution::ApiKeyExecutionConfig>,
    #[serde(default)]
    upstream_context: RelayUpstreamContextDto,
    #[serde(default)]
    supplier_facts: Option<RelaySupplierFactsDto>,
    #[serde(default)]
    observation: Option<RelayObservationDto>,
    #[serde(default)]
    message_context: Option<RelayMessageContext>,
    #[serde(default)]
    values: BTreeMap<String, String>,
    #[serde(default)]
    input_policy: Option<InputRequestPolicy>,
    #[serde(default)]
    image_model_permissions: Option<Vec<ImageModelPermission>>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelayUpstreamContextDto {
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    binding_id: String,
    #[serde(default)]
    service_tier: Option<String>,
    #[serde(default)]
    continuation_token: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelaySupplierFactsDto {
    #[serde(default)]
    client_surface: Option<String>,
    #[serde(default)]
    session_id: String,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    installation_id: Option<String>,
    #[serde(default)]
    device_id: Option<String>,
    #[serde(default)]
    thread_id: Option<String>,
    #[serde(default)]
    turn_id: Option<String>,
    #[serde(default)]
    root_turn_id: Option<String>,
    #[serde(default)]
    window_id: Option<String>,
    #[serde(default)]
    window_number: Option<u64>,
    #[serde(default)]
    context_window_id: Option<String>,
    #[serde(default)]
    turn_started_at_unix_millis: Option<u64>,
    #[serde(default)]
    initial_content_facts: Option<InitialContentFacts>,
    #[serde(default)]
    reviewer: Option<ReviewerContextFacts>,
    #[serde(default)]
    parent_thread_id: Option<String>,
    #[serde(default)]
    parent_turn_id: Option<String>,
    #[serde(default)]
    parent_response_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelayObservationDto {
    observed_at_unix_millis: u64,
    #[serde(default)]
    timezone: String,
    #[serde(default)]
    local_date_override: Option<String>,
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.and_then(|v| {
        let trimmed = v.trim();
        (!trimmed.is_empty()).then_some(trimmed.to_string())
    })
}

impl RequestFingerprintContext {
    /// A new execution observes its own send clock. Existing execution clones
    /// retain their identity across retries and attachment recovery.
    pub(crate) fn for_new_execution(&self) -> Self {
        let mut context = self.clone();
        context.observation = None;
        context
    }

    pub(crate) fn bind_configuration(
        &mut self,
        bundle: crate::domain::compatibility::PinnedFingerprintBundle,
    ) {
        self.bundle = OnceLock::from(bundle);
    }

    pub(crate) fn pinned_bundle(
        &self,
    ) -> AttestedWorkerResult<Arc<crate::domain::fingerprint_bundle::ActiveFingerprintBundle>> {
        if let Some(bundle) = self.bundle.get() {
            return Ok(bundle.0.clone());
        }
        let bundle = crate::domain::compatibility::PinnedFingerprintBundle::current()?;
        Ok(self.bundle.get_or_init(|| bundle).0.clone())
    }

    pub(crate) fn pinned_compatibility(
        &self,
    ) -> AttestedWorkerResult<crate::domain::compatibility::PinnedFingerprintBundle> {
        self.pinned_bundle()?;
        Ok(self
            .bundle
            .get()
            .expect("pinned bundle initialized")
            .clone())
    }

    pub(crate) fn for_moderation_call(
        &self,
        account_id: &str,
        request_id: &str,
        timezone: &str,
    ) -> AttestedWorkerResult<Self> {
        let mut context = self.clone();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| fingerprint_error(&context.provider, ErrorCause::source(error)))?
            .as_millis() as u64;
        let session_id = Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("primerouter-moderation:{account_id}:{request_id}").as_bytes(),
        )
        .to_string();
        let turn_id = Uuid::now_v7().to_string();
        context.identity.session_id = session_id;
        context.identity.turn_id = Some(turn_id.clone());
        context.identity.root_turn_id = Some(turn_id.clone());
        context.identity.context_window_id = Some(Uuid::now_v7().to_string());
        context.identity.turn_started_at_unix_millis = Some(now);
        context.identity.initial_content_facts = Some(InitialContentFacts {
            turn_id,
            observed_at_unix_millis: now,
        });
        context.observation = Some(ObservationClock {
            observed_at_unix_millis: now,
            timezone: if timezone.trim().is_empty() {
                context.effective_timezone()
            } else {
                timezone.to_string()
            },
            local_date_override: None,
        });
        context.message_context = None;
        context.message_state = Default::default();
        Ok(context)
    }

    pub(crate) fn derive_route_context(
        mut self,
        timezone: &str,
        observed_at_unix_millis: u64,
    ) -> AttestedWorkerResult<Self> {
        if self.execution.is_some() {
            return Ok(self);
        }
        if self.identity.session_id.trim().is_empty() {
            self.identity.session_id = Uuid::now_v7().to_string();
        }
        if self.identity.turn_id.is_none() {
            let turn_id = Uuid::now_v7().to_string();
            self.identity.turn_id = Some(turn_id.clone());
            self.identity.root_turn_id.get_or_insert(turn_id);
        }
        self.identity.turn_started_at_unix_millis = Some(observed_at_unix_millis);
        self.observation = Some(ObservationClock {
            observed_at_unix_millis,
            timezone: if timezone.trim().is_empty() {
                self.effective_timezone()
            } else {
                timezone.to_string()
            },
            local_date_override: None,
        });
        Ok(self)
    }

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        if raw.is_empty() {
            return None;
        }
        let dto = serde_json::from_str::<RelayRequestFingerprintDto>(raw).ok()?;
        let valid = dto.schema_version == 1
            && (dto.execution.is_some() && !dto.provider.trim().is_empty()
                || matches!(
                    primerouter_compat_contract::ProviderId::parse(&dto.provider),
                    Some(
                        primerouter_compat_contract::ProviderId::Anthropic
                            | primerouter_compat_contract::ProviderId::OpenAi
                            | primerouter_compat_contract::ProviderId::Google
                            | primerouter_compat_contract::ProviderId::Antigravity
                    )
                ) && !dto.values.is_empty());
        if !valid {
            return None;
        }

        let binding_mode = match dto
            .upstream_context
            .mode
            .as_deref()
            .map(str::trim)
            .unwrap_or("continue")
            .to_ascii_lowercase()
            .as_str()
        {
            "rebuild" => BindingMode::Rebuild,
            _ => BindingMode::Continue,
        };
        let binding = BindingContext {
            mode: binding_mode,
            binding_id: dto.upstream_context.binding_id,
            service_tier: dto
                .upstream_context
                .service_tier
                .as_deref()
                .and_then(ServiceTier::parse),
            continuation_token: non_empty(dto.upstream_context.continuation_token),
        };

        let mut remaining = dto.values;
        let platform = remaining
            .remove("v-platform-key")
            .and_then(|raw| PlatformKey::parse(&raw));
        let client_surface = remaining
            .remove("v-client-surface")
            .and_then(|raw| ClientSurface::parse(&raw))
            .or_else(|| {
                dto.supplier_facts
                    .as_ref()
                    .and_then(|facts| facts.client_surface.as_deref())
                    .and_then(ClientSurface::parse)
            })
            .unwrap_or_else(|| {
                if matches!(
                    primerouter_compat_contract::ProviderId::parse(&dto.provider),
                    Some(
                        primerouter_compat_contract::ProviderId::Antigravity
                            | primerouter_compat_contract::ProviderId::Google
                    )
                ) {
                    ClientSurface::Desktop
                } else {
                    ClientSurface::Cli
                }
            });

        let os_env = OsEnvironment {
            local_source: remaining.remove("v-local-source"),
            local_installation: remaining.remove("v-local-installation"),
            username: remaining.remove("v-username"),
            os_name: remaining.remove("v-os-name"),
            os_version: remaining.remove("v-os-version"),
            kernel_version: remaining.remove("v-kernel-version"),
            os_edition: remaining.remove("v-os-edition"),
            architecture: remaining.remove("v-architecture"),
        };
        let virtual_cwd = remaining.remove("v-cwd");

        let facts = dto.supplier_facts.unwrap_or_default();
        let fallback_window = remaining.remove("v-window");
        let identity = SupplierIdentityFacts {
            session_id: facts.session_id,
            account_id: facts.account_id,
            installation_id: facts.installation_id,
            device_id: facts.device_id,
            thread_id: facts.thread_id,
            turn_id: facts.turn_id,
            root_turn_id: facts.root_turn_id,
            window_id: facts.window_id.or(fallback_window),
            window_number: facts.window_number,
            context_window_id: facts.context_window_id,
            turn_started_at_unix_millis: facts.turn_started_at_unix_millis,
            parent_thread_id: facts.parent_thread_id,
            parent_turn_id: facts.parent_turn_id,
            parent_response_id: facts.parent_response_id,
            reviewer: facts.reviewer,
            initial_content_facts: facts.initial_content_facts,
        };

        let fallback_timezone = non_empty(remaining.remove("v-timezone"));
        let observation = dto.observation.map(|obs| ObservationClock {
            observed_at_unix_millis: obs.observed_at_unix_millis,
            timezone: if obs.timezone.trim().is_empty() {
                fallback_timezone
                    .clone()
                    .unwrap_or_else(|| "UTC".to_string())
            } else {
                obs.timezone
            },
            local_date_override: obs.local_date_override,
        });
        let antigravity_project_id = non_empty(remaining.remove("v-project"));
        let mut opaque_map: serde_json::Map<String, Value> = remaining
            .into_iter()
            .map(|(k, v)| (k, Value::String(v)))
            .collect();
        if let Some(policy) = dto.input_policy.as_ref() {
            if policy.allow_context_1m_beta {
                opaque_map.insert("allowContext1mBeta".to_string(), Value::Bool(true));
            }
            if policy.allow_context_1m_selection {
                opaque_map.insert("allowContext1mSelection".to_string(), Value::Bool(true));
            }
        }
        let opaque_vendor_context = (!opaque_map.is_empty()).then_some(Value::Object(opaque_map));

        Some(Self {
            bundle: OnceLock::new(),
            execution: dto.execution,
            binding,
            client_surface,
            platform,
            os_env,
            virtual_cwd,
            opaque_vendor_context,
            identity,
            observation,
            fallback_timezone,
            antigravity_project_id,
            message_context: dto.message_context,
            message_state: SharedMessageContextState::default(),
            observed_platforms: None,
            schema_version: dto.schema_version,
            provider: dto.provider,
            input_policy: dto.input_policy,
            image_model_permissions: dto.image_model_permissions,
        })
    }

    pub(crate) fn is_codex(&self) -> bool {
        primerouter_compat_contract::ProviderId::parse(&self.provider)
            == Some(primerouter_compat_contract::ProviderId::OpenAi)
    }

    pub(crate) fn client_surface(&self) -> ClientSurface {
        self.client_surface
    }

    pub(crate) fn effective_timezone(&self) -> String {
        self.observation
            .as_ref()
            .map(|obs| obs.timezone.as_str())
            .filter(|tz| !tz.trim().is_empty())
            .or(self.fallback_timezone.as_deref())
            .unwrap_or("UTC")
            .to_string()
    }

    /// Build a strictly typed ABI v1 `SessionAnchor` forwarding only public host-attested fields
    /// plus opaque vendor context for private WASM interpretation.
    pub(crate) fn to_session_anchor(
        &self,
        request_event: Option<RequestEvent>,
        search_api_provider: Option<AntigravitySearchApiProvider>,
        connection: Option<ConnectionAnchor>,
    ) -> SessionAnchor {
        let mut identity = self.identity.clone();
        if let Some(state) = self
            .message_state
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            && let Some(facts) = state.initial_content_facts.as_ref()
        {
            identity.initial_content_facts = Some(facts.clone());
        }
        let clock = self.observation.clone().unwrap_or_else(|| {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_millis() as u64)
                .unwrap_or(0);
            ObservationClock {
                observed_at_unix_millis: now,
                timezone: self.effective_timezone(),
                local_date_override: None,
            }
        });
        SessionAnchor {
            client_surface: self.client_surface,
            platform: self.platform,
            os_env: self.os_env.clone(),
            virtual_cwd: self.virtual_cwd.clone(),
            identity,
            clock,
            request_event,
            connection,
            project_id: self.antigravity_project_id.clone(),
            search_api_provider,
            opaque_vendor_context: self.opaque_vendor_context.clone(),
        }
    }
}

fn fingerprint_error(provider: &str, error: ErrorCause) -> AttestedWorkerError {
    let status = if primerouter_compat_contract::ProviderId::parse(provider)
        == Some(primerouter_compat_contract::ProviderId::Anthropic)
    {
        AttestedWorkerRuntimeStatus::ClaudeFingerprintContextInvalid
    } else {
        AttestedWorkerRuntimeStatus::CodexFingerprintContextInvalid
    };
    AttestedWorkerError::runtime_cause(status, "derive moderation request fingerprint", error)
}
