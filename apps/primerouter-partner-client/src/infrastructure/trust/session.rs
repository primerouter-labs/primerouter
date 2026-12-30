use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::partner_context::PartnerClientContext;
use crate::domain::partner_llm_account::PartnerCredentialRegistrationPreparationResponse;
use crate::domain::tee_trust::{PartnerTrustReleaseHistoryQuery, tee_profile_id};
use crate::infrastructure::relay::{decode_api_response, post_json_to_relay};
use crate::infrastructure::trust::model::{
    CreatePartnerE2eeSessionRequest, PartnerE2eeSessionResolveResponse, PartnerE2eeSessionResponse,
    ResolvePartnerE2eeSessionRequest,
};
use crate::infrastructure::trust::registry::HttpPartnerTeeRegistryReader;
use crate::infrastructure::trust::util::{
    base64_url_to_standard, generate_protocol_challenge, unix_now,
};
use crate::ports::tee_trust::{
    PartnerTeeRegistryReader, PartnerTeeSessionCache, PartnerTeeTrustPolicyRepository,
};
use primerouter_trust::{
    AttestationDocument, AttestationVerificationPolicy, PARTNER_E2EE_NOISE_PATTERN,
    PARTNER_E2EE_PROTOCOL_VERSION, PartnerCredentialAuthMode,
    PartnerE2eeAttestationVerificationPolicy, TeeRegistry, validate_attestation_document_with_verifier,
    validate_partner_e2ee_attestation_document_with_verifier, verify_tee_registry_signature_with_keys,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub(crate) struct ObservedPartnerCpaState {
    pub(crate) version: String,
    pub(crate) git_commit: String,
    pub(crate) binary_sha256: String,
    pub(crate) previous_binary_sha256: Option<String>,
    pub(crate) hot_swap_detected: bool,
    pub(crate) last_observed_at_unix: u64,
}

fn observed_partner_cpa_map() -> &'static Mutex<HashMap<String, ObservedPartnerCpaState>> {
    static MAP: OnceLock<Mutex<HashMap<String, ObservedPartnerCpaState>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn observed_partner_cpa_state(user_id: &str) -> Option<ObservedPartnerCpaState> {
    observed_partner_cpa_map()
        .lock()
        .ok()
        .and_then(|map| map.get(user_id.trim()).cloned())
}

fn record_observed_partner_cpa(user_id: &str, statement: &primerouter_trust::SignedCpaAttestation) {
    let Ok(mut map) = observed_partner_cpa_map().lock() else {
        return;
    };
    let next_sha = statement
        .payload
        .cpa_binary_sha256
        .trim()
        .to_ascii_lowercase();
    let entry = map
        .entry(user_id.trim().to_string())
        .or_insert_with(|| ObservedPartnerCpaState {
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

pub(crate) fn is_cpa_credential(
    channel_code: Option<&str>,
    auth_mode: PartnerCredentialAuthMode,
) -> bool {
    matches!(auth_mode, PartnerCredentialAuthMode::KiroCpaOAuth)
        || channel_code == Some(crate::domain::oauth::LlmProviderOAuthFlow::KiroBuilderId.channel_code())
}

pub(crate) fn partner_e2ee_session_for_credential(
    config: &PartnerClientContext,
    policies: &dyn PartnerTeeTrustPolicyRepository,
    target_worker_name: Option<&str>,
    preparation: Option<(&PartnerCredentialRegistrationPreparationResponse, &str)>,
    enforce_cpa_policy: bool,
) -> PartnerClientResult<PartnerE2eeSessionResponse> {
    if !enforce_cpa_policy {
        return partner_e2ee_session(config, policies, target_worker_name, preparation);
    }
    let active_cpa_query = PartnerTrustReleaseHistoryQuery {
        kind: Some(
            primerouter_trust::TrustReleaseHistoryKind::Cpa
                .as_wire_name()
                .to_string(),
        ),
        status: Some(
            primerouter_trust::TrustReleaseStatus::Active
                .as_wire_name()
                .to_string(),
        ),
        page_no: Some(1),
        page_size: Some(5),
    };
    let active_cpa_sha = HttpPartnerTeeRegistryReader
        .load_release_history_page(config, &active_cpa_query)
        .ok()
        .and_then(|page| {
            page.items
                .into_iter()
                .find(|release| release.status == primerouter_trust::TrustReleaseStatus::Active)
                .map(|release| release.digest)
        });
    let session = partner_e2ee_session(config, policies, target_worker_name, preparation)?;
    let stale_cached_cpa = session.worker_attestation_document_json.is_none()
        || active_cpa_sha.as_deref().is_some_and(|active_sha| {
            session
                .cpa_binary_sha256
                .as_deref()
                .is_none_or(|cached_sha| !cached_sha.eq_ignore_ascii_case(active_sha))
        });
    let session = if stale_cached_cpa {
        PartnerE2eeSessionCacheManager.evict(config)?;
        partner_e2ee_session(config, policies, target_worker_name, preparation)?
    } else {
        session
    };
    enforce_cpa_session_trust(config, policies, &session)?;
    Ok(session)
}

pub(crate) fn enforce_cpa_session_trust(
    config: &PartnerClientContext,
    policies: &dyn PartnerTeeTrustPolicyRepository,
    session: &PartnerE2eeSessionResponse,
) -> PartnerClientResult<()> {
    let worker_doc_json = session
        .worker_attestation_document_json
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::AttestedWorkerAttestationFailed,
                "Partner E2EE session for CPA upload must include Worker attestation document",
            )
        })?;
    let worker_doc: AttestationDocument =
        serde_json::from_str(worker_doc_json).map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::AttestedWorkerAttestationFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;
    let statement = worker_doc.cpa_attestation.as_ref().ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::AttestedWorkerAttestationFailed,
            "CPA credential upload requires Worker-signed cpa_attestation",
        )
    })?;
    if let Some(session_sha) = session
        .cpa_binary_sha256
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        && !session_sha.eq_ignore_ascii_case(&statement.payload.cpa_binary_sha256)
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::AttestedWorkerAttestationFailed,
            "Partner E2EE session CPA digest does not match Worker-signed cpa_attestation",
        ));
    }
    let bundle = policies.load(&config.user_id)?.normalized();
    bundle
        .cpa_policy
        .enforce_statement(statement)
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::TeeTrustPolicyDenied,
                error.to_string(),
            )
            .with_local_error(error)
        })
}

type SessionGate = Mutex<Option<(Instant, PartnerClientError)>>;

pub(crate) fn partner_e2ee_session(
    config: &PartnerClientContext,
    policies: &dyn PartnerTeeTrustPolicyRepository,
    target_worker_name: Option<&str>,
    preparation: Option<(&PartnerCredentialRegistrationPreparationResponse, &str)>,
) -> PartnerClientResult<PartnerE2eeSessionResponse> {
    let cache_key = match preparation {
        Some((prepared, worker_name)) => format!(
            "{}assigned\0{}\0{}",
            partner_e2ee_session_cache_key(config, None),
            worker_name,
            prepared.attested_worker_generation
        ),
        None => partner_e2ee_session_cache_key(config, target_worker_name),
    };
    // Hold a per-key gate across resolve/create and cache publication. Independent
    // Workers remain parallel, while concurrent uploads share one attestation.
    let gate = session_gate(&cache_key);
    let mut guard = gate.lock().unwrap_or_else(|error| error.into_inner());
    if let Some((at, error)) = &*guard
        && at.elapsed() < Duration::from_secs(5)
    {
        return Err(error.clone());
    }
    let result = load_partner_e2ee_session(
        config,
        policies,
        target_worker_name,
        preparation.map(|(p, _)| p.provision_id.as_str()),
        &cache_key,
    );
    *guard = result
        .as_ref()
        .err()
        .map(|error| (Instant::now(), error.clone()));
    result
}

fn load_partner_e2ee_session(
    config: &PartnerClientContext,
    policies: &dyn PartnerTeeTrustPolicyRepository,
    target_worker_name: Option<&str>,
    provision_id: Option<&str>,
    cache_key: &str,
) -> PartnerClientResult<PartnerE2eeSessionResponse> {
    let cached_session = {
        partner_e2ee_session_cache()
            .read()
            .map_err(|_| {
                PartnerClientError::new(
                    PartnerClientApiStatus::TeeSessionCacheReadFailed,
                    "partner E2EE session cache poisoned",
                )
            })?
            .get(cache_key)
            .cloned()
    };
    if let Some(session) = cached_session {
        if resolve_partner_e2ee_session(config, &session.session_id, provision_id)? {
            return Ok(session);
        }
        partner_e2ee_session_cache()
            .write()
            .map_err(|_| {
                PartnerClientError::new(
                    PartnerClientApiStatus::TeeSessionCacheWriteFailed,
                    "partner E2EE session cache poisoned",
                )
            })?
            .remove(cache_key);
    }

    let session = create_partner_e2ee_session(config, policies, target_worker_name, provision_id)?;
    partner_e2ee_session_cache()
        .write()
        .map_err(|_| {
            PartnerClientError::new(
                PartnerClientApiStatus::TeeSessionCacheWriteFailed,
                "partner E2EE session cache poisoned",
            )
        })?
        .insert(cache_key.to_string(), session.clone());
    Ok(session)
}

fn partner_e2ee_session_cache_key(
    config: &PartnerClientContext,
    target_worker_name: Option<&str>,
) -> String {
    format!(
        "{}\0{}\0{}",
        config.relay_service_url.trim_end_matches('/'),
        config.user_id.trim(),
        target_worker_name.unwrap_or_default()
    )
}

fn create_partner_e2ee_session(
    config: &PartnerClientContext,
    policies: &dyn PartnerTeeTrustPolicyRepository,
    target_worker_name: Option<&str>,
    provision_id: Option<&str>,
) -> PartnerClientResult<PartnerE2eeSessionResponse> {
    let challenge = generate_protocol_challenge()?;
    let url = format!(
        "{}/partner-e2ee-operator/sessions",
        config.relay_service_url.trim_end_matches('/')
    );
    let request = CreatePartnerE2eeSessionRequest {
        target_worker_name: target_worker_name.map(str::to_string),
        provision_id: provision_id.map(str::to_string),
        protocol_version: PARTNER_E2EE_PROTOCOL_VERSION,
        challenge: challenge.clone(),
    };
    let request = serde_json::to_vec(&request).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::PartnerE2eeSessionRequestSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let response = post_json_to_relay(config, &url, &request)?;
    let session: PartnerE2eeSessionResponse =
        decode_api_response(&response, "Partner E2EE session")?;
    validate_partner_e2ee_session(config, policies, &challenge, &session)?;
    Ok(session)
}

fn resolve_partner_e2ee_session(
    config: &PartnerClientContext,
    session_id: &str,
    provision_id: Option<&str>,
) -> PartnerClientResult<bool> {
    let url = format!(
        "{}/partner-e2ee-operator/sessions/resolve",
        config.relay_service_url.trim_end_matches('/')
    );
    let request = ResolvePartnerE2eeSessionRequest {
        session_id: session_id.to_string(),
        provision_id: provision_id.map(str::to_string),
    };
    let request = serde_json::to_vec(&request).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::PartnerE2eeSessionResolveRequestSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let response = post_json_to_relay(config, &url, &request)?;
    let resolved: PartnerE2eeSessionResolveResponse =
        decode_api_response(&response, "Partner E2EE session resolve")?;
    Ok(resolved.active)
}

fn partner_e2ee_session_cache() -> &'static RwLock<HashMap<String, PartnerE2eeSessionResponse>> {
    static CACHE: OnceLock<RwLock<HashMap<String, PartnerE2eeSessionResponse>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn session_gates() -> &'static Mutex<HashMap<String, std::sync::Weak<SessionGate>>> {
    static GATES: OnceLock<Mutex<HashMap<String, std::sync::Weak<SessionGate>>>> = OnceLock::new();
    GATES.get_or_init(Mutex::default)
}

fn session_gate(key: &str) -> Arc<SessionGate> {
    let mut gates = session_gates()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    gates.retain(|_, gate| gate.strong_count() > 0);
    if let Some(gate) = gates.get(key).and_then(std::sync::Weak::upgrade) {
        return gate;
    }
    let gate = Arc::new(Mutex::new(None));
    gates.insert(key.to_string(), Arc::downgrade(&gate));
    gate
}

fn clear_session_gates(predicate: impl Fn(&str) -> bool) {
    let matching: Vec<Arc<SessionGate>> = {
        let mut gates = session_gates()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut matched = Vec::new();
        gates.retain(|key, weak| {
            let Some(gate) = weak.upgrade() else {
                return false;
            };
            if predicate(key) {
                matched.push(gate);
                false
            } else {
                true
            }
        });
        matched
    };
    for gate in matching {
        *gate.lock().unwrap_or_else(|error| error.into_inner()) = None;
    }
}

pub(crate) fn clear_user(user_id: &str) {
    let user_id = user_id.trim();
    partner_e2ee_session_cache()
        .write()
        .unwrap_or_else(|error| error.into_inner())
        .retain(|key, _| key.split('\0').nth(1) != Some(user_id));
    clear_session_gates(|key| key.split('\0').nth(1) == Some(user_id));
}

pub(crate) fn validate_partner_e2ee_session(
    config: &PartnerClientContext,
    policies: &dyn PartnerTeeTrustPolicyRepository,
    challenge: &str,
    session: &PartnerE2eeSessionResponse,
) -> PartnerClientResult<()> {
    if session.protocol_version != PARTNER_E2EE_PROTOCOL_VERSION {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::TeeProtocolVersionMismatch,
            format!(
                "unsupported Partner E2EE protocol version {}",
                session.protocol_version
            ),
        ));
    }
    if session.noise_pattern != PARTNER_E2EE_NOISE_PATTERN {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::TeeNoisePatternMismatch,
            "Partner E2EE session returned unsupported Noise pattern",
        ));
    }
    let transcript = &session.attestation_proof.transcript;
    if transcript.protocol_version != session.protocol_version {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::TeeTranscriptProtocolMismatch,
            "Partner E2EE transcript protocol version does not match session",
        ));
    }
    if transcript.challenge != challenge {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::TeeTranscriptChallengeMismatch,
            "Partner E2EE transcript challenge does not match local challenge",
        ));
    }
    if transcript.session_id != session.session_id {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::TeeTranscriptSessionMismatch,
            "Partner E2EE transcript sessionId does not match session",
        ));
    }
    if transcript.noise_pattern != session.noise_pattern {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::TeeTranscriptNoiseMismatch,
            "Partner E2EE transcript Noise pattern does not match session",
        ));
    }
    if transcript.attested_noise_public_key != session.attested_noise_public_key {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::TeeTranscriptKeyMismatch,
            "Partner E2EE attested Noise key does not match transcript",
        ));
    }
    let tee_registry: TeeRegistry = verify_tee_registry_signature_with_keys(
        &session.tee_registry_json,
        &config.tee_registry_public_key_b64,
    )
    .map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::TeeRegistrySignatureInvalid,
            error.to_string(),
        )
        .with_local_error(error)
    })?;
    let worker_version = session
        .attested_worker_version
        .as_deref()
        .map(str::trim)
        .filter(|version| !version.is_empty())
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::TeeWorkerVersionRequired,
                "Partner E2EE session must include an explicit attested Worker version",
            )
        })?;
    validate_partner_e2ee_attestation_document_with_verifier(
        &session.attestation_proof.document,
        transcript,
        &PartnerE2eeAttestationVerificationPolicy {
            attested_worker_tee_profile: session.tee_profile.clone(),
            attested_worker_version: worker_version,
            registry: &tee_registry,
            max_age_seconds: config.attestation_max_age_seconds,
            now_unix: unix_now(),
        },
        config.attestation_verifier.as_ref(),
    )
    .map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::AttestedWorkerAttestationFailed,
            error.to_string(),
        )
        .with_local_error(error)
    })?;
    let profile = tee_registry
        .attested_worker_profile(&session.tee_profile, worker_version)
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::TeeWorkerProfileVersionMissing,
                "TEE registry does not include the attested Worker profile and version",
            )
        })?;
    let profile_id = tee_profile_id(profile)?;
    if !policies
        .load(&config.user_id)?
        .normalized()
        .tee
        .allows_profile(&profile_id)
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::TeeTrustPolicyDenied,
            format!(
                "TEE profile {} version {} is not trusted by this Partner",
                profile.tee_profile.as_wire_name(),
                profile.attested_worker_version
            ),
        ));
    }
    if let Some(worker_doc_json) = session
        .worker_attestation_document_json
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let worker_doc: AttestationDocument =
            serde_json::from_str(worker_doc_json).map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::AttestedWorkerAttestationFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?;
        if worker_doc.tee_profile != session.tee_profile {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::AttestedWorkerAttestationFailed,
                format!(
                    "worker attestation document TEE profile {} does not match session TEE profile {}",
                    worker_doc.tee_profile.as_wire_name(),
                    session.tee_profile.as_wire_name(),
                ),
            ));
        }
        let expected_noise_key_b64 = base64_url_to_standard(&session.attested_noise_public_key)?;
        if worker_doc.attested_worker_public_key_b64.trim() != expected_noise_key_b64 {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::TeeTranscriptKeyMismatch,
                "worker attestation document Noise public key does not match session attested Noise public key",
            ));
        }
        let nonce_b64 = base64_url_to_standard(&transcript.challenge)?;
        validate_attestation_document_with_verifier(
            &worker_doc,
            &AttestationVerificationPolicy {
                attested_worker_tee_profile: session.tee_profile.clone(),
                attested_worker_version: worker_version,
                registry: &tee_registry,
                nonce_b64: &nonce_b64,
                max_age_seconds: config.attestation_max_age_seconds,
                now_unix: unix_now(),
            },
            config.attestation_verifier.as_ref(),
        )
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::AttestedWorkerAttestationFailed,
                error.to_string(),
            )
            .with_local_error(error)
        })?;
        if let Some(statement) = worker_doc.cpa_attestation.as_ref() {
            record_observed_partner_cpa(&config.user_id, statement);
        }
    }
    Ok(())
}

pub(crate) struct PartnerE2eeSessionCacheManager;

impl PartnerTeeSessionCache for PartnerE2eeSessionCacheManager {
    fn evict(&self, config: &PartnerClientContext) -> PartnerClientResult<()> {
        let prefix = partner_e2ee_session_cache_key(config, None);
        partner_e2ee_session_cache()
            .write()
            .map_err(|_| {
                PartnerClientError::new(
                    PartnerClientApiStatus::TeeSessionCacheWriteFailed,
                    "partner E2EE session cache poisoned",
                )
            })?
            .retain(|key, _| !key.starts_with(&prefix));
        clear_session_gates(|key| key.starts_with(&prefix));
        Ok(())
    }
}
