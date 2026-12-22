use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error::{AttestedWorkerError, AttestedWorkerResult};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::infrastructure::http_transport::UpstreamTransportFingerprint;
use crate::infrastructure::provider::endpoints;
use crate::infrastructure::provider::fingerprint::{
    compile_resolved_transport, headers_from_resolved,
};
use primerouter_compat_contract::{
    ChannelKind, ProviderId,
    auxiliary::{AuxiliaryOperation, EndpointParams, ResolvedEndpoint},
};
use primerouter_trust::PartnerCredentialAuthMode;
use reqwest::header::HeaderMap;

#[derive(Clone, Copy)]
pub(crate) struct ClaudeFingerprintPolicy<'a> {
    credential: &'a StoredPartnerCredential,
    context: Option<&'a RequestFingerprintContext>,
}

impl<'a> ClaudeFingerprintPolicy<'a> {
    pub(crate) fn for_request(
        credential: &'a StoredPartnerCredential,
        request: &'a CompletionRequest,
    ) -> Self {
        Self {
            credential,
            context: request.request_fingerprint.as_ref(),
        }
    }

    pub(crate) fn for_context(
        credential: &'a StoredPartnerCredential,
        context: Option<&'a RequestFingerprintContext>,
    ) -> Self {
        Self {
            credential,
            context,
        }
    }

    pub(crate) fn resolve_endpoint(
        self,
        operation: AuxiliaryOperation,
        params: EndpointParams,
    ) -> AttestedWorkerResult<(ResolvedEndpoint, HeaderMap, UpstreamTransportFingerprint)> {
        let context = self.require_context()?;
        let resolved = endpoints::resolve_context(
            context,
            ChannelKind::ClaudeOauth,
            operation,
            None,
            params,
        )?;
        let headers = headers_from_resolved(
            &resolved,
            Some(self.credential.access_token.trim()),
            None,
            None,
        )?;
        let bundle = context.pinned_bundle()?;
        let transport = compile_resolved_transport(
            &bundle,
            ProviderId::Anthropic,
            ChannelKind::ClaudeOauth,
            operation,
            None,
            context.platform,
            Some(context.client_surface()),
            &resolved,
        )?;
        Ok((resolved, headers, transport))
    }

    pub(crate) fn require_context(self) -> AttestedWorkerResult<&'a RequestFingerprintContext> {
        require_oauth_credential(self.credential)?;
        let Some(context) = self.context else {
            return Err(AttestedWorkerError::claude_fingerprint_unsupported(
                "missing",
                "Claude requests require a Relay fingerprint context",
            ));
        };
        if context
            .input_policy
            .as_ref()
            .is_some_and(|policy| policy.allow_usage_credits)
        {
            return Err(AttestedWorkerError::claude_fingerprint_unsupported(
                "usage-credits",
                "Subscription usage credits are prohibited",
            ));
        }
        Ok(context)
    }
}

pub(crate) fn require_claude_code_fingerprint_context(
    credential: &StoredPartnerCredential,
    context: Option<&RequestFingerprintContext>,
) -> AttestedWorkerResult<()> {
    ClaudeFingerprintPolicy::for_context(credential, context)
        .require_context()
        .map(|_| ())
}

fn require_oauth_credential(credential: &StoredPartnerCredential) -> AttestedWorkerResult<()> {
    if credential.auth_mode == PartnerCredentialAuthMode::ApiKey {
        return Err(AttestedWorkerError::claude_fingerprint_unsupported(
            "auth-mode",
            "API Key accounts do not use CLI fingerprints",
        ));
    }
    Ok(())
}
