use crate::ports::client_content::ClientContentSource;
use primerouter_core::client_content::{ClientContentDocument, ClientNotice};
use std::sync::Arc;
pub(crate) struct ClientContentUseCases {
    pub source: Arc<dyn ClientContentSource>,
}
impl ClientContentUseCases {
    pub fn snapshot(&self) -> ClientContentDocument {
        self.source.content()
    }
    pub fn notices(&self, owner: &str, key: &str, locale: &str) -> Vec<ClientNotice> {
        self.source.notices(owner, key, locale)
    }
}
