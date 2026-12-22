//! Native-shell exit handoff for the shared update core. No download or install engine.
use std::sync::Arc;
use tauri::Runtime;

/// Use the ordinary ExitRequested/cleanup lifecycle after the core has handed
/// the verified package to its independent platform installer.
pub fn register<R: Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder.plugin(
        tauri::plugin::Builder::<R>::new("primerouter-update-exit")
            .setup(|app, _| {
                let app = app.clone();
                primerouter_update::register_exit_handler(Arc::new(move || app.exit(0)));
                Ok(())
            })
            .build(),
    )
}
