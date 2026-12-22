mod codex_history;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::domain::tool_config::{
    Backup, Committed, Document, Error, ErrorCode, Model, Result, Snapshot, Source, Tool,
};
use crate::ports::tool_config::{ConfigFiles, SourceResolver};
use fs2::FileExt;
use primerouter_user_client::bootstrap::{DesktopToolConfigAccessError, DesktopUserClientServer};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;
use uuid::Uuid;

pub(crate) struct NativeSource(pub Arc<DesktopUserClientServer>);

impl SourceResolver for NativeSource {
    fn resolve(&self, credential: &str) -> Result<Source> {
        let source = self.0.tool_config_source(credential).map_err(|error| {
            Error::new(match error {
                DesktopToolConfigAccessError::Forbidden => ErrorCode::Forbidden,
                DesktopToolConfigAccessError::UnknownKey
                | DesktopToolConfigAccessError::Unavailable => ErrorCode::SourceUnavailable,
            })
        })?;
        Ok(Source {
            key_id: source.local_key_id,
            label: source.label,
            credential: source.credential,
            gateway_url: self.0.local_url().trim_end_matches('/').to_string(),
            can_import: source.can_import,
            models: source
                .models
                .into_iter()
                .map(|model| Model {
                    id: model.id,
                    name: model.name,
                    provider: model.provider,
                    max_input_tokens: model.max_input_tokens,
                    supports_image_input: model.supports_image_input,
                    sort_order: model.sort_order,
                    reasoning: model.reasoning,
                    supported_reasoning_efforts: model.supported_reasoning_efforts,
                    reasoning_capabilities: model
                        .reasoning_capabilities
                        .into_iter()
                        .map(|(operation, capability)| {
                            (
                                operation,
                                crate::domain::tool_config::ReasoningCapability {
                                    supports_reasoning: capability.supports_reasoning,
                                    can_disable_reasoning: capability.can_disable_reasoning,
                                    efforts_configured: capability.efforts_configured,
                                    supported_efforts: capability.supported_efforts,
                                    default_effort: capability.default_effort,
                                    accepts_default: capability.accepts_default,
                                },
                            )
                        })
                        .collect(),
                })
                .collect(),
        })
    }

    fn resolve_codex_model_catalog_json(&self, credential: &str) -> Result<String> {
        self.0
            .codex_model_catalog_json(credential)
            .map_err(|error| {
                Error::new(match error {
                    DesktopToolConfigAccessError::Forbidden => ErrorCode::Forbidden,
                    DesktopToolConfigAccessError::UnknownKey
                    | DesktopToolConfigAccessError::Unavailable => ErrorCode::SourceUnavailable,
                })
            })
    }
}

pub(crate) struct NativeConfigFiles {
    paths: BTreeMap<(Tool, Document), PathBuf>,
    backup_dir: PathBuf,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoredBackup {
    schema: u32,
    path: String,
    created_at: u64,
    before: Option<Vec<u8>>,
    after_revision: String,
}

impl NativeConfigFiles {
    pub(crate) fn new(
        paths: BTreeMap<(Tool, Document), PathBuf>,
        backup_dir: PathBuf,
    ) -> Result<Self> {
        if paths.values().any(|path| !path.is_absolute()) || !backup_dir.is_absolute() {
            return Err(Error::new(ErrorCode::InvalidConfig));
        }
        fs::create_dir_all(&backup_dir)
            .map_err(|error| at(ErrorCode::Io, &backup_dir).with_source(error))?;
        private_permissions(&backup_dir, true)?;
        Ok(Self { paths, backup_dir })
    }

    fn target(&self, tool: Tool, document: Document) -> PathBuf {
        if let Document::DesktopProfile(id) = document {
            return self.paths[&(tool, Document::Primary)].with_file_name(format!("{id}.json"));
        }
        self.paths[&(tool, document)].clone()
    }
    fn directory(&self, tool: Tool, document: Document) -> PathBuf {
        let directory = self.backup_dir.join(tool.id());
        match document {
            Document::Connections => directory.join("connections"),
            Document::Primary => directory,
            Document::DesktopConfig => directory.join("desktop-config"),
            Document::DesktopThirdParty => directory.join("third-party-config"),
            Document::DesktopProfile(id) => directory.join("profiles").join(id.to_string()),
        }
    }

    fn codex_model_catalog_target(&self) -> PathBuf {
        self.paths[&(Tool::Codex, Document::Primary)]
            .with_file_name(crate::domain::tool_config::render::CODEX_MODEL_CATALOG_FILENAME)
    }

    fn codex_model_catalog_backup_dir(&self) -> PathBuf {
        self.backup_dir.join(Tool::Codex.id()).join("model-catalog")
    }

    fn read_path(&self, path: &Path) -> Result<Snapshot> {
        let bytes = read_private_file(path)?;
        Ok(Snapshot {
            path: path.to_string_lossy().to_string(),
            revision: revision(bytes.as_deref()),
            bytes,
        })
    }

    fn backup_record(
        &self,
        tool: Tool,
        document: Document,
        current_revision: &str,
    ) -> Result<Option<(PathBuf, StoredBackup)>> {
        self.backup_record_in(
            &self.directory(tool, document),
            &self.path(tool, document),
            current_revision,
        )
    }

    fn backup_record_in(
        &self,
        directory: &Path,
        target_path: &str,
        current_revision: &str,
    ) -> Result<Option<(PathBuf, StoredBackup)>> {
        if !directory.exists() {
            return Ok(None);
        }
        let mut records = Vec::new();
        for entry in fs::read_dir(directory)
            .map_err(|error| at(ErrorCode::Io, directory).with_source(error))?
        {
            let path = entry
                .map_err(|error| at(ErrorCode::Io, directory).with_source(error))?
                .path();
            if path.extension().is_none_or(|extension| extension != "json") {
                continue;
            }
            let bytes =
                read_private_file(&path)?.ok_or_else(|| at(ErrorCode::BackupMissing, &path))?;
            let record: StoredBackup = serde_json::from_slice(&bytes)
                .map_err(|error| at(ErrorCode::InvalidBackup, &path).with_source(error))?;
            if record.schema != 1 {
                return Err(at(ErrorCode::InvalidBackup, &path));
            }
            if record.path != target_path {
                continue;
            }
            records.push((path, record));
        }
        records.sort_by(|left, right| {
            right
                .1
                .created_at
                .cmp(&left.1.created_at)
                .then_with(|| right.0.cmp(&left.0))
        });
        let matched = records
            .iter()
            .position(|(_, backup)| backup.after_revision == current_revision)
            .unwrap_or(0);
        Ok(if records.is_empty() {
            None
        } else {
            Some(records.swap_remove(matched))
        })
    }

    fn commit_target(
        &self,
        target: &Path,
        directory: &Path,
        expected_revision: &str,
        replacement: Option<&[u8]>,
        restore: bool,
    ) -> Result<Committed> {
        let target_path = target.to_string_lossy().to_string();
        fs::create_dir_all(directory)
            .map_err(|error| at(ErrorCode::Io, directory).with_source(error))?;
        private_permissions(directory, true)?;
        let lock_path = directory.join("write.lock");
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|error| at(ErrorCode::Io, &lock_path).with_source(error))?;
        private_permissions(&lock_path, false)?;
        lock.try_lock_exclusive()
            .map_err(|error| at(ErrorCode::Busy, target).with_source(error))?;
        let current = self.read_path(target)?;
        if current.revision != expected_revision {
            return Err(at(ErrorCode::FileChanged, target));
        }
        if current.bytes.as_deref() == replacement {
            return Ok(Committed {
                backup_at: self
                    .backup_record_in(directory, &target_path, &current.revision)?
                    .map(|(_, record)| record.created_at),
                revision: current.revision,
            });
        }
        if restore {
            let (backup_path, backup) = self
                .backup_record_in(directory, &target_path, &current.revision)?
                .ok_or_else(|| Error::new(ErrorCode::BackupMissing))?;
            if backup.after_revision != current.revision || backup.before.as_deref() != replacement
            {
                return Err(at(ErrorCode::RestoreConflict, target));
            }
            replace_file(target, replacement)?;
            if let Err(rename_error) =
                fs::rename(&backup_path, backup_path.with_extension("restored"))
            {
                let original = at(ErrorCode::Io, &backup_path).with_source(rename_error);
                if let Err(rollback_error) = replace_file(target, current.bytes.as_deref()) {
                    return Err(at(ErrorCode::RollbackFailed, &backup_path)
                        .with_source(rollback_error)
                        .with_related(&original));
                }
                return Err(original);
            }
            return Ok(Committed {
                backup_at: None,
                revision: revision(replacement),
            });
        }
        let created_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|time| time.as_millis() as u64)
            .unwrap_or(0);
        let backup = StoredBackup {
            schema: 1,
            path: target_path,
            created_at,
            before: current.bytes.clone(),
            after_revision: revision(replacement),
        };
        let backup_path = directory.join(format!("{}.json", Uuid::now_v7()));
        let bytes = serde_json::to_vec(&backup)
            .map_err(|error| at(ErrorCode::InvalidConfig, &backup_path).with_source(error))?;
        // Persist the recoverable snapshot before the atomic target replacement.
        replace_file(&backup_path, Some(&bytes))?;
        if let Err(error) = replace_file(target, replacement) {
            fs::rename(&backup_path, backup_path.with_extension("failed")).map_err(
                |rollback_error| {
                    at(ErrorCode::RollbackFailed, &backup_path)
                        .with_source(rollback_error)
                        .with_related(&error)
                },
            )?;
            return Err(error);
        }
        Ok(Committed {
            backup_at: Some(created_at),
            revision: backup.after_revision,
        })
    }
}

impl ConfigFiles for NativeConfigFiles {
    fn path(&self, tool: Tool, document: Document) -> String {
        self.target(tool, document).to_string_lossy().to_string()
    }
    fn read(&self, tool: Tool, document: Document) -> Result<Snapshot> {
        document.validate(tool)?;
        self.read_path(&self.target(tool, document))
    }

    fn codex_model_catalog_path(&self) -> String {
        self.codex_model_catalog_target()
            .to_string_lossy()
            .to_string()
    }

    fn read_codex_model_catalog(&self) -> Result<Snapshot> {
        self.read_path(&self.codex_model_catalog_target())
    }

    fn commit_codex_model_catalog(
        &self,
        expected_revision: &str,
        replacement: Option<&[u8]>,
        restore: bool,
    ) -> Result<Committed> {
        let target = self.codex_model_catalog_target();
        let directory = self.codex_model_catalog_backup_dir();
        self.commit_target(&target, &directory, expected_revision, replacement, restore)
    }

    fn migrate_codex_history(&self, original: Option<&[u8]>) -> Result<()> {
        let config_path = self.target(Tool::Codex, Document::Primary);
        let home = config_path
            .parent()
            .ok_or_else(|| at(ErrorCode::InvalidConfig, &config_path))?;
        let backup = self
            .backup_dir
            .join("codex-history")
            .join(uuid::Uuid::now_v7().to_string());
        tauri::async_runtime::block_on(codex_history::migrate(home, &backup, original))
    }

    fn backup(&self, tool: Tool, document: Document) -> Result<Option<Backup>> {
        let current = self.read(tool, document)?;
        Ok(self
            .backup_record(tool, document, &current.revision)?
            .map(|(_, record)| Backup {
                created_at: record.created_at,
                before: record.before,
                after_revision: record.after_revision,
            }))
    }

    fn commit(
        &self,
        tool: Tool,
        document: Document,
        expected_revision: &str,
        replacement: Option<&[u8]>,
        restore: bool,
    ) -> Result<Committed> {
        document.validate(tool)?;
        self.commit_target(
            &self.target(tool, document),
            &self.directory(tool, document),
            expected_revision,
            replacement,
            restore,
        )
    }
}

fn revision(bytes: Option<&[u8]>) -> String {
    match bytes {
        None => "missing".to_string(),
        Some(bytes) => format!("present:{:x}", Sha256::digest(bytes)),
    }
}

fn at(code: ErrorCode, path: &Path) -> Error {
    Error::at(code, &path.to_string_lossy())
}

pub(super) fn read_private_file(path: &Path) -> Result<Option<Vec<u8>>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(at(ErrorCode::Io, path).with_source(error)),
    };
    if metadata.file_type().is_symlink() {
        return Err(at(ErrorCode::Symlink, path));
    }
    if !metadata.is_file() {
        return Err(at(ErrorCode::InvalidConfig, path));
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|error| at(ErrorCode::Io, path).with_source(error))?
        .read_to_end(&mut bytes)
        .map_err(|error| at(ErrorCode::Io, path).with_source(error))?;
    Ok(Some(bytes))
}

pub(super) fn replace_file(path: &Path, bytes: Option<&[u8]>) -> Result<()> {
    if fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err(at(ErrorCode::Symlink, path));
    }
    let Some(bytes) = bytes else {
        return match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(at(ErrorCode::Io, path).with_source(error)),
        };
    };
    let parent = path.parent().ok_or_else(|| at(ErrorCode::Io, path))?;
    fs::create_dir_all(parent).map_err(|error| at(ErrorCode::Io, parent).with_source(error))?;
    let mut temp = NamedTempFile::new_in(parent)
        .map_err(|error| at(ErrorCode::Io, path).with_source(error))?;
    private_permissions(temp.path(), false)?;
    temp.write_all(bytes)
        .map_err(|error| at(ErrorCode::Io, path).with_source(error))?;
    temp.as_file()
        .sync_all()
        .map_err(|error| at(ErrorCode::Io, path).with_source(error))?;
    temp.persist(path)
        .map_err(|error| at(ErrorCode::Io, path).with_source(error))?;
    #[cfg(unix)]
    if let Ok(directory) = File::open(parent) {
        let _ = directory.sync_all();
    }
    Ok(())
}

#[cfg(unix)]
pub(super) fn private_permissions(path: &Path, directory: bool) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(
        path,
        fs::Permissions::from_mode(if directory { 0o700 } else { 0o600 }),
    )
    .map_err(|error| at(ErrorCode::Io, path).with_source(error))
}

#[cfg(not(unix))]
pub(super) fn private_permissions(_path: &Path, _directory: bool) -> Result<()> {
    Ok(())
}
