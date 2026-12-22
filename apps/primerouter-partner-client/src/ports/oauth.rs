use crate::domain::credential::ProvisionCredentialRequest;
use crate::domain::error::PartnerClientError;
use crate::domain::oauth::{
    AntigravityCredentialImportRequest, AntigravityOAuthSessionStatusView,
    ClaudeCredentialImportRequest, KiroCredentialImportRequest, KiroDeviceAuthPollRequest,
    KiroDeviceAuthStartRequest, KiroDeviceAuthStartView, LlmProviderOAuthAuthUrlRequest,
    LlmProviderOAuthAuthUrlView, LlmProviderOAuthCredential, LlmProviderOAuthExchangeCodeRequest,
    OpenAiCodexCredentialImportRequest,
};
use crate::domain::oauth_account::OAuthAccountView;
use crate::domain::partner_context::PartnerClientContext;

pub type PortResult<T> = Result<T, PartnerClientError>;

pub trait OAuthProvider {
    fn generate_openai_codex_auth_url(
        &self,
        config: &PartnerClientContext,
        request: LlmProviderOAuthAuthUrlRequest,
    ) -> PortResult<LlmProviderOAuthAuthUrlView>;
    fn generate_claude_code_auth_url(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<LlmProviderOAuthAuthUrlView>;
    fn generate_claude_setup_token_auth_url(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<LlmProviderOAuthAuthUrlView>;
    fn exchange_openai_codex_code(
        &self,
        config: &PartnerClientContext,
        request: LlmProviderOAuthExchangeCodeRequest,
    ) -> PortResult<LlmProviderOAuthCredential>;
    fn exchange_claude_code(
        &self,
        config: &PartnerClientContext,
        request: LlmProviderOAuthExchangeCodeRequest,
    ) -> PortResult<LlmProviderOAuthCredential>;
    fn import_openai_codex_credential(
        &self,
        config: &PartnerClientContext,
        request: OpenAiCodexCredentialImportRequest,
    ) -> PortResult<LlmProviderOAuthCredential>;
    fn import_claude_credential(
        &self,
        config: &PartnerClientContext,
        request: ClaudeCredentialImportRequest,
    ) -> PortResult<LlmProviderOAuthCredential>;
    fn import_antigravity_credential(
        &self,
        config: &PartnerClientContext,
        request: AntigravityCredentialImportRequest,
    ) -> PortResult<LlmProviderOAuthCredential>;
    fn resolve_imported_oauth_credential(
        &self,
        config: &PartnerClientContext,
        request: &mut ProvisionCredentialRequest,
    ) -> PortResult<()>;
    fn antigravity_session_status(
        &self,
        config: &PartnerClientContext,
        session_id: &str,
    ) -> PortResult<AntigravityOAuthSessionStatusView>;
    fn generate_antigravity_native_auth_url(
        &self,
        config: &PartnerClientContext,
        request: LlmProviderOAuthAuthUrlRequest,
    ) -> PortResult<LlmProviderOAuthAuthUrlView>;
    fn exchange_antigravity_native_code(
        &self,
        config: &PartnerClientContext,
        request: LlmProviderOAuthExchangeCodeRequest,
    ) -> PortResult<LlmProviderOAuthCredential>;
    fn start_kiro_device_auth(
        &self,
        config: &PartnerClientContext,
        request: KiroDeviceAuthStartRequest,
    ) -> PortResult<KiroDeviceAuthStartView>;
    fn poll_kiro_device_auth(
        &self,
        config: &PartnerClientContext,
        request: &KiroDeviceAuthPollRequest,
    ) -> PortResult<Option<LlmProviderOAuthCredential>>;
    fn import_kiro_credential(
        &self,
        config: &PartnerClientContext,
        request: KiroCredentialImportRequest,
    ) -> PortResult<LlmProviderOAuthCredential>;
}

pub trait LocalOAuthAccountSaver {
    fn save_oauth_credential(
        &self,
        config: &PartnerClientContext,
        credential: LlmProviderOAuthCredential,
    ) -> PortResult<OAuthAccountView>;
}
