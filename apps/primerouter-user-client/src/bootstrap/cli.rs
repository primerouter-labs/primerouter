//! User client CLI composition.

use crate::bootstrap::config::ClientNetwork;
use crate::bootstrap::runtime::run;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::interface::cli::{ClientCliCommand, parse_command, print_help};

pub fn run_from_args() -> UserClientResult<()> {
    run_from_args_with_network(|| Ok(ClientNetwork::production()))
}

pub fn run_from_args_with_network(
    load_network: impl FnOnce() -> std::io::Result<ClientNetwork>,
) -> UserClientResult<()> {
    match parse_command(std::env::args().skip(1))? {
        ClientCliCommand::Serve => run(load_network().map_err(|error| {
            UserClientError::new(UserClientApiStatus::GatewayConfigLoadFailed, error.to_string())
                .with_source(error)
        })?),
        ClientCliCommand::Help => {
            print_help();
            Ok(())
        }
    }
}
