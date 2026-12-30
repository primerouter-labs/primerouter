pub mod error;
pub mod recovery;
mod shutdown;
pub mod updates;
pub use shutdown::DesktopShutdown;

pub const MAIN_WINDOW_LABEL: &str = "main";

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum TrayMenuItemId {
    Show,
    Quit,
}

impl TrayMenuItemId {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Show => "show",
            Self::Quit => "quit",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "show" => Some(Self::Show),
            "quit" => Some(Self::Quit),
            _ => None,
        }
    }
}

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use tauri::{LogicalSize, Manager, PhysicalPosition, WebviewWindow, WindowEvent};

#[derive(Clone, Serialize, Deserialize)]
struct Placement {
    width: f64,
    height: f64,
    x: i32,
    y: i32,
    maximized: bool,
}

struct WindowStore {
    path: PathBuf,
    placement: Mutex<Placement>,
    wake: mpsc::SyncSender<()>,
    persistence: Mutex<()>,
}

impl WindowStore {
    fn capture(&self, window: &WebviewWindow) {
        if window.is_minimized().unwrap_or(true) || window.is_fullscreen().unwrap_or(true) {
            return;
        }
        let Ok(maximized) = window.is_maximized() else {
            return;
        };
        // Native window queries may dispatch to the UI thread. Never hold the
        // placement lock across them or across filesystem writes.
        let geometry = if !maximized {
            match (
                window.inner_size(),
                window.outer_position(),
                window.scale_factor(),
            ) {
                (Ok(size), Ok(position), Ok(scale)) => {
                    Some((size.to_logical::<f64>(scale), position))
                }
                _ => None,
            }
        } else {
            None
        };
        let mut placement = self
            .placement
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        placement.maximized = maximized;
        if let Some((size, position)) = geometry
            && size.width > 0.0
            && size.height > 0.0
        {
            placement.width = size.width;
            placement.height = size.height;
            placement.x = position.x;
            placement.y = position.y;
        }
    }

    fn persist(&self) {
        let _writer = self
            .persistence
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let placement = self
            .placement
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            let temporary = self.path.with_extension("tmp");
            fs::write(&temporary, serde_json::to_vec(&placement)?)?;
            fs::rename(temporary, &self.path)?;
            Ok(())
        })();
        if let Err(error) = result {
            tracing::warn!(%error, "PrimeRouter could not save window placement");
        }
    }
}

/// Restore a visible placement, then persist geometry independently of Client databases.
pub fn restore_window(window: &WebviewWindow, data_dir: &Path) -> tauri::Result<()> {
    let path = data_dir.join("window-state.json");
    let saved = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Placement>(&bytes).ok())
        .filter(|value| {
            value.width.is_finite()
                && value.height.is_finite()
                && value.width > 0.0
                && value.height > 0.0
        });
    let monitors = window.available_monitors()?;
    let monitor = saved
        .as_ref()
        .and_then(|value| {
            monitors.iter().find(|monitor| {
                let area = monitor.work_area();
                let x = i64::from(value.x);
                let y = i64::from(value.y);
                x >= i64::from(area.position.x)
                    && y >= i64::from(area.position.y)
                    && x < i64::from(area.position.x) + i64::from(area.size.width)
                    && y < i64::from(area.position.y) + i64::from(area.size.height)
            })
        })
        .cloned()
        .or(window.primary_monitor()?)
        .or_else(|| monitors.first().cloned());
    let mut placement = saved.clone().unwrap_or(Placement {
        width: 1200.0,
        height: 800.0,
        x: 0,
        y: 0,
        maximized: false,
    });
    if let Some(monitor) = monitor {
        let area = monitor.work_area();
        let scale = monitor.scale_factor();
        let available_width = (f64::from(area.size.width) / scale - 32.0).max(320.0);
        let available_height = (f64::from(area.size.height) / scale - 80.0).max(240.0);
        let minimum_width = 1024.0_f64.min(available_width);
        let minimum_height = 680.0_f64.min(available_height);
        placement.width = placement.width.clamp(minimum_width, available_width);
        placement.height = placement.height.clamp(minimum_height, available_height);
        let right = i64::from(area.position.x)
            + (f64::from(area.size.width) - (placement.width + 16.0) * scale).max(0.0) as i64;
        let bottom = i64::from(area.position.y)
            + (f64::from(area.size.height) - (placement.height + 48.0) * scale).max(0.0) as i64;
        placement.x = saved
            .as_ref()
            .map_or((i64::from(area.position.x) + right) / 2, |value| {
                i64::from(value.x)
            })
            .clamp(i64::from(area.position.x), right) as i32;
        placement.y = saved
            .as_ref()
            .map_or((i64::from(area.position.y) + bottom) / 2, |value| {
                i64::from(value.y)
            })
            .clamp(i64::from(area.position.y), bottom) as i32;
        window.set_min_size(Some(LogicalSize::new(minimum_width, minimum_height)))?;
        window.set_size(LogicalSize::new(placement.width, placement.height))?;
        window.set_position(PhysicalPosition::new(placement.x, placement.y))?;
    } else {
        window.set_size(LogicalSize::new(placement.width, placement.height))?;
        window.center()?;
    }
    if placement.maximized {
        window.maximize()?;
    }
    let (sender, receiver) = mpsc::sync_channel::<()>(1);
    let store = Arc::new(WindowStore {
        path,
        placement: Mutex::new(placement),
        wake: sender,
        persistence: Mutex::new(()),
    });
    window.app_handle().manage(Arc::clone(&store));
    let writer = Arc::downgrade(&store);
    std::thread::spawn(move || {
        while receiver.recv().is_ok() {
            while receiver.recv_timeout(Duration::from_millis(350)).is_ok() {}
            let Some(writer) = writer.upgrade() else {
                break;
            };
            writer.persist();
        }
    });
    let tracked_window = window.clone();
    window.on_window_event(move |event| {
        if matches!(
            event,
            WindowEvent::Moved(_)
                | WindowEvent::Resized(_)
                | WindowEvent::ScaleFactorChanged { .. }
                | WindowEvent::Focused(false)
                | WindowEvent::CloseRequested { .. }
        ) {
            store.capture(&tracked_window);
            let _ = store.wake.try_send(());
        }
    });
    Ok(())
}

pub fn save_window(window: &WebviewWindow) {
    if let Some(store) = window.app_handle().try_state::<Arc<WindowStore>>() {
        store.capture(window);
        let _ = store.wake.try_send(());
    }
}

/// Flush captured geometry during background cleanup; never query native UI here.
pub fn flush_window_state(app: &tauri::AppHandle) {
    if let Some(store) = app.try_state::<Arc<WindowStore>>() {
        store.persist();
    }
}
