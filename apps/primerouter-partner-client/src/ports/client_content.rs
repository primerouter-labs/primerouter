use primerouter_core::client_content::{ClientContentDocument, ClientNotice};
pub(crate) trait ClientContentSource: Send + Sync {
    fn content(&self) -> ClientContentDocument;
    fn notices(&self, owner: &str, key: &str, locale: &str) -> Vec<ClientNotice>;
}
