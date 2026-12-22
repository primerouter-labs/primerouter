use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::response_store::{
    StoredResponse, StoredResponseSessionBinding, StoredSessionState,
};
use crate::ports::response_store::{
    ResponseHistoryPersistence, ResponseHistoryReader, ResponseHistoryStore,
    ResponseHistoryStoreFactory,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod persistence;
use persistence::{Persistence, ReplayedUpdate, Snapshot, Update};

#[derive(Debug)]
pub(crate) struct ResponseStore {
    records: HashMap<String, Arc<StoredResponse>>,
    session_turn_states: HashMap<String, StoredSessionState>,
    response_session_bindings: HashMap<String, StoredResponseSessionBinding>,
    pub(crate) insertion_order: VecDeque<String>,
    session_insertion_order: VecDeque<String>,
    response_session_insertion_order: VecDeque<String>,
    capacity: usize,
    state_path: Option<PathBuf>,
    persistence: Option<Arc<Persistence>>,
    disabled: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct LocalResponseHistoryStoreFactory;

impl ResponseStore {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            records: HashMap::new(),
            session_turn_states: HashMap::new(),
            response_session_bindings: HashMap::new(),
            insertion_order: VecDeque::new(),
            session_insertion_order: VecDeque::new(),
            response_session_insertion_order: VecDeque::new(),
            capacity: capacity.max(1),
            state_path: None,
            persistence: None,
            disabled: false,
        }
    }

    pub(crate) fn load(state_path: Option<&str>, capacity: usize) -> Self {
        let state_path = state_path
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let Some(path) = state_path else {
            return Self::new(capacity);
        };

        let mut store = Self {
            records: HashMap::new(),
            session_turn_states: HashMap::new(),
            response_session_bindings: HashMap::new(),
            insertion_order: VecDeque::new(),
            session_insertion_order: VecDeque::new(),
            response_session_insertion_order: VecDeque::new(),
            capacity: capacity.max(1),
            state_path: Some(path.clone()),
            persistence: None,
            disabled: false,
        };
        let mut revision = 0;
        let mut writable = true;
        let mut snapshot_bytes = 0_u64;
        match fs::File::open(&path) {
            Ok(file) => {
                snapshot_bytes = file.metadata().map(|meta| meta.len()).unwrap_or(0);
                let reader = std::io::BufReader::with_capacity(256 * 1024, file);
                match serde_json::from_reader::<_, ResponseStoreSnapshot>(reader) {
                    Ok(snapshot) => {
                        revision = snapshot.revision;
                        for record in snapshot.records {
                            store.insert_loaded(record);
                        }
                        for session_state in snapshot.session_states {
                            store.insert_session_state_loaded(session_state);
                        }
                        for response_session in snapshot.response_sessions {
                            store.insert_response_session_loaded(response_session);
                        }
                    }
                    Err(error) => {
                        writable = false;
                        tracing::warn!(
                            path = %path.display(),
                            %error,
                            "failed to parse responses state file"
                        );
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                writable = false;
                tracing::warn!(
                    path = %path.display(),
                    %error,
                    "failed to read responses state file"
                );
            }
        }
        if writable {
            match persistence::replay(&path, revision, |update| match update {
                ReplayedUpdate::Response(record) => {
                    store.insert_loaded(record);
                }
                ReplayedUpdate::Session(state) => store.insert_session_state_loaded(state),
                ReplayedUpdate::Binding(binding) => store.insert_response_session_loaded(binding),
            }) {
                Ok((revision, changes, journal_bytes)) => {
                    let compact_on_load = snapshot_bytes >= persistence::JOURNAL_COMPACT_BYTES;
                    store.persistence = Some(Arc::new(Persistence::new(
                        path,
                        store.snapshot(revision),
                        changes,
                        journal_bytes,
                        compact_on_load,
                    )));
                }
                Err(error) => {
                    tracing::warn!(%error, "Responses journal replay failed; existing files retained")
                }
            }
        }
        store
    }

    fn insert_loaded(&mut self, record: StoredResponse) -> Arc<StoredResponse> {
        let record = Arc::new(normalize_stored_response(record));
        self.insert_normalized(record)
    }

    fn insert_loaded_shared(&mut self, record: Arc<StoredResponse>) -> Arc<StoredResponse> {
        let record = if is_stateless_http_request_body(&record.request_body) {
            Arc::new(normalize_stored_response(record.as_ref().clone()))
        } else {
            record
        };
        self.insert_normalized(record)
    }

    fn insert_normalized(&mut self, record: Arc<StoredResponse>) -> Arc<StoredResponse> {
        if !self.records.contains_key(&record.id) {
            self.insertion_order.push_back(record.id.clone());
        }
        self.records.insert(record.id.clone(), Arc::clone(&record));
        self.prune_to_capacity();
        record
    }

    fn insert_session_state_loaded(&mut self, session_state: StoredSessionState) {
        let Some(key) = normalized_session_key(&session_state.key).map(str::to_string) else {
            return;
        };
        let Some(turn_state) = normalized_turn_state(&session_state.turn_state).map(str::to_string)
        else {
            return;
        };
        if !self.session_turn_states.contains_key(&key) {
            self.session_insertion_order.push_back(key.clone());
        }
        self.session_turn_states.insert(
            key.clone(),
            StoredSessionState {
                key,
                turn_state,
                updated_at: session_state.updated_at,
            },
        );
        self.prune_to_capacity();
    }

    fn insert_response_session_loaded(&mut self, binding: StoredResponseSessionBinding) {
        let Some(response_id) = normalized_response_id(&binding.response_id).map(str::to_string)
        else {
            return;
        };
        let Some(cache_session_key) =
            normalized_session_key(&binding.cache_session_key).map(str::to_string)
        else {
            return;
        };
        if !self.response_session_bindings.contains_key(&response_id) {
            self.response_session_insertion_order
                .push_back(response_id.clone());
        }
        self.response_session_bindings.insert(
            response_id.clone(),
            StoredResponseSessionBinding {
                platform_request_id: binding.platform_request_id,
                response_id,
                cache_session_key,
                updated_at: binding.updated_at,
            },
        );
        self.prune_to_capacity();
    }

    fn prune_to_capacity(&mut self) {
        while self.records.len() > self.capacity {
            if let Some(oldest_id) = self.insertion_order.pop_front() {
                self.records.remove(&oldest_id);
            } else {
                break;
            }
        }
        while self.session_turn_states.len() > self.capacity {
            if let Some(oldest_key) = self.session_insertion_order.pop_front() {
                self.session_turn_states.remove(&oldest_key);
            } else {
                break;
            }
        }
        while self.response_session_bindings.len() > self.capacity {
            if let Some(oldest_response_id) = self.response_session_insertion_order.pop_front() {
                self.response_session_bindings.remove(&oldest_response_id);
            } else {
                break;
            }
        }
    }

    fn snapshot(&self, revision: u64) -> Snapshot {
        Snapshot {
            revision,
            records: self
                .insertion_order
                .iter()
                .filter_map(|id| self.records.get(id).map(Arc::clone))
                .collect(),
            session_states: self
                .session_insertion_order
                .iter()
                .filter_map(|key| self.session_turn_states.get(key).cloned())
                .collect(),
            response_sessions: self
                .response_session_insertion_order
                .iter()
                .filter_map(|response_id| self.response_session_bindings.get(response_id).cloned())
                .collect(),
        }
    }

    pub(crate) fn clear_files(state_path: Option<&str>) -> UserClientResult<()> {
        let Some(path) = state_path
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
        else {
            return Ok(());
        };
        remove_store_files(&path)
    }

    fn queue(&self, update: Update) {
        if let Some(persistence) = &self.persistence {
            persistence.queue(update, self.snapshot(0));
        }
    }
}

impl ResponseHistoryStoreFactory for LocalResponseHistoryStoreFactory {
    fn load(&self, config: &ClientServiceConfig) -> Box<dyn ResponseHistoryStore> {
        Box::new(ResponseStore::load(
            config.responses_state_path.as_deref(),
            config.responses_state_capacity,
        ))
    }
}

impl ResponseHistoryReader for ResponseStore {
    fn platform_request_id_for_response(&self, id: &str) -> Option<String> {
        self.records
            .get(id)
            .and_then(|record| record.platform_request_id.clone())
            .or_else(|| {
                self.response_session_bindings
                    .get(id)
                    .and_then(|binding| binding.platform_request_id.clone())
            })
    }
    fn get(&self, id: &str) -> Option<StoredResponse> {
        self.records.get(id).map(|record| record.as_ref().clone())
    }
    fn get_shared(&self, id: &str) -> Option<Arc<StoredResponse>> {
        self.records.get(id).map(Arc::clone)
    }

    fn response_for_item(&self, item_id: &str) -> Option<StoredResponse> {
        self.response_for_item_shared(item_id)
            .map(|record| record.as_ref().clone())
    }

    fn response_for_item_shared(&self, item_id: &str) -> Option<Arc<StoredResponse>> {
        let mut records = self
            .records
            .values()
            .filter(|record| record.contains_output_item(item_id));
        let record = records.next()?;
        records.next().is_none().then(|| Arc::clone(record))
    }

    fn cache_session_key_for_response(&self, response_id: &str) -> Option<String> {
        let response_id = normalized_response_id(response_id)?;
        self.records
            .get(response_id)
            .map(|record| record.cache_session_key())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .or_else(|| {
                self.response_session_bindings
                    .get(response_id)
                    .map(|binding| binding.cache_session_key.as_str())
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
            })
            .map(str::to_string)
    }

    fn get_session_turn_state(&self, key: &str) -> Option<String> {
        let key = normalized_session_key(key)?;
        self.session_turn_states
            .get(key)
            .map(|state| state.turn_state.as_str())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    }

    fn reasoning_content_for_item(&self, item_id: &str) -> Option<String> {
        let item_id = item_id.trim();
        if item_id.is_empty() {
            return None;
        }
        self.insertion_order
            .iter()
            .rev()
            .filter_map(|response_id| self.records.get(response_id))
            .find_map(|record| record.reasoning_content_for_item(item_id))
    }
}

impl ResponseHistoryStore for ResponseStore {
    fn persistence(&self) -> Option<Arc<dyn ResponseHistoryPersistence>> {
        self.persistence
            .as_ref()
            .map(|value| value.clone() as Arc<dyn ResponseHistoryPersistence>)
    }

    fn clear(&mut self) -> UserClientResult<()> {
        if let Some(persistence) = &self.persistence {
            persistence.clear()?;
        } else if let Some(path) = self.state_path.as_deref() {
            remove_store_files(path)?;
        }
        self.disabled = true;
        self.records.clear();
        self.session_turn_states.clear();
        self.response_session_bindings.clear();
        self.insertion_order.clear();
        self.session_insertion_order.clear();
        self.response_session_insertion_order.clear();

        Ok(())
    }

    fn insert(&mut self, record: StoredResponse) {
        if self.disabled {
            return;
        }
        let stored = self.insert_loaded(record);
        self.queue(Update::Response(stored));
    }

    fn insert_shared(&mut self, record: Arc<StoredResponse>) {
        if self.disabled {
            return;
        }
        let stored = self.insert_loaded_shared(record);
        self.queue(Update::Response(stored));
    }

    fn bind_session_turn_state(&mut self, key: &str, turn_state: &str, updated_at: u64) {
        if self.disabled {
            return;
        }
        let Some(key) = normalized_session_key(key).map(str::to_string) else {
            return;
        };
        let Some(turn_state) = normalized_turn_state(turn_state).map(str::to_string) else {
            return;
        };
        let state = StoredSessionState {
            key,
            turn_state,
            updated_at,
        };
        self.insert_session_state_loaded(state.clone());
        self.queue(Update::Session(state));
    }

    fn bind_response_session(
        &mut self,
        response_id: &str,
        cache_session_key: &str,
        platform_request_id: Option<&str>,
        updated_at: u64,
    ) {
        if self.disabled {
            return;
        }
        let Some(response_id) = normalized_response_id(response_id).map(str::to_string) else {
            return;
        };
        let Some(cache_session_key) = normalized_session_key(cache_session_key).map(str::to_string)
        else {
            return;
        };
        let binding = StoredResponseSessionBinding {
            platform_request_id: platform_request_id
                .map(str::to_string)
                .or_else(|| self.platform_request_id_for_response(&response_id)),
            response_id,
            cache_session_key,
            updated_at,
        };
        self.insert_response_session_loaded(binding.clone());
        self.queue(Update::Binding(binding));
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResponseStoreSnapshot {
    #[serde(default)]
    revision: u64,
    records: Vec<StoredResponse>,
    session_states: Vec<StoredSessionState>,
    response_sessions: Vec<StoredResponseSessionBinding>,
}

fn normalized_response_id(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

fn normalized_session_key(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

fn normalized_turn_state(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

fn normalize_stored_response(mut record: StoredResponse) -> StoredResponse {
    if is_stateless_http_request_body(&record.request_body) {
        record.request_body = compact_request_body(&record.request_body);
    }
    record
}

fn is_stateless_http_request_body(request_body: &serde_json::Value) -> bool {
    let Some(object) = request_body.as_object() else {
        return false;
    };
    let store_disabled = object
        .get("store")
        .and_then(serde_json::Value::as_bool)
        == Some(false);
    if !store_disabled {
        return false;
    }
    // Preserve Responses WebSocket turns (`type == "response.create"`) and any turn chained via
    // `previous_response_id` regardless of payload size so L2 replay never wipes prior history.
    if object
        .get("type")
        .and_then(serde_json::Value::as_str)
        == Some("response.create")
    {
        return false;
    }
    object
        .get("previous_response_id")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .is_none_or(str::is_empty)
}

fn compact_request_body(request_body: &serde_json::Value) -> serde_json::Value {
    let Some(object) = request_body.as_object() else {
        return serde_json::Value::Null;
    };
    let mut compact = serde_json::Map::new();
    for key in ["previous_response_id", "prompt_cache_key"] {
        if let Some(value) = object
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            compact.insert(key.to_string(), serde_json::Value::String(value.to_string()));
        }
    }
    if let Some(store) = object.get("store").and_then(serde_json::Value::as_bool) {
        compact.insert("store".to_string(), serde_json::Value::Bool(store));
    }
    if let Some(parent_id) = object
        .get("client_metadata")
        .and_then(serde_json::Value::as_object)
        .and_then(|meta| meta.get("parent_response_id"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let mut meta = serde_json::Map::new();
        meta.insert(
            "parent_response_id".to_string(),
            serde_json::Value::String(parent_id.to_string()),
        );
        compact.insert(
            "client_metadata".to_string(),
            serde_json::Value::Object(meta),
        );
    }
    serde_json::Value::Object(compact)
}

pub(crate) fn temp_snapshot_path(path: &Path) -> PathBuf {
    let mut temp_path = path.to_path_buf();
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| format!("{value}.tmp"))
        .unwrap_or_else(|| "tmp".to_string());
    temp_path.set_extension(extension);
    temp_path
}

fn remove_store_files(path: &Path) -> UserClientResult<()> {
    for path in [
        path.to_path_buf(),
        temp_snapshot_path(path),
        persistence::journal_path(path),
        persistence::journal_path(path).with_extension("journal.tmp"),
    ] {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(UserClientError::new(
                    UserClientApiStatus::ResponseStoreClearFailed,
                    error.to_string(),
                )
                .with_source(error));
            }
        }
    }
    Ok(())
}
