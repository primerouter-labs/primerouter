use super::store::AccountCommandStore;
use crate::application::events::{publish_account_command_event, remove_account_command_event_bus};
use crate::domain::account_command::{
    AccountCommand, AccountCommandPayload, AccountCommandView, AccountRecovery,
    AccountRoutingResult,
};
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::error_codes as codes;
use crate::domain::lifecycle::{
    binding_needs_upload, credential_authorization_blocks_upload, credential_registration_matches,
    local_target_is_superseded, merge_partner_llm_account_lifecycle,
};
use crate::domain::oauth_account::{CredentialImportRecovery, StoredOAuthAccount};
use crate::domain::partner_context::PartnerClientContext;
use crate::domain::partner_llm_account::{
    PartnerCredentialBindingStatus, PartnerLlmAccountConfigurationUpdate,
    PartnerLlmAccountLifecycleView,
};
use crate::infrastructure::credential::{OAuthAccountStore, embedded_partner_client_error};
use crate::infrastructure::credential_sync::reconcile_partner_credential_refresh_results;
use crate::infrastructure::database::PartnerDatabase;
use crate::infrastructure::partner_llm_account::{
    delete_partner_llm_account, load_partner_account_inventory, provision_partner_credential,
    update_partner_llm_account_profile, update_partner_llm_account_routing,
};
use crate::infrastructure::tee_rollout::{
    desired_tee_rollout_commands, execute_tee_rollout_command,
};
use std::collections::{HashMap, HashSet, hash_map::DefaultHasher};
use std::hash::{Hash, Hasher};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;
use tokio::sync::{Notify, watch};
use tokio::task::{self, JoinSet};
use tokio::time::{Instant, MissedTickBehavior};

const LEASE_SECONDS: u64 = 3 * 60;
const MAX_CONCURRENT_ACCOUNT_COMMANDS: usize = 8;
const INVENTORY_OBSERVATION_SECONDS: u64 = 60;
const CONVERGENCE_OBSERVATION_SECONDS: u64 = 15;
const MAX_TIMER_BACKOFF_SECONDS: u64 = 3 * 60;

#[derive(Default)]
enum RelayReconciliationWake {
    #[default]
    None,
    Registrations(HashSet<String>),
    All,
}

impl RelayReconciliationWake {
    fn wake_all(&mut self) {
        *self = Self::All;
    }

    fn wake_registration(&mut self, registration_id: Option<&str>) {
        let Some(registration_id) = registration_id.map(str::trim).filter(|id| !id.is_empty())
        else {
            *self = Self::All;
            return;
        };
        match self {
            Self::All => {}
            Self::Registrations(ids) => {
                ids.insert(registration_id.to_string());
            }
            Self::None => {
                let mut ids = HashSet::new();
                ids.insert(registration_id.to_string());
                *self = Self::Registrations(ids);
            }
        }
    }
}

struct ExecutorControl {
    config: RwLock<PartnerClientContext>,
    database: PartnerDatabase,
    wake: Notify,
    reconciliation_requested: AtomicBool,
    worker_inventory_changed: AtomicBool,
    relay_recovery_wake: Mutex<RelayReconciliationWake>,
    stop: watch::Sender<bool>,
    shutdown_complete: watch::Sender<bool>,
}

struct ShutdownCompleteGuard {
    user_id: String,
    control: Arc<ExecutorControl>,
}

impl Drop for ShutdownCompleteGuard {
    fn drop(&mut self) {
        if let Some(controls) = EXECUTORS.get() {
            let mut controls = controls
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if controls
                .get(&self.user_id)
                .is_some_and(|existing| Arc::ptr_eq(existing, &self.control))
            {
                controls.remove(&self.user_id);
            }
        }
        self.control.shutdown_complete.send_replace(true);
    }
}

pub(crate) fn start_account_command_executor(
    database: PartnerDatabase,
    config: PartnerClientContext,
) {
    let user_id = config.user_id.clone();
    let (control, should_start) = executor_control(database, config.clone());
    *control
        .config
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = config;
    let recovery_database = control.database.clone();
    let recovery_user = user_id.clone();
    let executor_user = user_id.clone();
    tokio::spawn(async move {
        // MySQL I/O must not synchronously park the runtime driving its connections.
        let _ = task::spawn_blocking(move || {
            if let Ok(store) = AccountCommandStore::new(recovery_database, recovery_user) {
                let _ = store.wake_recovery(AccountRecovery::PartnerAuthentication, unix_now());
                let _ = store.wake_recovery(AccountRecovery::PolicyChange, unix_now());
                if let Err(error) = store.wake_local_login_monitor(unix_now()) {
                    tracing::warn!(%error, "Local login upload recovery failed");
                }
            }
        })
        .await;
        if should_start {
            run_executor(executor_user, control).await;
        } else {
            control.wake.notify_one();
        }
    });
    request_partner_reconciliation(&user_id);
}

pub(crate) async fn stop_account_command_executor(user_id: &str) {
    let control = EXECUTORS.get().and_then(|controls| {
        controls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(user_id)
    });
    if let Some(control) = control {
        let mut completed = control.shutdown_complete.subscribe();
        control.stop.send_replace(true);
        control.wake.notify_waiters();
        let _ = completed.wait_for(|&done| done).await;
    }
    remove_account_command_event_bus(user_id);
}

pub(crate) fn request_partner_reconciliation(user_id: &str) {
    if let Some(control) = executor_for_user(user_id) {
        control
            .reconciliation_requested
            .store(true, Ordering::Release);
        control.wake.notify_one();
    }
}

pub(crate) fn request_worker_recovery_reconciliation(user_id: &str) {
    if let Some(control) = executor_for_user(user_id) {
        control
            .worker_inventory_changed
            .store(true, Ordering::Release);
        control
            .relay_recovery_wake
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .wake_all();
        control
            .reconciliation_requested
            .store(true, Ordering::Release);
        control.wake.notify_one();
    }
}

pub(crate) fn request_relay_inventory_reconciliation(
    user_id: &str,
    credential_registration_id: Option<&str>,
) {
    if let Some(control) = executor_for_user(user_id) {
        control
            .relay_recovery_wake
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .wake_registration(credential_registration_id);
        control
            .reconciliation_requested
            .store(true, Ordering::Release);
        control.wake.notify_one();
    }
}

pub(crate) fn request_policy_recovery(user_id: &str) {
    if let Some(control) = executor_for_user(user_id) {
        if let Ok(store) = AccountCommandStore::new(control.database.clone(), user_id) {
            let _ = store.wake_recovery(AccountRecovery::PolicyChange, unix_now());
        }
        control.wake.notify_one();
    }
}

pub(crate) fn enqueue_ensure_deployed(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    account_key: impl Into<String>,
    target_worker_name: Option<&str>,
    purpose_transition: bool,
    retry_failed: bool,
    refresh_token: bool,
) -> io::Result<AccountCommandView> {
    let account_key = account_key.into();
    let accounts = OAuthAccountStore::load(database, config)?;
    let mut account = accounts
        .account(&account_key)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "saved account was not found"))?;
    let target_worker_name = match account.account_purpose {
        primerouter_core::account::AccountPurpose::Moderation => {
            if target_worker_name.is_some() {
                accounts.set_target_worker_name(&account_key, target_worker_name, unix_now())?;
                account = accounts.account(&account_key)?.ok_or_else(|| {
                    io::Error::new(io::ErrorKind::NotFound, "saved account was not found")
                })?;
            }
            account.target_worker_name.clone().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "moderation account requires a persisted target Worker",
                )
            })?
        }
        primerouter_core::account::AccountPurpose::Standard => {
            if target_worker_name.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "standard account cannot target a moderation Worker",
                ));
            }
            if account.target_worker_name.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "standard account must not have a target Worker",
                ));
            }
            String::new()
        }
        primerouter_core::account::AccountPurpose::Byok => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unsupported account purpose",
            ));
        }
    };
    let payload = AccountCommandPayload::EnsureDeployed {
        refresh_token,
        local_account_id: account.local_account_id,
        purpose_transition,
        expected_runtime_config_revision_id: account.runtime_config_revision_id,
        expected_runtime_config_revision: account.runtime_config_revision,
        expected_token_revision: account.token_revision,
        expected_secret_fingerprint: account.secret_fingerprint,
        expected_auth_mode: account.credential.auth_mode.unwrap_or_default(),
        target_worker_name: (!target_worker_name.is_empty()).then_some(target_worker_name),
    };
    let command = command_store(database, config)?.enqueue(payload, unix_now())?;
    let command = if retry_failed {
        command_store(database, config)?.retry_provision(&command.command_id, unix_now())?
    } else {
        command
    };
    publish_account_command_event(
        &config.user_id,
        crate::domain::partner_llm_account::PartnerAccountChange {
            account_key: command.account_key.clone(),
            credential_registration_id: command.credential_registration_id.clone(),
            ..Default::default()
        },
    );
    if let Some(control) = executor_for_user(&config.user_id) {
        control.wake.notify_one();
    }
    Ok(command)
}

pub(crate) fn enqueue_delete_account(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    account: Option<&StoredOAuthAccount>,
    credential_registration_id: impl Into<String>,
    account_purpose: primerouter_core::account::AccountPurpose,
) -> io::Result<AccountCommandView> {
    if !matches!(
        account_purpose,
        primerouter_core::account::AccountPurpose::Standard
            | primerouter_core::account::AccountPurpose::Moderation
    ) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "account purpose must be STANDARD or MODERATION",
        ));
    }
    enqueue(
        database,
        config,
        AccountCommandPayload::DeleteAccount {
            local_account_id: account.map(|value| value.local_account_id.clone()),
            credential_registration_id: credential_registration_id.into(),
            account_purpose,
            expected_runtime_config_revision_id: account
                .map(|value| value.runtime_config_revision_id.clone()),
            expected_runtime_config_revision: account.map(|value| value.runtime_config_revision),
            expected_token_revision: account.map(|value| value.token_revision),
            expected_secret_fingerprint: account.map(|value| value.secret_fingerprint.clone()),
        },
    )
}

pub(crate) fn enqueue_account_configuration(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    remote: &crate::domain::partner_llm_account::PartnerLlmAccountResponse,
    update: PartnerLlmAccountConfigurationUpdate,
) -> io::Result<AccountCommandView> {
    let registration_id = update.credential_registration_id.trim();
    if registration_id.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "credential registration id is required",
        ));
    }
    if remote.credential_registration_id != registration_id {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "configuration intent must use its authoritative inventory record",
        ));
    }
    let account_purpose = update.account_purpose.unwrap_or(remote.account_purpose);
    let now = unix_now();
    let store = command_store(database, config)?;
    let command = store.enqueue_account_configuration_intent(
        registration_id,
        account_purpose,
        remote.routing_policy_enabled,
        remote.public_route_enabled,
        &remote.account_display_name,
        &remote.private_space_ids,
        update.routing_enabled,
        update.public_route_enabled,
        update.account_display_name.as_deref(),
        update.private_space_ids.as_deref(),
        now,
    )?;
    publish_account_command_event(
        &config.user_id,
        crate::domain::partner_llm_account::PartnerAccountChange {
            account_purpose: Some(remote.account_purpose),
            account_key: command.account_key.clone(),
            credential_registration_id: command.credential_registration_id.clone(),
            ..Default::default()
        },
    );
    if let Some(control) = executor_for_user(&config.user_id) {
        control.wake.notify_one();
    }
    Ok(command)
}

pub(crate) fn enqueue_routing_configuration(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    registration_id: &str,
    routing_enabled: Option<bool>,
    public_route_enabled: Option<bool>,
) -> io::Result<AccountCommandView> {
    let command = command_store(database, config)?.enqueue_account_configuration_intent(
        registration_id,
        primerouter_core::account::AccountPurpose::Standard,
        false,
        false,
        "",
        &[],
        routing_enabled,
        public_route_enabled,
        None,
        None,
        unix_now(),
    )?;
    publish_account_command_event(
        &config.user_id,
        crate::domain::partner_llm_account::PartnerAccountChange {
            account_purpose: Some(primerouter_core::account::AccountPurpose::Standard),
            account_key: command.account_key.clone(),
            credential_registration_id: command.credential_registration_id.clone(),
            ..Default::default()
        },
    );
    if let Some(control) = executor_for_user(&config.user_id) {
        control.wake.notify_one();
    }
    Ok(command)
}

pub(crate) fn account_command(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    command_id: &str,
) -> io::Result<AccountCommandView> {
    command_store(database, config)?.command(command_id)
}

pub(crate) fn list_actionable_account_commands(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
) -> io::Result<Vec<AccountCommandView>> {
    command_store(database, config)?.list_actionable()
}

pub(crate) fn supersede_deployments(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    local_account_id: Option<&str>,
    credential_registration_id: Option<&str>,
    include_terminal: bool,
) -> io::Result<u64> {
    let affected = command_store(database, config)?.supersede_deployments(
        local_account_id,
        credential_registration_id,
        include_terminal,
        unix_now(),
    )?;
    if affected > 0 {
        publish_account_command_event(
            &config.user_id,
            crate::domain::partner_llm_account::PartnerAccountChange {
                local_account_id: local_account_id.map(str::to_owned),
                credential_registration_id: credential_registration_id.map(str::to_owned),
                ..Default::default()
            },
        );
    }
    Ok(affected)
}

fn enqueue(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    payload: AccountCommandPayload,
) -> io::Result<AccountCommandView> {
    let account_purpose = payload.account_purpose();
    let command = command_store(database, config)?.enqueue(payload, unix_now())?;
    publish_account_command_event(
        &config.user_id,
        crate::domain::partner_llm_account::PartnerAccountChange {
            account_purpose,
            account_key: command.account_key.clone(),
            credential_registration_id: command.credential_registration_id.clone(),
            ..Default::default()
        },
    );
    if let Some(control) = executor_for_user(&config.user_id) {
        control.wake.notify_one();
    }
    Ok(command)
}

async fn run_executor(user_id: String, control: Arc<ExecutorControl>) {
    let _shutdown_guard = ShutdownCompleteGuard {
        user_id,
        control: control.clone(),
    };
    let mut next_reconcile = 0;
    let mut active_aggregates = HashSet::new();
    let mut tasks = JoinSet::new();
    let mut task_aggregates = HashMap::new();
    let mut client_update_recovery_done = false;
    let mut reconciliation_task: Option<task::JoinHandle<_>> = None;
    loop {
        if *control.stop.borrow() {
            if let Some(reconciliation) = reconciliation_task.take() {
                if let Err(error) = reconciliation.await {
                    tracing::warn!(%error, "account reconciliation task failed during shutdown");
                }
            }
            while tasks.join_next().await.is_some() {}
            return;
        }
        let config = control
            .config
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let database = control.database.clone();
        let access = crate::infrastructure::upstream_agent::partner_instance_access(&config);
        if access.borrow().suspends_account_commands() {
            wait_for_signal(
                &control,
                &mut tasks,
                &mut active_aggregates,
                &mut task_aggregates,
                &mut reconciliation_task,
                &mut next_reconcile,
                INVENTORY_OBSERVATION_SECONDS,
            )
            .await;
            continue;
        }
        let now = unix_now();
        if !client_update_recovery_done {
            if let Ok(store) = command_store(&database, &config) {
                let _ = store.wake_recovery(AccountRecovery::ClientUpdate, now);
            }
            client_update_recovery_done = true;
        }
        let periodic_observation = now >= next_reconcile;
        if reconciliation_task.is_none()
            && (control.reconciliation_requested.load(Ordering::Acquire) || periodic_observation)
        {
            control
                .reconciliation_requested
                .swap(false, Ordering::AcqRel);
            let worker_inventory_changed = control
                .worker_inventory_changed
                .swap(false, Ordering::AcqRel);
            let relay_recovery_wake = std::mem::take(
                &mut *control
                    .relay_recovery_wake
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()),
            );
            let reconcile_config = config.clone();
            let reconcile_database = database.clone();
            reconciliation_task = Some(task::spawn_blocking(move || {
                reconcile_desired_state(
                    &reconcile_database,
                    &reconcile_config,
                    worker_inventory_changed || periodic_observation,
                    relay_recovery_wake,
                )
            }));
        }
        let store = match command_store(&database, &config) {
            Ok(value) => value,
            Err(error) => {
                tracing::warn!(%error, "account command store initialization failed");
                wait_for_signal(
                    &control,
                    &mut tasks,
                    &mut active_aggregates,
                    &mut task_aggregates,
                    &mut reconciliation_task,
                    &mut next_reconcile,
                    5,
                )
                .await;
                continue;
            }
        };
        while !access.borrow().suspends_account_commands() {
            // Configuration does not consume upload capacity; the per-account
            // aggregate still prevents overlap with its own lifecycle commands.
            let configuration_only = tasks.len() >= MAX_CONCURRENT_ACCOUNT_COMMANDS;
            let claim_store = store.clone();
            let excluded = active_aggregates.clone();
            let claim = task::spawn_blocking(move || {
                claim_store.claim_due_excluding(
                    unix_now(),
                    LEASE_SECONDS,
                    &excluded,
                    configuration_only,
                )
            })
            .await;
            match claim {
                Ok(Ok(Some(command))) => {
                    let aggregate = command.aggregate_key.clone();
                    let Some(claim_id) = command.claim_id.clone() else {
                        break;
                    };
                    active_aggregates.insert(aggregate.clone());
                    publish_account_command_event(
                        &config.user_id,
                        crate::domain::partner_llm_account::PartnerAccountChange {
                            account_purpose: command.payload.account_purpose(),
                            local_account_id: command.payload.local_account_id().map(str::to_owned),
                            account_key: command.account_key.clone(),
                            credential_registration_id: command.credential_registration_id.clone(),
                            ..Default::default()
                        },
                    );
                    let task_aggregate = aggregate.clone();
                    let task = tasks.spawn(run_claimed_command(
                        store.clone(),
                        database.clone(),
                        config.clone(),
                        claim_id,
                        command,
                        aggregate,
                    ));
                    task_aggregates.insert(task.id(), task_aggregate);
                }
                Ok(Ok(None)) => break,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "account command claim failed");
                    break;
                }
                Err(error) => {
                    tracing::warn!(%error, "account command claim task failed");
                    break;
                }
            }
        }
        let due_store = store.clone();
        let configuration_only = tasks.len() >= MAX_CONCURRENT_ACCOUNT_COMMANDS;
        let next_due = task::spawn_blocking(move || due_store.next_due_at(configuration_only))
            .await
            .ok()
            .and_then(Result::ok)
            .flatten();
        let now = unix_now();
        let wake_at = next_due.unwrap_or(next_reconcile).min(next_reconcile);
        wait_for_signal(
            &control,
            &mut tasks,
            &mut active_aggregates,
            &mut task_aggregates,
            &mut reconciliation_task,
            &mut next_reconcile,
            wake_at.saturating_sub(now).max(1),
        )
        .await;
    }
}

async fn run_claimed_command(
    store: AccountCommandStore,
    database: PartnerDatabase,
    config: PartnerClientContext,
    claim_id: String,
    command: AccountCommand,
    aggregate: String,
) -> String {
    let command_id = command.command_id.clone();
    let execution_store = store.clone();
    let execution_claim = claim_id.clone();
    let mut execution = task::spawn_blocking(move || {
        complete_command(
            &execution_store,
            &database,
            &config,
            &execution_claim,
            command,
        )
    });
    let heartbeat_seconds = (LEASE_SECONDS / 3).max(1);
    let mut heartbeat = tokio::time::interval_at(
        Instant::now() + Duration::from_secs(heartbeat_seconds),
        Duration::from_secs(heartbeat_seconds),
    );
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            result = &mut execution => {
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        tracing::warn!(%error, command_id = %command_id, "account command completion persistence failed");
                        recover_command_completion_failure(
                            &store,
                            &command_id,
                            &claim_id,
                            "Account command result could not be persisted",
                        ).await;
                    }
                    Err(error) => {
                        tracing::warn!(%error, command_id = %command_id, "account command execution task failed");
                        recover_command_completion_failure(
                            &store,
                            &command_id,
                            &claim_id,
                            "Account command execution task terminated unexpectedly",
                        ).await;
                    }
                }
                break;
            }
            _ = heartbeat.tick() => {
                let lease_store = store.clone();
                let lease_id = command_id.clone();
                let lease_claim = claim_id.clone();
                match task::spawn_blocking(move || lease_store.renew_lease(
                    &lease_id, &lease_claim, unix_now(), LEASE_SECONDS,
                )).await {
                    Ok(Ok(true)) => {}
                    Ok(Ok(false)) => tracing::warn!(
                        command_id = %command_id,
                        "account command lease is no longer owned"
                    ),
                    Ok(Err(error)) => tracing::warn!(
                        %error,
                        command_id = %command_id,
                        "account command lease renewal failed"
                    ),
                    Err(error) => tracing::warn!(
                        %error,
                        command_id = %command_id,
                        "account command lease renewal task failed"
                    ),
                }
            }
        }
    }
    aggregate
}

async fn recover_command_completion_failure(
    store: &AccountCommandStore,
    command_id: &str,
    claim_id: &str,
    message: &'static str,
) {
    let retry_store = store.clone();
    let retry_id = command_id.to_string();
    let retry_claim = claim_id.to_string();
    let _ = task::spawn_blocking(move || {
        let now = unix_now();
        retry_store.mark_waiting(
            &retry_id,
            &retry_claim,
            AccountRecovery::Timer,
            Some(now.saturating_add(5)),
            &PartnerClientError::new(
                PartnerClientApiStatus::AccountCommandStatePersistFailed,
                message,
            ),
            now,
        )
    })
    .await;
}

async fn wait_for_signal(
    control: &ExecutorControl,
    tasks: &mut JoinSet<String>,
    active: &mut HashSet<String>,
    task_aggregates: &mut HashMap<task::Id, String>,
    reconciliation: &mut Option<task::JoinHandle<PartnerClientResult<ReconciliationState>>>,
    next_reconcile: &mut u64,
    seconds: u64,
) {
    let mut stop = control.stop.subscribe();
    if *stop.borrow_and_update() {
        return;
    }
    if tasks.is_empty() && reconciliation.is_none() {
        tokio::select! {
            _ = stop.wait_for(|&stopped| stopped) => {}
            _ = control.wake.notified() => {}
            _ = tokio::time::sleep(Duration::from_secs(seconds)) => {}
        }
        return;
    }
    tokio::select! {
        _ = stop.wait_for(|&stopped| stopped) => {}
        _ = control.wake.notified() => {}
        result = async {
            match reconciliation.as_mut() {
                Some(task) => task.await,
                None => std::future::pending().await,
            }
        } => {
            *reconciliation = None;
            *next_reconcile = unix_now().saturating_add(match &result {
                Ok(Ok(ReconciliationState::Settled)) => INVENTORY_OBSERVATION_SECONDS,
                _ => CONVERGENCE_OBSERVATION_SECONDS,
            });
            match result {
                Ok(Err(error)) => tracing::warn!(%error, "account reconciliation failed"),
                Err(error) => tracing::warn!(%error, "account reconciliation task failed"),
                Ok(Ok(_)) => {}
            }
        }
        completed = tasks.join_next(), if !tasks.is_empty() => {
            match completed {
                Some(Ok(key)) => {
                    active.remove(&key);
                    task_aggregates.retain(|_, aggregate| aggregate != &key);
                }
                Some(Err(error)) => {
                    if let Some(key) = task_aggregates.remove(&error.id()) {
                        active.remove(&key);
                    }
                    tracing::warn!(%error, "account command task failed before aggregate release");
                }
                None => {}
            }
        }
        _ = tokio::time::sleep(Duration::from_secs(seconds)) => {}
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReconciliationState {
    Settled,
    Converging,
}

fn reconcile_desired_state(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    wake_worker_recovery: bool,
    relay_recovery_wake: RelayReconciliationWake,
) -> PartnerClientResult<ReconciliationState> {
    let now = unix_now();
    let store = command_store(database, config).map_err(command_store_error)?;
    if wake_worker_recovery {
        store
            .wake_recovery(AccountRecovery::WorkerOnline, now)
            .map_err(command_store_error)?;
        store
            .wake_recovery(AccountRecovery::RuntimeSession, now)
            .map_err(command_store_error)?;
    }
    if config.is_org_partner_key() {
        // BYOK credentials are provisioned directly to their attested Worker.
        // This executor applies shared profile intents, not personal OAuth rollout.
        apply_relay_recovery_wake(&store, &relay_recovery_wake, now)
            .map_err(command_store_error)?;
        return Ok(ReconciliationState::Settled);
    }
    // Observe command identity first: later inventory must not erase a newer attempt.
    let observed_commands = store.list_actionable().map_err(command_store_error)?;
    let running_before_inventory = observed_commands
        .iter()
        .filter(|command| {
            command.command_type
                == crate::domain::account_command::AccountCommandType::EnsureDeployed
                && command.phase == crate::domain::account_command::AccountCommandPhase::Running
        })
        .filter_map(|command| {
            Some((
                command.account_key.clone()?,
                command.runtime_config_revision_id.clone()?,
                command.token_revision?,
            ))
        })
        .collect::<HashSet<_>>();
    let inventory = load_partner_account_inventory(config)?;
    OAuthAccountStore::load(database, config)
        .map_err(account_store_read_error)?
        .sync_remote_active_bindings(&inventory.accounts, &config.client_instance_id, now)
        .map_err(account_store_read_error)?;
    let refresh_error = reconcile_partner_credential_refresh_results(database, config, now).err();
    crate::infrastructure::account_deletion::reconcile_remote_account_deletions(
        database, config, &inventory,
    )?;
    let rollout_eligible_registration_ids = inventory
        .accounts
        .iter()
        .filter(|account| {
            matches!(
                account.account_purpose,
                primerouter_core::account::AccountPurpose::Standard
                    | primerouter_core::account::AccountPurpose::Moderation
            ) && account.registration_status
                == crate::domain::partner_llm_account::PartnerAccountRegistrationState::Active
                && account
                    .partner_instance_id
                    .eq_ignore_ascii_case(&config.client_instance_id)
                && account.worker_deployment_enabled
                && account.active_binding_id.is_some()
        })
        .map(|account| account.credential_registration_id.clone())
        .collect::<HashSet<_>>();
    let moderation_allowed = inventory.moderation_allowed;
    let local_accounts: Vec<_> = OAuthAccountStore::load(database, config)
        .map_err(account_store_read_error)?
        .views()
        .map_err(account_store_read_error)?
        .into_iter()
        .filter(|account| {
            moderation_allowed
                || account.account_purpose != primerouter_core::account::AccountPurpose::Moderation
        })
        .collect();
    if local_accounts.is_empty() || config.partner_api_key.trim().is_empty() {
        apply_relay_recovery_wake(&store, &relay_recovery_wake, now)
            .map_err(command_store_error)?;
        return refresh_error.map_or(Ok(ReconciliationState::Settled), Err);
    }
    let lifecycle = merge_partner_llm_account_lifecycle(
        &config.client_instance_id,
        now,
        local_accounts,
        inventory.accounts,
    )?;
    for command in &observed_commands {
        if command.command_type
            != crate::domain::account_command::AccountCommandType::EnsureDeployed
            || command.phase == crate::domain::account_command::AccountCommandPhase::Running
        {
            continue;
        }
        let Some(row) = lifecycle.iter().find(|row| {
            row.local.as_ref().is_some_and(|local| {
                command.account_key.as_deref() == Some(local.account_key.as_str())
            })
        }) else {
            continue;
        };
        let local = row.local.as_ref().expect("local account matched above");
        let obsolete_target = command.runtime_config_revision_id.as_deref()
            != Some(local.runtime_config_revision_id.as_str())
            || command.token_revision != Some(local.token_revision)
            || row
                .remote
                .as_ref()
                .is_some_and(|remote| local_target_is_superseded(local, remote))
            || (row.maintenance_owner
                == crate::domain::partner_llm_account::PartnerAccountMaintenanceOwner::OtherClient
                && !local.takeover_pending);
        // LOADED/auth OK may predate a newer failure on the same target. Only a
        // different target/owner retires an intent; normal observations never clear it.
        if obsolete_target
            && store
                .supersede_observed_deployment(command, now)
                .map_err(command_store_error)?
        {
            publish_account_command_event(
                &config.user_id,
                crate::domain::partner_llm_account::PartnerAccountChange {
                    account_key: Some(local.account_key.clone()),
                    credential_registration_id: local.credential_registration_id.clone(),
                    ..Default::default()
                },
            );
        }
    }
    // Wake Relay reconciliation waiters only after retiring obsolete observed commands,
    // so supersede_observed_deployment still matches their WAITING phase.
    apply_relay_recovery_wake(&store, &relay_recovery_wake, now).map_err(command_store_error)?;
    let commands = store.list_actionable().map_err(command_store_error)?;
    let mut busy = commands
        .iter()
        .filter(|command| {
            command.command_type
                == crate::domain::account_command::AccountCommandType::EnsureDeployed
                && (matches!(
                    command.phase,
                    crate::domain::account_command::AccountCommandPhase::Queued
                        | crate::domain::account_command::AccountCommandPhase::Running
                ) || (command.phase
                    == crate::domain::account_command::AccountCommandPhase::Waiting
                    && command.recovery != AccountRecovery::RelayReconciliation))
        })
        .filter_map(|command| {
            Some((
                command.account_key.clone()?,
                command.runtime_config_revision_id.clone()?,
                command.token_revision?,
            ))
        })
        .collect::<HashSet<_>>();
    // An upload already running when inventory was read may have finished while this
    // reconciliation ran; do not enqueue a duplicate upload from pre-completion inventory.
    busy.extend(running_before_inventory.iter().cloned());
    let terminal = commands
        .iter()
        .filter(|command| {
            command.command_type
                == crate::domain::account_command::AccountCommandType::EnsureDeployed
                && command.phase == crate::domain::account_command::AccountCommandPhase::Terminal
        })
        .filter_map(|command| {
            Some((
                command.account_key.clone()?,
                command.runtime_config_revision_id.clone()?,
                command.token_revision?,
            ))
        })
        .collect::<HashSet<_>>();
    let rollout_commands =
        desired_tee_rollout_commands(database, config, &rollout_eligible_registration_ids);
    let rollout_accounts = rollout_commands
        .as_ref()
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|payload| payload.local_account_id().map(str::to_owned))
        .collect::<HashSet<_>>();
    let mut reconciliation_state = if running_before_inventory.is_empty() {
        ReconciliationState::Settled
    } else {
        ReconciliationState::Converging
    };
    let mut reconciliation_error = refresh_error;
    for row in lifecycle {
        // An assigned migration/recovery owns this account's upload; ordinary repair must not create a competing binding.
        if row
            .local
            .as_ref()
            .is_some_and(|local| rollout_accounts.contains(&local.local_account_id))
        {
            continue;
        }
        let lifecycle_key = row.lifecycle_key.clone();
        match reconcile_account(database, config, &busy, &terminal, row, now) {
            Ok(ReconciliationState::Settled) => {}
            Ok(ReconciliationState::Converging) => {
                reconciliation_state = ReconciliationState::Converging;
            }
            Err(error) => {
                tracing::warn!(%error, lifecycle_key = %lifecycle_key, "account reconciliation failed");
                reconciliation_state = ReconciliationState::Converging;
                if reconciliation_error.is_none() {
                    reconciliation_error = Some(error);
                }
            }
        }
    }
    match rollout_commands {
        Ok(payloads) => {
            for payload in payloads {
                let aggregate = payload
                    .local_account_id()
                    .or_else(|| payload.credential_registration_id())
                    .unwrap_or("unknown")
                    .to_string();
                if let Err(error) =
                    enqueue(database, config, payload).map_err(command_enqueue_error)
                {
                    tracing::warn!(%error, aggregate = %aggregate, "TEE rollout reconciliation failed");
                    reconciliation_state = ReconciliationState::Converging;
                    if reconciliation_error.is_none() {
                        reconciliation_error = Some(error);
                    }
                }
            }
        }
        Err(error) => {
            reconciliation_state = ReconciliationState::Converging;
            if reconciliation_error.is_none() {
                reconciliation_error = Some(error);
            }
        }
    }
    if let Some(error) = reconciliation_error {
        return Err(error);
    }
    Ok(reconciliation_state)
}

fn reconcile_account(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    busy: &HashSet<(String, String, u64)>,
    terminal: &HashSet<(String, String, u64)>,
    row: PartnerLlmAccountLifecycleView,
    now: u64,
) -> PartnerClientResult<ReconciliationState> {
    let Some(local) = row.local else {
        return Ok(ReconciliationState::Settled);
    };
    let _guard = database
        .local_login_serial
        .lock()
        .map_err(|error| account_store_write_error(io::Error::other(error.to_string())))?;
    if local.refresh_owner == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
        && local
            .local_login
            .as_ref()
            .is_none_or(|source| !source.enabled || !source.status.is_reconcilable())
    {
        return Ok(ReconciliationState::Settled);
    }
    let command_identity = (
        local.account_key.clone(),
        local.runtime_config_revision_id.clone(),
        local.token_revision,
    );
    if local.desired_intent != crate::domain::oauth_account::LocalAccountIntent::Active
        || busy.contains(&command_identity)
    {
        return Ok(ReconciliationState::Settled);
    }
    if terminal.contains(&command_identity) {
        return Ok(ReconciliationState::Settled);
    }
    if row.remote.as_ref().is_some_and(|remote| {
        credential_registration_matches(&local, remote)
            && (!remote.worker_deployment_enabled
                || credential_authorization_blocks_upload(local.token_revision, remote)
                || local_target_is_superseded(&local, remote))
    }) {
        return Ok(ReconciliationState::Settled);
    }
    if row.maintenance_owner
        == crate::domain::partner_llm_account::PartnerAccountMaintenanceOwner::OtherClient
        && !local.takeover_pending
    {
        return Ok(ReconciliationState::Settled);
    }
    let mut accounts =
        OAuthAccountStore::load(database, config).map_err(account_store_read_error)?;
    let Some(mut current) = accounts
        .account(&local.account_key)
        .map_err(account_store_read_error)?
    else {
        return Ok(ReconciliationState::Settled);
    };
    if current.desired_intent != crate::domain::oauth_account::LocalAccountIntent::Active
        || current.local_account_id != local.local_account_id
        || current.runtime_config_revision != local.runtime_config_revision
        || current.runtime_config_revision_id != local.runtime_config_revision_id
        || current.token_revision != local.token_revision
    {
        return Ok(ReconciliationState::Settled);
    }
    let target_worker_name = match current.account_purpose {
        primerouter_core::account::AccountPurpose::Moderation => {
            current.target_worker_name.clone().or_else(|| {
                row.remote.as_ref().and_then(|remote| {
                    if remote.account_purpose
                        == primerouter_core::account::AccountPurpose::Moderation
                        && credential_registration_matches(&local, remote)
                        && remote.runtime_config_revision == current.runtime_config_revision
                        && !local.takeover_pending
                    {
                        remote
                            .worker_name
                            .clone()
                            .filter(|name| !name.trim().is_empty())
                    } else {
                        None
                    }
                })
            })
        }
        primerouter_core::account::AccountPurpose::Standard
            if current.target_worker_name.is_none() =>
        {
            None
        }
        primerouter_core::account::AccountPurpose::Standard => {
            tracing::warn!(
                account_key = %current.account_key,
                "standard account has an invalid persisted target Worker"
            );
            return Ok(ReconciliationState::Converging);
        }
        primerouter_core::account::AccountPurpose::Byok => {
            tracing::warn!(
                account_key = %current.account_key,
                "account has an unsupported persisted purpose"
            );
            return Ok(ReconciliationState::Converging);
        }
    };
    if current.account_purpose == primerouter_core::account::AccountPurpose::Moderation
        && current.target_worker_name != target_worker_name
        && target_worker_name.is_some()
    {
        accounts
            .set_target_worker_name(&current.account_key, target_worker_name.as_deref(), now)
            .map_err(account_store_write_error)?;
        current = accounts
            .account(&current.account_key)
            .map_err(account_store_read_error)?
            .ok_or_else(|| {
                account_store_read_error(io::Error::other(
                    "account missing after Worker affinity recovery",
                ))
            })?;
    }
    if current.account_purpose == primerouter_core::account::AccountPurpose::Moderation
        && target_worker_name.is_none()
    {
        return Ok(ReconciliationState::Converging);
    }
    if current.runtime_config_revision_action
        == crate::domain::oauth_account::RuntimeConfigRevisionAction::Takeover
    {
        let Some(remote) = row.remote.as_ref() else {
            return Ok(ReconciliationState::Settled);
        };
        if remote
            .partner_instance_id
            .eq_ignore_ascii_case(&config.client_instance_id)
            && remote.runtime_config_revision == current.runtime_config_revision
            && remote.runtime_config_revision_id == current.runtime_config_revision_id
            && remote.token_revision == current.token_revision
            && remote.binding_status == Some(PartnerCredentialBindingStatus::Loaded)
            && let (Some(binding_id), Some(generation)) = (
                remote.active_binding_id.as_deref(),
                remote.attested_worker_generation,
            )
        {
            accounts
                .mark_uploaded(
                    &current.account_key,
                    &current.secret_fingerprint,
                    &remote.credential_registration_id,
                    binding_id,
                    current.runtime_config_revision,
                    &current.runtime_config_revision_id,
                    generation,
                    now,
                )
                .map_err(account_store_write_error)?;
            return Ok(ReconciliationState::Settled);
        }
        if remote.runtime_config_revision.checked_add(1) != Some(current.runtime_config_revision)
            || remote.token_revision >= current.token_revision
        {
            return Ok(ReconciliationState::Settled);
        }
        // Retry the user's fenced takeover, never convert it into automatic rotation.
        drop(accounts);
        enqueue_ensure_deployed(
            database,
            config,
            current.account_key,
            target_worker_name.as_deref(),
            false,
            false,
            false,
        )
        .map_err(command_enqueue_error)?;
        return Ok(ReconciliationState::Converging);
    }
    if row.remote.is_none() && current.credential_registration_id.is_some() {
        accounts
            .recover_registration_if_current(
                &current.account_key,
                &current.secret_fingerprint,
                current.runtime_config_revision,
                &current.runtime_config_revision_id,
                CredentialImportRecovery::RecreateRegistration,
                now,
            )
            .map_err(account_store_write_error)?;
        let recovered = accounts
            .account(&current.account_key)
            .map_err(account_store_read_error)?
            .ok_or_else(|| {
                account_store_read_error(io::Error::other("recreated account missing"))
            })?;
        drop(accounts);
        enqueue_ensure_deployed(
            database,
            config,
            recovered.account_key,
            target_worker_name.as_deref(),
            false,
            false,
            false,
        )
        .map_err(command_enqueue_error)?;
        return Ok(ReconciliationState::Converging);
    }
    if let Some(remote) = row.remote.as_ref() {
        let same_registration = credential_registration_matches(&local, remote);
        let remote_revision = remote
            .pending_runtime_config_revision
            .unwrap_or(remote.runtime_config_revision);
        let remote_revision_id = remote
            .pending_runtime_config_revision_id
            .as_deref()
            .unwrap_or(&remote.runtime_config_revision_id);
        if same_registration
            && (remote_revision != current.runtime_config_revision
                || remote_revision_id != current.runtime_config_revision_id)
            && remote_revision.checked_add(1) != Some(current.runtime_config_revision)
        {
            let revision = accounts
                .recover_registration_if_current(
                    &current.account_key,
                    &current.secret_fingerprint,
                    current.runtime_config_revision,
                    &current.runtime_config_revision_id,
                    CredentialImportRecovery::RotateRemote {
                        credential_registration_id: remote.credential_registration_id.clone(),
                        current_runtime_config_revision: remote_revision,
                    },
                    now,
                )
                .map_err(account_store_write_error)?;
            let recovered = accounts
                .account(&current.account_key)
                .map_err(account_store_read_error)?
                .ok_or_else(|| {
                    account_store_read_error(io::Error::other("recovered account missing"))
                })?;
            debug_assert_eq!(revision, recovered.runtime_config_revision);
            drop(accounts);
            enqueue_ensure_deployed(
                database,
                config,
                recovered.account_key,
                target_worker_name.as_deref(),
                remote.account_purpose != recovered.account_purpose,
                false,
                false,
            )
            .map_err(command_enqueue_error)?;
            return Ok(ReconciliationState::Converging);
        }
    }
    let deployment = row
        .remote
        .as_ref()
        .map_or(DeploymentReconciliation::Upload, |remote| {
            deployment_reconciliation(&config.client_instance_id, &local, &current, remote)
        });
    match deployment {
        DeploymentReconciliation::Stable => Ok(ReconciliationState::Settled),
        DeploymentReconciliation::Observe => Ok(ReconciliationState::Converging),
        DeploymentReconciliation::Upload => {
            drop(accounts);
            let purpose_transition = row
                .remote
                .as_ref()
                .is_some_and(|remote| remote.account_purpose != local.account_purpose);
            enqueue_ensure_deployed(
                database,
                config,
                local.account_key,
                target_worker_name.as_deref(),
                purpose_transition,
                false,
                false,
            )
            .map_err(command_enqueue_error)?;
            Ok(ReconciliationState::Converging)
        }
    }
}

enum ExecutionOutcome {
    Completed,
    Superseded,
    RoutingCompleted(AccountRoutingResult),
}

fn complete_command(
    store: &AccountCommandStore,
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    claim_id: &str,
    command: AccountCommand,
) -> io::Result<()> {
    let outcome = execute_command(store, database, config, &command);
    let now = unix_now();
    let persisted = match outcome {
        Ok(ExecutionOutcome::Completed) => {
            store.mark_succeeded(&command.command_id, claim_id, now)?
        }
        Ok(ExecutionOutcome::RoutingCompleted(result)) => {
            store.mark_routing_succeeded(&command.command_id, claim_id, result, now)?
        }
        Ok(ExecutionOutcome::Superseded) => {
            store.mark_superseded(&command.command_id, claim_id, now)?
        }
        Err(error) => {
            let disposition = recovery_disposition(&command, &error);
            match disposition {
                RecoveryDisposition::Wait(recovery) => {
                    let next = (recovery == AccountRecovery::Timer)
                        .then(|| now.saturating_add(timer_delay(&command)));
                    store.mark_waiting(
                        &command.command_id,
                        claim_id,
                        recovery,
                        next,
                        &error,
                        now,
                    )?
                }
                RecoveryDisposition::Terminal(recovery) => {
                    store.mark_terminal(&command.command_id, claim_id, recovery, &error, now)?
                }
            }
        }
    };
    if !persisted {
        return Err(io::Error::other(
            "account command claim is no longer active",
        ));
    }
    publish_account_command_event(
        &config.user_id,
        crate::domain::partner_llm_account::PartnerAccountChange {
            account_purpose: command.payload.account_purpose(),
            local_account_id: command.payload.local_account_id().map(str::to_owned),
            account_key: command.account_key.clone(),
            credential_registration_id: command.credential_registration_id.clone(),
            ..Default::default()
        },
    );
    // Finishing a command is not evidence that its recovery condition changed.
    request_partner_reconciliation(&config.user_id);
    Ok(())
}

fn execute_command(
    store: &AccountCommandStore,
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    command: &AccountCommand,
) -> PartnerClientResult<ExecutionOutcome> {
    match &command.payload {
        AccountCommandPayload::EnsureDeployed {
            refresh_token,
            local_account_id,
            purpose_transition,
            expected_runtime_config_revision_id,
            expected_runtime_config_revision,
            expected_token_revision,
            expected_secret_fingerprint,
            expected_auth_mode,
            target_worker_name,
        } => {
            let inventory = load_partner_account_inventory(config)?;
            crate::infrastructure::account_deletion::reconcile_remote_account_deletions(
                database, config, &inventory,
            )?;
            let Some(account) = OAuthAccountStore::load(database, config)
                .map_err(account_store_read_error)?
                .account_by_id(local_account_id)
                .map_err(account_store_read_error)?
            else {
                return Ok(ExecutionOutcome::Superseded);
            };
            if account.desired_intent != crate::domain::oauth_account::LocalAccountIntent::Active
                || account.runtime_config_revision_id != *expected_runtime_config_revision_id
                || account.runtime_config_revision != *expected_runtime_config_revision
                || account.token_revision != *expected_token_revision
                || account.secret_fingerprint != *expected_secret_fingerprint
                || account.credential.auth_mode.as_deref().unwrap_or_default() != expected_auth_mode
                || account.target_worker_name.as_deref() != target_worker_name.as_deref()
            {
                return Ok(ExecutionOutcome::Superseded);
            }
            if let Some(registration_id) = account.credential_registration_id.as_deref()
                && let Some(remote) = inventory
                    .accounts
                    .into_iter()
                    .find(|remote| remote.credential_registration_id == registration_id)
            {
                if !remote.worker_deployment_enabled
                    || (!remote
                        .partner_instance_id
                        .eq_ignore_ascii_case(&config.client_instance_id)
                        && account.runtime_config_revision_action
                            != crate::domain::oauth_account::RuntimeConfigRevisionAction::Takeover)
                    || remote.runtime_config_revision > account.runtime_config_revision
                    || (remote.runtime_config_revision == account.runtime_config_revision
                        && remote.runtime_config_revision_id != account.runtime_config_revision_id)
                    || remote.token_revision > account.token_revision
                    || (!refresh_token
                        && remote.active_binding_id.is_some()
                        && credential_authorization_blocks_upload(account.token_revision, &remote))
                {
                    return Ok(ExecutionOutcome::Superseded);
                }
                if !*refresh_token
                    && remote_deployment_matches_target(
                        &config.client_instance_id,
                        &account,
                        &remote,
                    )
                    && let (Some(binding_id), Some(generation)) = (
                        remote.active_binding_id.as_deref(),
                        remote.attested_worker_generation,
                    )
                {
                    if account.account_purpose
                        != primerouter_core::account::AccountPurpose::Moderation
                        && let Some(public_route_enabled) =
                            account.credential.initial_public_route_enabled
                    {
                        ensure_initial_public_route_configuration(
                            store,
                            &remote.credential_registration_id,
                            public_route_enabled,
                            &account.credential.label,
                        )?;
                    }
                    match OAuthAccountStore::load(database, config)
                        .map_err(account_store_read_error)?
                        .mark_uploaded(
                            &account.account_key,
                            &account.secret_fingerprint,
                            &remote.credential_registration_id,
                            binding_id,
                            remote.runtime_config_revision,
                            &account.runtime_config_revision_id,
                            generation,
                            unix_now(),
                        )
                        .map_err(account_store_write_error)
                    {
                        Ok(()) => {}
                        Err(error)
                            if error.status()
                                == PartnerClientApiStatus::CredentialOperationSuperseded =>
                        {
                            return Ok(ExecutionOutcome::Superseded);
                        }
                        Err(error) => return Err(error),
                    }
                    enqueue_pending_configuration_after_deployment(
                        store,
                        database,
                        config,
                        local_account_id,
                    )?;
                    return Ok(ExecutionOutcome::Completed);
                }
            }
            tracing::info!(
                command_id = %command.command_id,
                revision_id = %account.runtime_config_revision_id,
                attempt = command.attempt_count,
                phase = crate::domain::account_command::ProvisioningPhase::Dispatch.as_str(),
                "partner credential upload"
            );
            match provision_partner_credential(
                database,
                config,
                account.credential.clone(),
                target_worker_name.as_deref(),
                *purpose_transition,
                *refresh_token,
            ) {
                Ok(_) => {}
                Err(error)
                    if error.status() == PartnerClientApiStatus::CredentialOperationSuperseded =>
                {
                    return Ok(ExecutionOutcome::Superseded);
                }
                Err(error)
                    if !refresh_token
                        && error.biz_code()
                            == codes::ATTESTED_WORKER_UPSTREAM_ACCESS_TOKEN_REFRESH_REQUIRED
                        && account.credential.refresh_owner
                            == primerouter_trust::PartnerCredentialRefreshOwner::Worker
                        && account.credential.has_refresh_token() =>
                {
                    // A rejected AT selects RT bootstrap, not reauthorization or
                    // another upload of the same rejected access token.
                    provision_partner_credential(
                        database,
                        config,
                        account.credential,
                        target_worker_name.as_deref(),
                        *purpose_transition,
                        true,
                    )?;
                }
                Err(error)
                    if error.biz_code()
                        == codes::ATTESTED_WORKER_PROVISION_ACCOUNT_KEY_MISMATCH
                        && account.credential.refresh_owner
                            == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient =>
                {
                    pause_local_login_account_changed(
                        database,
                        &config.user_id,
                        &account.account_key,
                    );
                    return Err(error);
                }
                Err(error) => return Err(error),
            }
            enqueue_pending_configuration_after_deployment(
                store,
                database,
                config,
                local_account_id,
            )?;
            Ok(ExecutionOutcome::Completed)
        }
        AccountCommandPayload::DeleteAccount {
            local_account_id,
            credential_registration_id,
            account_purpose,
            expected_runtime_config_revision_id,
            expected_runtime_config_revision,
            expected_token_revision,
            expected_secret_fingerprint,
        } => {
            let current = delete_command_is_current(
                database,
                config,
                local_account_id.as_deref(),
                credential_registration_id,
                *account_purpose,
                expected_runtime_config_revision_id.as_deref(),
                *expected_runtime_config_revision,
                *expected_token_revision,
                expected_secret_fingerprint.as_deref(),
            )?;
            if !current {
                return Ok(ExecutionOutcome::Superseded);
            }
            delete_partner_llm_account(config, credential_registration_id)?;
            let facts = crate::infrastructure::partner_llm_account::query_account_deletions(
                config,
                &[credential_registration_id.clone()],
            )?;
            crate::infrastructure::account_deletion::apply_deletion_facts(
                database, config, &facts,
            )?;
            Ok(ExecutionOutcome::Completed)
        }
        AccountCommandPayload::SyncConfiguration {
            credential_registration_id,
            account_purpose,
            desired_revision,
            fields,
            ..
        } => {
            let Some(intent) = store
                .account_configuration_intent(credential_registration_id, *desired_revision)
                .map_err(command_store_error)?
            else {
                return Ok(ExecutionOutcome::Superseded);
            };
            // The queue serializes this registration with deletion/deployment. Routing
            // updates do not upload credentials; Relay validates current ownership/purpose.
            if !store
                .configuration_is_current(&command.command_id)
                .map_err(command_store_error)?
            {
                return Ok(ExecutionOutcome::Superseded);
            }
            if fields.profile || fields.private_spaces {
                match ensure_routing_deployment_current(
                    database,
                    config,
                    credential_registration_id,
                    *account_purpose,
                ) {
                    Ok(()) => {}
                    Err(error)
                        if error.status()
                            == PartnerClientApiStatus::CredentialOperationSuperseded =>
                    {
                        return Ok(ExecutionOutcome::Superseded);
                    }
                    Err(error) => return Err(error),
                }
            }
            if *account_purpose == primerouter_core::account::AccountPurpose::Moderation
                && ((fields.routing && intent.routing_enabled)
                    || (fields.public_route && intent.public_route_enabled))
            {
                return Err(PartnerClientError::new(
                    PartnerClientApiStatus::AccountPurposeInvalid,
                    "moderation accounts cannot carry standard routing settings",
                ));
            }
            if fields.profile
                && let Some(display_name) = intent.account_display_name.as_deref()
            {
                match update_partner_llm_account_profile(
                    config,
                    credential_registration_id,
                    *account_purpose,
                    display_name,
                ) {
                    Ok(_) => {}
                    Err(error)
                        if error.status()
                            == PartnerClientApiStatus::CredentialOperationSuperseded =>
                    {
                        return Ok(ExecutionOutcome::Superseded);
                    }
                    Err(error) => return Err(error),
                }
            }
            if *account_purpose == primerouter_core::account::AccountPurpose::Moderation {
                return Ok(ExecutionOutcome::Completed);
            }
            let routing = if fields.routing || fields.public_route {
                match update_partner_llm_account_routing(
                    config,
                    credential_registration_id,
                    fields.routing.then_some(intent.routing_enabled),
                    fields.public_route.then_some(intent.public_route_enabled),
                ) {
                    Ok(remote) => Some(remote),
                    Err(error)
                        if error.status()
                            == PartnerClientApiStatus::CredentialOperationSuperseded =>
                    {
                        return Ok(ExecutionOutcome::Superseded);
                    }
                    Err(error) => return Err(error),
                }
            } else {
                None
            };
            if fields.private_spaces {
                match crate::infrastructure::partner_llm_account::update_partner_llm_account_private_spaces(
                    config, credential_registration_id, &intent.private_space_ids,
                ) {
                    Ok(_) => {}
                    Err(error)
                        if error.status() == PartnerClientApiStatus::CredentialOperationSuperseded =>
                    {
                        return Ok(ExecutionOutcome::Superseded);
                    }
                    Err(error) => return Err(error),
                }
            }
            Ok(match routing {
                Some(remote) => ExecutionOutcome::RoutingCompleted(AccountRoutingResult {
                    routing_policy_enabled: remote.routing_policy_enabled,
                    public_route_enabled: remote.public_route_enabled,
                    routing_minimum_online_seconds: remote.routing_minimum_online_seconds,
                    routing_disable_allowed_at: remote.routing_disable_allowed_at,
                    routing_effective: remote.routing_effective,
                }),
                None => ExecutionOutcome::Completed,
            })
        }
        AccountCommandPayload::TeeRollout {
            local_account_id,
            rollout_id,
            placement_id,
            credential_registration_id,
            expected_runtime_config_revision_id,
            expected_runtime_config_revision,
            expected_token_revision,
            expected_secret_fingerprint,
            expected_auth_mode,
            target_attested_worker_id,
            target_worker_generation,
        } => match execute_tee_rollout_command(
            database,
            config,
            local_account_id,
            rollout_id,
            placement_id,
            credential_registration_id,
            expected_runtime_config_revision_id,
            *expected_runtime_config_revision,
            *expected_token_revision,
            expected_secret_fingerprint,
            expected_auth_mode,
            target_attested_worker_id.as_deref(),
            *target_worker_generation,
        ) {
            Ok(()) => Ok(ExecutionOutcome::Completed),
            Err(error)
                if error.status() == PartnerClientApiStatus::CredentialOperationSuperseded =>
            {
                Ok(ExecutionOutcome::Superseded)
            }
            Err(error) => Err(error),
        },
    }
}

fn ensure_routing_deployment_current(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    credential_registration_id: &str,
    account_purpose: primerouter_core::account::AccountPurpose,
) -> PartnerClientResult<()> {
    let inventory = load_partner_account_inventory(config)?;
    let Some(remote) = inventory
        .accounts
        .into_iter()
        .find(|account| account.credential_registration_id == credential_registration_id)
    else {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::AccountRoutingDeploymentPending,
            "account settings will be applied after the current credential deployment",
        ));
    };
    if remote.account_purpose != account_purpose {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::AccountRoutingDeploymentPending,
            "account settings will be applied after the current credential deployment",
        ));
    }
    if !remote.worker_deployment_enabled
        || !remote
            .partner_instance_id
            .eq_ignore_ascii_case(&config.client_instance_id)
    {
        return Ok(());
    }
    let local = OAuthAccountStore::load(database, config)
        .map_err(account_store_read_error)?
        .views()
        .map_err(account_store_read_error)?
        .into_iter()
        .find(|account| {
            account.credential_registration_id.as_deref() == Some(credential_registration_id)
        });
    let ready = local.as_ref().is_none_or(|local| {
        local.desired_intent != crate::domain::oauth_account::LocalAccountIntent::Active
            || local_target_is_superseded(local, &remote)
            || (remote.runtime_config_revision == local.runtime_config_revision
                && remote.runtime_config_revision_id == local.runtime_config_revision_id
                && (local.account_purpose != primerouter_core::account::AccountPurpose::Moderation
                    || local
                        .target_worker_name
                        .as_deref()
                        .is_some_and(|target| Some(target) == remote.worker_name.as_deref()))
                && remote.binding_status == Some(PartnerCredentialBindingStatus::Loaded))
    });
    if ready {
        Ok(())
    } else {
        Err(PartnerClientError::new(
            PartnerClientApiStatus::AccountRoutingDeploymentPending,
            "account settings will be applied after the current credential deployment",
        ))
    }
}

#[allow(clippy::too_many_arguments)]
fn delete_command_is_current(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    local_account_id: Option<&str>,
    credential_registration_id: &str,
    account_purpose: primerouter_core::account::AccountPurpose,
    expected_runtime_config_revision_id: Option<&str>,
    expected_runtime_config_revision: Option<u64>,
    expected_token_revision: Option<u64>,
    expected_secret_fingerprint: Option<&str>,
) -> PartnerClientResult<bool> {
    let Some(local_account_id) = local_account_id else {
        let local_registration_exists = OAuthAccountStore::load(database, config)
            .map_err(account_store_read_error)?
            .views()
            .map_err(account_store_read_error)?
            .into_iter()
            .any(|account| {
                account.credential_registration_id.as_deref() == Some(credential_registration_id)
            });
        return Ok(!local_registration_exists
            && expected_runtime_config_revision_id.is_none()
            && expected_runtime_config_revision.is_none()
            && expected_token_revision.is_none()
            && expected_secret_fingerprint.is_none());
    };
    let account = OAuthAccountStore::load(database, config)
        .map_err(account_store_read_error)?
        .account_by_id(local_account_id)
        .map_err(account_store_read_error)?;
    let Some(account) = account else {
        return Ok(false);
    };
    Ok(
        account.desired_intent == crate::domain::oauth_account::LocalAccountIntent::DeleteRequested
            && account.credential_registration_id.as_deref() == Some(credential_registration_id)
            && account.account_purpose == account_purpose
            && Some(account.runtime_config_revision_id.as_str())
                == expected_runtime_config_revision_id
            && Some(account.runtime_config_revision) == expected_runtime_config_revision
            && Some(account.token_revision) == expected_token_revision
            && Some(account.secret_fingerprint.as_str()) == expected_secret_fingerprint,
    )
}

enum RecoveryDisposition {
    Wait(AccountRecovery),
    Terminal(AccountRecovery),
}

fn recovery_disposition(
    command: &AccountCommand,
    error: &PartnerClientError,
) -> RecoveryDisposition {
    let code = error.biz_code();
    if matches!(
        error.status(),
        PartnerClientApiStatus::LocalLoginMonitorUnavailable
            | PartnerClientApiStatus::LocalLoginUnavailable
            | PartnerClientApiStatus::LocalLoginReadFailed
    ) {
        return RecoveryDisposition::Wait(AccountRecovery::Timer);
    }
    if matches!(
        code,
        codes::PARTNER_CREDENTIAL_PROVISION_PERSIST_FAILED
            | codes::PARTNER_CREDENTIAL_PROVISION_EXPIRED
    ) {
        return RecoveryDisposition::Wait(AccountRecovery::Timer);
    }
    if code == codes::PARTNER_RUNTIME_SESSION_NOT_ACTIVE {
        return RecoveryDisposition::Wait(AccountRecovery::RuntimeSession);
    }
    if matches!(
        code,
        codes::NO_ACTIVE_ATTESTED_WORKER
            | codes::ATTESTED_WORKER_UNAVAILABLE
            | codes::ATTESTED_WORKER_TIMED_OUT
            | codes::ATTESTED_WORKER_CAPACITY_EXHAUSTED
            | codes::ATTESTED_WORKER_INCARNATION_STALE
            | codes::PARTNER_E2EE_SESSION_NOT_FOUND
            | codes::PARTNER_CREDENTIAL_FORWARDING_FAILED
            | codes::ATTESTED_WORKER_SELECTED_CREDENTIAL_UNAVAILABLE
            | codes::ATTESTED_WORKER_OAUTH_REFRESH_CONTROL_STREAM_FAILED
    ) {
        return RecoveryDisposition::Wait(AccountRecovery::WorkerOnline);
    }
    if matches!(
        code,
        codes::PARTNER_RUNTIME_CONFIG_REVISION_SUPERSEDED
            | codes::PARTNER_CREDENTIAL_REGISTRATION_ALREADY_EXISTS
            | codes::PARTNER_LLM_ACCOUNT_STATE_CONFLICT
            | codes::PARTNER_RUNTIME_CONFIG_REVISION_CONFLICT
            | codes::PARTNER_CREDENTIAL_REGISTRATION_DELETING
            | codes::PARTNER_CREDENTIAL_BINDING_MISMATCH
            | codes::PARTNER_CREDENTIAL_PROVISION_CONFLICT
            | codes::PARTNER_CLIENT_ACCOUNT_ROUTING_DEPLOYMENT_PENDING
            | codes::ATTESTED_WORKER_RUNTIME_CONFIG_REVISION_MISMATCH
            | codes::ATTESTED_WORKER_GENERATION_MISMATCH
            | codes::ATTESTED_WORKER_CREDENTIAL_BINDING_CONFLICT
            | codes::ATTESTED_WORKER_CREDENTIAL_PROVISION_STALE
            | codes::ATTESTED_WORKER_RUNTIME_CONFIG_REVISION_CONFLICT
            | codes::ATTESTED_WORKER_CREDENTIAL_TOKEN_PROVISION_STALE
            | codes::PARTNER_CLIENT_CREDENTIAL_REGISTRATION_MISSING_ON_RELAY
    ) {
        return RecoveryDisposition::Wait(AccountRecovery::RelayReconciliation);
    }
    if code == codes::PARTNER_CLIENT_TEE_TRUST_POLICY_DENIED {
        return RecoveryDisposition::Wait(AccountRecovery::PolicyChange);
    }
    if matches!(
        code,
        codes::PARTNER_API_KEY_REVOKED
            | codes::PARTNER_CLIENT_API_KEY_UNAUTHORIZED
            | codes::PARTNER_CLIENT_API_KEY_NOT_FOUND
            | codes::PARTNER_CLIENT_API_KEY_DISABLED
    ) {
        return RecoveryDisposition::Wait(AccountRecovery::PartnerAuthentication);
    }
    if matches!(
        code,
        codes::PARTNER_CLIENT_OAUTH_TOKEN_EXPIRED
            | codes::PARTNER_CLIENT_LOCAL_LOGIN_EXPIRED
            | codes::PARTNER_CLIENT_OAUTH_REFRESH_TOKEN_MISSING
            | codes::PARTNER_CREDENTIAL_REAUTHORIZATION_REQUIRED
            | codes::ATTESTED_WORKER_OAUTH_REFRESH_GRANT_INVALID
            | codes::ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_INVALID
            | codes::ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_EXPIRED
            | codes::ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_REVOKED
            | codes::ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_INVALIDATED
            | codes::ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_REUSED
            | codes::ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_REJECTED
            | codes::ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_MISSING
            | codes::ATTESTED_WORKER_PROVISION_ACCOUNT_KEY_MISMATCH
    ) {
        return RecoveryDisposition::Terminal(AccountRecovery::Reauthorize);
    }
    if code == codes::ATTESTED_WORKER_UPSTREAM_ACCESS_TOKEN_REFRESH_REQUIRED {
        return RecoveryDisposition::Wait(AccountRecovery::RelayReconciliation);
    }
    if matches!(
        code,
        codes::ATTESTED_WORKER_UPSTREAM_AUTH_FAILED
            | codes::ATTESTED_WORKER_UPSTREAM_CREDENTIAL_INVALID
            | codes::ATTESTED_WORKER_UPSTREAM_CREDENTIAL_EXPIRED
            | codes::ATTESTED_WORKER_UPSTREAM_CREDENTIAL_REVOKED
            | codes::ATTESTED_WORKER_UPSTREAM_CREDENTIAL_INVALIDATED
            | codes::ATTESTED_WORKER_UPSTREAM_API_KEY_AUTHENTICATION_DISABLED
    ) {
        let api_key = matches!(
            &command.payload,
            AccountCommandPayload::EnsureDeployed { expected_auth_mode, .. }
                if matches!(
                    primerouter_trust::PartnerCredentialAuthMode::from_wire_name(expected_auth_mode),
                    Some(
                        primerouter_trust::PartnerCredentialAuthMode::ApiKey
                            | primerouter_trust::PartnerCredentialAuthMode::CodexPat
                    )
                )
        );
        return RecoveryDisposition::Terminal(if api_key {
            AccountRecovery::ReplaceCredential
        } else {
            AccountRecovery::Reauthorize
        });
    }
    if matches!(
        code,
        codes::ATTESTED_WORKER_UPSTREAM_PAYMENT_REQUIRED
            | codes::ATTESTED_WORKER_UPSTREAM_WORKSPACE_DEACTIVATED
            | codes::ATTESTED_WORKER_UPSTREAM_TOS_VIOLATION
            | codes::ATTESTED_WORKER_OAUTH_REFRESH_ACCOUNT_ON_HOLD
            | codes::ATTESTED_WORKER_UPSTREAM_OAUTH_ORGANIZATION_NOT_ALLOWED
            | codes::ATTESTED_WORKER_UPSTREAM_CLAUDE_SUBSCRIPTION_ACCESS_DISABLED
            | codes::PARTNER_CLIENT_OAUTH_PROVIDER_ACCESS_RESTRICTED
    ) {
        return RecoveryDisposition::Terminal(AccountRecovery::OperatorIntervention);
    }
    if matches!(
        code,
        codes::ATTESTED_WORKER_OAUTH_REFRESH_SCOPE_INVALID
            | codes::PARTNER_CLIENT_RELAY_RESPONSE_JSON_INVALID
            | codes::PARTNER_CLIENT_RELAY_RESPONSE_PAYLOAD_INVALID
            | codes::PARTNER_CLIENT_RELAY_RESPONSE_ENVELOPE_INVALID
            | codes::PARTNER_CLIENT_RELAY_RESPONSE_DATA_MISSING
            | codes::ATTESTED_WORKER_PARTNER_ACCOUNT_TIER_MISSING
            | codes::ATTESTED_WORKER_UPSTREAM_USAGE_ENDPOINT_UNSUPPORTED
    ) {
        return RecoveryDisposition::Wait(AccountRecovery::ClientUpdate);
    }
    if matches!(
        error.status(),
        PartnerClientApiStatus::RelayHttpRequestTimedOut
            | PartnerClientApiStatus::RelayHttpRequestFailed
            | PartnerClientApiStatus::RelayHttpResponseBodyReadTimedOut
            | PartnerClientApiStatus::RelayHttpResponseBodyReadFailed
            | PartnerClientApiStatus::RelayHttpResponseStreamReadFailed
            | PartnerClientApiStatus::RelayGrpcTransportFailed
            | PartnerClientApiStatus::EgressPrimaryRequestFailed
            | PartnerClientApiStatus::EgressPrimaryStatusRejected
            | PartnerClientApiStatus::EgressPrimaryBodyReadFailed
            | PartnerClientApiStatus::EgressFallbackRequestFailed
            | PartnerClientApiStatus::EgressFallbackStatusRejected
            | PartnerClientApiStatus::EgressFallbackBodyReadFailed
    ) || matches!(
        code,
        codes::CLIENT_HTTP_RATE_LIMIT_EXCEEDED
            | codes::CLIENT_HTTP_CONCURRENCY_LIMIT_EXCEEDED
            | codes::SERVICE_UNAVAILABLE
            | codes::ATTESTED_WORKER_FINGERPRINT_BUNDLE_JSON_INVALID
            | codes::ATTESTED_WORKER_PARTNER_COORDINATOR_CONNECT_FAILED
            | codes::ATTESTED_WORKER_PARTNER_COORDINATOR_REQUEST_FAILED
            | codes::PARTNER_ACCOUNT_MINIMUM_ONLINE_PERIOD_ACTIVE
            | codes::ATTESTED_WORKER_UPSTREAM_SERVER_OVERLOADED
            | codes::ATTESTED_WORKER_UPSTREAM_SERVER_FAILED
            | codes::ATTESTED_WORKER_UPSTREAM_RATE_LIMITED
            | codes::ATTESTED_WORKER_UPSTREAM_CONCURRENCY_LIMITED
            | codes::ATTESTED_WORKER_UPSTREAM_QUOTA_EXCEEDED
            | codes::ATTESTED_WORKER_ROUTE_MONITOR_TIMED_OUT
            | codes::ATTESTED_WORKER_PROXY_UNAVAILABLE
            | codes::TRANSPORT_OPERATION_TIMED_OUT
            | codes::TRANSPORT_TCP_CONNECT_FAILED
            | codes::TRANSPORT_TLS_HANDSHAKE_FAILED
            | codes::TRANSPORT_FINGERPRINT_TLS_HANDSHAKE_FAILED
            | codes::TRANSPORT_HTTP_REQUEST_SEND_FAILED
            | codes::TRANSPORT_HTTP_RESPONSE_BODY_READ_FAILED
            | codes::TRANSPORT_HTTP_RESPONSE_STREAM_READ_FAILED
            | codes::TRANSPORT_HTTP1_HANDSHAKE_FAILED
            | codes::TRANSPORT_HTTP1_REQUEST_SEND_FAILED
            | codes::TRANSPORT_HTTP2_HANDSHAKE_FAILED
            | codes::TRANSPORT_HTTP2_REQUEST_SEND_FAILED
            | codes::TRANSPORT_HYPER_RESPONSE_BODY_READ_FAILED
            | codes::TRANSPORT_TLS_HANDSHAKE_TIMED_OUT
            | codes::TRANSPORT_HTTP1_HANDSHAKE_TIMED_OUT
            | codes::TRANSPORT_HTTP1_REQUEST_TIMED_OUT
            | codes::TRANSPORT_HTTP2_HANDSHAKE_TIMED_OUT
            | codes::TRANSPORT_HTTP2_REQUEST_TIMED_OUT
            | codes::TRANSPORT_FINGERPRINT_TCP_CONNECT_TIMED_OUT
            | codes::TRANSPORT_FINGERPRINT_TLS_HANDSHAKE_TIMED_OUT
            | codes::PARTNER_UPSTREAM_AGENT_NOT_CONNECTED
            | codes::PARTNER_UPSTREAM_AGENT_ON_DIFFERENT_RELAY_INSTANCE
            | codes::PARTNER_UPSTREAM_AGENT_REPLACED
            | codes::RELAY_INSTANCE_NOT_ACTIVE
            | codes::RELAY_GRPC_AUTH_SERVICE_UNAVAILABLE
    ) {
        return RecoveryDisposition::Wait(AccountRecovery::Timer);
    }
    RecoveryDisposition::Terminal(AccountRecovery::OperatorIntervention)
}

fn timer_delay(command: &AccountCommand) -> u64 {
    let exponent = command.attempt_count.saturating_sub(1).min(10);
    let base = 5_u64
        .saturating_mul(1_u64 << exponent)
        .min(MAX_TIMER_BACKOFF_SECONDS);
    let mut hasher = DefaultHasher::new();
    command.command_id.hash(&mut hasher);
    command.attempt_count.hash(&mut hasher);
    (base.saturating_mul(75 + (hasher.finish() % 51)) / 100).min(MAX_TIMER_BACKOFF_SECONDS)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeploymentReconciliation {
    Stable,
    Observe,
    Upload,
}

fn deployment_reconciliation(
    current_partner_instance_id: &str,
    local_view: &crate::domain::oauth_account::OAuthAccountView,
    local: &StoredOAuthAccount,
    remote: &crate::domain::partner_llm_account::PartnerLlmAccountResponse,
) -> DeploymentReconciliation {
    if !binding_needs_upload(current_partner_instance_id, local_view, remote) {
        return DeploymentReconciliation::Stable;
    }
    let exact_accepted_binding = local.deployment_accepted
        && local.credential_registration_id.as_deref()
            == Some(remote.credential_registration_id.as_str())
        && local.runtime_config_revision == remote.runtime_config_revision
        && local.runtime_config_revision_id == remote.runtime_config_revision_id
        && local.token_revision == remote.token_revision
        && local.active_binding_id.is_some()
        && local.active_binding_id.as_deref() == remote.active_binding_id.as_deref()
        && local.attested_worker_generation.is_some()
        && local.attested_worker_generation == remote.attested_worker_generation;
    if exact_accepted_binding
        && remote.binding_status == Some(PartnerCredentialBindingStatus::Pending)
    {
        DeploymentReconciliation::Observe
    } else {
        DeploymentReconciliation::Upload
    }
}

fn command_store(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
) -> io::Result<AccountCommandStore> {
    AccountCommandStore::new(database.clone(), &config.user_id)
}

fn command_store_error(error: io::Error) -> PartnerClientError {
    PartnerClientError::new(
        PartnerClientApiStatus::AccountCommandStoreInitializationFailed,
        error.to_string(),
    )
    .with_source(error)
}

fn command_enqueue_error(error: io::Error) -> PartnerClientError {
    PartnerClientError::new(
        PartnerClientApiStatus::AccountCommandReconciliationEnqueueFailed,
        error.to_string(),
    )
    .with_source(error)
}

fn account_store_read_error(error: io::Error) -> PartnerClientError {
    PartnerClientError::new(
        PartnerClientApiStatus::LocalAccountStoreReadFailed,
        error.to_string(),
    )
    .with_source(error)
}

fn account_store_write_error(error: io::Error) -> PartnerClientError {
    embedded_partner_client_error(&error).unwrap_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::LocalAccountStoreWriteFailed,
            error.to_string(),
        )
        .with_source(error)
    })
}

fn executor_control(
    database: PartnerDatabase,
    config: PartnerClientContext,
) -> (Arc<ExecutorControl>, bool) {
    let controls = EXECUTORS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut controls = controls
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(control) = controls.get(&config.user_id) {
        return (control.clone(), false);
    }
    let control = Arc::new(ExecutorControl {
        config: RwLock::new(config.clone()),
        database,
        wake: Notify::new(),
        reconciliation_requested: AtomicBool::new(false),
        worker_inventory_changed: AtomicBool::new(false),
        relay_recovery_wake: Mutex::new(RelayReconciliationWake::None),
        stop: watch::channel(false).0,
        shutdown_complete: watch::channel(false).0,
    });
    controls.insert(config.user_id, control.clone());
    (control, true)
}

fn apply_relay_recovery_wake(
    store: &AccountCommandStore,
    wake: &RelayReconciliationWake,
    now: u64,
) -> io::Result<()> {
    match wake {
        RelayReconciliationWake::None => Ok(()),
        RelayReconciliationWake::All => {
            store.wake_recovery(AccountRecovery::RelayReconciliation, now)?;
            Ok(())
        }
        RelayReconciliationWake::Registrations(ids) => {
            let ids = ids.iter().cloned().collect::<Vec<_>>();
            store.wake_relay_reconciliation_for_registrations(&ids, now)?;
            Ok(())
        }
    }
}

fn remote_deployment_matches_target(
    client_instance_id: &str,
    account: &StoredOAuthAccount,
    remote: &crate::domain::partner_llm_account::PartnerLlmAccountResponse,
) -> bool {
    remote.registration_status
        == crate::domain::partner_llm_account::PartnerAccountRegistrationState::Active
        && remote.worker_deployment_enabled
        && remote
            .partner_instance_id
            .eq_ignore_ascii_case(client_instance_id)
        && remote.account_purpose == account.account_purpose
        && remote.runtime_config_revision == account.runtime_config_revision
        && remote.runtime_config_revision_id == account.runtime_config_revision_id
        && remote.token_revision == account.token_revision
        && remote
            .configured_egress_source
            .is_none_or(|source| account.credential.egress_source == Some(source))
        && remote.binding_status == Some(PartnerCredentialBindingStatus::Loaded)
        && remote.worker_runtime_status
            == Some(
                crate::domain::partner_llm_account::PartnerLlmAccountWorkerRuntimeStatus::Online,
            )
        && remote.worker_credential_status
            == crate::domain::partner_llm_account::PartnerLlmAccountWorkerCredentialStatus::Loaded
        && (account.account_purpose != primerouter_core::account::AccountPurpose::Moderation
            || account
                .target_worker_name
                .as_deref()
                .is_some_and(|target| Some(target) == remote.worker_name.as_deref()))
}

fn ensure_initial_public_route_configuration(
    store: &AccountCommandStore,
    credential_registration_id: &str,
    public_route_enabled: bool,
    label: &str,
) -> PartnerClientResult<()> {
    if !store
        .account_configuration_intent_exists(credential_registration_id)
        .map_err(command_enqueue_error)?
    {
        store
            .enqueue_account_configuration_intent(
                credential_registration_id,
                primerouter_core::account::AccountPurpose::Standard,
                false,
                public_route_enabled,
                label,
                &[],
                Some(false),
                Some(public_route_enabled),
                Some(label),
                Some(&[]),
                unix_now(),
            )
            .map_err(command_enqueue_error)?;
    }
    Ok(())
}

fn enqueue_pending_configuration_after_deployment(
    store: &AccountCommandStore,
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    local_account_id: &str,
) -> PartnerClientResult<()> {
    if let Some(uploaded) = OAuthAccountStore::load(database, config)
        .map_err(account_store_read_error)?
        .account_by_id(local_account_id)
        .map_err(account_store_read_error)?
        && let Some(registration_id) = uploaded.credential_registration_id
        && store
            .enqueue_pending_account_configuration(
                &registration_id,
                uploaded.account_purpose,
                unix_now(),
            )
            .map_err(command_store_error)?
            .is_some()
    {
        publish_account_command_event(
            &config.user_id,
            crate::domain::partner_llm_account::PartnerAccountChange {
                account_purpose: Some(uploaded.account_purpose),
                local_account_id: Some(local_account_id.to_string()),
                credential_registration_id: Some(registration_id),
                ..Default::default()
            },
        );
    }
    Ok(())
}

fn executor_for_user(user_id: &str) -> Option<Arc<ExecutorControl>> {
    EXECUTORS.get().and_then(|controls| {
        controls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(user_id)
            .cloned()
    })
}

fn pause_local_login_account_changed(database: &PartnerDatabase, user_id: &str, account_key: &str) {
    use crate::ports::local_login::LocalLoginRepository;
    let Ok(bindings) = database.bindings(user_id) else {
        return;
    };
    for mut binding in bindings {
        if binding.account_key != account_key || !binding.enabled {
            continue;
        }
        binding.enabled = false;
        binding.upload_pending = false;
        binding.status = crate::domain::local_login::LocalLoginBindingStatus::AccountChanged;
        let _ = database.save(user_id, &binding);
    }
}

fn unix_now() -> u64 {
    crate::infrastructure::trust::util::unix_now()
}

static EXECUTORS: OnceLock<Mutex<HashMap<String, Arc<ExecutorControl>>>> = OnceLock::new();
