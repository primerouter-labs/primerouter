use crate::domain::credential::{
    PartnerCredentialFence, PartnerCredentialRefreshUpdate, StoredPartnerCredential,
};
use crate::domain::error::{
    AttestedWorkerApiStatus, AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::{ErrorClassifier, UpstreamFailureDecision};
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;
use crate::ports::credential::PartnerCredentialRepository;
use crate::ports::oauth_refresh::{OAuthRefreshOutcome, PartnerOAuthRefreshPort};
use primerouter_trust::PartnerCredentialRefreshResultPayload;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) struct RefreshPartnerOAuthCredentialCommand {
    pub(crate) operation_id: String,
    pub(crate) fence: PartnerCredentialFence,
    pub(crate) expected_token_revision: u64,
    pub(crate) expected_sync_key_id: String,
    pub(crate) llm_provider_code: String,
    pub(crate) channel_id: String,
    pub(crate) partner_llm_account_key: String,
    pub(crate) upstream_route: AttestedWorkerUpstreamRoute,
    pub(crate) request_fingerprint:
        Option<crate::domain::request_fingerprint::RequestFingerprintContext>,
}

pub(crate) enum RefreshPartnerOAuthCredentialOutcome {
    Refreshed {
        payload: PartnerCredentialRefreshResultPayload,
        sync_public_key_b64: String,
    },
    Rejected {
        failure: UpstreamFailureDecision,
    },
}

pub(crate) async fn refresh_partner_oauth_credential(
    credentials: &dyn PartnerCredentialRepository,
    oauth_refresh: &dyn PartnerOAuthRefreshPort,
    command: RefreshPartnerOAuthCredentialCommand,
) -> AttestedWorkerResult<RefreshPartnerOAuthCredentialOutcome> {
    if command.operation_id.trim().is_empty()
        || command.expected_token_revision == 0
        || command.expected_sync_key_id.trim().is_empty()
        || command.llm_provider_code.trim().is_empty()
        || command.channel_id.trim().is_empty()
        || command.partner_llm_account_key.trim().is_empty()
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::OAuthRefreshFieldsMissing,
            "refresh Partner OAuth credential",
            "operation, token revision, sync key, provider, channel, and account are required",
        ));
    }
    let credential = credentials
        .get_for_maintenance(&command.fence)
        .ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::OAuthRefreshCredentialUnavailable,
                "refresh Partner OAuth credential",
                "the exact credential binding is not loaded",
            )
        })?;
    validate_selection_identity(&credential, &command)?;
    if credential.refresh_owner()
        == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::OAuthRefreshModeUnsupported,
            "refresh Partner OAuth credential",
            "the official client owns credential refresh",
        ));
    }
    if !credential.auth_mode.supports_refresh() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::OAuthRefreshModeUnsupported,
            "refresh Partner OAuth credential",
            "credential auth mode does not rotate access tokens",
        ));
    }
    credential.validate_fingerprint(command.request_fingerprint.as_ref())?;
    if let Some(payload) = credentials.begin_oauth_refresh(
        &command.operation_id,
        &command.fence,
        command.expected_token_revision,
        &command.expected_sync_key_id,
    )? {
        if credential.is_cpa_oauth() {
            crate::infrastructure::cpa::sync_credential_without_auto_probe(&credential).await?;
        }
        return Ok(RefreshPartnerOAuthCredentialOutcome::Refreshed {
            payload,
            sync_public_key_b64: credential.sync_public_key_b64().to_string(),
        });
    }
    if !credential.is_cpa_oauth()
        && credential
            .refresh_token()
            .is_none_or(|value| value.trim().is_empty())
    {
        credentials.cancel_oauth_refresh(&command.operation_id, &command.fence);
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::OAuthRefreshTokenMissing,
            "refresh Partner OAuth credential",
            "refresh token is missing",
        ));
    }
    let refresh = oauth_refresh
        .refresh(
            command.upstream_route.clone(),
            &credential,
            command.request_fingerprint.as_ref(),
            true,
        )
        .await;
    let outcome = match refresh {
        Ok(outcome) => outcome,
        Err(error) => {
            credentials.cancel_oauth_refresh(&command.operation_id, &command.fence);
            return Err(error);
        }
    };
    match outcome {
        OAuthRefreshOutcome::Rejected(rejection) => {
            credentials.cancel_oauth_refresh(&command.operation_id, &command.fence);
            let status = oauth_refresh_rejection_status(rejection.failure_status);
            let mut decision = rejection.failure;
            if status != rejection.failure_status {
                let mut normalized = ErrorClassifier::classify_status(status, decision.diagnostic);
                normalized.upstream_status_code = decision.upstream_status_code;
                normalized.upstream_error_code = decision.upstream_error_code;
                normalized.audit_upstream_body = decision.audit_upstream_body;
                normalized.retry_at_unix_millis = decision.retry_at_unix_millis;
                normalized.limit_targets = decision.limit_targets;
                normalized.transient_rate_limit = decision.transient_rate_limit;
                decision = normalized;
            }
            Ok(RefreshPartnerOAuthCredentialOutcome::Rejected { failure: decision })
        }
        OAuthRefreshOutcome::Refreshed(tokens) => {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|error| {
                    AttestedWorkerError::runtime(
                        AttestedWorkerRuntimeStatus::SystemTimeReadFailed,
                        "timestamp refreshed OAuth credential",
                        error,
                    )
                })?
                .as_secs();
            let sync_public_key_b64 = credential.sync_public_key_b64().to_string();
            let update = PartnerCredentialRefreshUpdate {
                operation_id: command.operation_id.clone(),
                fence: command.fence.clone(),
                expected_token_revision: command.expected_token_revision,
                expected_sync_key_id: command.expected_sync_key_id,
                access_token: tokens.access_token,
                refresh_token: tokens
                    .refresh_token
                    .filter(|value| !value.trim().is_empty())
                    .or_else(|| credential.refresh_token().map(str::to_string)),
                id_token: tokens
                    .id_token
                    .filter(|value| !value.trim().is_empty())
                    .or_else(|| credential.id_token().map(str::to_string)),
                cpa_auth_json: tokens.cpa_auth_json,
                access_token_expires_at_unix: now.saturating_add(tokens.expires_in_seconds.max(1)),
            };
            let payload = match credentials.apply_oauth_refresh(update) {
                Ok(payload) => payload,
                Err(error) => {
                    credentials.cancel_oauth_refresh(&command.operation_id, &command.fence);
                    return Err(error);
                }
            };
            if let Some(updated) = credentials.get_for_maintenance(&command.fence) {
                crate::infrastructure::compat_session::on_credential_updated(&updated);
                if credential.is_cpa_oauth() {
                    crate::infrastructure::cpa::sync_credential_without_auto_probe(&updated)
                        .await?;
                }
            }
            Ok(RefreshPartnerOAuthCredentialOutcome::Refreshed {
                payload,
                sync_public_key_b64,
            })
        }
    }
}

pub(crate) fn oauth_refresh_rejection_status(
    observed: AttestedWorkerApiStatus,
) -> AttestedWorkerApiStatus {
    // The fixed module interprets provider errors; the credential workflow alone
    // determines whether a refresh rejection changes credential lifecycle state.
    if matches!(
        observed,
        AttestedWorkerApiStatus::Runtime(
            AttestedWorkerRuntimeStatus::OAuthRefreshAccountOnHold
                | AttestedWorkerRuntimeStatus::OAuthRefreshTokenRejected
                | AttestedWorkerRuntimeStatus::OAuthRefreshScopeInvalid
        )
    ) {
        return observed;
    }
    if matches!(
        observed,
        AttestedWorkerApiStatus::UpstreamAuthFailed
            | AttestedWorkerApiStatus::UpstreamCredentialInvalid
            | AttestedWorkerApiStatus::UpstreamCredentialExpired
            | AttestedWorkerApiStatus::UpstreamCredentialRevoked
            | AttestedWorkerApiStatus::UpstreamCredentialInvalidated
            | AttestedWorkerApiStatus::UpstreamRequestMalformed
    ) {
        return AttestedWorkerApiStatus::Runtime(
            AttestedWorkerRuntimeStatus::OAuthRefreshUpstreamRejectionUnconfirmed,
        );
    }
    observed
}

pub(crate) fn is_credential_invalidating_rejection(observed: AttestedWorkerApiStatus) -> bool {
    matches!(
        oauth_refresh_rejection_status(observed),
        AttestedWorkerApiStatus::Runtime(
            AttestedWorkerRuntimeStatus::OAuthRefreshGrantInvalid
                | AttestedWorkerRuntimeStatus::OAuthRefreshTokenInvalid
                | AttestedWorkerRuntimeStatus::OAuthRefreshTokenExpired
                | AttestedWorkerRuntimeStatus::OAuthRefreshTokenRevoked
                | AttestedWorkerRuntimeStatus::OAuthRefreshTokenInvalidated
                | AttestedWorkerRuntimeStatus::OAuthRefreshTokenReused
                | AttestedWorkerRuntimeStatus::OAuthRefreshTokenRejected
        )
    )
}

fn validate_selection_identity(
    credential: &StoredPartnerCredential,
    command: &RefreshPartnerOAuthCredentialCommand,
) -> AttestedWorkerResult<()> {
    if credential.llm_provider_code != command.llm_provider_code
        || credential.channel_id != command.channel_id
        || credential.partner_llm_account_key != command.partner_llm_account_key
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::OAuthRefreshCredentialUnavailable,
            "validate OAuth refresh selection",
            "provider, channel, or account does not match the loaded credential",
        ));
    }
    Ok(())
}
