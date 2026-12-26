use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::UserClientResult;
use crate::domain::model_catalog::{CodexModelConfiguration, CodexModelList, ModelList};

pub type PortResult<T> = UserClientResult<T>;

pub(crate) trait CodexModelConfigurationSource: Send + Sync {
    fn current(&self, platform: Option<&str>) -> PortResult<CodexModelConfiguration>;
    fn ensure_cached(&self) -> Result<(), String>;
}

pub trait ModelCatalogSource {
    fn load_models(&self, config: &ClientServiceConfig) -> PortResult<ModelList>;
    fn load_codex_models(
        &self,
        config: &ClientServiceConfig,
        platform: Option<&str>,
    ) -> PortResult<CodexModelList>;
}
