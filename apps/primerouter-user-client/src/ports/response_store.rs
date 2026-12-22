use crate::domain::client_config::ClientServiceConfig;
use crate::domain::response_store::StoredResponse;
use std::sync::Arc;

pub(crate) trait ResponseHistoryPersistence: Send + Sync {
    fn flush(&self) -> crate::domain::error::UserClientResult<()>;
}

pub(crate) trait ResponseHistoryReader: Send {
    fn get(&self, id: &str) -> Option<StoredResponse>;
    fn get_shared(&self, id: &str) -> Option<Arc<StoredResponse>> {
        self.get(id).map(Arc::new)
    }
    /// Search only this user's local store; an ambiguous item has no trusted owner.
    fn response_for_item(&self, item_id: &str) -> Option<StoredResponse>;
    fn response_for_item_shared(&self, item_id: &str) -> Option<Arc<StoredResponse>> {
        self.response_for_item(item_id).map(Arc::new)
    }
    fn platform_request_id_for_response(&self, id: &str) -> Option<String> {
        self.get_shared(id)
            .and_then(|response| response.platform_request_id.clone())
    }
    fn cache_session_key_for_response(&self, response_id: &str) -> Option<String>;
    fn get_session_turn_state(&self, key: &str) -> Option<String>;
    fn reasoning_content_for_item(&self, item_id: &str) -> Option<String>;
}

pub(crate) trait ResponseHistoryStore: ResponseHistoryReader {
    fn persistence(&self) -> Option<Arc<dyn ResponseHistoryPersistence>> {
        None
    }
    fn clear(&mut self) -> crate::domain::error::UserClientResult<()>;
    fn insert(&mut self, record: StoredResponse);
    fn insert_shared(&mut self, record: Arc<StoredResponse>) {
        self.insert(record.as_ref().clone());
    }
    fn bind_session_turn_state(&mut self, key: &str, turn_state: &str, updated_at: u64);
    fn bind_response_session(
        &mut self,
        response_id: &str,
        cache_session_key: &str,
        platform_request_id: Option<&str>,
        updated_at: u64,
    );
}

pub(crate) trait ResponseHistoryStoreFactory {
    fn load(&self, config: &ClientServiceConfig) -> Box<dyn ResponseHistoryStore>;
}
