use crate::domain::error::PartnerClientResult;
use crate::domain::partner_context::PartnerClientContext;
use crate::domain::tee_trust::{
    PartnerTrustPolicyBundle, PartnerTrustReleaseHistoryPage, PartnerTrustReleaseHistoryQuery,
    TeeRegistryDocument,
};

pub(crate) trait PartnerTeeTrustPolicyRepository {
    fn load(&self, user_id: &str) -> PartnerClientResult<PartnerTrustPolicyBundle>;
    fn save(
        &self,
        user_id: &str,
        policy: &PartnerTrustPolicyBundle,
        now_unix: u64,
    ) -> PartnerClientResult<()>;
}

pub(crate) trait PartnerTeeRegistryReader {
    fn load_registry(
        &self,
        config: &PartnerClientContext,
    ) -> PartnerClientResult<TeeRegistryDocument>;
    fn load_release_history_page(
        &self,
        config: &PartnerClientContext,
        query: &PartnerTrustReleaseHistoryQuery,
    ) -> PartnerClientResult<PartnerTrustReleaseHistoryPage>;
}

pub(crate) trait PartnerTeeSessionCache {
    fn evict(&self, config: &PartnerClientContext) -> PartnerClientResult<()>;
}
