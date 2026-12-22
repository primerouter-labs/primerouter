use crate::domain::error::PartnerClientResult;
use crate::domain::proxy::{
    PartnerProxyAccountView, PartnerProxyDataItem, PartnerProxyListQuery, PartnerProxyPage,
    PartnerProxyProbeResult, PartnerProxyQualityReport, PartnerProxyView,
};
use primerouter_trust::PartnerProxyConfig;

/// Optional native runtime. Implementations leave ordinary proxies untouched.
pub trait DesktopProxyRuntime: Send + Sync {
    /// Read a matching native TCP sample without starting an engine or a probe.
    fn cached_node_connect(
        &self,
        proxy: &PartnerProxyConfig,
    ) -> std::io::Result<Option<crate::domain::proxy::PartnerProxyNodeConnectSample>>;
    /// Verify that this configuration belongs to the native managed registry.
    fn is_managed(&self, proxy: &PartnerProxyConfig) -> std::io::Result<bool>;
    /// Prepare a managed route before binding. The native adapter owns its warm lease.
    fn ensure(&self, proxy: &PartnerProxyConfig) -> std::io::Result<()>;
    /// Keep routes needed by the complete persisted binding set across all users.
    fn reconcile(&self, proxies: &[PartnerProxyConfig]) -> std::io::Result<()>;
}

pub trait LocalProxyRepository {
    fn bound_configs(&self) -> PartnerClientResult<Vec<PartnerProxyConfig>>;
    fn list(&self, user_id: &str) -> PartnerClientResult<Vec<PartnerProxyView>>;
    fn page(
        &self,
        user_id: &str,
        query: PartnerProxyListQuery,
        now: u64,
    ) -> PartnerClientResult<PartnerProxyPage>;
    fn save(
        &self,
        user_id: &str,
        proxy: PartnerProxyConfig,
        expiry_warn_days: u16,
        clear_password: bool,
        now: u64,
    ) -> PartnerClientResult<(PartnerProxyView, Vec<String>)>;
    fn delete(&self, user_id: &str, proxy_id: &str) -> PartnerClientResult<bool>;
    fn config(
        &self,
        user_id: &str,
        proxy_id: &str,
    ) -> PartnerClientResult<Option<PartnerProxyConfig>>;
    fn data_items(&self, user_id: &str) -> PartnerClientResult<Vec<PartnerProxyDataItem>>;
    fn set_enabled(
        &self,
        user_id: &str,
        proxy_id: &str,
        enabled: bool,
        now: u64,
    ) -> PartnerClientResult<bool>;
    fn save_probe_result(
        &self,
        user_id: &str,
        proxy_id: &str,
        result: &PartnerProxyProbeResult,
    ) -> PartnerClientResult<()>;
    fn save_quality_report(
        &self,
        user_id: &str,
        proxy_id: &str,
        report: &PartnerProxyQualityReport,
    ) -> PartnerClientResult<()>;
    fn accounts(
        &self,
        user_id: &str,
        proxy_id: &str,
    ) -> PartnerClientResult<Vec<PartnerProxyAccountView>>;
    fn bind_account(
        &self,
        user_id: &str,
        account_key: &str,
        egress_source: primerouter_trust::PartnerAccountEgressSource,
        proxy_id: Option<&str>,
        now: u64,
    ) -> PartnerClientResult<()>;
}

pub trait PartnerProxyProber {
    fn probe(
        &self,
        proxy: &PartnerProxyConfig,
        now: u64,
    ) -> PartnerClientResult<PartnerProxyProbeResult>;
    fn check_quality(
        &self,
        proxy: &PartnerProxyConfig,
        now: u64,
    ) -> PartnerClientResult<PartnerProxyQualityReport>;
}
