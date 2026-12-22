use serde::{Deserialize, Serialize};
use std::{fs, io, io::Write, path::Path};

#[derive(Serialize, Deserialize)]
struct InstallationIdentity {
    id: String,
}

pub(crate) fn load(path: &Path) -> io::Result<String> {
    if path.exists() {
        return read_identity(path);
    }
    let identity = InstallationIdentity {
        id: uuid::Uuid::now_v7().to_string(),
    };
    validate_id(&identity.id)?;
    if let Some(directory) = path.parent().filter(|path| !path.as_os_str().is_empty()) {
        fs::create_dir_all(directory)?;
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(path) {
        Ok(mut file) => {
            file.write_all(&serde_json::to_vec_pretty(&identity).map_err(io::Error::other)?)?;
            file.sync_all()?;
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    read_identity(path)
}

fn read_identity(path: &Path) -> io::Result<String> {
    let mut last_error = None;
    // A concurrent first launch can observe the newly created file before its write completes.
    for _ in 0..20 {
        match fs::read(path).and_then(|bytes| {
            serde_json::from_slice::<InstallationIdentity>(&bytes).map_err(io::Error::other)
        }) {
            Ok(identity) => {
                validate_id(&identity.id)?;
                return Ok(identity.id);
            }
            Err(error) => last_error = Some(error),
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Err(last_error
        .unwrap_or_else(|| io::Error::other("Partner installation identity is unavailable")))
}

fn validate_id(id: &str) -> io::Result<()> {
    if id.is_empty() || id.len() > 128 || id.trim() != id || id.chars().any(char::is_control) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid Partner installation identity",
        ));
    }
    Ok(())
}
