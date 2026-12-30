use crate::application::user_session::sha256_hex;
use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::provider_api::{
    InboundOperation, PrepareRelayCompletionRoute, PreparedRelayCompletionRoute, RelayRequestType,
    RequestCharacteristic,
};
use crate::domain::trust::{
    ClientCpaReleaseHistoryItem, ClientCpaRuntimeStatus, ClientTeeRegistry,
    ClientTeeReleaseHistoryItem, ClientTrustPolicyBundle, ClientTrustReleaseHistoryPage,
    ClientTrustReleaseHistoryQuery, PrepareRelayRealtimeRoute, PreparedRelayRealtimeRoute,
    TeeTrustPolicy, TeeTrustProfileState, TrustReleaseHistoryKind, TrustReleaseStatus,
};
use crate::ports::trust::{
    ClientCompletionRoutePreparer, ClientCompletionTrustVerifier, ClientRealtimeRoutePreparer,
    ClientRealtimeTrustVerifier, ClientRouteTeeRegistryStore, ClientTeeRegistryReader,
    ClientTeeTrustPolicyStore, ClientTrustReleaseHistoryReader, VerifiedRelayRealtimeRoute,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use primerouter_trust::{
    AttestationDocument, AttestationVerificationPolicy, AttestationVerifier, CpaTrustPolicy, TeeProfilePolicy,
    TeeRegistry, validate_attestation_document_with_verifier as validate_protocol_attestation_document,
    verify_tee_registry_signature_with_keys,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub(crate) struct ClientTrustService<'a> {
    pub(crate) evidence_store: std::sync::Arc<dyn crate::ports::usage::ClientRequestEvidenceStore>,
    pub(crate) registry: &'a dyn ClientTeeRegistryReader,
    pub(crate) release_history: &'a dyn ClientTrustReleaseHistoryReader,
    pub(crate) route_registry_store: &'a dyn ClientRouteTeeRegistryStore,
    pub(crate) policy_store: &'a dyn ClientTeeTrustPolicyStore,
    pub(crate) completion_routes: &'a dyn ClientCompletionRoutePreparer,
    pub(crate) realtime_routes: &'a dyn ClientRealtimeRoutePreparer,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientTeeTrustStatus {
    pub(crate) service: &'static str,
    pub(crate) policy: TeeTrustPolicy,
    pub(crate) cpa_policy: CpaTrustPolicy,
    pub(crate) upstream_domain_policy: crate::domain::allowed_domains::UpstreamDomainPolicy,
    pub(crate) registry: ClientTeeTrustRegistryStatus,
    pub(crate) profiles: Vec<ClientTeeTrustProfile>,
    pub(crate) cpa_runtime: ClientCpaRuntimeStatus,
    pub(crate) tee_releases: Vec<ClientTeeReleaseHistoryItem>,
    pub(crate) cpa_releases: Vec<ClientCpaReleaseHistoryItem>,
    pub(crate) public_key_count: usize,
    pub(crate) attestation_max_age_seconds: u64,
    pub(crate) errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientTeeTrustRegistryStatus {
    pub(crate) available: bool,
    pub(crate) verified: bool,
    pub(crate) version: Option<String>,
    pub(crate) release_sequence: Option<u64>,
    pub(crate) bundle_sha256: Option<String>,
    pub(crate) signing_key_id: Option<String>,
    pub(crate) published_at: Option<String>,
    pub(crate) profile_count: usize,
    pub(crate) error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientTeeTrustProfile {
    pub(crate) id: String,
    pub(crate) tee_profile: String,
    pub(crate) tee_profile_label: String,
    pub(crate) evidence_format: String,
    pub(crate) evidence_format_label: String,
    pub(crate) attested_worker_version: String,
    pub(crate) git_commit: Option<String>,
    pub(crate) claims_hash: String,
    pub(crate) claim_count: usize,
    pub(crate) claims: Vec<ClientTeeTrustClaim>,
    pub(crate) state: TeeTrustProfileState,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientTeeTrustClaim {
    pub(crate) name: String,
    pub(crate) value: String,
}

impl<'a> ClientTrustService<'a> {
    pub(crate) fn trust_status(
        &self,
        config: &ClientServiceConfig,
    ) -> UserClientResult<ClientTeeTrustStatus> {
        let bundle = self.policy_store.load_policy(&config.user_id)?.normalized();
        let policy = bundle.tee;
        let cpa_policy = bundle.cpa_policy;
        let upstream_domain_policy = bundle.upstream_domain_policy;
        let mut errors = Vec::new();
        let (registry, profiles) = match self.registry.load_tee_registry(config) {
            Ok(registry) => self.inspect_tee_registry(config, registry, &policy, &mut errors)?,
            Err(error) => {
                let message = format!("TEE registry check failed: {error}");
                errors.push(message.clone());
                (
                    ClientTeeTrustRegistryStatus {
                        available: false,
                        verified: false,
                        version: None,
                        release_sequence: None,
                        bundle_sha256: None,
                        signing_key_id: None,
                        published_at: None,
                        profile_count: 0,
                        error: Some(message),
                    },
                    Vec::new(),
                )
            }
        };
        let active_cpa_query = ClientTrustReleaseHistoryQuery {
            kind: TrustReleaseHistoryKind::Cpa,
            status: Some(TrustReleaseStatus::Active),
            page_no: 1,
            page_size: 10,
        };
        let cpa_releases: Vec<ClientCpaReleaseHistoryItem> = match self
            .release_history
            .load_release_history_page(config, &active_cpa_query)
        {
            Ok(page) => page
                .items
                .into_iter()
                .filter(|item| item.status == TrustReleaseStatus::Active)
                .map(|item| {
                    let state = Some(cpa_policy.cpa_state(&item.digest));
                    ClientCpaReleaseHistoryItem {
                        release_id: item.release_id,
                        version: item.version,
                        git_commit: item.git_commit.unwrap_or_default(),
                        binary_sha256: item.digest,
                        status: item.status,
                        activated_at_unix_millis: item.published_at_unix_millis,
                        created_at_unix_millis: item
                            .issued_at_unix_millis
                            .unwrap_or(item.timestamp_unix_millis),
                        state,
                    }
                })
                .collect(),
            Err(error) => {
                errors.push(format!("Trust release history check failed: {error}"));
                Vec::new()
            }
        };
        let cpa_runtime = build_cpa_runtime_status(&config.user_id, &cpa_policy, &cpa_releases);
        Ok(ClientTeeTrustStatus {
            service: "primerouter-user-client",
            policy,
            cpa_policy,
            upstream_domain_policy,
            registry,
            profiles,
            cpa_runtime,
            tee_releases: Vec::new(),
            cpa_releases,
            public_key_count: public_key_count(&config.tee_registry_public_key_b64),
            attestation_max_age_seconds: config.attestation_max_age_seconds,
            errors,
        })
    }

    pub(crate) fn trust_release_history_page(
        &self,
        config: &ClientServiceConfig,
        query: &ClientTrustReleaseHistoryQuery,
    ) -> UserClientResult<ClientTrustReleaseHistoryPage> {
        let normalized_query = ClientTrustReleaseHistoryQuery {
            kind: query.kind,
            status: query.status,
            page_no: query.page_no.max(1),
            page_size: if query.page_size == 0 {
                20
            } else {
                query.page_size
            },
        };
        self.release_history
            .load_release_history_page(config, &normalized_query)
    }

    pub(crate) fn save_trust_policy(
        &self,
        config: &ClientServiceConfig,
        policy: Option<TeeTrustPolicy>,
        cpa_policy: Option<CpaTrustPolicy>,
        upstream_domain_policy: Option<crate::domain::allowed_domains::UpstreamDomainPolicy>,
    ) -> UserClientResult<ClientTrustPolicyBundle> {
        let mut bundle = self.policy_store.load_policy(&config.user_id)?.normalized();
        if let Some(policy) = policy {
            bundle.tee = policy.normalized();
        }
        if let Some(cpa_policy) = cpa_policy {
            bundle.cpa_policy = cpa_policy.normalized();
        }
        if let Some(upstream_domain_policy) = upstream_domain_policy {
            bundle.upstream_domain_policy = upstream_domain_policy.validated()?;
        }
        self.policy_store.save_policy(&config.user_id, &bundle)?;
        Ok(bundle)
    }

    pub(crate) fn prepare_completion_route(
        &self,
        config: &ClientServiceConfig,
        request_id: &str,
        provider: &str,
        candidate_provider_codes: &[String],
        model: &str,
        cache_session_key: Option<&str>,
        inbound_operation: InboundOperation,
        operation_path: Option<&str>,
        request_characteristics: &[RequestCharacteristic],
        request_type: RelayRequestType,
        retry_of_request_id: Option<&str>,
        reasoning_effort: Option<&str>,
        reasoning_intent: Option<&primerouter_core::relay::RequestReasoningIntent>,
        agent_context: Option<&primerouter_compat_contract::agent::AgentRequestContext>,
        service_tier: Option<&str>,
        fallback_from_model: Option<&str>,
        referenced_file_ids: &[String],
    ) -> UserClientResult<PreparedRelayCompletionRoute> {
        let mut local = crate::application::usage::local_request_record(
            config,
            request_id,
            provider,
            model,
            request_type,
        );
        local["requestedReasoningEffort"] = serde_json::json!(reasoning_effort);
        if let Some(tier) = service_tier.map(str::trim).filter(|it| !it.is_empty()) {
            local["requestedServiceTier"] = serde_json::json!(tier);
        }
        if let Some(context) = agent_context {
            local["clientRequestSource"] = serde_json::json!(context.source);
            local["clientRequestSourceVersion"] = serde_json::json!(context.source_version);
            local["clientOperatingSystem"] = serde_json::json!(context.client_operating_system);
        }
        let scope = crate::application::usage::scope(config);
        self.evidence_store.begin_record(&scope, &local)?;
        let record_failure = |error: UserClientError| {
            if let Err(persistence) = self.evidence_store.fail_preparation(&scope, request_id, &error) {
                tracing::warn!(
                    request_id = %request_id,
                    error = %persistence,
                    "failed to persist route preparation error"
                );
            }
            error.with_request_id(request_id)
        };
        let registry_scope = route_registry_scope(config);
        let cached_registry = self.route_registry_store.load_route_registry(&registry_scope)
            .map_err(&record_failure)?;
        let cached_verified = cached_registry.as_deref().and_then(|raw| {
            lookup_verified_route_registry(
                &registry_scope,
                &config.tee_registry_public_key_b64,
                raw,
            )
        });
        let nonce_b64 = client_attestation_nonce_b64(request_id);
        let mut request = PrepareRelayCompletionRoute::new(
            request_id,
            provider,
            model,
            nonce_b64.clone(),
            inbound_operation,
            request_type,
        )
        .with_request_characteristics(request_characteristics.to_vec());
        request.provider_pinned = config.provider_pinned;
        if !config.provider_pinned {
            request.candidate_provider_codes = candidate_provider_codes.to_vec();
        }
        request.cached_tee_registry_sha256 = cached_verified
            .as_ref()
            .map(|entry| entry.sha256_hex.clone())
            .or_else(|| cached_registry.as_deref().map(sha256_hex))
            .unwrap_or_default();
        request.reasoning_intent = reasoning_intent.cloned();
        request.user_client = Some(config.client_instance.clone());
        if let Some(context) = agent_context {
            request.codex_thread = context.codex_thread.clone();
            request.client_request_source = context.source.clone();
            request.client_request_source_version =
                context.source_version.clone().unwrap_or_default();
            request.client_operating_system = context.client_operating_system;
        }
        if let Some(operation_path) = operation_path.map(str::trim).filter(|it| !it.is_empty()) {
            request = request.with_operation_path(operation_path);
        }
        if let Some(cache_session_key) = normalized_cache_session_key(cache_session_key) {
            request = request.with_cache_session_key(cache_session_key);
        }
        if let Some(retry_of_request_id) = retry_of_request_id
            .map(str::trim)
            .filter(|it| !it.is_empty())
        {
            request = request.with_retry_of_request_id(retry_of_request_id);
        }
        if let Some(reasoning_effort) = reasoning_effort.map(str::trim).filter(|it| !it.is_empty())
        {
            request = request.with_reasoning_effort(reasoning_effort);
        }
        if let Some(service_tier) = service_tier.map(str::trim).filter(|it| !it.is_empty()) {
            request = request.with_service_tier(service_tier);
        }
        if let Some(fallback_from) = fallback_from_model
            .map(str::trim)
            .filter(|it| !it.is_empty())
        {
            request = request.with_fallback_from_model(fallback_from);
        }
        if !referenced_file_ids.is_empty() {
            request = request.with_referenced_file_ids(referenced_file_ids.to_vec());
        }
        let mut prepared_route = self
            .completion_routes
            .prepare_completion_route(config, &request)
            .and_then(|prepared| {
                validate_prepared_completion_route(&prepared, request_id)?;
                Ok(prepared)
            })
            .map_err(|error| error.with_diagnostic_context("Relay completion route preparation"))
            .map_err(&record_failure)?;
        if prepared_route.provider_code != provider
            || (!prepared_route.model.is_empty() && prepared_route.model != model)
        {
            if let Err(persistence) = self.evidence_store.update_target(
                &scope,
                request_id,
                &prepared_route.provider_code,
                &prepared_route.model,
            ) {
                tracing::warn!(
                    request_id = %request_id,
                    error = %persistence,
                    "failed to update usage record target"
                );
            }
        }
        let selected_provider_code = if prepared_route.provider_code.trim().is_empty() {
            provider
        } else {
            prepared_route.provider_code.trim()
        };
        let selected_model = if prepared_route.model.trim().is_empty() {
            model
        } else {
            prepared_route.model.trim()
        };
        let (_, buyer_allowed_upstream_domains) = self
            .verify_route_attestation(
                config,
                request_id,
                selected_provider_code,
                selected_model,
                &registry_scope,
                cached_registry.as_deref(),
                cached_verified.as_ref(),
                &prepared_route.tee_registry_sha256,
                prepared_route.tee_registry_json.as_deref(),
                &prepared_route.attested_worker_tee_profile,
                prepared_route
                    .attested_worker_version
                    .as_deref()
                    .unwrap_or(""),
                &prepared_route.attestation_document,
                prepared_route.cpa_binary_sha256.as_deref(),
                prepared_route.cpa_version.as_deref(),
            )
            .map_err(|error| error.with_diagnostic_context("Worker attestation verification"))
            .map_err(record_failure)?;
        prepared_route.buyer_allowed_upstream_domains = buyer_allowed_upstream_domains;
        Ok(prepared_route)
    }

    pub(crate) fn list_upstream_files(
        &self,
        config: &ClientServiceConfig,
        query: Option<&str>,
    ) -> UserClientResult<serde_json::Value> {
        self.completion_routes.list_upstream_files(config, query)
    }

    pub(crate) fn prepare_upstream_file_upload(
        &self,
        config: &ClientServiceConfig,
        request_id: &str,
        agent_context: Option<&primerouter_compat_contract::agent::AgentRequestContext>,
    ) -> UserClientResult<PreparedRelayCompletionRoute> {
        let local = crate::application::usage::local_request_record(
            config,
            request_id,
            primerouter_core::protocol::ProviderId::OpenAi.as_str(),
            "",
            RelayRequestType::Sync,
        );
        let scope = crate::application::usage::scope(config);
        self.evidence_store.begin_record(&scope, &local)?;
        let record_failure = |error: UserClientError| {
            let _ = self
                .evidence_store
                .fail_preparation(&scope, request_id, &error);
            error.with_request_id(request_id)
        };
        let registry_scope = route_registry_scope(config);
        let cached_registry = self
            .route_registry_store
            .load_route_registry(&registry_scope)
            .map_err(&record_failure)?;
        let cached_verified = cached_registry.as_deref().and_then(|raw| {
            lookup_verified_route_registry(
                &registry_scope,
                &config.tee_registry_public_key_b64,
                raw,
            )
        });
        let nonce_b64 = client_attestation_nonce_b64(request_id);
        let cached_tee_registry_sha256 = cached_verified
            .as_ref()
            .map(|entry| entry.sha256_hex.clone())
            .or_else(|| cached_registry.as_deref().map(sha256_hex))
            .unwrap_or_default();
        let request = crate::domain::provider_api::PrepareUpstreamFileUploadRequest {
            request_id: request_id.to_string(),
            nonce_b64,
            cached_tee_registry_sha256,
            user_client: Some(config.client_instance.clone()),
            client_request_source: agent_context
                .map(|ctx| ctx.source.clone())
                .unwrap_or_default(),
            client_request_source_version: agent_context
                .and_then(|ctx| ctx.source_version.clone())
                .unwrap_or_default(),
            client_operating_system: agent_context
                .map(|ctx| ctx.client_operating_system)
                .unwrap_or_default(),
        };
        let mut prepared_route = self
            .completion_routes
            .prepare_upstream_file_upload(config, &request)
            .and_then(|prepared| {
                validate_prepared_completion_route(&prepared, request_id)?;
                Ok(prepared)
            })
            .map_err(|error| {
                error.with_diagnostic_context("Relay upstream file upload preparation")
            })
            .map_err(&record_failure)?;
        let selected_provider_code = if prepared_route.provider_code.trim().is_empty() {
            primerouter_core::protocol::ProviderId::OpenAi.as_str()
        } else {
            prepared_route.provider_code.trim()
        };
        let (_, buyer_allowed_upstream_domains) = self
            .verify_route_attestation(
                config,
                request_id,
                selected_provider_code,
                prepared_route.model.trim(),
                &registry_scope,
                cached_registry.as_deref(),
                cached_verified.as_ref(),
                &prepared_route.tee_registry_sha256,
                prepared_route.tee_registry_json.as_deref(),
                &prepared_route.attested_worker_tee_profile,
                prepared_route
                    .attested_worker_version
                    .as_deref()
                    .unwrap_or(""),
                &prepared_route.attestation_document,
                prepared_route.cpa_binary_sha256.as_deref(),
                prepared_route.cpa_version.as_deref(),
            )
            .map_err(|error| error.with_diagnostic_context("Worker attestation verification"))
            .map_err(record_failure)?;
        prepared_route.buyer_allowed_upstream_domains = buyer_allowed_upstream_domains;
        Ok(prepared_route)
    }

    pub(crate) fn prepare_upstream_file_access(
        &self,
        config: &ClientServiceConfig,
        request_id: &str,
        file_id: &str,
        http_method: primerouter_core::protocol::HttpMethod,
        content: bool,
        agent_context: Option<&primerouter_compat_contract::agent::AgentRequestContext>,
    ) -> UserClientResult<PreparedRelayCompletionRoute> {
        let local = crate::application::usage::local_request_record(
            config,
            request_id,
            primerouter_core::protocol::ProviderId::OpenAi.as_str(),
            "",
            RelayRequestType::Sync,
        );
        let scope = crate::application::usage::scope(config);
        self.evidence_store.begin_record(&scope, &local)?;
        let record_failure = |error: UserClientError| {
            let _ = self
                .evidence_store
                .fail_preparation(&scope, request_id, &error);
            error.with_request_id(request_id)
        };
        let registry_scope = route_registry_scope(config);
        let cached_registry = self
            .route_registry_store
            .load_route_registry(&registry_scope)
            .map_err(&record_failure)?;
        let cached_verified = cached_registry.as_deref().and_then(|raw| {
            lookup_verified_route_registry(
                &registry_scope,
                &config.tee_registry_public_key_b64,
                raw,
            )
        });
        let nonce_b64 = client_attestation_nonce_b64(request_id);
        let cached_tee_registry_sha256 = cached_verified
            .as_ref()
            .map(|entry| entry.sha256_hex.clone())
            .or_else(|| cached_registry.as_deref().map(sha256_hex))
            .unwrap_or_default();
        let method_name = http_method.as_str();
        let request = crate::domain::provider_api::PrepareUpstreamFileAccessRequest {
            request_id: request_id.to_string(),
            nonce_b64,
            cached_tee_registry_sha256,
            http_method: method_name.to_string(),
            content,
            user_client: Some(config.client_instance.clone()),
            client_request_source: agent_context
                .map(|ctx| ctx.source.clone())
                .unwrap_or_default(),
            client_request_source_version: agent_context
                .and_then(|ctx| ctx.source_version.clone())
                .unwrap_or_default(),
            client_operating_system: agent_context
                .map(|ctx| ctx.client_operating_system)
                .unwrap_or_default(),
        };
        let mut prepared_route = self
            .completion_routes
            .prepare_upstream_file_access(config, file_id, &request)
            .and_then(|prepared| {
                validate_prepared_completion_route(&prepared, request_id)?;
                Ok(prepared)
            })
            .map_err(|error| {
                error.with_diagnostic_context("Relay upstream file access preparation")
            })
            .map_err(&record_failure)?;
        let selected_provider_code = if prepared_route.provider_code.trim().is_empty() {
            primerouter_core::protocol::ProviderId::OpenAi.as_str()
        } else {
            prepared_route.provider_code.trim()
        };
        let (_, buyer_allowed_upstream_domains) = self
            .verify_route_attestation(
                config,
                request_id,
                selected_provider_code,
                prepared_route.model.trim(),
                &registry_scope,
                cached_registry.as_deref(),
                cached_verified.as_ref(),
                &prepared_route.tee_registry_sha256,
                prepared_route.tee_registry_json.as_deref(),
                &prepared_route.attested_worker_tee_profile,
                prepared_route
                    .attested_worker_version
                    .as_deref()
                    .unwrap_or(""),
                &prepared_route.attestation_document,
                prepared_route.cpa_binary_sha256.as_deref(),
                prepared_route.cpa_version.as_deref(),
            )
            .map_err(|error| error.with_diagnostic_context("Worker attestation verification"))
            .map_err(record_failure)?;
        prepared_route.buyer_allowed_upstream_domains = buyer_allowed_upstream_domains;
        Ok(prepared_route)
    }

    pub(crate) fn prepare_realtime_route(
        &self,
        config: &ClientServiceConfig,
        request_id: &str,
        provider: &str,
        candidate_provider_codes: &[String],
        model: &str,
        inbound_operation: InboundOperation,
        cache_session_key: Option<&str>,
        reasoning_effort: Option<&str>,
        reasoning_intent: Option<&primerouter_core::relay::RequestReasoningIntent>,
        agent_context: &primerouter_compat_contract::agent::AgentRequestContext,
        service_tier: Option<&str>,
        fallback_from_model: Option<&str>,
    ) -> UserClientResult<VerifiedRelayRealtimeRoute> {
        let registry_scope = route_registry_scope(config);
        let cached_registry = self.route_registry_store.load_route_registry(&registry_scope)?;
        let cached_verified = cached_registry.as_deref().and_then(|raw| {
            lookup_verified_route_registry(
                &registry_scope,
                &config.tee_registry_public_key_b64,
                raw,
            )
        });
        let nonce_b64 = client_attestation_nonce_b64(request_id);
        let mut request = PrepareRelayRealtimeRoute::new(
            request_id,
            provider,
            model,
            nonce_b64.clone(),
            inbound_operation,
        );
        request.provider_pinned = config.provider_pinned;
        if !config.provider_pinned {
            request.candidate_provider_codes = candidate_provider_codes.to_vec();
        }
        request.cached_tee_registry_sha256 = cached_verified
            .as_ref()
            .map(|entry| entry.sha256_hex.clone())
            .or_else(|| cached_registry.as_deref().map(sha256_hex))
            .unwrap_or_default();
        request.reasoning_intent = reasoning_intent.cloned();
        request.codex_thread = agent_context.codex_thread.clone();
        request.client_request_source = agent_context.source.clone();
        request.client_request_source_version =
            agent_context.source_version.clone().unwrap_or_default();
        request.user_client_json =
            serde_json::to_string(&config.client_instance).map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::CompletionRouteRequestSerializationFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?;
        request.client_operating_system = agent_context.client_operating_system;
        if let Some(cache_session_key) = normalized_cache_session_key(cache_session_key) {
            request = request.with_cache_session_key(cache_session_key);
        }
        if let Some(reasoning_effort) = reasoning_effort.map(str::trim).filter(|it| !it.is_empty())
        {
            request = request.with_reasoning_effort(reasoning_effort);
        }
        if let Some(service_tier) = service_tier.map(str::trim).filter(|it| !it.is_empty()) {
            request = request.with_service_tier(service_tier);
        }
        if let Some(fallback_from) = fallback_from_model
            .map(str::trim)
            .filter(|it| !it.is_empty())
        {
            request = request.with_fallback_from_model(fallback_from);
        }
        let prepared_route = self
            .realtime_routes
            .prepare_realtime_route(config, &request)?;
        validate_prepared_realtime_route(&prepared_route, request_id)?;
        let selected_provider_code = if prepared_route.provider_code.trim().is_empty() {
            provider
        } else {
            prepared_route.provider_code.trim()
        };
        let selected_model = if prepared_route.model.trim().is_empty() {
            model
        } else {
            prepared_route.model.trim()
        };
        let (tee_proof, buyer_allowed_upstream_domains) = self.verify_route_attestation(
            config,
            request_id,
            selected_provider_code,
            selected_model,
            &registry_scope,
            cached_registry.as_deref(),
            cached_verified.as_ref(),
            &prepared_route.tee_registry_sha256,
            prepared_route.tee_registry_json.as_deref(),
            &prepared_route.attested_worker_tee_profile,
            &prepared_route.attested_worker_version,
            &prepared_route.attestation_document,
            Some(prepared_route.cpa_binary_sha256.as_str()),
            Some(prepared_route.cpa_version.as_str()),
        )?;
        Ok(VerifiedRelayRealtimeRoute {
            route: prepared_route,
            tee_proof,
            buyer_allowed_upstream_domains,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn verify_route_attestation(
        &self,
        config: &ClientServiceConfig,
        request_id: &str,
        selected_provider_code: &str,
        selected_model: &str,
        registry_scope: &str,
        cached_registry: Option<&str>,
        cached_verified: Option<&std::sync::Arc<VerifiedRouteRegistry>>,
        registry_sha256: &str,
        registry_json: Option<&str>,
        tee_profile: &primerouter_trust::TeeProfile,
        worker_version: &str,
        document: &AttestationDocument,
        route_cpa_binary_sha256: Option<&str>,
        route_cpa_version: Option<&str>,
    ) -> UserClientResult<(
        crate::domain::trust::HistoricalTeeProof,
        crate::domain::allowed_domains::BuyerAllowedDomainsResolution,
    )> {
        let verified_registry = if registry_json.is_none()
            && let Some(cached) = cached_verified
            && cached.sha256_hex == registry_sha256
        {
            cached.clone()
        } else {
            let signed_registry = registry_json.or(cached_registry).ok_or_else(|| {
                UserClientError::new(
                    UserClientApiStatus::TeeRegistryDocumentMissing,
                    "Prepared route did not include the signed TEE registry",
                )
            })?;
            let computed_sha256 = sha256_hex(signed_registry);
            if computed_sha256 != registry_sha256 {
                return Err(UserClientError::new(
                    UserClientApiStatus::TeeRegistryInvalid,
                    "Signed TEE registry does not match the prepared route digest",
                ));
            }
            let registry = verify_tee_registry_signature_with_keys(
                signed_registry,
                &config.tee_registry_public_key_b64,
            )
            .map_err(|error| {
                UserClientError::new(UserClientApiStatus::TeeRegistryInvalid, error.to_string())
                    .with_local_error(error)
            })?;
            let serialized_registry_json = serde_json::to_string(&registry).map_err(|error| {
                UserClientError::new(UserClientApiStatus::UsageSyncInvalid, error.to_string())
            })?;
            if let Some(registry_json) = registry_json {
                self.route_registry_store
                    .save_route_registry(registry_scope, registry_json)?;
            }
            let entry = std::sync::Arc::new(VerifiedRouteRegistry {
                signed_registry_json: signed_registry.to_string(),
                sha256_hex: computed_sha256,
                registry,
                serialized_registry_json,
            });
            store_verified_route_registry(
                registry_scope,
                &config.tee_registry_public_key_b64,
                entry.clone(),
            );
            entry
        };
        let nonce = client_attestation_nonce_b64(request_id);
        let profile = validate_attestation_document(
            config,
            request_id,
            &nonce,
            &verified_registry.registry,
            tee_profile,
            worker_version,
            document,
        )?;
        let bundle = self.policy_store.load_policy(&config.user_id)?.normalized();
        let profile_id = tee_profile_id(profile)?;
        if !bundle.tee.allows_profile(&profile_id) {
            return Err(UserClientError::new(
                UserClientApiStatus::TeeTrustPolicyDenied,
                format!(
                    "TEE profile {} version {} is not trusted by local policy",
                    profile.tee_profile.as_wire_name(),
                    profile.attested_worker_version
                ),
            ));
        }
        enforce_cpa_route_trust(
            &config.user_id,
            selected_provider_code,
            &bundle.cpa_policy,
            document,
            route_cpa_binary_sha256,
            route_cpa_version,
        )?;
        let buyer_allowed_upstream_domains =
            crate::domain::allowed_domains::resolve_buyer_allowed_domains(
                config,
                selected_provider_code,
                selected_model,
                &bundle.upstream_domain_policy,
            )?;
        let proof = self.save_historical_proof(
            config,
            request_id,
            worker_version,
            document,
            &verified_registry.serialized_registry_json,
        )?;
        Ok((proof, buyer_allowed_upstream_domains))
    }

    fn save_historical_proof(
        &self,
        config: &ClientServiceConfig,
        request_id: &str,
        version: &str,
        document: &AttestationDocument,
        serialized_registry_json: &str,
    ) -> UserClientResult<crate::domain::trust::HistoricalTeeProof> {
        let proof = crate::domain::trust::HistoricalTeeProof {
            challenge_request_id: request_id.to_string(),
            attested_worker_version: version.to_string(),
            attestation_document_json: serde_json::to_string(document).map_err(|error| {
                UserClientError::new(UserClientApiStatus::UsageSyncInvalid, error.to_string())
            })?,
            registry_json: serialized_registry_json.to_string(),
        };
        self.evidence_store.save_proof(
            &crate::application::usage::scope(config),
            request_id,
            &proof,
            true,
        )?;
        Ok(proof)
    }

    fn inspect_tee_registry(
        &self,
        config: &ClientServiceConfig,
        registry: ClientTeeRegistry,
        policy: &TeeTrustPolicy,
        errors: &mut Vec<String>,
    ) -> UserClientResult<(ClientTeeTrustRegistryStatus, Vec<ClientTeeTrustProfile>)> {
        if !registry.available {
            let message = "TEE registry is unavailable".to_string();
            errors.push(message.clone());
            return Ok((
                ClientTeeTrustRegistryStatus {
                    available: false,
                    verified: false,
                    version: None,
                    release_sequence: registry.release_sequence,
                    bundle_sha256: registry.bundle_sha256,
                    signing_key_id: registry.signing_key_id,
                    published_at: registry.published_at,
                    profile_count: 0,
                    error: Some(message),
                },
                Vec::new(),
            ));
        }
        let release_sequence = registry.release_sequence;
        let bundle_sha256 = registry.bundle_sha256.clone();
        let signing_key_id = registry.signing_key_id.clone();
        let published_at = registry.published_at.clone();
        let tee_registry = match verified_tee_registry(config, registry) {
            Ok(registry) => registry,
            Err(error) => {
                let message = format!("TEE registry is not verified: {error}");
                errors.push(message.clone());
                return Ok((
                    ClientTeeTrustRegistryStatus {
                        available: true,
                        verified: false,
                        version: None,
                        release_sequence,
                        bundle_sha256,
                        signing_key_id,
                        published_at,
                        profile_count: 0,
                        error: Some(message),
                    },
                    Vec::new(),
                ));
            }
        };
        let verifier = config.attestation_verifier.as_ref();
        let profiles = tee_registry
            .profiles
            .iter()
            .filter(|profile| {
                profile.tee_profile == verifier.tee_profile()
                    && profile.evidence_format == verifier.evidence_format()
            })
            .map(|profile| tee_trust_profile_view(profile, policy, verifier))
            .collect::<UserClientResult<Vec<_>>>()?;
        Ok((
            ClientTeeTrustRegistryStatus {
                available: true,
                verified: true,
                version: Some(tee_registry.version),
                release_sequence,
                bundle_sha256,
                signing_key_id,
                published_at,
                profile_count: profiles.len(),
                error: None,
            },
            profiles,
        ))
    }

}

fn enforce_cpa_route_trust(
    user_id: &str,
    selected_provider_code: &str,
    cpa_policy: &CpaTrustPolicy,
    document: &AttestationDocument,
    route_cpa_binary_sha256: Option<&str>,
    route_cpa_version: Option<&str>,
) -> UserClientResult<()> {
    let route_sha = route_cpa_binary_sha256
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let _route_ver = route_cpa_version
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let is_cpa_provider = primerouter_core::provider::LlmProviderCode::new(selected_provider_code)
        .is_ok_and(|code| code.is_kiro())
        || route_sha.is_some();
    let Some(statement) = document.cpa_attestation.as_ref() else {
        if is_cpa_provider {
            return Err(UserClientError::new(
                UserClientApiStatus::AttestationEvidenceVerificationFailed,
                "CPA route requires Worker-signed cpa_attestation",
            ));
        }
        return Ok(());
    };
    if let Some(expected_sha) = route_sha
        && !expected_sha.eq_ignore_ascii_case(&statement.payload.cpa_binary_sha256)
    {
        return Err(UserClientError::new(
            UserClientApiStatus::AttestationEvidenceVerificationFailed,
            "Prepared route CPA digest does not match Worker-signed cpa_attestation",
        ));
    }
    record_observed_cpa(user_id, statement);
    if !is_cpa_provider {
        return Ok(());
    }
    cpa_policy.enforce_statement(statement).map_err(|error| {
        UserClientError::new(UserClientApiStatus::TeeTrustPolicyDenied, error.to_string())
            .with_local_error(error)
    })
}

#[derive(Debug, Clone)]
struct ObservedCpaState {
    version: String,
    git_commit: String,
    binary_sha256: String,
    previous_binary_sha256: Option<String>,
    hot_swap_detected: bool,
    last_observed_at_unix: u64,
}

fn observed_cpa_runtime_map() -> &'static Mutex<HashMap<String, ObservedCpaState>> {
    static STATE: OnceLock<Mutex<HashMap<String, ObservedCpaState>>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn record_observed_cpa(user_id: &str, statement: &primerouter_trust::SignedCpaAttestation) {
    let Ok(mut map) = observed_cpa_runtime_map().lock() else {
        return;
    };
    let next_sha = statement.payload.cpa_binary_sha256.trim().to_ascii_lowercase();
    let entry = map.entry(user_id.trim().to_string()).or_insert_with(|| ObservedCpaState {
        version: statement.payload.cpa_version.clone(),
        git_commit: statement.payload.cpa_git_commit.clone(),
        binary_sha256: next_sha.clone(),
        previous_binary_sha256: None,
        hot_swap_detected: false,
        last_observed_at_unix: statement.payload.issued_at_unix,
    });
    if !entry.binary_sha256.eq_ignore_ascii_case(&next_sha) {
        entry.previous_binary_sha256 = Some(entry.binary_sha256.clone());
        entry.hot_swap_detected = true;
    }
    entry.version = statement.payload.cpa_version.clone();
    entry.git_commit = statement.payload.cpa_git_commit.clone();
    entry.binary_sha256 = next_sha;
    entry.last_observed_at_unix = statement.payload.issued_at_unix;
}

fn build_cpa_runtime_status(
    user_id: &str,
    cpa_policy: &CpaTrustPolicy,
    cpa_releases: &[ClientCpaReleaseHistoryItem],
) -> ClientCpaRuntimeStatus {
    let active = cpa_releases
        .iter()
        .find(|item| item.status == TrustReleaseStatus::Active);
    let observed = observed_cpa_runtime_map()
        .lock()
        .ok()
        .and_then(|map| map.get(user_id.trim()).cloned());
    let active_binary_sha256 = active.map(|item| item.binary_sha256.clone());
    let observed_binary_sha256 = observed.as_ref().map(|item| item.binary_sha256.clone());
    let registry_mismatch = match (&active_binary_sha256, &observed_binary_sha256) {
        (Some(active_sha), Some(obs_sha)) => !active_sha.eq_ignore_ascii_case(obs_sha),
        _ => false,
    };
    let state = observed_binary_sha256
        .as_deref()
        .or(active_binary_sha256.as_deref())
        .map(|sha| cpa_policy.cpa_state(sha));
    ClientCpaRuntimeStatus {
        available: active.is_some() || observed.is_some(),
        active_version: active.map(|item| item.version.clone()),
        active_git_commit: active.map(|item| item.git_commit.clone()),
        active_binary_sha256,
        activated_at_unix_millis: active.and_then(|item| item.activated_at_unix_millis),
        observed_version: observed.as_ref().map(|item| item.version.clone()),
        observed_git_commit: observed.as_ref().map(|item| item.git_commit.clone()),
        observed_binary_sha256,
        previous_observed_binary_sha256: observed
            .as_ref()
            .and_then(|item| item.previous_binary_sha256.clone()),
        hot_swap_detected: observed
            .as_ref()
            .is_some_and(|item| item.hot_swap_detected)
            || registry_mismatch,
        last_observed_at_unix: observed.as_ref().map(|item| item.last_observed_at_unix),
        state,
    }
}

impl ClientCompletionTrustVerifier for ClientTrustService<'_> {
    fn prepare_completion_route(
        &self,
        config: &ClientServiceConfig,
        request_id: &str,
        provider: &str,
        candidate_provider_codes: &[String],
        model: &str,
        cache_session_key: Option<&str>,
        inbound_operation: InboundOperation,
        operation_path: Option<&str>,
        request_characteristics: &[RequestCharacteristic],
        request_type: RelayRequestType,
        retry_of_request_id: Option<&str>,
        reasoning_effort: Option<&str>,
        reasoning_intent: Option<&primerouter_core::relay::RequestReasoningIntent>,
        agent_context: Option<&primerouter_compat_contract::agent::AgentRequestContext>,
        service_tier: Option<&str>,
        fallback_from_model: Option<&str>,
        referenced_file_ids: &[String],
    ) -> UserClientResult<PreparedRelayCompletionRoute> {
        ClientTrustService::prepare_completion_route(
            self,
            config,
            request_id,
            provider,
            candidate_provider_codes,
            model,
            cache_session_key,
            inbound_operation,
            operation_path,
            request_characteristics,
            request_type,
            retry_of_request_id,
            reasoning_effort,
            reasoning_intent,
            agent_context,
            service_tier,
            fallback_from_model,
            referenced_file_ids,
        )
    }

    fn list_upstream_files(
        &self,
        config: &ClientServiceConfig,
        query: Option<&str>,
    ) -> UserClientResult<serde_json::Value> {
        ClientTrustService::list_upstream_files(self, config, query)
    }

    fn prepare_upstream_file_upload(
        &self,
        config: &ClientServiceConfig,
        request_id: &str,
        agent_context: Option<&primerouter_compat_contract::agent::AgentRequestContext>,
    ) -> UserClientResult<PreparedRelayCompletionRoute> {
        ClientTrustService::prepare_upstream_file_upload(
            self,
            config,
            request_id,
            agent_context,
        )
    }

    fn prepare_upstream_file_access(
        &self,
        config: &ClientServiceConfig,
        request_id: &str,
        file_id: &str,
        http_method: primerouter_core::protocol::HttpMethod,
        content: bool,
        agent_context: Option<&primerouter_compat_contract::agent::AgentRequestContext>,
    ) -> UserClientResult<PreparedRelayCompletionRoute> {
        ClientTrustService::prepare_upstream_file_access(
            self,
            config,
            request_id,
            file_id,
            http_method,
            content,
            agent_context,
        )
    }
}

impl ClientRealtimeTrustVerifier for ClientTrustService<'_> {
    fn prepare_realtime_route(
        &self,
        config: &ClientServiceConfig,
        request_id: &str,
        provider: &str,
        candidate_provider_codes: &[String],
        model: &str,
        inbound_operation: InboundOperation,
        cache_session_key: Option<&str>,
        reasoning_effort: Option<&str>,
        reasoning_intent: Option<&primerouter_core::relay::RequestReasoningIntent>,
        agent_context: &primerouter_compat_contract::agent::AgentRequestContext,
        service_tier: Option<&str>,
        fallback_from_model: Option<&str>,
    ) -> UserClientResult<VerifiedRelayRealtimeRoute> {
        ClientTrustService::prepare_realtime_route(
            self,
            config,
            request_id,
            provider,
            candidate_provider_codes,
            model,
            inbound_operation,
            cache_session_key,
            reasoning_effort,
            reasoning_intent,
            agent_context,
            service_tier,
            fallback_from_model,
        )
    }
}

struct VerifiedRouteRegistry {
    signed_registry_json: String,
    sha256_hex: String,
    registry: TeeRegistry,
    serialized_registry_json: String,
}

fn verified_route_registry_cache()
-> &'static std::sync::RwLock<HashMap<(String, String), std::sync::Arc<VerifiedRouteRegistry>>> {
    static CACHE: OnceLock<
        std::sync::RwLock<HashMap<(String, String), std::sync::Arc<VerifiedRouteRegistry>>>,
    > = OnceLock::new();
    CACHE.get_or_init(|| std::sync::RwLock::new(HashMap::new()))
}

fn lookup_verified_route_registry(
    registry_scope: &str,
    public_keys: &str,
    signed_registry_json: &str,
) -> Option<std::sync::Arc<VerifiedRouteRegistry>> {
    let cache = verified_route_registry_cache()
        .read()
        .unwrap_or_else(|error| error.into_inner());
    cache
        .get(&(registry_scope.to_string(), public_keys.to_string()))
        .filter(|entry| entry.signed_registry_json == signed_registry_json)
        .cloned()
}

fn store_verified_route_registry(
    registry_scope: &str,
    public_keys: &str,
    entry: std::sync::Arc<VerifiedRouteRegistry>,
) {
    let mut cache = verified_route_registry_cache()
        .write()
        .unwrap_or_else(|error| error.into_inner());
    if cache.len() >= 32 {
        cache.clear();
    }
    cache.insert((registry_scope.to_string(), public_keys.to_string()), entry);
}

fn route_registry_scope(config: &ClientServiceConfig) -> String {
    sha256_hex(&format!(
        "{}\n{}",
        config.relay_service_url.trim_end_matches('/'),
        config.tee_registry_public_key_b64,
    ))
}

fn verified_tee_registry(
    config: &ClientServiceConfig,
    registry: ClientTeeRegistry,
) -> UserClientResult<TeeRegistry> {
    if !registry.available {
        return Err(UserClientError::new(
            UserClientApiStatus::TeeRegistryUnavailable,
            "TEE registry is not available",
        ));
    }
    let registry_json = registry.registry_json.ok_or_else(|| {
        UserClientError::new(
            UserClientApiStatus::TeeRegistryDocumentMissing,
            "TEE registry response did not include registryJson",
        )
    })?;
    Ok(
        verify_tee_registry_signature_with_keys(
            &registry_json,
            &config.tee_registry_public_key_b64,
        )
        .map_err(tee_registry_error)?,
    )
}

fn public_key_count(value: &str) -> usize {
    value
        .split(|character: char| character == ',' || character.is_whitespace())
        .filter(|part| !part.trim().is_empty())
        .count()
}

fn client_attestation_nonce_b64(request_id: &str) -> String {
    STANDARD.encode(format!("client-attestation-nonce:{request_id}"))
}

fn normalized_cache_session_key(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn validate_prepared_completion_route(
    route: &PreparedRelayCompletionRoute,
    request_id: &str,
) -> UserClientResult<()> {
    if route.request_id != request_id {
        return Err(UserClientError::new(
            UserClientApiStatus::CompletionRouteRequestIdMismatch,
            "completion route requestId does not match request",
        ));
    }
    Ok(())
}

fn validate_prepared_realtime_route(
    route: &PreparedRelayRealtimeRoute,
    request_id: &str,
) -> UserClientResult<()> {
    if route.request_id != request_id {
        return Err(UserClientError::new(
            UserClientApiStatus::RealtimeRouteRequestIdMismatch,
            "realtime route requestId does not match request",
        ));
    }
    Ok(())
}

fn validate_attestation_document<'a>(
    config: &ClientServiceConfig,
    _request_id: &str,
    nonce_b64: &str,
    registry: &'a TeeRegistry,
    attested_worker_tee_profile: &primerouter_trust::TeeProfile,
    attested_worker_version: &str,
    document: &AttestationDocument,
) -> UserClientResult<&'a TeeProfilePolicy> {
    validate_protocol_attestation_document(
        document,
        &AttestationVerificationPolicy {
            attested_worker_tee_profile: attested_worker_tee_profile.clone(),
            attested_worker_version,
            registry,
            nonce_b64,
            max_age_seconds: config.attestation_max_age_seconds,
            now_unix: crate::application::provider_api::unix_now(),
        },
        config.attestation_verifier.as_ref(),
    )
    .map_err(trust_verification_error)?;
    matching_registry_profile(
        registry,
        attested_worker_tee_profile,
        attested_worker_version,
    )
}

fn trust_verification_error(error: primerouter_trust::TrustError) -> UserClientError {
    UserClientError::new(
        UserClientApiStatus::AttestationEvidenceVerificationFailed,
        error.to_string(),
    )
    .with_local_error(error)
}

fn tee_registry_error(error: primerouter_trust::TrustError) -> UserClientError {
    UserClientError::new(UserClientApiStatus::TeeRegistryInvalid, error.to_string())
        .with_local_error(error)
}

fn matching_registry_profile<'a>(
    registry: &'a TeeRegistry,
    tee_profile: &primerouter_trust::TeeProfile,
    attested_worker_version: &str,
) -> UserClientResult<&'a TeeProfilePolicy> {
    let attested_worker_version = attested_worker_version.trim();
    if attested_worker_version.is_empty() {
        let mut matches = registry
            .profiles
            .iter()
            .filter(|profile| &profile.tee_profile == tee_profile);
        let Some(profile) = matches.next() else {
            return Err(UserClientError::new(
                UserClientApiStatus::TeeRegistryProfileMissing,
                "TEE registry does not include attested profile",
            ));
        };
        if matches.next().is_some() {
            return Err(UserClientError::new(
                UserClientApiStatus::TeeRegistryWorkerVersionRequired,
                "selected worker version is required when multiple registry profiles share a TEE profile",
            ));
        }
        return Ok(profile);
    }
    registry
        .attested_worker_profile(tee_profile, attested_worker_version)
        .ok_or_else(|| {
            UserClientError::new(
                UserClientApiStatus::TeeRegistryProfileVersionMissing,
                "TEE registry does not include selected worker TEE profile and version",
            )
        })
}

fn tee_trust_profile_view(
    profile: &TeeProfilePolicy,
    policy: &TeeTrustPolicy,
    verifier: &dyn AttestationVerifier,
) -> UserClientResult<ClientTeeTrustProfile> {
    let claims_hash = tee_profile_claims_hash(profile)?;
    let id = tee_profile_id_from_claims_hash(profile, &claims_hash);
    Ok(ClientTeeTrustProfile {
        id: id.clone(),
        tee_profile: profile.tee_profile.as_wire_name().to_string(),
        tee_profile_label: verifier.profile_label().to_owned(),
        evidence_format: profile.evidence_format.as_wire_name().to_string(),
        evidence_format_label: verifier.evidence_label().to_owned(),
        attested_worker_version: profile.attested_worker_version.clone(),
        git_commit: profile.git_commit.clone(),
        claims_hash,
        claim_count: profile.claims.len(),
        claims: profile
            .claims
            .iter()
            .map(|claim| ClientTeeTrustClaim {
                name: claim.name.clone(),
                value: claim.value.clone(),
            })
            .collect(),
        state: policy.profile_state(&id),
    })
}

fn tee_profile_id(profile: &TeeProfilePolicy) -> UserClientResult<String> {
    let claims_hash = tee_profile_claims_hash(profile)?;
    Ok(tee_profile_id_from_claims_hash(profile, &claims_hash))
}

fn tee_profile_id_from_claims_hash(profile: &TeeProfilePolicy, claims_hash: &str) -> String {
    format!(
        "{}:{}:{}:{}",
        profile.tee_profile.as_wire_name(),
        profile.evidence_format.as_wire_name(),
        profile.attested_worker_version.trim(),
        claims_hash
    )
}

fn tee_profile_claims_hash(profile: &TeeProfilePolicy) -> UserClientResult<String> {
    let mut claims = profile
        .claims
        .iter()
        .map(|claim| TeeClaimIdentity {
            name: claim.name.trim().to_string(),
            value: claim.value.trim().to_string(),
        })
        .collect::<Vec<_>>();
    claims.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then(left.value.cmp(&right.value))
    });
    let claims = serde_json::to_vec(&claims).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::TeeClaimsSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    Ok(sha256_lower_hex(&claims))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TeeClaimIdentity {
    name: String,
    value: String,
}

fn sha256_lower_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
}

/// Archived proofs establish historical key identity; this does not assert that a Worker is online now.
pub(crate) fn verify_historical_proof(
    config: &ClientServiceConfig,
    proof: &crate::domain::trust::HistoricalTeeProof,
) -> UserClientResult<AttestationDocument> {
    verify_tee_registry_signature_with_keys(
        &proof.registry_json,
        &config.tee_registry_public_key_b64,
    )
    .map_err(trust_verification_error)?;
    let registry: TeeRegistry = serde_json::from_str(&proof.registry_json).map_err(|error| {
        UserClientError::new(UserClientApiStatus::TeeRegistryInvalid, error.to_string())
    })?;
    let document: AttestationDocument = serde_json::from_str(&proof.attestation_document_json)
        .map_err(|error| {
            UserClientError::new(UserClientApiStatus::UsageSyncInvalid, error.to_string())
        })?;
    let nonce = client_attestation_nonce_b64(&proof.challenge_request_id);
    primerouter_trust::validate_historical_attestation_document_with_verifier(
        &document,
        &AttestationVerificationPolicy {
            attested_worker_tee_profile: document.tee_profile.clone(),
            attested_worker_version: &proof.attested_worker_version,
            registry: &registry,
            nonce_b64: &nonce,
            max_age_seconds: config.attestation_max_age_seconds,
            now_unix: crate::application::provider_api::unix_now(),
        },
        config.attestation_verifier.as_ref(),
    )
    .map_err(trust_verification_error)?;
    Ok(document)
}
