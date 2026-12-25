use crate::{
    application::local_login::LocalLoginUseCases,
    bootstrap::config::PartnerRuntimeConfig,
    infrastructure::{
        database::PartnerDatabase,
        local_login::monitor::{LoginFileWatcher, LoginMonitorSignals},
    },
};
use std::{
    io,
    path::PathBuf,
    sync::{Arc, Weak, atomic::Ordering},
    time::{Duration, SystemTime},
};
use tokio::time::{Instant, MissedTickBehavior};

const LOCAL_RECHECK_INTERVAL: Duration = Duration::from_secs(60);
const WAKE_JUMP_THRESHOLD: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct LocalLoginMonitorHandle {
    pub(crate) signals: Arc<LoginMonitorSignals>,
}

impl LocalLoginMonitorHandle {
    pub fn request_check(&self) {
        self.signals.local.notify_one();
    }

    pub fn request_wake_check(&self) {
        self.signals.wake_renewal.store(true, Ordering::Release);
        self.signals.local.notify_one();
    }
}

pub(crate) async fn check_users(
    database: &PartnerDatabase,
    config: &PartnerRuntimeConfig,
    service: Arc<LocalLoginUseCases>,
) -> io::Result<bool> {
    let mut retry = false;
    for user in database.active_partner_users().await? {
        let context = config.for_user(&user.context);
        let service = service.clone();
        retry |= tokio::task::spawn_blocking(move || service.check_local(&context))
            .await
            .map_err(io::Error::other)?
            .map_err(io::Error::other)?;
    }
    Ok(retry)
}

pub(crate) fn start(
    database: PartnerDatabase,
    config: PartnerRuntimeConfig,
    service: Weak<LocalLoginUseCases>,
    watch_files: Box<dyn Fn() -> Vec<PathBuf> + Send>,
    signals: Arc<LoginMonitorSignals>,
) {
    let renewal_database = database.clone();
    let renewal_config = config.clone();
    let renewal_service = service.clone();
    let renewal_signals = signals.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(LOCAL_RECHECK_INTERVAL);
        interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = interval.tick() => {}
                _ = renewal_signals.renewal.notified() => {}
            }
            let Some(service) = renewal_service.upgrade() else {
                break;
            };
            let Ok(users) = renewal_database.active_partner_users().await else {
                continue;
            };
            for user in users {
                let context = renewal_config.for_user(&user.context);
                let service = service.clone();
                let _ = tokio::task::spawn_blocking(move || service.renew_expiring(&context)).await;
            }
        }
    });
    let local_database = database.clone();
    let local_config = config.clone();
    let local_service = service.clone();
    let local_signals = signals.clone();
    tokio::spawn(async move {
        let mut watcher = LoginFileWatcher::new(watch_files, local_signals.clone()).ok();
        if watcher.is_none() {
            tracing::warn!("Local login filesystem events unavailable; periodic checks are active");
        }
        let mut periodic = tokio::time::interval(LOCAL_RECHECK_INTERVAL);
        periodic.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut pulse = tokio::time::interval(Duration::from_secs(2));
        pulse.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut last_wall = SystemTime::now();
        let mut last_mono = std::time::Instant::now();
        let mut retry_at = None;
        loop {
            let select_wall = SystemTime::now();
            let mut inspect = true;
            tokio::select! {
                _ = local_signals.local.notified() => {
                    // A bounded debounce lets atomic credential/config writes settle.
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    let _ = tokio::time::timeout(Duration::ZERO, local_signals.local.notified()).await;
                }
                _ = periodic.tick() => {}
                _ = pulse.tick() => {
                    inspect = retry_at.is_some_and(|at| Instant::now() >= at);
                }
            }
            let now_wall = SystemTime::now();
            let now_mono = std::time::Instant::now();
            let select_wall_delta = now_wall.duration_since(select_wall).unwrap_or_default();
            let tick_wall_delta = now_wall.duration_since(last_wall).unwrap_or_default();
            let tick_mono_delta = now_mono.saturating_duration_since(last_mono);
            last_wall = now_wall;
            last_mono = now_mono;
            let wall_vs_mono_jump = tick_wall_delta.saturating_sub(tick_mono_delta);
            let woke_from_sleep = wall_vs_mono_jump >= WAKE_JUMP_THRESHOLD
                || select_wall_delta >= WAKE_JUMP_THRESHOLD;
            let resumed = select_wall_delta > Duration::from_secs(5)
                || wall_vs_mono_jump > Duration::from_secs(5);
            let explicit_wake = local_signals.wake_renewal.swap(false, Ordering::AcqRel);
            if woke_from_sleep || resumed || explicit_wake {
                inspect = true;
            }
            let Some(service) = local_service.upgrade() else {
                break;
            };
            if !inspect {
                continue;
            }
            if let Some(watcher) = watcher.as_mut() {
                watcher.refresh();
            }
            retry_at = match check_users(&local_database, &local_config, service).await {
                Ok(true) | Err(_) => Some(Instant::now() + Duration::from_secs(1)),
                Ok(false) => None,
            };
            if woke_from_sleep || explicit_wake {
                local_signals.renewal.notify_one();
            }
        }
    });
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(10));
        interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut last_observation = Instant::now();
        loop {
            let observe_custody = tokio::select! {
                _ = signals.remote.notified() => false,
                _ = interval.tick() => last_observation.elapsed() >= Duration::from_secs(60),
            };
            if observe_custody {
                last_observation = Instant::now();
            }
            let Some(service) = service.upgrade() else {
                break;
            };
            let Ok(users) = database.active_partner_users().await else {
                continue;
            };
            for user in users {
                let context = config.for_user(&user.context);
                let service = service.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    service.reconcile_remote(&context, observe_custody)
                })
                .await;
            }
        }
    });
}
