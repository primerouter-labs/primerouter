use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};

pub fn load() -> AttestedWorkerResult<Option<String>> {
    match std::env::var("PRIMEROUTER_ATTESTED_WORKER_API_KEY_FD") {
        Ok(value) => from_fd(&value).map(Some),
        Err(std::env::VarError::NotPresent) => {
            Ok(std::env::var("PRIMEROUTER_ATTESTED_WORKER_API_KEY")
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty()))
        }
        Err(error) => Err(key_error(error)),
    }
}

#[cfg(unix)]
fn from_fd(value: &str) -> AttestedWorkerResult<String> {
    use std::io::Read;
    use std::os::fd::{FromRawFd, RawFd};

    let fd = value.parse::<RawFd>().map_err(key_error)?;
    unsafe extern "C" {
        fn fcntl(fd: std::os::raw::c_int, command: std::os::raw::c_int, ...)
        -> std::os::raw::c_int;
    }
    // F_GETFD is 1 on Unix. Confirm validity before constructing an owned File;
    // FromRawFd requires a live descriptor and transfers its close responsibility.
    if unsafe { fcntl(fd, 1) } == -1 {
        return Err(key_error(std::io::Error::last_os_error()));
    }
    // SAFETY: this live descriptor is transferred by the launcher to config loading.
    let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
    let mut key = String::new();
    file.read_to_string(&mut key).map_err(key_error)?;
    Ok(key)
}

#[cfg(not(unix))]
fn from_fd(_: &str) -> AttestedWorkerResult<String> {
    Err(key_error(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "API key descriptors require Unix",
    )))
}

fn key_error(error: impl std::error::Error + Send + Sync + 'static) -> AttestedWorkerError {
    AttestedWorkerError::runtime(
        AttestedWorkerRuntimeStatus::ConfigWorkerApiKeyMissing,
        "read Worker API key",
        error,
    )
}
