use crate::domain::network_health::ClientNetworkHealth;
use crate::domain::partner_context::PartnerClientContext;
use crate::ports::network_health::ClientNetworkProbe;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub struct HttpClientNetworkProbe;
type Snapshots = HashMap<String, (Instant, ClientNetworkHealth)>;
static SNAPSHOTS: OnceLock<Mutex<Snapshots>> = OnceLock::new();
fn snapshots() -> &'static Mutex<Snapshots> {
    SNAPSHOTS.get_or_init(|| Mutex::new(HashMap::new()))
}
static REFRESH: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
pub(crate) const OBSERVATION_INTERVAL: Duration = Duration::from_secs(180);

#[async_trait::async_trait]
impl ClientNetworkProbe for HttpClientNetworkProbe {
    fn snapshot(&self, context: &PartnerClientContext) -> Option<ClientNetworkHealth> {
        snapshot(context)
    }
    async fn refresh(&self, context: &PartnerClientContext) -> ClientNetworkHealth {
        refresh(context, true).await
    }
}

pub(crate) fn snapshot(context: &PartnerClientContext) -> Option<ClientNetworkHealth> {
    let mut value = snapshots()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&context.user_id)
        .map(|(_, value)| value.clone())?;
    let (status, error) = super::upstream_agent::partner_control_stream_status(context);
    value.control_stream_status = status.wire_name().to_string();
    value.control_stream_error = error;
    Some(value)
}

pub(crate) fn clear_user(user_id: &str) {
    snapshots()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(user_id);
}

pub(crate) fn refresh_if_due(context: &PartnerClientContext) {
    let due = snapshots()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&context.user_id)
        .is_none_or(|(at, _)| at.elapsed() >= OBSERVATION_INTERVAL);
    if due
        && REFRESH
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .try_lock()
            .is_ok()
    {
        let context = context.clone();
        tokio::spawn(async move {
            refresh(&context, false).await;
        });
    }
}

pub(crate) async fn refresh(context: &PartnerClientContext, force: bool) -> ClientNetworkHealth {
    refresh_with_observation(context, force, None).await
}

pub(crate) fn observe_initial(
    context: &PartnerClientContext,
    observation: primerouter_core::egress::EgressObservation,
) {
    let changed = snapshot(context)
        .and_then(|value| value.egress)
        .is_none_or(|old| old.ip != observation.ip);
    let context = context.clone();
    tokio::spawn(async move {
        refresh_with_observation(&context, changed, Some(observation)).await;
    });
}

async fn refresh_with_observation(
    context: &PartnerClientContext,
    force: bool,
    observation: Option<primerouter_core::egress::EgressObservation>,
) -> ClientNetworkHealth {
    let requested = Instant::now();
    let _guard = REFRESH
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    {
        let cache = snapshots().lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, value)) = cache.get(&context.user_id)
            && (*at >= requested || (!force && at.elapsed() < OBSERVATION_INTERVAL))
        {
            return value.clone();
        }
    }
    let quality = tokio::task::spawn_blocking(super::proxy_probe::check_direct_quality);
    let egress = async {
        if let Some(value) = observation {
            Ok(value)
        } else {
            super::egress::observe_direct().await
        }
    };
    let (egress, quality) = tokio::join!(egress, quality);
    let (targets, targets_error) = match quality {
        Ok(Ok(items)) => (items, None),
        Ok(Err(error)) => (Vec::new(), Some(error.to_string())),
        Err(error) => (Vec::new(), Some(error.to_string())),
    };
    let (egress, egress_error) = match egress {
        Ok(value) => (Some(value), None),
        Err(error) => (
            snapshot(context).and_then(|previous| previous.egress),
            Some(error.to_string()),
        ),
    };
    let (control_status, control_error) =
        super::upstream_agent::partner_control_stream_status(context);
    let value = ClientNetworkHealth {
        egress,
        egress_error,
        targets,
        targets_error,
        control_stream_status: control_status.wire_name().to_string(),
        control_stream_error: control_error,
        checked_at_unix_millis: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64,
    };
    let mut cache = snapshots().lock().unwrap_or_else(|e| e.into_inner());
    cache.insert(context.user_id.clone(), (Instant::now(), value.clone()));
    if cache.len() > 64
        && let Some(oldest) = cache
            .iter()
            .min_by_key(|(_, (at, _))| *at)
            .map(|(owner, _)| owner.clone())
    {
        cache.remove(&oldest);
    }
    value
}
