use crate::domain::credential::StoredPartnerCredential;
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::infrastructure::http_transport::{UpstreamHttpClient, UpstreamTransportFingerprint};
use crate::infrastructure::provider::endpoints;
use crate::infrastructure::provider::fingerprint::{
    codex::codex_resolved_endpoint, compile_resolved_transport,
};
use primerouter_compat_contract::{
    ChannelKind, ProviderId,
    auxiliary::{AuxiliaryOperation, EndpointParams},
};
use primerouter_trust::{PartnerCredentialAuthMode, UsageReceiptLatencyMetrics};

pub(crate) async fn measure_origin_connection(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request_fingerprint: Option<&RequestFingerprintContext>,
) -> Option<UsageReceiptLatencyMetrics> {
    credential.validate_fingerprint(request_fingerprint).ok()?;
    let (origin, profile) = monitor_connection(credential, request_fingerprint)?;
    http_client
        .clone()
        .with_credential_scope(credential)
        .probe_connection(&origin, profile)
        .await
        .ok()
}

fn monitor_connection(
    credential: &StoredPartnerCredential,
    context: Option<&RequestFingerprintContext>,
) -> Option<(String, UpstreamTransportFingerprint)> {
    if credential.auth_mode == PartnerCredentialAuthMode::ApiKey {
        let execution = context?.execution.as_ref()?;
        crate::infrastructure::provider::api_key::validate_config(execution).ok()?;
        let origin = execution.default_endpoint().ok()?.url.clone();
        // Public API requests use the transport's default TLS policy.
        return Some((origin, UpstreamTransportFingerprint::default()));
    }
    if credential.auth_mode.is_codex_subscription_token() {
        let (resolved, profile) = codex_resolved_endpoint(
            context?,
            AuxiliaryOperation::CodexWhamUsage,
            None,
            EndpointParams::default(),
        )
        .ok()?;
        return Some((resolved.url, profile));
    }
    if credential.auth_mode.is_claude_oauth_token() && is_claude(credential) {
        let context = context?;
        // Use the same platform-aware policy as the account profile probe.
        let resolved = endpoints::resolve_context(
            context,
            ChannelKind::ClaudeOauth,
            AuxiliaryOperation::OAuthProfile,
            None,
            EndpointParams::default(),
        )
        .ok()?;
        let bundle = context.pinned_bundle().ok()?;
        let profile = compile_resolved_transport(
            &bundle,
            ProviderId::Anthropic,
            ChannelKind::ClaudeOauth,
            AuxiliaryOperation::OAuthProfile,
            None,
            context.platform,
            Some(context.client_surface()),
            &resolved,
        )
        .ok()?;
        return Some((resolved.url, profile));
    }
    if credential.auth_mode == PartnerCredentialAuthMode::AntigravityOAuth && is_google(credential)
    {
        let context = context?;
        let provider = endpoints::provider_id_for_code(&context.provider).ok()?;
        let resolved = endpoints::resolve_context(
            context,
            ChannelKind::AntigravityOauth,
            AuxiliaryOperation::LoadCodeAssist,
            None,
            EndpointParams::default(),
        )
        .ok()?;
        let bundle = context.pinned_bundle().ok()?;
        let profile = compile_resolved_transport(
            &bundle,
            provider,
            ChannelKind::AntigravityOauth,
            AuxiliaryOperation::LoadCodeAssist,
            None,
            context.platform,
            Some(context.client_surface()),
            &resolved,
        )
        .ok()?;
        return Some((resolved.url, profile));
    }
    None
}

fn is_claude(credential: &StoredPartnerCredential) -> bool {
    crate::infrastructure::provider::endpoints::provider_id_for_code(&credential.llm_provider_code)
        .ok()
        == Some(ProviderId::Anthropic)
}

fn is_google(credential: &StoredPartnerCredential) -> bool {
    matches!(
        crate::infrastructure::provider::endpoints::provider_id_for_code(
            &credential.llm_provider_code
        )
        .ok(),
        Some(ProviderId::Google | ProviderId::Antigravity)
    )
}
