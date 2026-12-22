use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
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
pub(crate) struct AntigravityFingerprintPolicy<'a> {
    credential: &'a StoredPartnerCredential,
    context: Option<&'a RequestFingerprintContext>,
}

impl<'a> AntigravityFingerprintPolicy<'a> {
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

    pub(crate) fn require_context(self) -> AttestedWorkerResult<&'a RequestFingerprintContext> {
        require_oauth_credential(self.credential)?;
        let context = self.context.ok_or_else(|| {
            fingerprint_error("Antigravity requests require a Relay fingerprint context")
        })?;
        if context
            .input_policy
            .as_ref()
            .is_some_and(|policy| policy.allow_usage_credits)
        {
            return Err(fingerprint_error(
                "Subscription usage credits are prohibited",
            ));
        }
        Ok(context)
    }

    pub(crate) fn resolve_endpoint(
        self,
        operation: AuxiliaryOperation,
        model: Option<&str>,
    ) -> AttestedWorkerResult<(ResolvedEndpoint, HeaderMap, UpstreamTransportFingerprint)> {
        let context = self.require_context()?;
        let params = EndpointParams {
            project_id: self
                .credential
                .antigravity_project_id
                .clone()
                .or_else(|| context.antigravity_project_id.clone()),
            ..Default::default()
        };
        let resolved = endpoints::resolve_context(
            context,
            ChannelKind::AntigravityOauth,
            operation,
            model,
            params,
        )?;
        let headers = headers_from_resolved(
            &resolved,
            Some(self.credential.access_token.trim()),
            None,
            None,
        )?;
        let bundle = context.pinned_bundle()?;
        let provider = endpoints::provider_id_for_code(&context.provider)
            .unwrap_or(ProviderId::Antigravity);
        let transport = compile_resolved_transport(
            &bundle,
            provider,
            ChannelKind::AntigravityOauth,
            operation,
            model,
            context.platform,
            Some(context.client_surface()),
            &resolved,
        )?;
        Ok((resolved, headers, transport))
    }
}

pub(crate) fn operation_selector(
    endpoint: AttestedWorkerProviderEndpoint,
) -> Option<AuxiliaryOperation> {
    match endpoint {
        AttestedWorkerProviderEndpoint::AntigravityStreamGenerateContent => {
            Some(AuxiliaryOperation::StreamGenerateContent)
        }
        AttestedWorkerProviderEndpoint::AntigravityGenerateContent => {
            Some(AuxiliaryOperation::GenerateContent)
        }
        AttestedWorkerProviderEndpoint::AntigravityLoadCodeAssist => {
            Some(AuxiliaryOperation::LoadCodeAssist)
        }
        AttestedWorkerProviderEndpoint::AntigravityFetchAvailableModels => {
            Some(AuxiliaryOperation::FetchAvailableModels)
        }
        AttestedWorkerProviderEndpoint::AntigravityRetrieveUserQuotaSummary => {
            Some(AuxiliaryOperation::RetrieveUserQuotaSummary)
        }
        AttestedWorkerProviderEndpoint::AntigravityFetchUserInfo => {
            Some(AuxiliaryOperation::FetchUserInfo)
        }
        AttestedWorkerProviderEndpoint::AntigravityUserInfo => Some(AuxiliaryOperation::Userinfo),
        _ => None,
    }
}

pub(crate) fn require_antigravity_fingerprint_context(
    credential: &StoredPartnerCredential,
    context: Option<&RequestFingerprintContext>,
) -> AttestedWorkerResult<()> {
    AntigravityFingerprintPolicy::for_context(credential, context)
        .require_context()
        .map(|_| ())
}

fn require_oauth_credential(credential: &StoredPartnerCredential) -> AttestedWorkerResult<()> {
    if credential.auth_mode != PartnerCredentialAuthMode::AntigravityOAuth {
        return Err(fingerprint_error(
            "Antigravity requests require an Antigravity OAuth credential",
        ));
    }
    Ok(())
}

fn fingerprint_error(message: &str) -> AttestedWorkerError {
    AttestedWorkerError::runtime_message(
        AttestedWorkerRuntimeStatus::FingerprintBundleProfilesMissing,
        "validate Antigravity fingerprint context",
        message,
    )
}
