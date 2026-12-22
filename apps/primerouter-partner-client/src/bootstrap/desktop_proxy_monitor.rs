use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Notify;

use crate::application::account::{DesktopProxyReconcileState, PartnerAccountUseCases};

const ACTIVE_RECHECK_INTERVAL: Duration = Duration::from_secs(2);
const IDLE_RECHECK_INTERVAL: Duration = Duration::from_secs(30);

pub(super) async fn start(accounts: &Arc<PartnerAccountUseCases>, wake: Arc<Notify>) {
    // Restore persisted routes before any account background runtime can start.
    let mut state = reconcile(accounts.clone()).await;
    let accounts = Arc::downgrade(accounts);
    tokio::spawn(async move {
        loop {
            let delay = match state {
                DesktopProxyReconcileState::Active | DesktopProxyReconcileState::Failed => {
                    ACTIVE_RECHECK_INTERVAL
                }
                DesktopProxyReconcileState::Idle => IDLE_RECHECK_INTERVAL,
            };
            tokio::select! {
                () = tokio::time::sleep(delay) => {}
                () = wake.notified() => {}
            }
            let Some(accounts) = accounts.upgrade() else {
                break;
            };
            state = reconcile(accounts).await;
        }
    });
}

async fn reconcile(accounts: Arc<PartnerAccountUseCases>) -> DesktopProxyReconcileState {
    match tokio::task::spawn_blocking(move || accounts.reconcile_desktop_proxies_for_monitor())
        .await
    {
        Ok(state) => state,
        Err(_) => {
            tracing::warn!("Desktop proxy monitor task failed; periodic retry remains active");
            DesktopProxyReconcileState::Failed
        }
    }
}
