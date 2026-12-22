use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;
use tauri::AppHandle;

/// Keep the event loop alive while cleanup runs, with a finite exit budget.
#[derive(Default)]
pub struct DesktopShutdown {
    started: AtomicBool,
    complete: Arc<AtomicBool>,
}

impl DesktopShutdown {
    pub fn is_complete(&self) -> bool {
        self.complete.load(Ordering::Acquire)
    }

    pub fn start(&self, app: AppHandle, code: i32, cleanup: impl FnOnce() + Send + 'static) {
        if self.started.swap(true, Ordering::AcqRel) {
            return;
        }
        let complete = self.complete.clone();
        let fallback_app = app.clone();
        let fallback_complete = complete.clone();
        let result = std::thread::Builder::new()
            .name("desktop-shutdown".into())
            .spawn(move || {
                let (sender, receiver) = mpsc::sync_channel(1);
                let _ = std::thread::Builder::new()
                    .name("desktop-cleanup".into())
                    .spawn(move || {
                        cleanup();
                        let _ = sender.send(());
                    });
                if let Err(error) = receiver.recv_timeout(Duration::from_secs(10)) {
                    tracing::warn!(%error, "PrimeRouter desktop cleanup did not finish");
                }
                complete.store(true, Ordering::Release);
                app.exit(code);
            });
        if let Err(error) = result {
            tracing::warn!(%error, "PrimeRouter could not start desktop cleanup");
            fallback_complete.store(true, Ordering::Release);
            fallback_app.exit(code);
        }
    }
}
