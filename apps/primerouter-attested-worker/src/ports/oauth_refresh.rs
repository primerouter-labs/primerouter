use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error::{AttestedWorkerApiStatus, AttestedWorkerResult};
use crate::domain::error_classifier::UpstreamFailureDecision;
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct RefreshedOAuthTokens {
    pub(crate) access_token: String,
    pub(crate) refresh_token: Option<String>,
    pub(crate) id_token: Option<String>,
    pub(crate) cpa_auth_json: Option<String>,
    pub(crate) expires_in_seconds: u64,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct OAuthRefreshRejection {
    pub(crate) failure_status: AttestedWorkerApiStatus,
    pub(crate) failure: UpstreamFailureDecision,
    pub(crate) upstream_error_description: Option<String>,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) enum OAuthRefreshOutcome {
    Refreshed(RefreshedOAuthTokens),
    Rejected(OAuthRefreshRejection),
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct ImportedOAuthCredential {
    pub(crate) access_token: String,
    pub(crate) refresh_token: Option<String>,
    pub(crate) id_token: Option<String>,
    pub(crate) expires_in: Option<u64>,
    pub(crate) account_id: Option<String>,
    pub(crate) email: Option<String>,
    pub(crate) organization_id: Option<String>,
    pub(crate) rate_limit_tier: Option<String>,
}

pub(crate) type OAuthRefreshFuture<'a> =
    Pin<Box<dyn Future<Output = AttestedWorkerResult<OAuthRefreshOutcome>> + Send + 'a>>;

pub(crate) type OAuthCredentialImportFuture<'a> =
    Pin<Box<dyn Future<Output = AttestedWorkerResult<ImportedOAuthCredential>> + Send + 'a>>;

pub(crate) trait PartnerOAuthRefreshPort: Send + Sync + 'static {
    fn import_codex_refresh_token<'a>(
        &'a self,
        llm_provider_id: &'a str,
        operation_id: &'a str,
        refresh_token: &'a str,
        allowed_upstream_domains: &'a [String],
    ) -> OAuthRefreshFuture<'a>;

    fn import_oauth_credential<'a>(
        &'a self,
        llm_provider_id: &'a str,
        llm_provider_code: &'a str,
        route: AttestedWorkerUpstreamRoute,
        proxy: Option<primerouter_trust::PartnerProxyConfig>,
        operation_id: &'a str,
        access_token: Option<&'a str>,
        refresh_token: Option<&'a str>,
        allowed_upstream_domains: &'a [String],
    ) -> OAuthCredentialImportFuture<'a>;

    fn refresh<'a>(
        &'a self,
        upstream_route: AttestedWorkerUpstreamRoute,
        credential: &'a StoredPartnerCredential,
        context: Option<&'a RequestFingerprintContext>,
        emit_refresh_event: bool,
    ) -> OAuthRefreshFuture<'a>;
}

pub(crate) type SharedPartnerOAuthRefreshPort = Arc<dyn PartnerOAuthRefreshPort>;
