use crate::domain::client_config::{ClientStorageConfig, ClientStorageDriver};
use sha2::{Digest, Sha256};
use std::{io, path::Path, path::PathBuf};

pub(crate) fn sqlite_database_url(path: &Path) -> io::Result<String> {
    let path = path.to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "SQLite path must be valid UTF-8",
        )
    })?;
    // An opaque URL keeps Windows drive letters out of the URL authority.
    let encoded = percent_encoding::utf8_percent_encode(path, percent_encoding::NON_ALPHANUMERIC);
    Ok(format!("sqlite:{encoded}?mode=rwc"))
}

pub(crate) fn default_client_data_dir() -> io::Result<PathBuf> {
    primerouter_maintenance::data_root(primerouter_maintenance::Product::User)
}

pub(crate) fn default_client_database_path() -> io::Result<PathBuf> {
    Ok(default_client_data_dir()?.join("user-client.sqlite3"))
}

pub(crate) fn responses_state_path(
    storage: &ClientStorageConfig,
    data_dir: Option<&Path>,
) -> io::Result<PathBuf> {
    let directory = crate::infrastructure::client_instance::data_directory(storage, data_dir)?;
    let identity = match storage.driver {
        ClientStorageDriver::Sqlite => storage
            .database_url
            .parse::<sqlx::sqlite::SqliteConnectOptions>()
            .map_err(io::Error::other)?
            .get_filename()
            .to_string_lossy()
            .into_owned(),
        ClientStorageDriver::Mysql => {
            let url = url::Url::parse(&storage.database_url).map_err(io::Error::other)?;
            format!(
                "{}:{}{}",
                url.host_str().unwrap_or_default(),
                url.port().unwrap_or(3306),
                url.path()
            )
        }
    };
    let digest = format!("{:x}", Sha256::digest(identity.as_bytes()));
    Ok(directory
        .join("responses-state")
        .join(format!("responses-{}.json", &digest[..16])))
}
