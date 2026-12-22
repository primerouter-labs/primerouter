use super::{Error, ErrorCode, Result, at, private_permissions};
use crate::domain::tool_config::render::{self, codex_history::SHARED_PROVIDER};
use serde_json::Value;
use sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

struct Rewrite {
    path: PathBuf,
    backup: PathBuf,
    replacement: NamedTempFile,
    original: fs::Metadata,
}

fn io_error(path: &Path, error: io::Error) -> Error {
    at(ErrorCode::Io, path).with_source(error)
}

fn private_directory(path: &Path) -> Result<()> {
    fs::create_dir_all(path).map_err(|error| io_error(path, error))?;
    private_permissions(path, true)
}

fn collect(directory: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    if !directory.exists() {
        return Ok(());
    }
    if fs::symlink_metadata(directory)
        .map_err(|error| io_error(directory, error))?
        .is_symlink()
    {
        return Err(at(ErrorCode::Symlink, directory));
    }
    for entry in fs::read_dir(directory).map_err(|error| io_error(directory, error))? {
        let entry = entry.map_err(|error| io_error(directory, error))?;
        let path = entry.path();
        let kind = entry.file_type().map_err(|error| io_error(&path, error))?;
        if kind.is_dir() {
            collect(&path, files)?;
        } else if kind.is_file()
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(".jsonl") || name.ends_with(".jsonl.zst"))
        {
            files.push(path);
        }
    }
    Ok(())
}

fn prepare(
    home: &Path,
    backup: &Path,
    path: PathBuf,
    sources: &BTreeSet<String>,
) -> Result<Option<Rewrite>> {
    let file = File::open(&path).map_err(|error| io_error(&path, error))?;
    let original = file.metadata().map_err(|error| io_error(&path, error))?;
    let compressed = path.extension().is_some_and(|extension| extension == "zst");
    let input: Box<dyn Read> = if compressed {
        Box::new(zstd::stream::read::Decoder::new(file).map_err(|error| io_error(&path, error))?)
    } else {
        Box::new(file)
    };
    let mut reader = BufReader::new(input);
    let mut header = Vec::new();
    reader
        .read_until(b'\n', &mut header)
        .map_err(|error| io_error(&path, error))?;
    if header.is_empty() {
        return Ok(None);
    }
    let Ok(mut event) = serde_json::from_slice::<Value>(&header) else {
        return Ok(None);
    };
    if event["type"].as_str() != Some("session_meta") {
        return Ok(None);
    }
    let Some(provider) = event["payload"]["model_provider"].as_str() else {
        return Ok(None);
    };
    if !sources.contains(provider) {
        return Ok(None);
    }
    event["payload"]["model_provider"] = Value::String(SHARED_PROVIDER.into());
    let renamed = serde_json::to_vec(&event)
        .map_err(|error| at(ErrorCode::InvalidConfig, &path).with_source(error))?;
    let mut replacement =
        NamedTempFile::new_in(path.parent().ok_or_else(|| at(ErrorCode::Io, &path))?)
            .map_err(|error| io_error(&path, error))?;
    let write = |out: &mut dyn Write| -> io::Result<()> {
        out.write_all(&renamed)?;
        if header.ends_with(b"\r\n") {
            out.write_all(b"\r\n")?;
        } else if header.ends_with(b"\n") {
            out.write_all(b"\n")?;
        }
        Ok(())
    };
    if compressed {
        let mut out = zstd::stream::write::Encoder::new(replacement.as_file_mut(), 0)
            .map_err(|error| io_error(&path, error))?;
        write(&mut out)
            .and_then(|()| io::copy(&mut reader, &mut out).map(|_| ()))
            .map_err(|error| io_error(&path, error))?;
        out.finish().map_err(|error| io_error(&path, error))?;
    } else {
        write(replacement.as_file_mut())
            .and_then(|()| io::copy(&mut reader, replacement.as_file_mut()).map(|_| ()))
            .map_err(|error| io_error(&path, error))?;
    }
    replacement
        .as_file()
        .sync_all()
        .map_err(|error| io_error(&path, error))?;
    let saved = backup.join(
        path.strip_prefix(home)
            .map_err(|_| at(ErrorCode::InvalidConfig, &path))?,
    );
    private_directory(saved.parent().ok_or_else(|| at(ErrorCode::Io, &saved))?)?;
    let rewrite = Rewrite {
        path,
        backup: saved,
        replacement,
        original,
    };
    unchanged(&rewrite)?;
    fs::copy(&rewrite.path, &rewrite.backup).map_err(|error| io_error(&rewrite.backup, error))?;
    private_permissions(&rewrite.backup, false)?;
    File::open(&rewrite.backup)
        .and_then(|file| file.sync_all())
        .map_err(|error| io_error(&rewrite.backup, error))?;
    Ok(Some(rewrite))
}

fn unchanged(rewrite: &Rewrite) -> Result<()> {
    let current =
        fs::symlink_metadata(&rewrite.path).map_err(|error| io_error(&rewrite.path, error))?;
    if !current.is_file()
        || current.len() != rewrite.original.len()
        || current.modified().ok() != rewrite.original.modified().ok()
    {
        return Err(at(ErrorCode::FileChanged, &rewrite.path));
    }
    Ok(())
}

fn restore(path: &Path, backup: &Path) -> Result<()> {
    let mut original = File::open(backup).map_err(|error| io_error(backup, error))?;
    let mut replacement =
        NamedTempFile::new_in(path.parent().ok_or_else(|| at(ErrorCode::Io, path))?)
            .map_err(|error| io_error(path, error))?;
    io::copy(&mut original, replacement.as_file_mut())
        .and_then(|_| replacement.as_file().sync_all())
        .map_err(|error| io_error(path, error))?;
    replacement
        .persist(path)
        .map_err(|error| io_error(path, error.error))?;
    Ok(())
}

pub(super) async fn migrate(home: &Path, backup: &Path, original: Option<&[u8]>) -> Result<()> {
    let config = render::codex(original)?;
    let sources: BTreeSet<_> = render::codex_history::migration_sources(&config)
        .into_iter()
        .collect();
    let sqlite_home = config
        .get("sqlite_home")
        .and_then(toml_edit::Item::as_str)
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("CODEX_SQLITE_HOME").map(PathBuf::from));
    let db_file = sqlite_home
        .as_deref()
        .map(|directory| home.join(directory))
        .unwrap_or_else(|| home.to_path_buf())
        .join("state_5.sqlite");
    private_directory(backup)?;
    let mut db = None;
    if db_file.exists() {
        if fs::symlink_metadata(&db_file)
            .map_err(|error| io_error(&db_file, error))?
            .is_symlink()
        {
            return Err(at(ErrorCode::Symlink, &db_file));
        }
        let options = SqliteConnectOptions::new()
            .filename(&db_file)
            .busy_timeout(std::time::Duration::ZERO);
        let mut connection = SqliteConnection::connect_with(&options)
            .await
            .map_err(|error| at(ErrorCode::Io, &db_file).with_source(error))?;
        let snapshot = backup.join("state_5.sqlite");
        sqlx::query("VACUUM INTO ?")
            .bind(snapshot.to_string_lossy().as_ref())
            .execute(&mut connection)
            .await
            .map_err(|error| at(ErrorCode::Io, &db_file).with_source(error))?;
        private_permissions(&snapshot, false)?;
        db = Some(connection);
    }
    let mut transaction = if let Some(connection) = db.as_mut() {
        Some(
            connection
                .begin_with("BEGIN IMMEDIATE")
                .await
                .map_err(|error| at(ErrorCode::Busy, &db_file).with_source(error))?,
        )
    } else {
        None
    };
    let mut paths = Vec::new();
    collect(&home.join("sessions"), &mut paths)?;
    collect(&home.join("archived_sessions"), &mut paths)?;
    let mut rewrites = Vec::new();
    for path in paths {
        if let Some(rewrite) = prepare(home, backup, path, &sources)? {
            rewrites.push(rewrite);
        }
    }
    if let Some(transaction) = transaction.as_mut() {
        for source in &sources {
            sqlx::query("UPDATE threads SET model_provider = ? WHERE model_provider = ?")
                .bind(SHARED_PROVIDER)
                .bind(source)
                .execute(&mut **transaction)
                .await
                .map_err(|error| at(ErrorCode::Io, &db_file).with_source(error))?;
        }
    }
    let mut written = Vec::new();
    let result: Result<()> = async {
        for rewrite in rewrites {
            unchanged(&rewrite)?;
            rewrite
                .replacement
                .persist(&rewrite.path)
                .map_err(|error| io_error(&rewrite.path, error.error))?;
            written.push((rewrite.path, rewrite.backup));
        }
        if let Some(transaction) = transaction {
            transaction
                .commit()
                .await
                .map_err(|error| at(ErrorCode::Io, &db_file).with_source(error))?;
        }
        Ok(())
    }
    .await;
    if let Err(error) = result {
        for (path, backup) in written.into_iter().rev() {
            restore(&path, &backup).map_err(|rollback| {
                at(ErrorCode::RollbackFailed, &path)
                    .with_source(rollback)
                    .with_related(&error)
            })?;
        }
        return Err(error);
    }
    tracing_history_complete(backup);
    Ok(())
}

fn tracing_history_complete(backup: &Path) {
    tracing::info!(backup = %backup.display(), "Codex session history backup completed");
}
