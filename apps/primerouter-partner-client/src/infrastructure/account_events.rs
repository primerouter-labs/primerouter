use std::collections::HashMap;
use std::sync::{Condvar, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use primerouter_transport::error::TransportResult;
use primerouter_transport::http::sse::{BlockingSseRequest, stream_blocking_sse_events};
use sha2::{Digest, Sha256};

use crate::application::events::{
    clear_partner_llm_account_event_history, publish_partner_llm_account_event,
    remove_partner_llm_account_event_bus,
};
use crate::domain::partner_context::PartnerClientContext;
use crate::domain::upstream_agent::PartnerInstanceAccess;

const RECONNECT_INITIAL_DELAY: Duration = Duration::from_secs(2);
const RECONNECT_MAX_DELAY: Duration = Duration::from_secs(30);

pub(crate) fn start(config: PartnerClientContext) {
    let listener_key = listener_key(&config);
    let Some(generation) = activate_generation(&config.user_id, listener_key) else {
        return;
    };
    let standard_config = config.clone();
    thread::spawn(move || listen(standard_config, generation, false));
    thread::spawn(move || {
        let mut retry_delay = RECONNECT_INITIAL_DELAY;
        while generation_is_active(generation) {
            if !wait_while_instance_disabled(&config, generation) {
                return;
            }
            match crate::infrastructure::partner_llm_account::check_moderation_account_provisioning(
                &config,
            ) {
                Ok(true) => {
                    listen(config, generation, true);
                    return;
                }
                Ok(false) => return,
                Err(error) => {
                    if !generation_is_active(generation) {
                        return;
                    }
                    if error.error_code()
                        == crate::domain::upstream_agent::remote_error_codes::PARTNER_CLIENT_INSTANCE_DISABLED
                    {
                        if !wait_interruptible(generation, RECONNECT_MAX_DELAY) {
                            return;
                        }
                        continue;
                    }
                    if crate::infrastructure::upstream_agent::is_terminal_agent_error(&error) {
                        tracing::warn!(
                            %error,
                            "partner moderation event subscription stopped on authentication error"
                        );
                        crate::infrastructure::upstream_agent::mark_partner_instance_unauthorized(
                            &config,
                            error.to_string(),
                        );
                        return;
                    }
                    tracing::warn!(
                        %error,
                        "partner moderation event subscription check failed; retrying"
                    );
                    if !wait_interruptible(generation, retry_delay) {
                        return;
                    }
                    retry_delay = retry_delay.saturating_mul(2).min(RECONNECT_MAX_DELAY);
                }
            }
        }
    });
}

fn listen(config: PartnerClientContext, generation: u64, moderation: bool) {
    let mut reconnect_delay = RECONNECT_INITIAL_DELAY;
    while generation_is_active(generation) {
        if !wait_while_instance_disabled(&config, generation) {
            break;
        }
        crate::infrastructure::coordination::request_partner_reconciliation(&config.user_id);
        let healthy_stream = match stream_once(&config, generation, moderation) {
            Ok(()) if generation_is_active(generation) => {
                tracing::info!("partner account event stream ended; reconnecting");
                true
            }
            Err(error) if generation_is_active(generation) => {
                tracing::warn!(%error, "partner account event stream disconnected");
                false
            }
            _ => break,
        };
        if healthy_stream {
            reconnect_delay = RECONNECT_INITIAL_DELAY;
        }
        if !wait_interruptible(generation, reconnect_delay) {
            break;
        }
        if !healthy_stream {
            reconnect_delay = reconnect_delay.saturating_mul(2).min(RECONNECT_MAX_DELAY);
        }
    }
}

pub(crate) fn wake() {
    {
        let mut state = listener_state()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.wake_seq = state.wake_seq.wrapping_add(1);
    }
    listener_condvar().notify_all();
}

pub(crate) fn stop(user_id: &str) {
    {
        let mut state = listener_state()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.active.remove(user_id);
        state.wake_seq = state.wake_seq.wrapping_add(1);
    }
    listener_condvar().notify_all();
    remove_partner_llm_account_event_bus(user_id);
}

#[derive(Debug, Default)]
struct ListenerRegistry {
    active: HashMap<String, (String, u64)>,
    next_generation: u64,
    wake_seq: u64,
}

fn listener_state() -> &'static Mutex<ListenerRegistry> {
    static STATE: OnceLock<Mutex<ListenerRegistry>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(ListenerRegistry::default()))
}

fn listener_condvar() -> &'static Condvar {
    static CONDVAR: OnceLock<Condvar> = OnceLock::new();
    CONDVAR.get_or_init(Condvar::new)
}

fn wait_interruptible(generation: u64, duration: Duration) -> bool {
    let state = listener_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let observed_seq = state.wake_seq;
    let (state, _) = listener_condvar()
        .wait_timeout_while(state, duration, |state| {
            state.wake_seq == observed_seq
                && state
                    .active
                    .values()
                    .any(|(_, active)| *active == generation)
        })
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state
        .active
        .values()
        .any(|(_, active)| *active == generation)
}

fn wait_while_instance_disabled(config: &PartnerClientContext, generation: u64) -> bool {
    loop {
        let observed_seq = {
            let state = listener_state()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !state
                .active
                .values()
                .any(|(_, active)| *active == generation)
            {
                return false;
            }
            state.wake_seq
        };
        let access =
            *crate::infrastructure::upstream_agent::partner_instance_access(config).borrow();
        if !matches!(
            access,
            PartnerInstanceAccess::Disabled | PartnerInstanceAccess::Unauthorized
        ) {
            return true;
        }
        let state = listener_state()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = listener_condvar()
            .wait_while(state, |state| {
                state.wake_seq == observed_seq
                    && state
                        .active
                        .values()
                        .any(|(_, active)| *active == generation)
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !state
            .active
            .values()
            .any(|(_, active)| *active == generation)
        {
            return false;
        }
    }
}

fn activate_generation(user_id: &str, listener_key: String) -> Option<u64> {
    let generation = {
        let mut state = listener_state()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state
            .active
            .get(user_id)
            .is_some_and(|(active_key, _)| active_key == &listener_key)
        {
            return None;
        }
        state.next_generation = state.next_generation.saturating_add(1);
        let generation = state.next_generation;
        state
            .active
            .insert(user_id.to_string(), (listener_key, generation));
        state.wake_seq = state.wake_seq.wrapping_add(1);
        generation
    };
    listener_condvar().notify_all();
    clear_partner_llm_account_event_history(user_id);
    Some(generation)
}

fn generation_is_active(generation: u64) -> bool {
    listener_state()
        .lock()
        .map(|state| {
            state
                .active
                .values()
                .any(|(_, active)| *active == generation)
        })
        .unwrap_or(false)
}

fn listener_key(config: &PartnerClientContext) -> String {
    let api_key_fingerprint = Sha256::digest(config.partner_api_key.as_bytes());
    [
        config.relay_service_url.trim(),
        config.user_id.trim(),
        config.client_instance_id.trim(),
        &format!("{api_key_fingerprint:x}"),
    ]
    .join("\u{1f}")
}

fn stream_once(
    config: &PartnerClientContext,
    generation: u64,
    moderation: bool,
) -> TransportResult<()> {
    let url = format!(
        "{}{}",
        config.relay_service_url.trim_end_matches('/'),
        if moderation {
            "/partner-moderation-accounts?stream=true"
        } else {
            "/partner-llm-account-events/stream"
        }
    );
    let key = config.partner_api_key.trim();
    let request = BlockingSseRequest::get(url)
        .header("Accept", "text/event-stream")?
        .header("Partner-Api-Key", key)?
        .header(
            "x-primerouter-tee-profile",
            config.attestation_verifier.tee_profile().as_wire_name(),
        )?;
    let mut last_reconciliation_key = None;
    stream_blocking_sse_events(
        request,
        || {
            generation_is_active(generation)
                && !matches!(
                    *crate::infrastructure::upstream_agent::partner_instance_access(config)
                        .borrow(),
                    PartnerInstanceAccess::Disabled | PartnerInstanceAccess::Unauthorized
                )
        },
        |data| {
            handle_event(config, data, &mut last_reconciliation_key);
            Ok(())
        },
    )
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum AccountEventStreamStatus {
    Connected,
}

impl AccountEventStreamStatus {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "connected" => Some(Self::Connected),
            _ => None,
        }
    }
}

fn handle_event(
    config: &PartnerClientContext,
    data: &str,
    last_reconciliation_key: &mut Option<String>,
) {
    let payload = serde_json::from_str::<serde_json::Value>(data).ok();
    let connected = payload
        .as_ref()
        .and_then(|value| value.get("status"))
        .and_then(|value| value.as_str())
        .and_then(AccountEventStreamStatus::parse)
        == Some(AccountEventStreamStatus::Connected);
    if connected {
        crate::application::events::publish_relay_account_sync_required(&config.user_id);
        crate::infrastructure::coordination::request_partner_reconciliation(&config.user_id);
        return;
    }
    let event = match publish_partner_llm_account_event(&config.user_id, data) {
        Ok(event) => event,
        Err(error) => {
            tracing::warn!(%error, "partner account event payload rejected");
            return;
        }
    };
    let credential_inventory_changed = event.event_type
        == crate::application::events::PartnerAccountEventType::CredentialInventoryChanged;
    let worker_generation_changed = credential_inventory_changed
        && event.error_code.as_deref()
            == Some(
                crate::domain::upstream_agent::remote_error_codes::PARTNER_LLM_CREDENTIAL_INVENTORY_WORKER_GENERATION_CHANGED,
            );
    if !credential_inventory_changed {
        return;
    }
    let reconciliation_key = event.event_id;
    if last_reconciliation_key.as_deref() == Some(reconciliation_key.as_str()) {
        return;
    }
    *last_reconciliation_key = Some(reconciliation_key);
    if worker_generation_changed {
        crate::infrastructure::coordination::request_worker_recovery_reconciliation(
            &config.user_id,
        );
    } else {
        let registration_id = Some(event.account_id.as_str()).filter(|id| !id.trim().is_empty());
        crate::infrastructure::coordination::request_relay_inventory_reconciliation(
            &config.user_id,
            registration_id,
        );
    }
}
