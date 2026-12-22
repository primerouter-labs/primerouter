//! Native entry points: no browser JavaScript, database or HTTP server required.
use primerouter_maintenance::{Product, text};
use tauri::AppHandle;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

fn locale() -> String {
    sys_locale::get_locale().unwrap_or_else(|| "en".into())
}

pub fn confirm_reset(app: &AppHandle, product: Product) {
    confirm_reset_inner(app, product, None);
}

fn reset_error(
    app: &AppHandle,
    product: Product,
    message: String,
    return_to_failure: Option<String>,
) {
    let handle = app.clone();
    app.dialog()
        .message(message)
        .title(product.name())
        .kind(MessageDialogKind::Error)
        .show(move |_| {
            if let Some(message) = return_to_failure {
                startup_failure(&handle, product, message);
            }
        });
}

fn confirm_reset_inner(app: &AppHandle, product: Product, return_to_failure: Option<String>) {
    let locale = locale();
    let labels = text::labels(&locale);
    if let Err(error) = primerouter_maintenance::planned_paths(product) {
        reset_error(
            app,
            product,
            format!("{}\n{error}", labels.failed),
            return_to_failure,
        );
        return;
    }
    let handle = app.clone();
    app.dialog()
        .message(labels.warning)
        .title(product.name())
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            labels.reset.into(),
            labels.cancel.into(),
        ))
        .show(move |confirmed| {
            if !confirmed {
                if let Some(message) = return_to_failure {
                    startup_failure(&handle, product, message);
                }
                return;
            }
            match primerouter_maintenance::schedule_reset(product, product.confirmation(), &locale)
            {
                Ok(()) => handle.exit(0), // helper waits for the whole process, not just server shutdown
                Err(error) => reset_error(
                    &handle,
                    product,
                    format!("{}\n{error}", text::labels(&locale).failed),
                    return_to_failure,
                ),
            }
        });
}

pub fn startup_failure(app: &AppHandle, product: Product, message: impl Into<String>) {
    let labels = text::labels(&locale());
    let handle = app.clone();
    let message = message.into();
    app.dialog()
        .message(message.clone())
        .title(product.name())
        .kind(MessageDialogKind::Error)
        .buttons(MessageDialogButtons::OkCancelCustom(
            labels.reset.into(),
            labels.quit.into(),
        ))
        .show(move |reset| {
            if reset {
                confirm_reset_inner(&handle, product, Some(message));
            } else {
                handle.exit(1);
            }
        });
}

pub fn dispatch(product: Product, context: tauri::Context<tauri::Wry>) -> bool {
    let Some(outcome) = primerouter_maintenance::dispatch(product) else {
        return false;
    };
    if !outcome.scheduled {
        show_outcome(product, context, &outcome.message, outcome.failed);
    }
    true
}

pub fn show_outcome(
    product: Product,
    context: tauri::Context<tauri::Wry>,
    message: &str,
    failed: bool,
) {
    tracing::error!("{message}");
    let message = message.to_string();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let handle = app.handle().clone();
            app.dialog()
                .message(message.clone())
                .title(product.name())
                .kind(if failed {
                    MessageDialogKind::Error
                } else {
                    MessageDialogKind::Info
                })
                .show(move |_| handle.exit(if failed { 1 } else { 0 }));
            Ok(())
        })
        .build(context);
    match app {
        Ok(app) => app.run(|_, _| {}),
        Err(error) => tracing::error!(%error, "Native recovery diagnostic could not open"),
    }
}
