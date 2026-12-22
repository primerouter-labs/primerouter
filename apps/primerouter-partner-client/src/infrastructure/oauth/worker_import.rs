use primerouter_trust::crypto::{PartnerClientSyncKeypair, seal_json_to_attested_worker};
use serde::Deserialize;

use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::partner_context::PartnerClientContext;
use crate::infrastructure::database::PartnerDatabase;
use crate::infrastructure::relay::{decode_api_response, post_json_to_relay_with_timeout};
use crate::infrastructure::trust::session::partner_e2ee_session;
use crate::infrastructure::trust::util::base64_url_to_standard;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) struct WorkerOAuthImportResponse {
    pub(crate) access_token: String,
    #[serde(default)]
    pub(crate) refresh_token: Option<String>,
    #[serde(default)]
    pub(crate) id_token: Option<String>,
    #[serde(default)]
    pub(crate) expires_in: Option<u64>,
    #[serde(default)]
    pub(crate) account_id: Option<String>,
    #[serde(default)]
    pub(crate) email: Option<String>,
    #[serde(default)]
    pub(crate) organization_id: Option<String>,
}

pub(crate) fn import_oauth_credential_via_worker(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    provider_code: &str,
    access_token: Option<&str>,
    refresh_token: Option<&str>,
) -> PartnerClientResult<WorkerOAuthImportResponse> {
    let access_token = access_token
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let refresh_token = refresh_token
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let session = partner_e2ee_session(config, database, None, None)?;
    let operation_id = uuid::Uuid::now_v7().to_string();
    let context = format!(
        "oauth-credential-import/{}/{operation_id}",
        session.session_id
    );
    let exchange_error = |error: primerouter_trust::TrustError| {
        PartnerClientError::new(
            PartnerClientApiStatus::CredentialEnvelopeEncryptionFailed,
            format!("exchange encrypted {provider_code} OAuth import credentials"),
        )
        .with_source(error)
    };
    let response_key = PartnerClientSyncKeypair::generate().map_err(exchange_error)?;
    use primerouter_trust::PartnerAccountEgressSource as Egress;
    let allowed_upstream_domains: Vec<String> =
        crate::domain::allowed_domains::preset_domains_for_provider(provider_code)
            .iter()
            .map(|domain| (*domain).to_string())
            .collect();
    if allowed_upstream_domains.is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::TeeTrustPolicyDenied,
            format!(
                "no built-in allowed upstream domains are configured for OAuth import provider '{provider_code}'"
            ),
        ));
    }
    let (source, proxy) = match &config.account_egress {
        Some((source, proxy)) => (*source, proxy.as_ref()),
        None => (Egress::PartnerClient, None),
    };
    // Every import has a fresh operation id and one immutable route revision.
    let _binding = matches!(source, Egress::PartnerClient | Egress::PartnerProxy).then(|| {
        database.pending_egress.bind(
            &config.user_id,
            &operation_id,
            1,
            proxy.filter(|_| source == Egress::PartnerProxy),
            allowed_upstream_domains.clone(),
            false,
        )
    });
    let sealed = seal_json_to_attested_worker(
        &base64_url_to_standard(&session.attested_noise_public_key)?,
        &context,
        &serde_json::json!({
            "egressSource": source,
            "partnerInstanceId": config.client_instance_id,
            "proxy": proxy,
            "accessToken": access_token,
            "refreshToken": refresh_token,
            "responsePublicKeyB64": response_key.public_key_b64(),
            "allowedUpstreamDomains": allowed_upstream_domains,
        }),
    )
    .map_err(exchange_error)?;
    let envelope = serde_json::to_vec(&serde_json::json!({
        "operationId": operation_id,
        "sessionId": session.session_id,
        "llmProviderCode": provider_code,
        "sealedPayload": sealed,
    }))
    .map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::CredentialEnvelopeEncryptionFailed,
            format!("serialize encrypted {provider_code} OAuth import request"),
        )
        .with_source(error)
    })?;
    // Relay/Worker owns the upstream OAuth import deadline.
    let body = post_json_to_relay_with_timeout(
        config,
        &format!(
            "{}/partner-e2ee-operator/oauth-credential-import",
            config.relay_service_url.trim_end_matches('/')
        ),
        &envelope,
        None,
    )?;
    let sealed: primerouter_trust::SealedPartnerClientPayload =
        decode_api_response(&body, "OAuth credential import")?;
    response_key
        .open_refresh_result_json(&operation_id, &sealed)
        .map_err(exchange_error)
}
