//! User client CLI adapter.

use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) enum ClientCliCommand {
    Serve,
    Help,
}

pub(crate) fn parse_command<I, S>(args: I) -> UserClientResult<ClientCliCommand>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let args = args.into_iter().map(Into::into).collect::<Vec<_>>();
    let Some(command) = args.first().map(String::as_str) else {
        return Ok(ClientCliCommand::Serve);
    };
    match command {
        "serve" => Ok(ClientCliCommand::Serve),
        "help" | "--help" | "-h" => Ok(ClientCliCommand::Help),
        other => Err(UserClientError::new(
            UserClientApiStatus::CliCommandUnsupported,
            format!("unknown primerouter-user-client command: {other}"),
        )),
    }
}

pub(crate) fn print_help() {
    println!(
        "Usage: primerouter-user-client [serve|help]\n\
         Commands:\n\
           serve                         Start the local gateway\n\
           help, --help, -h              Print command help\n\
           maintenance reset-local-data  Offline recovery; prints scope and requires explicit --confirm\n\
         Storage: PRIMEROUTER_USER_DATABASE_URL (sqlite: or mysql://; default local SQLite)"
    );
}
