use crate::domain::{
    client_config::ClientServiceConfig,
    error::UserClientResult,
    usage::{
        CachedUsageDetail, ClientUsagePage, ClientUsageQuery, ClientUsageSyncBatch,
        ClientUsageSyncState, ClientUsageSyncStatus, UsageScope,
    },
};
use serde_json::Value;

pub(crate) trait ClientUsageRelay {
    fn sync(
        &self,
        config: &ClientServiceConfig,
        cursor: Option<&str>,
    ) -> UserClientResult<ClientUsageSyncBatch>;
    fn detail(&self, config: &ClientServiceConfig, id: &str) -> UserClientResult<Value>;
    fn clients(&self, config: &ClientServiceConfig) -> UserClientResult<Vec<Value>>;
}

pub(crate) trait ClientUsageStore: Send + Sync {
    fn state(&self, scope: &UsageScope) -> UserClientResult<ClientUsageSyncState>;
    fn apply(
        &self,
        scope: &UsageScope,
        expected_cursor: Option<&str>,
        batch: &ClientUsageSyncBatch,
        now_ms: u64,
    ) -> UserClientResult<bool>;
    fn list(
        &self,
        scope: &UsageScope,
        query: &ClientUsageQuery,
    ) -> UserClientResult<ClientUsagePage>;
    fn options(&self, scope: &UsageScope) -> UserClientResult<Value>;
    fn record_revision(&self, scope: &UsageScope, id: &str) -> UserClientResult<Option<u64>>;
    fn cached_detail(
        &self,
        scope: &UsageScope,
        id: &str,
    ) -> UserClientResult<Option<CachedUsageDetail>>;
    fn save_detail(
        &self,
        scope: &UsageScope,
        id: &str,
        detail: &CachedUsageDetail,
    ) -> UserClientResult<()>;
    fn has_pending(&self, scope: &UsageScope) -> UserClientResult<bool>;
    fn count(&self, scope: &UsageScope) -> UserClientResult<u64>;
}

pub(crate) trait ClientUsageSyncScheduler: Send + Sync {
    fn request(&self, config: &ClientServiceConfig, force: bool);
    fn request_detail(&self, config: &ClientServiceConfig, request_id: &str);
    fn detail_pending(&self, config: &ClientServiceConfig, request_id: &str) -> bool;
    fn status(&self, config: &ClientServiceConfig) -> UserClientResult<ClientUsageSyncStatus>;
    fn forget(&self, user_id: &str);
}

/// Local observations and evidence are independent of the Relay synchronization cursor.
pub(crate) trait ClientRequestEvidenceStore: Send + Sync {
    fn insert_diagnostic_and_observe(
        &self,
        config: &ClientServiceConfig,
        record: &crate::domain::request_diagnostic::ClientRequestRecord,
    ) -> UserClientResult<()>;
    fn replace_diagnostic_and_observe(
        &self,
        config: &ClientServiceConfig,
        record: &crate::domain::request_diagnostic::ClientRequestRecord,
    ) -> UserClientResult<bool>;
    fn begin_record(&self, scope: &UsageScope, record: &Value) -> UserClientResult<()>;
    fn begin_record_with_proof(
        &self,
        scope: &UsageScope,
        record: &Value,
        proof: &crate::domain::trust::HistoricalTeeProof,
        verified: bool,
    ) -> UserClientResult<()>;
    fn update_model(&self, scope: &UsageScope, request_id: &str, model: &str) -> UserClientResult<()>;
    fn update_target(
        &self,
        scope: &UsageScope,
        request_id: &str,
        provider: &str,
        model: &str,
    ) -> UserClientResult<()>;
    fn fail_preparation(
        &self,
        scope: &UsageScope,
        request_id: &str,
        error: &crate::domain::error::UserClientError,
    ) -> UserClientResult<()>;
    fn cancel_local_record(
        &self,
        scope: &UsageScope,
        request_id: &str,
        reason: Option<&str>,
    ) -> UserClientResult<()>;
    fn discard_unsent_local_turn(
        &self,
        scope: &UsageScope,
        request_id: &str,
    ) -> UserClientResult<()>;
    fn save_proof(
        &self,
        scope: &UsageScope,
        request_id: &str,
        proof: &crate::domain::trust::HistoricalTeeProof,
        verified: bool,
    ) -> UserClientResult<()>;
    fn save_receipt(
        &self,
        scope: &UsageScope,
        request_id: &str,
        original: &str,
    ) -> UserClientResult<()>;
    fn save_moderation_receipt(
        &self,
        scope: &UsageScope,
        request_id: &str,
        original: &str,
        verified: bool,
    ) -> UserClientResult<()>;
    fn local_record(&self, scope: &UsageScope, request_id: &str)
    -> UserClientResult<Option<Value>>;
    fn evidence(&self, scope: &UsageScope, request_id: &str) -> UserClientResult<Value>;
}
