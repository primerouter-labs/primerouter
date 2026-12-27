use crate::domain::client_config::ClientStorageConfig;
use crate::domain::client_instance::{UserClientInstance, UserClientInstanceKind};
use crate::infrastructure::data_paths::default_client_data_dir;
use std::{fs, io, io::Write, path::Path};

pub(crate) fn data_directory(
    _storage: &ClientStorageConfig,
    data_dir: Option<&Path>,
) -> io::Result<std::path::PathBuf> {
    match data_dir {
        Some(path) => Ok(path.to_path_buf()),
        None => default_client_data_dir(),
    }
}

pub(crate) fn load(
    storage: &ClientStorageConfig,
    data_dir: Option<&Path>,
    desktop: bool,
    bind_addr: &str,
) -> io::Result<UserClientInstance> {
    let directory = data_directory(storage, data_dir)?;
    fs::create_dir_all(&directory)?;
    let path = directory.join("user-client-instance.json");
    let os = match std::env::consts::OS {
        "macos" => "macOS",
        "windows" => "Windows",
        "linux" => "Linux",
        _ => "Unknown",
    };
    let candidate = UserClientInstance {
        capabilities: Vec::new(),
        id: uuid::Uuid::now_v7().to_string(),
        name: format!(
            "{} ({}, {})",
            whoami::devicename(),
            if desktop { "Desktop" } else { "Client" },
            bind_addr.rsplit(':').next().unwrap_or_default()
        ),
        os: os.to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        kind: if desktop {
            UserClientInstanceKind::Desktop
        } else {
            UserClientInstanceKind::Gateway
        },
    };
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(&path) {
        Ok(mut file) => {
            file.write_all(&serde_json::to_vec_pretty(&candidate)?)?;
            file.sync_all()?;
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    // Concurrent startup may observe the winner's file before its write completes.
    let mut last_error = None;
    for _ in 0..20 {
        match fs::read(&path).and_then(|data| {
            serde_json::from_slice::<UserClientInstance>(&data).map_err(io::Error::other)
        }) {
            Ok(mut identity) => {
                uuid::Uuid::parse_str(&identity.id).map_err(io::Error::other)?;
                identity.capabilities = candidate.capabilities;
                identity.os = candidate.os;
                identity.version = candidate.version;
                identity.kind = candidate.kind;
                return Ok(identity);
            }
            Err(error) => {
                last_error = Some(error);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
    Err(last_error.unwrap_or_else(|| io::Error::other("Client identity is unavailable")))
}
