mod application;
mod bootstrap;
mod domain;
mod infrastructure;
mod interface;
mod ports;

use primerouter_partner_client::bootstrap::desktop_config_from_data_dir;

pub type ConfigLoader =
    fn(
        &std::path::Path,
    ) -> std::io::Result<primerouter_partner_client::bootstrap::PartnerBootstrapConfig>;

pub fn run() {
    run_with_config(desktop_config_from_data_dir);
}

pub fn run_with_config(load_config: ConfigLoader) {
    if primerouter_update::run_internal_update_mode(primerouter_update::Product::PartnerClient) {
        return;
    }
    use primerouter_maintenance::Product;
    let context = bootstrap::context();
    if primerouter_desktop_shell::recovery::dispatch(Product::Partner, context) {
        return;
    }
    if let Some(status) = bootstrap::background_mode() {
        std::process::exit(status);
    }

    bootstrap::run(load_config);
}
