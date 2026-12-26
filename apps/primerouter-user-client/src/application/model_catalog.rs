use crate::domain::client_config::ClientServiceConfig;
use crate::domain::model_catalog::{CodexModelList, Model, ModelList};
use crate::ports::dashboard::ClientPolicyRelay;
use crate::ports::model_catalog::{CodexModelConfigurationSource, ModelCatalogSource, PortResult};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub(crate) struct CatalogChangeNotifier {
    listeners: Mutex<Vec<Arc<dyn Fn() + Send + Sync>>>,
}

impl CatalogChangeNotifier {
    pub(crate) fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) {
        self.listeners
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(listener);
    }

    pub(crate) fn notify(&self) {
        let listeners = self
            .listeners
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        for listener in listeners {
            listener();
        }
    }
}

pub(crate) struct LocalModelCatalog {
    policy: Arc<dyn ClientPolicyRelay + Send + Sync>,
    descriptors: Arc<dyn CodexModelConfigurationSource>,
}

impl LocalModelCatalog {
    pub(crate) fn new(
        policy: Arc<dyn ClientPolicyRelay + Send + Sync>,
        descriptors: Arc<dyn CodexModelConfigurationSource>,
    ) -> Self {
        Self {
            policy,
            descriptors,
        }
    }
}

impl ModelCatalogSource for LocalModelCatalog {
    fn load_models(&self, config: &ClientServiceConfig) -> PortResult<ModelList> {
        let catalog = self.policy.current_catalog(config)?;
        let coverage = self.policy.current_private_space_coverage(config)?;
        Ok(crate::domain::model_catalog::project_models(
            config, &catalog, &coverage,
        ))
    }

    fn load_codex_models(
        &self,
        config: &ClientServiceConfig,
        platform: Option<&str>,
    ) -> PortResult<CodexModelList> {
        let catalog = self.policy.current_catalog(config)?;
        let coverage = self.policy.current_private_space_coverage(config)?;
        let descriptors = self.descriptors.current(platform)?;
        Ok(crate::domain::model_catalog::project_codex_models(
            config,
            &catalog,
            &coverage,
            &descriptors,
        ))
    }
}

pub fn load_model_list(
    relay: &dyn ModelCatalogSource,
    config: &ClientServiceConfig,
) -> PortResult<ModelList> {
    relay.load_models(config)
}

pub(crate) fn load_codex_model_list(
    relay: &dyn ModelCatalogSource,
    config: &ClientServiceConfig,
    platform: Option<&str>,
) -> PortResult<CodexModelList> {
    relay.load_codex_models(config, platform)
}

pub(crate) fn load_model_detail(
    relay: &dyn ModelCatalogSource,
    config: &ClientServiceConfig,
    model_id: &str,
) -> PortResult<Option<Model>> {
    if model_id.is_empty() {
        return Ok(None);
    }
    let requested_model = model_id.to_string();
    Ok(load_model_list(relay, config)?
        .data
        .into_iter()
        .find(|model| model.id == requested_model))
}
