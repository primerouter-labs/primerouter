use crate::ports::client_content::ClientContentSource;
use primerouter_core::client_content::{ClientContentDocument, ClientNotice};
impl ClientContentSource for primerouter_transport::http::client_content::ClientContentRuntime {
    fn content(&self) -> ClientContentDocument {
        self.snapshot()
    }
    fn notices(&self, owner: &str, key: &str, locale: &str) -> Vec<ClientNotice> {
        self.notices(owner, key, locale, false)
    }
}
