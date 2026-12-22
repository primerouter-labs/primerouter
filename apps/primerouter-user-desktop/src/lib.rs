mod application;
mod bootstrap;
mod domain;
mod infrastructure;
mod interface;
mod ports;

use primerouter_user_client::bootstrap::start_desktop_server;

pub type ServerStarter = fn(
    &std::path::Path,
) -> Result<
    primerouter_user_client::bootstrap::DesktopUserClientServer,
    primerouter_desktop_shell::error::DesktopShellError,
>;

pub fn run() {
    run_with_server(starter);
}

fn starter(
    path: &std::path::Path,
) -> Result<
    primerouter_user_client::bootstrap::DesktopUserClientServer,
    primerouter_desktop_shell::error::DesktopShellError,
> {
    start_desktop_server(path)
        .map_err(primerouter_desktop_shell::error::DesktopShellError::startup_typed)
}

pub fn run_with_server(start_server: ServerStarter) {
    if primerouter_update::run_internal_update_mode(primerouter_update::Product::UserClient) {
        return;
    }
    use primerouter_maintenance::Product;
    let context = bootstrap::context();
    if primerouter_desktop_shell::recovery::dispatch(Product::User, context) {
        return;
    }

    bootstrap::run(start_server);
}
