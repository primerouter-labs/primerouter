use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

use primerouter_core::account::AccountPurpose;
use primerouter_core::relay::{ProbeStage, ProbeStepState};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use tokio::sync::broadcast;

const ACCOUNT_EVENT_CHANNEL_CAPACITY: usize = 256;
const ACCOUNT_EVENT_HISTORY_LIMIT: usize = 100;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartnerAccountEventType {
    AccountUsed,
    AccountFailure,
    StatusReported,
    CredentialInventoryChanged,
    EgressObservationUpdated,
    ProbeProgress,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartnerAccountEventStatus {
    Success,
    Failure,
    Running,
    Completed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountEventView {
    #[serde(default)]
    pub account: Option<crate::domain::partner_llm_account::PartnerLlmAccountResponse>,
    #[serde(default)]
    pub deletion: Option<crate::domain::account_deletion::PartnerAccountDeletionFact>,
    pub account_purpose: AccountPurpose,
    #[serde(default)]
    pub probe_progress: Option<ProbeProgressView>,
    pub event_id: String,
    pub event_type: PartnerAccountEventType,
    #[serde(default)]
    pub request_id: Option<String>,
    pub account_id: String,
    pub llm_provider_id: String,
    pub partner_llm_account_key: String,
    #[serde(default)]
    pub account_tier: Option<String>,
    #[serde(default)]
    pub account_email: Option<String>,
    pub status: PartnerAccountEventStatus,
    pub error_code: Option<String>,
    pub failure_reason: Option<String>,
    pub observed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeProgressView {
    pub request_id: String,
    pub sequence: u64,
    pub attempt: u32,
    pub completed: bool,
    pub outcome: Option<String>,
    pub items: Vec<ProbeStepView>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeStepView {
    pub stage: ProbeStage,
    pub state: ProbeStepState,
    pub error_code: Option<String>,
    pub message: Option<String>,
    pub upstream_status_code: Option<u16>,
    pub upstream_body: Option<String>,
}

struct UserAccountEventBus {
    sender: broadcast::Sender<PartnerLlmAccountEventView>,
    history: VecDeque<PartnerLlmAccountEventView>,
}

impl UserAccountEventBus {
    fn new() -> Self {
        Self {
            sender: broadcast::channel(ACCOUNT_EVENT_CHANNEL_CAPACITY).0,
            history: VecDeque::with_capacity(ACCOUNT_EVENT_HISTORY_LIMIT),
        }
    }
}

pub fn subscribe_partner_llm_account_events(
    user_id: &str,
) -> broadcast::Receiver<PartnerLlmAccountEventView> {
    account_event_buses()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(user_id.to_string())
        .or_insert_with(UserAccountEventBus::new)
        .sender
        .subscribe()
}

pub fn recent_partner_llm_account_events(user_id: &str) -> Vec<PartnerLlmAccountEventView> {
    account_event_buses()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(user_id)
        .map(|bus| bus.history.iter().cloned().collect())
        .unwrap_or_default()
}

pub fn publish_partner_llm_account_event(
    user_id: &str,
    data: &str,
) -> Result<PartnerLlmAccountEventView, serde_json::Error> {
    let event = serde_json::from_str::<PartnerLlmAccountEventView>(data)?;
    let mut buses = account_event_buses()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let bus = buses
        .entry(user_id.to_string())
        .or_insert_with(UserAccountEventBus::new);
    if let Some(progress) = &event.probe_progress {
        if bus.history.iter().any(|item| {
            item.account_id == event.account_id
                && item.probe_progress.as_ref().is_some_and(|old| {
                    old.request_id == progress.request_id && old.sequence >= progress.sequence
                })
        }) {
            return Ok(event);
        }
        bus.history.retain(|item| {
            !(item.account_id == event.account_id
                && item
                    .probe_progress
                    .as_ref()
                    .is_some_and(|old| old.request_id == progress.request_id))
        });
    }
    if !bus
        .history
        .iter()
        .any(|item| item.event_id == event.event_id)
    {
        bus.history.push_front(event.clone());
        while bus.history.len() > ACCOUNT_EVENT_HISTORY_LIMIT {
            bus.history.pop_back();
        }
    }
    let _ = bus.sender.send(event.clone());
    Ok(event)
}

pub fn clear_partner_llm_account_event_history(user_id: &str) {
    if let Some(bus) = account_event_buses()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(user_id)
    {
        bus.history.clear();
    }
}

pub fn remove_partner_llm_account_event_bus(user_id: &str) {
    account_event_buses()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(user_id);
    cleanup_user_projection_state(user_id);
}

pub fn remove_account_command_event_bus(user_id: &str) {
    account_command_event_buses()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(user_id);
    cleanup_user_projection_state(user_id);
}

#[derive(Debug, Clone)]
pub enum AccountCommandEvent {
    Changed(crate::domain::partner_llm_account::PartnerAccountChange),
    RelayConnected,
}

pub fn publish_relay_account_sync_required(user_id: &str) {
    if let Some(sender) = account_command_event_buses()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(user_id)
    {
        let _ = sender.send(AccountCommandEvent::RelayConnected);
    }
}

pub fn subscribe_account_command_events(user_id: &str) -> broadcast::Receiver<AccountCommandEvent> {
    account_command_event_buses()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(user_id.to_string())
        .or_insert_with(|| broadcast::channel(128).0)
        .subscribe()
}

pub fn publish_account_command_event(
    user_id: &str,
    change: crate::domain::partner_llm_account::PartnerAccountChange,
) {
    if let Some(sender) = account_command_event_buses()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(user_id)
    {
        let _ = sender.send(AccountCommandEvent::Changed(change));
    }
}

fn account_event_buses() -> &'static Mutex<HashMap<String, UserAccountEventBus>> {
    static BUSES: OnceLock<Mutex<HashMap<String, UserAccountEventBus>>> = OnceLock::new();
    BUSES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn account_command_event_buses()
-> &'static Mutex<HashMap<String, broadcast::Sender<AccountCommandEvent>>> {
    static EVENTS: OnceLock<Mutex<HashMap<String, broadcast::Sender<AccountCommandEvent>>>> =
        OnceLock::new();
    EVENTS.get_or_init(|| Mutex::new(HashMap::new()))
}

// Scope query correlation to the authenticated inventory. Exclusion metadata
// from a moderation-capable key must never reach another key's standard list.
pub(crate) fn account_projection_scope(
    config: &crate::domain::partner_context::PartnerClientContext,
) -> String {
    format!(
        "{}\u{1f}{}\u{1f}{}\u{1f}{:x}",
        config.user_id,
        config.client_instance_id,
        config.relay_service_url,
        sha2::Sha256::digest(config.partner_api_key.as_bytes())
    )
}

// Only single-account reads share a lock. Inventory network I/O must remain
// independent from account events, commands and benefits.
type ProjectionSerials = HashMap<(String, String), Arc<Mutex<()>>>;

fn account_projection_serials() -> &'static Mutex<ProjectionSerials> {
    static SERIALS: OnceLock<Mutex<ProjectionSerials>> = OnceLock::new();
    SERIALS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn account_projection_serial(scope: &str, account_key: &str) -> Arc<Mutex<()>> {
    account_projection_serials()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry((scope.to_owned(), account_key.to_owned()))
        .or_default()
        .clone()
}

fn cleanup_user_projection_state(user_id: &str) {
    let prefix = format!("{user_id}\u{1f}");
    account_projection_serials()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .retain(|(scope, _), lock| !scope.starts_with(&prefix) || Arc::strong_count(lock) > 1);
    projection_reads()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .retain(|_, reads| !reads.is_empty());
}

#[derive(Default)]
struct ProjectionReads {
    accounts: HashMap<String, std::collections::HashSet<String>>,
    inventories: HashMap<String, std::collections::HashSet<String>>,
}

impl ProjectionReads {
    fn is_empty(&self) -> bool {
        self.accounts.is_empty() && self.inventories.is_empty()
    }
}

fn projection_reads() -> &'static Mutex<HashMap<String, ProjectionReads>> {
    static READS: OnceLock<Mutex<HashMap<String, ProjectionReads>>> = OnceLock::new();
    READS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn prune_empty_scope(all: &mut HashMap<String, ProjectionReads>, scope: &str) {
    if all.get(scope).is_some_and(ProjectionReads::is_empty) {
        all.remove(scope);
    }
}

// An inventory excludes every identity read concurrently with it. Completion
// order alone cannot order the facts returned by overlapping network queries.
pub(crate) struct AccountProjectionRead {
    scope: String,
    id: String,
}

impl AccountProjectionRead {
    pub(crate) fn begin(scope: &str, keys: Vec<String>) -> Self {
        let read = Self {
            scope: scope.to_owned(),
            id: uuid::Uuid::now_v7().to_string(),
        };
        projection_reads()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(scope.to_owned())
            .or_default()
            .accounts
            .insert(read.id.clone(), Default::default());
        read.include(keys);
        read
    }

    pub(crate) fn include(&self, keys: Vec<String>) {
        let mut all = projection_reads()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(reads) = all.get_mut(&self.scope) else {
            return;
        };
        if let Some(account_keys) = reads.accounts.get_mut(&self.id) {
            account_keys.extend(keys.iter().cloned());
        }
        for excluded in reads.inventories.values_mut() {
            excluded.extend(keys.iter().cloned());
        }
    }

    pub(crate) fn finish(self) -> String {
        let mut all = projection_reads()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(reads) = all.get_mut(&self.scope) {
            reads.accounts.remove(&self.id);
        }
        prune_empty_scope(&mut all, &self.scope);
        let version = uuid::Uuid::now_v7().to_string();
        drop(all);
        version
    }
}

impl Drop for AccountProjectionRead {
    fn drop(&mut self) {
        let mut all = projection_reads()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(reads) = all.get_mut(&self.scope) {
            reads.accounts.remove(&self.id);
        }
        prune_empty_scope(&mut all, &self.scope);
    }
}

pub(crate) struct InventoryProjectionRead {
    scope: String,
    id: String,
}

impl InventoryProjectionRead {
    pub(crate) fn begin(scope: &str) -> Self {
        let read = Self {
            scope: scope.to_owned(),
            id: uuid::Uuid::now_v7().to_string(),
        };
        let mut all = projection_reads()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let reads = all.entry(scope.to_owned()).or_default();
        let excluded = reads
            .accounts
            .values()
            .flat_map(|keys| keys.iter().cloned())
            .collect();
        reads.inventories.insert(read.id.clone(), excluded);
        read
    }

    pub(crate) fn finish(self) -> (String, Vec<String>) {
        let mut all = projection_reads()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let excluded = all
            .get_mut(&self.scope)
            .and_then(|reads| reads.inventories.remove(&self.id))
            .unwrap_or_default();
        prune_empty_scope(&mut all, &self.scope);
        let result = (
            uuid::Uuid::now_v7().to_string(),
            excluded.into_iter().collect(),
        );
        drop(all);
        result
    }
}

impl Drop for InventoryProjectionRead {
    fn drop(&mut self) {
        let mut all = projection_reads()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(reads) = all.get_mut(&self.scope) {
            reads.inventories.remove(&self.id);
        }
        prune_empty_scope(&mut all, &self.scope);
    }
}
