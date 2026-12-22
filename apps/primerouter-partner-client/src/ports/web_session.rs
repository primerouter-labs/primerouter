use async_trait::async_trait;

use crate::domain::error::PartnerClientResult;
use crate::domain::partner_context::PartnerClientContext;
use crate::domain::partner_session::PartnerSessionResponse;
use crate::domain::partner_user::{
    PartnerUserContext, PartnerWebSession, ResolvedPartnerWebSession,
};

#[async_trait]
pub trait PartnerWebSessionRepository: Send + Sync {
    async fn user_for_session(
        &self,
        session_token_hash: &str,
    ) -> PartnerClientResult<Option<ResolvedPartnerWebSession>>;
    async fn touch_session(&self, session_token_hash: &str, now: u64) -> PartnerClientResult<bool>;
    async fn upsert_user(
        &self,
        user: &PartnerUserContext,
        api_key_fingerprint: &str,
        now: u64,
    ) -> PartnerClientResult<()>;
    async fn insert_session(&self, session: &PartnerWebSession) -> PartnerClientResult<()>;
    async fn delete_session(&self, session_token_hash: &str) -> PartnerClientResult<()>;
    async fn clear_user_data(&self, user_id: &str) -> PartnerClientResult<bool>;
}

#[async_trait]
pub trait PartnerAuthenticationGateway: Send + Sync {
    async fn authenticate(
        &self,
        bootstrap_context: &PartnerClientContext,
    ) -> PartnerClientResult<PartnerSessionResponse>;

    async fn moderation_account_provisioning(
        &self,
        context: &PartnerClientContext,
    ) -> PartnerClientResult<bool>;
}

#[async_trait]
pub trait PartnerRuntimeLifecycle: Send + Sync {
    fn start(&self, context: PartnerClientContext);
    async fn stop(&self, user_id: &str);
    fn instance_access(
        &self,
        context: &PartnerClientContext,
    ) -> tokio::sync::watch::Receiver<crate::domain::upstream_agent::PartnerInstanceAccess>;
    fn recheck_instance_access(&self, context: &PartnerClientContext);
    fn clear_caches(&self, context: &PartnerClientContext);
}
