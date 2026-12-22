use crate::application::oauth::PartnerOAuthUseCases;
use crate::domain::oauth::{
    AntigravityCredentialImportRequest, AntigravityOAuthSessionStatusView,
    ClaudeCredentialImportRequest, KiroCredentialImportRequest, KiroDeviceAuthPollRequest,
    KiroDeviceAuthPollView, KiroDeviceAuthStartRequest, KiroDeviceAuthStartView,
    LlmProviderOAuthAuthUrlRequest, LlmProviderOAuthAuthUrlView,
    LlmProviderOAuthExchangeCodeRequest, OpenAiCodexCredentialImportRequest,
};
use crate::domain::oauth_account::OAuthAccountView;
use crate::domain::partner_context::PartnerClientContext;

use super::error::{PartnerWebError, PartnerWebResult};

pub fn generate_openai_codex_auth_url(
    use_cases: &PartnerOAuthUseCases,
    config: &PartnerClientContext,
    request: LlmProviderOAuthAuthUrlRequest,
) -> PartnerWebResult<LlmProviderOAuthAuthUrlView> {
    use_cases
        .generate_openai_codex_auth_url(config, request)
        .map_err(PartnerWebError::from)
}

pub fn generate_claude_code_auth_url(
    use_cases: &PartnerOAuthUseCases,
    config: &PartnerClientContext,
) -> PartnerWebResult<LlmProviderOAuthAuthUrlView> {
    use_cases
        .generate_claude_code_auth_url(config)
        .map_err(PartnerWebError::from)
}

pub fn generate_claude_setup_token_auth_url(
    use_cases: &PartnerOAuthUseCases,
    config: &PartnerClientContext,
) -> PartnerWebResult<LlmProviderOAuthAuthUrlView> {
    use_cases
        .generate_claude_setup_token_auth_url(config)
        .map_err(PartnerWebError::from)
}

pub fn exchange_openai_codex_code(
    use_cases: &PartnerOAuthUseCases,
    config: &PartnerClientContext,
    request: LlmProviderOAuthExchangeCodeRequest,
) -> PartnerWebResult<OAuthAccountView> {
    use_cases
        .exchange_openai_codex_code(config, request)
        .map_err(PartnerWebError::from)
}

pub fn exchange_claude_code(
    use_cases: &PartnerOAuthUseCases,
    config: &PartnerClientContext,
    request: LlmProviderOAuthExchangeCodeRequest,
) -> PartnerWebResult<OAuthAccountView> {
    use_cases
        .exchange_claude_code(config, request)
        .map_err(PartnerWebError::from)
}

pub fn import_openai_codex_credential(
    use_cases: &PartnerOAuthUseCases,
    config: &PartnerClientContext,
    request: OpenAiCodexCredentialImportRequest,
) -> PartnerWebResult<OAuthAccountView> {
    use_cases
        .import_openai_codex_credential(config, request)
        .map_err(PartnerWebError::from)
}

pub fn import_claude_credential(
    use_cases: &PartnerOAuthUseCases,
    config: &PartnerClientContext,
    request: ClaudeCredentialImportRequest,
) -> PartnerWebResult<OAuthAccountView> {
    use_cases
        .import_claude_credential(config, request)
        .map_err(PartnerWebError::from)
}

pub fn import_antigravity_credential(
    use_cases: &PartnerOAuthUseCases,
    config: &PartnerClientContext,
    request: AntigravityCredentialImportRequest,
) -> PartnerWebResult<OAuthAccountView> {
    use_cases
        .import_antigravity_credential(config, request)
        .map_err(PartnerWebError::from)
}

pub fn antigravity_session_status(
    use_cases: &PartnerOAuthUseCases,
    config: &PartnerClientContext,
    session_id: &str,
) -> PartnerWebResult<AntigravityOAuthSessionStatusView> {
    use_cases
        .antigravity_session_status(config, session_id)
        .map_err(PartnerWebError::from)
}

pub fn generate_antigravity_native_auth_url(
    use_cases: &PartnerOAuthUseCases,
    config: &PartnerClientContext,
    request: LlmProviderOAuthAuthUrlRequest,
) -> PartnerWebResult<LlmProviderOAuthAuthUrlView> {
    use_cases
        .generate_antigravity_native_auth_url(config, request)
        .map_err(PartnerWebError::from)
}

pub fn exchange_antigravity_native_code(
    use_cases: &PartnerOAuthUseCases,
    config: &PartnerClientContext,
    request: LlmProviderOAuthExchangeCodeRequest,
) -> PartnerWebResult<OAuthAccountView> {
    use_cases
        .exchange_antigravity_native_code(config, request)
        .map_err(PartnerWebError::from)
}

pub fn start_kiro_device_auth(
    use_cases: &PartnerOAuthUseCases,
    config: &PartnerClientContext,
    request: KiroDeviceAuthStartRequest,
) -> PartnerWebResult<KiroDeviceAuthStartView> {
    use_cases
        .start_kiro_device_auth(config, request)
        .map_err(PartnerWebError::from)
}

pub fn poll_kiro_device_auth(
    use_cases: &PartnerOAuthUseCases,
    config: &PartnerClientContext,
    request: KiroDeviceAuthPollRequest,
) -> PartnerWebResult<KiroDeviceAuthPollView> {
    use_cases
        .poll_kiro_device_auth(config, request)
        .map_err(PartnerWebError::from)
}

pub fn import_kiro_credential(
    use_cases: &PartnerOAuthUseCases,
    config: &PartnerClientContext,
    request: KiroCredentialImportRequest,
) -> PartnerWebResult<OAuthAccountView> {
    use_cases
        .import_kiro_credential(config, request)
        .map_err(PartnerWebError::from)
}
