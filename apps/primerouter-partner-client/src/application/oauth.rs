use crate::domain::credential::ProvisionCredentialRequest;
use crate::domain::oauth::{
    AntigravityCredentialImportRequest, AntigravityOAuthSessionStatusView,
    ClaudeCredentialImportRequest, KiroCredentialImportRequest, KiroDeviceAuthPollRequest,
    KiroDeviceAuthPollView, KiroDeviceAuthStartRequest, KiroDeviceAuthStartView,
    LlmProviderOAuthAuthUrlRequest, LlmProviderOAuthAuthUrlView, LlmProviderOAuthCredential,
    LlmProviderOAuthExchangeCodeRequest, OpenAiCodexCredentialImportRequest,
};
use crate::domain::oauth_account::OAuthAccountView;
use crate::ports::oauth::{LocalOAuthAccountSaver, OAuthProvider, PortResult};
use std::sync::Arc;

pub struct PartnerOAuthUseCases {
    pub provider: Arc<dyn OAuthProvider + Send + Sync>,
    pub account_saver: Arc<dyn LocalOAuthAccountSaver + Send + Sync>,
}

impl PartnerOAuthUseCases {
    pub fn generate_openai_codex_auth_url(
        &self,
        config: &PartnerClientContext,
        request: LlmProviderOAuthAuthUrlRequest,
    ) -> PortResult<LlmProviderOAuthAuthUrlView> {
        self.provider
            .generate_openai_codex_auth_url(config, request)
    }

    pub fn generate_claude_code_auth_url(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<LlmProviderOAuthAuthUrlView> {
        self.provider.generate_claude_code_auth_url(config)
    }

    pub fn generate_claude_setup_token_auth_url(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<LlmProviderOAuthAuthUrlView> {
        self.provider.generate_claude_setup_token_auth_url(config)
    }

    pub fn exchange_openai_codex_code(
        &self,
        config: &PartnerClientContext,
        request: LlmProviderOAuthExchangeCodeRequest,
    ) -> PortResult<OAuthAccountView> {
        let credential = self.provider.exchange_openai_codex_code(config, request)?;
        self.account_saver.save_oauth_credential(config, credential)
    }

    pub fn exchange_claude_code(
        &self,
        config: &PartnerClientContext,
        request: LlmProviderOAuthExchangeCodeRequest,
    ) -> PortResult<OAuthAccountView> {
        let credential = self.provider.exchange_claude_code(config, request)?;
        self.account_saver.save_oauth_credential(config, credential)
    }

    pub fn import_openai_codex_credential(
        &self,
        config: &PartnerClientContext,
        request: OpenAiCodexCredentialImportRequest,
    ) -> PortResult<OAuthAccountView> {
        let credential = self
            .provider
            .import_openai_codex_credential(config, request)?;
        self.account_saver.save_oauth_credential(config, credential)
    }

    pub fn import_claude_credential(
        &self,
        config: &PartnerClientContext,
        request: ClaudeCredentialImportRequest,
    ) -> PortResult<OAuthAccountView> {
        let credential = self.provider.import_claude_credential(config, request)?;
        self.account_saver.save_oauth_credential(config, credential)
    }

    pub fn import_antigravity_credential(
        &self,
        config: &PartnerClientContext,
        request: AntigravityCredentialImportRequest,
    ) -> PortResult<OAuthAccountView> {
        let credential = self
            .provider
            .import_antigravity_credential(config, request)?;
        self.account_saver.save_oauth_credential(config, credential)
    }

    pub fn antigravity_session_status(
        &self,
        config: &PartnerClientContext,
        session_id: &str,
    ) -> PortResult<AntigravityOAuthSessionStatusView> {
        self.provider.antigravity_session_status(config, session_id)
    }

    pub fn generate_antigravity_native_auth_url(
        &self,
        config: &PartnerClientContext,
        request: LlmProviderOAuthAuthUrlRequest,
    ) -> PortResult<LlmProviderOAuthAuthUrlView> {
        self.provider
            .generate_antigravity_native_auth_url(config, request)
    }

    pub fn exchange_antigravity_native_code(
        &self,
        config: &PartnerClientContext,
        request: LlmProviderOAuthExchangeCodeRequest,
    ) -> PortResult<OAuthAccountView> {
        let credential = self
            .provider
            .exchange_antigravity_native_code(config, request)?;
        self.account_saver.save_oauth_credential(config, credential)
    }

    pub fn start_kiro_device_auth(
        &self,
        config: &PartnerClientContext,
        request: KiroDeviceAuthStartRequest,
    ) -> PortResult<KiroDeviceAuthStartView> {
        self.provider.start_kiro_device_auth(config, request)
    }

    pub fn poll_kiro_device_auth(
        &self,
        config: &PartnerClientContext,
        request: KiroDeviceAuthPollRequest,
    ) -> PortResult<KiroDeviceAuthPollView> {
        match self.provider.poll_kiro_device_auth(config, &request)? {
            Some(credential) => {
                let account = self
                    .account_saver
                    .save_oauth_credential(config, credential)?;
                Ok(KiroDeviceAuthPollView {
                    status: crate::domain::oauth::OAuthPollStatus::Completed,
                    account: Some(account),
                })
            }
            None => Ok(KiroDeviceAuthPollView {
                status: crate::domain::oauth::OAuthPollStatus::Pending,
                account: None,
            }),
        }
    }

    pub fn import_kiro_credential(
        &self,
        config: &PartnerClientContext,
        request: KiroCredentialImportRequest,
    ) -> PortResult<OAuthAccountView> {
        let credential = self.provider.import_kiro_credential(config, request)?;
        self.account_saver.save_oauth_credential(config, credential)
    }
}

pub fn oauth_credential_request(
    config: &PartnerClientContext,
    credential: LlmProviderOAuthCredential,
) -> ProvisionCredentialRequest {
    let initial_public_route_enabled = if credential.moderation {
        Some(false)
    } else {
        credential.initial_public_route_enabled
    };
    ProvisionCredentialRequest {
        local_installation: None,
        egress_source: config.account_egress.as_ref().map(|(source, _)| *source),
        refresh_owner: Default::default(),
        moderation: credential.moderation,
        llm_provider_code: Some(credential.llm_provider_code),
        channel_id: None,
        channel_code: Some(credential.channel_code),
        upstream_account_id: None,
        label: credential.label,
        email: credential.email,
        access_token: credential.access_token,
        refresh_token: credential.refresh_token,
        id_token: credential.id_token,
        account_id: credential.account_id,
        auth_mode: Some(credential.auth_mode.as_wire_name().to_string()),
        cpa_provider: credential.cpa_provider,
        cpa_auth_json: credential.cpa_auth_json,
        web_session_cookie: None,
        organization_id: credential.organization_id,
        organization_role: None,
        access_token_expires_at_unix: credential.access_token_expires_at_unix,
        access_token_expires_in_seconds: credential.access_token_expires_in_seconds,
        replaces_account_key: credential.replaces_account_key,
        replaces_registration_id: credential.replaces_registration_id,
        initial_public_route_enabled,
        proxy: None,
        confirmed_allowed_upstream_domains: Vec::new(),
        allowed_upstream_domains: Vec::new(),
        allowed_upstream_domains_exact: false,
    }
}
use crate::domain::partner_context::PartnerClientContext;
