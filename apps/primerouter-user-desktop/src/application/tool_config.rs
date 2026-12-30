use crate::domain::tool_config::{
    self as domain, Applied, Change, Document, Error, ErrorCode, Operation, Plan, Preview,
    Rendered, Result, Snapshot, Source, Tool,
};
use crate::ports::tool_config::{ConfigFiles, SourceResolver};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;
mod claude_desktop;

pub(crate) struct ToolConfigService {
    source: Arc<dyn SourceResolver>,
    files: Arc<dyn ConfigFiles>,
    plans: Mutex<BTreeMap<String, PreparedPlan>>,
}
struct PreparedPlan {
    migrate_codex_history: bool,
    plan: Plan,
    additional_files: Vec<FileWrite>,
    codex_model_catalog: Option<CodexCatalogWrite>,
}
struct CodexCatalogWrite {
    expected_revision: String,
    replacement: Vec<u8>,
}
struct FileWrite {
    document: Document,
    expected_revision: String,
    replacement: Option<Vec<u8>>,
    restore: bool,
}
impl ToolConfigService {
    pub(crate) fn new(source: Arc<dyn SourceResolver>, files: Arc<dyn ConfigFiles>) -> Self {
        Self {
            source,
            files,
            plans: Mutex::new(BTreeMap::new()),
        }
    }
    pub(crate) fn providers(
        &self,
        credential: &str,
        tool: Tool,
    ) -> Result<domain::providers::Catalog> {
        let source = self.source.resolve(credential)?;
        if tool == Tool::ClaudeDesktop {
            return self.desktop_providers(source.label);
        }
        let file = self.files.read(tool, Document::Primary)?;
        let (providers, write_model_catalog) = if tool == Tool::Codex {
            let managed_catalog_path = self.files.codex_model_catalog_path();
            #[cfg(target_arch = "wasm32")]
            let catalog_present = self.files.read_codex_model_catalog()?.bytes.is_some();
            #[cfg(not(target_arch = "wasm32"))]
            let catalog_present = self.sync_codex_model_catalog_on_read(
                credential,
                file.bytes.as_deref(),
                &managed_catalog_path,
            )?;
            (
                domain::render::providers(tool, file.bytes.as_deref())?,
                domain::render::codex_write_model_catalog_state(
                    file.bytes.as_deref(),
                    Some(&managed_catalog_path),
                    catalog_present,
                )?,
            )
        } else {
            let saved = self.files.read(tool, Document::Connections)?;
            let connections =
                domain::render::connections::Connections::read(saved.bytes.as_deref())?;
            (
                connections.providers(tool, file.bytes.as_deref())?,
                connections.active_write_model_catalog(tool, file.bytes.as_deref())?,
            )
        };
        Ok(domain::providers::Catalog {
            tool,
            connection_name: source.label,
            path: file.path,
            revision: file.revision,
            providers,
            backup_at: self
                .files
                .backup(tool, Document::Primary)?
                .map(|b| b.created_at),
            write_model_catalog,
            settings: domain::render::settings(tool, file.bytes.as_deref())?,
            codex_settings: if tool == Tool::Codex {
                Some(domain::render::codex_settings(file.bytes.as_deref())?)
            } else {
                None
            },
        })
    }
    pub(crate) fn edit_config(
        &self,
        request: domain::config_editor::Request,
    ) -> Result<domain::config_editor::Response> {
        self.source.resolve(&request.credential)?;
        request.document.validate(request.tool)?;
        if request.tool == Tool::ClaudeDesktop
            && !matches!(request.document, Document::DesktopProfile(_))
        {
            return Err(Error::new(ErrorCode::InvalidConfig));
        }
        let file = self.files.read(request.tool, request.document)?;
        if file.revision != request.expected_revision {
            return Err(Error::new(ErrorCode::FileChanged));
        }
        let text = if matches!(request.action, domain::config_editor::Action::Read) {
            String::from_utf8(file.bytes.unwrap_or_else(|| {
                if request.tool == Tool::Codex {
                    Vec::new()
                } else {
                    b"{}\n".to_vec()
                }
            }))
            .map_err(|error| Error::new(ErrorCode::InvalidConfig).with_source(error))?
        } else {
            request
                .text
                .ok_or_else(|| Error::new(ErrorCode::InvalidConfig))?
        };
        let preset = matches!(request.action, domain::config_editor::Action::Preset1m);
        if preset && request.document != Document::Primary {
            return Err(Error::new(ErrorCode::InvalidConfig));
        }
        if request.tool == Tool::Codex {
            Ok(domain::config_editor::validate(text, preset))
        } else {
            if preset {
                if request.tool == Tool::Claude {
                    return domain::config_editor::preset_claude(text);
                }
                return Err(Error::new(ErrorCode::InvalidConfig));
            }
            Ok(domain::config_editor::validate_json(request.tool, text))
        }
    }
    pub(crate) fn preview_provider(&self, request: domain::providers::Request) -> Result<Preview> {
        use domain::providers::Action;
        request.document.validate(request.tool)?;
        if request.tool == Tool::ClaudeDesktop {
            return self.desktop_preview(request);
        }
        if request.document != Document::Primary && !matches!(request.action, Action::Edit { .. }) {
            return Err(Error::new(ErrorCode::InvalidConfig));
        }
        let source = self.source.resolve(&request.credential)?;
        let file = self.files.read(request.tool, request.document)?;
        if request.expected_revision != file.revision {
            return Err(Error::at(ErrorCode::FileChanged, &file.path));
        }
        if request.tool == Tool::Claude {
            let saved = self.files.read(request.tool, Document::Connections)?;
            let mut connections =
                domain::render::connections::Connections::read(saved.bytes.as_deref())?;
            match &request.action {
                Action::Connect {
                    write_model_catalog,
                    ..
                } => {
                    if write_model_catalog.unwrap_or(true) && !source.can_import {
                        return Err(Error::new(ErrorCode::SourceUnavailable));
                    }
                    let rendered = connections.add(
                        request.tool,
                        file.bytes.as_deref(),
                        &source,
                        *write_model_catalog,
                    )?;
                    return self.prepare(
                        &request,
                        &source,
                        saved,
                        Document::Connections,
                        Operation::Connect,
                        rendered,
                    );
                }
                Action::Switch { id, .. } => {
                    connections.capture_current(request.tool, file.bytes.as_deref())?;
                    let rendered = connections.switch(request.tool, file.bytes.as_deref(), id)?;
                    let mut preview = self.prepare(
                        &request,
                        &source,
                        file,
                        Document::Primary,
                        Operation::Switch,
                        rendered,
                    )?;
                    let updated = connections.render()?;
                    if saved.bytes.as_deref() != Some(updated.bytes.as_slice()) {
                        self.plans
                            .lock()
                            .map_err(|_| Error::new(ErrorCode::Busy))?
                            .get_mut(&preview.token)
                            .expect("newly prepared token is registered")
                            .additional_files
                            .push(FileWrite {
                                document: Document::Connections,
                                expected_revision: saved.revision,
                                replacement: Some(updated.bytes),
                                restore: false,
                            });
                        preview.has_changes = true;
                    }
                    return Ok(preview);
                }
                Action::WriteModelCatalog { enabled } => {
                    if *enabled && !source.can_import {
                        return Err(Error::new(ErrorCode::SourceUnavailable));
                    }
                    let rendered = domain::render::claude_write_model_catalog(
                        file.bytes.as_deref(),
                        &source,
                        *enabled,
                    )?;
                    connections.capture_current(request.tool, Some(&rendered.bytes))?;
                    let mut preview = self.prepare(
                        &request,
                        &source,
                        file,
                        Document::Primary,
                        Operation::Edit,
                        rendered,
                    )?;
                    let updated = connections.render()?;
                    if saved.bytes.as_deref() != Some(updated.bytes.as_slice()) {
                        self.plans
                            .lock()
                            .map_err(|_| Error::new(ErrorCode::Busy))?
                            .get_mut(&preview.token)
                            .expect("newly prepared token is registered")
                            .additional_files
                            .push(FileWrite {
                                document: Document::Connections,
                                expected_revision: saved.revision,
                                replacement: Some(updated.bytes),
                                restore: false,
                            });
                        preview.has_changes = true;
                    }
                    return Ok(preview);
                }
                Action::Delete { id } if id.starts_with("connection-") => {
                    let rendered = connections.delete(request.tool, file.bytes.as_deref(), id)?;
                    return self.prepare(
                        &request,
                        &source,
                        saved,
                        Document::Connections,
                        Operation::Delete,
                        rendered,
                    );
                }
                _ => {}
            }
        }
        let codex_catalog_path = (request.tool == Tool::Codex)
            .then(|| self.files.codex_model_catalog_path());
        let (operation, rendered) = match &request.action {
            Action::Connect {
                preserve_official_login,
                standalone_web_search,
                write_model_catalog,
            } => {
                if !source.can_import {
                    return Err(Error::new(ErrorCode::SourceUnavailable));
                }
                (
                    Operation::Connect,
                    domain::render::connect(
                        &source,
                        request.tool,
                        file.bytes.as_deref(),
                        *preserve_official_login,
                        *standalone_web_search,
                        *write_model_catalog,
                        codex_catalog_path.as_deref(),
                    )?,
                )
            }
            Action::Edit { text } => (
                Operation::Edit,
                domain::render::edit(request.tool, file.bytes.as_deref(), text.clone())?,
            ),
            Action::Official if request.tool == Tool::Claude => (
                Operation::Switch,
                domain::render::claude_official(file.bytes.as_deref())?,
            ),
            action => {
                if request.tool != Tool::Codex {
                    return Err(Error::new(ErrorCode::InvalidConfig));
                }
                match action {
                    Action::Switch {
                        id,
                        preserve_official_login,
                        standalone_web_search,
                        write_model_catalog,
                    } => (
                        Operation::Switch,
                        domain::render::switch_codex(
                            file.bytes.as_deref(),
                            &source,
                            id,
                            false,
                            *preserve_official_login,
                            *standalone_web_search,
                            *write_model_catalog,
                            codex_catalog_path.as_deref(),
                        )?,
                    ),
                    Action::Delete { id } => (
                        Operation::Delete,
                        domain::render::switch_codex(
                            file.bytes.as_deref(),
                            &source,
                            id,
                            true,
                            false,
                            None,
                            None,
                            codex_catalog_path.as_deref(),
                        )?,
                    ),
                    Action::StandaloneWebSearch { enabled } => (
                        Operation::Edit,
                        domain::render::codex_standalone_web_search(
                            file.bytes.as_deref(),
                            *enabled,
                        )?,
                    ),
                    Action::WriteModelCatalog { enabled } => (
                        Operation::Edit,
                        domain::render::codex_write_model_catalog(
                            file.bytes.as_deref(),
                            &source,
                            *enabled,
                            codex_catalog_path.as_deref(),
                        )?,
                    ),
                    Action::UnifiedHistory { enabled, .. } => (
                        Operation::Edit,
                        domain::render::codex_unified_history(
                            file.bytes.as_deref(),
                            *enabled,
                            codex_catalog_path.as_deref(),
                        )?,
                    ),
                    Action::OfficialLogin { enabled } => (
                        Operation::Edit,
                        domain::render::official_login_mode(
                            file.bytes.as_deref(),
                            *enabled,
                            codex_catalog_path.as_deref(),
                        )?,
                    ),
                    Action::Official => return Err(Error::new(ErrorCode::InvalidConfig)),
                    Action::Connect { .. } | Action::Edit { .. } => unreachable!(),
                }
            }
        };
        let codex_catalog_write = if request.tool == Tool::Codex
            && !matches!(request.action, Action::Edit { .. })
            && let Some(managed_catalog_path) = codex_catalog_path.as_deref()
            && domain::render::codex_uses_managed_model_catalog(
                Some(&rendered.bytes),
                managed_catalog_path,
            )?
        {
            let catalog_bytes = self
                .resolve_codex_model_catalog_bytes(&request.credential, Some(&rendered.bytes))?;
            let catalog_file = self.files.read_codex_model_catalog()?;
            Some((managed_catalog_path.to_string(), catalog_file, catalog_bytes))
        } else {
            None
        };
        let mut preview = self.prepare(
            &request,
            &source,
            file,
            request.document,
            operation,
            rendered,
        )?;
        if let Some((managed_catalog_path, catalog_file, catalog_bytes)) = codex_catalog_write
            && catalog_file.bytes.as_deref() != Some(catalog_bytes.as_slice())
        {
            self.plans
                .lock()
                .map_err(|_| Error::new(ErrorCode::Busy))?
                .get_mut(&preview.token)
                .expect("newly prepared token is registered")
                .codex_model_catalog = Some(CodexCatalogWrite {
                expected_revision: catalog_file.revision,
                replacement: catalog_bytes,
            });
            preview.has_changes = true;
            if preview.changes.is_empty() {
                preview.changes.push(Change {
                    field: "model_catalog_json".into(),
                    before: catalog_file
                        .bytes
                        .as_ref()
                        .map(|_| domain::ConfigDiffLabel::Current.as_str().into()),
                    after: Some(managed_catalog_path),
                    secret: false,
                });
            }
        }
        Ok(preview)
    }

    fn sync_codex_model_catalog_on_read(
        &self,
        credential: &str,
        primary_bytes: Option<&[u8]>,
        managed_catalog_path: &str,
    ) -> Result<bool> {
        let catalog_file = self.files.read_codex_model_catalog()?;
        if domain::render::codex_uses_managed_model_catalog(primary_bytes, managed_catalog_path)?
            && let Ok(catalog_bytes) =
                self.resolve_codex_model_catalog_bytes(credential, primary_bytes)
            && catalog_file.bytes.as_deref() != Some(catalog_bytes.as_slice())
            && self
                .files
                .commit_codex_model_catalog(&catalog_file.revision, Some(&catalog_bytes), false)
                .is_ok()
        {
            return Ok(true);
        }
        Ok(catalog_file.bytes.is_some())
    }

    fn resolve_codex_model_catalog_bytes(
        &self,
        fallback_credential: &str,
        config_bytes: Option<&[u8]>,
    ) -> Result<Vec<u8>> {
        if let Some(active_token) = domain::render::codex_active_provider_token(config_bytes)?
            && active_token != fallback_credential
        {
            #[cfg(target_arch = "wasm32")]
            return Err(Error::new(ErrorCode::SourceUnavailable));
            #[cfg(not(target_arch = "wasm32"))]
            match self.source.resolve_codex_model_catalog_json(&active_token) {
                Ok(text) => return Ok(text.into_bytes()),
                Err(error)
                    if matches!(error.code, ErrorCode::SourceUnavailable | ErrorCode::Forbidden) => {}
                Err(error) => return Err(error),
            }
        }
        self.source
            .resolve_codex_model_catalog_json(fallback_credential)
            .map(String::into_bytes)
    }

    fn prepare(
        &self,
        request: &domain::providers::Request,
        source: &Source,
        file: Snapshot,
        document: Document,
        operation: Operation,
        rendered: Rendered,
    ) -> Result<Preview> {
        let connect = operation == Operation::Connect;
        let token = domain::render::fresh_id().to_string();
        let migrate_codex_history = matches!(
            request.action,
            domain::providers::Action::UnifiedHistory {
                enabled: true,
                migrate_existing: true
            }
        );
        let has_changes =
            migrate_codex_history || file.bytes.as_deref() != Some(rendered.bytes.as_slice());
        let backup_at = self
            .files
            .backup(request.tool, document)?
            .map(|b| b.created_at);
        self.store(
            Plan {
                token: token.clone(),
                key_id: source.key_id.clone(),
                tool: request.tool,
                document,
                operation,
                expected_revision: file.revision,
                replacement: Some(rendered.bytes),
                source_revision: if connect {
                    Some(source_revision(request.tool, source)?)
                } else {
                    None
                },
                expires_at: now() + 120000,
            },
            migrate_codex_history,
        )?;
        Ok(Preview {
            token,
            tool: request.tool,
            operation,
            path: file.path,
            changes: rendered.changes,
            has_changes,
            backup_at,
        })
    }
    pub(crate) fn preview_restore(
        &self,
        tool: Tool,
        document: Document,
        credential: &str,
    ) -> Result<Preview> {
        let source = self.source.resolve(credential)?;
        document.validate(tool)?;
        if tool == Tool::ClaudeDesktop {
            return self.desktop_restore(source, document);
        }
        let file = self.files.read(tool, document)?;
        let backup = self
            .files
            .backup(tool, document)?
            .ok_or_else(|| Error::new(ErrorCode::BackupMissing))?;
        if file.revision != backup.after_revision {
            return Err(Error::at(ErrorCode::RestoreConflict, &file.path));
        }
        let token = domain::render::fresh_id().to_string();
        let has_changes = file.bytes != backup.before;
        self.store(
            Plan {
                token: token.clone(),
                key_id: source.key_id,
                tool,
                operation: Operation::Restore,
                document,
                expected_revision: file.revision,
                replacement: backup.before,
                source_revision: None,
                expires_at: now() + 120000,
            },
            false,
        )?;
        Ok(Preview {
            token,
            tool,
            operation: Operation::Restore,
            path: file.path,
            changes: vec![Change {
                field: "file".into(),
                before: Some(domain::ConfigDiffLabel::Current.as_str().into()),
                after: Some(domain::ConfigDiffLabel::Backup.as_str().into()),
                secret: false,
            }],
            has_changes,
            backup_at: Some(backup.created_at),
        })
    }
    pub(crate) fn apply(&self, token: &str, credential: &str) -> Result<Applied> {
        let source = self.source.resolve(credential)?;
        let prepared = self
            .plans
            .lock()
            .map_err(|_| Error::new(ErrorCode::Busy))?
            .remove(token)
            .ok_or_else(|| Error::new(ErrorCode::PreviewExpired))?;
        let PreparedPlan {
            migrate_codex_history,
            plan,
            additional_files,
            codex_model_catalog,
        } = prepared;
        if plan.expires_at < now() {
            return Err(Error::new(ErrorCode::PreviewExpired));
        }
        if plan.key_id != source.key_id {
            return Err(Error::new(ErrorCode::Forbidden));
        }
        if let Some(expected) = &plan.source_revision {
            if &source_revision(plan.tool, &source)? != expected {
                return Err(Error::new(ErrorCode::SourceUnavailable));
            }
        }
        let mut writes = vec![FileWrite {
            document: plan.document,
            expected_revision: plan.expected_revision,
            replacement: plan.replacement,
            restore: plan.operation == Operation::Restore,
        }];
        writes.extend(additional_files);
        let mut originals = Vec::new();
        for write in &writes {
            let file = self.files.read(plan.tool, write.document)?;
            if file.revision != write.expected_revision {
                return Err(Error::at(ErrorCode::FileChanged, &file.path));
            }
            originals.push(file);
        }
        let original_codex_catalog = if let Some(catalog_write) = &codex_model_catalog {
            let file = self.files.read_codex_model_catalog()?;
            if file.revision != catalog_write.expected_revision {
                return Err(Error::at(ErrorCode::FileChanged, &file.path));
            }
            Some(file)
        } else {
            None
        };
        let path = originals[0].path.clone();
        let codex_catalog_changed = codex_model_catalog
            .as_ref()
            .zip(original_codex_catalog.as_ref())
            .is_some_and(|(write, before)| before.bytes.as_deref() != Some(write.replacement.as_slice()));
        let changed = codex_catalog_changed
            || writes
                .iter()
                .zip(&originals)
                .any(|(write, before)| write.replacement != before.bytes);
        // Write the referenced catalog JSON before committing config.toml so Codex never reads a dangling path.
        let mut committed_codex_catalog: Option<String> = None;
        if let Some(catalog_write) = &codex_model_catalog {
            let committed = self.files.commit_codex_model_catalog(
                &catalog_write.expected_revision,
                Some(&catalog_write.replacement),
                false,
            )?;
            if codex_catalog_changed {
                committed_codex_catalog = Some(committed.revision);
            }
        }
        let mut completed: Vec<(usize, String)> = Vec::new();
        let mut backup_at = None;
        for (index, write) in writes.iter().enumerate() {
            match self.files.commit(
                plan.tool,
                write.document,
                &write.expected_revision,
                write.replacement.as_deref(),
                write.restore,
            ) {
                Ok(committed) => {
                    if index == 0 {
                        backup_at = committed.backup_at;
                    }
                    if originals[index].bytes != write.replacement {
                        completed.push((index, committed.revision));
                    }
                }
                Err(error) => {
                    for (index, revision) in completed.into_iter().rev() {
                        let write = &writes[index];
                        if let Err(rollback) = self.files.commit(
                            plan.tool,
                            write.document,
                            &revision,
                            originals[index].bytes.as_deref(),
                            !write.restore,
                        ) {
                            return Err(Error::new(ErrorCode::RollbackFailed)
                                .with_source(rollback)
                                .with_related(&error));
                        }
                    }
                    if let (Some(revision), Some(before)) =
                        (committed_codex_catalog, original_codex_catalog.as_ref())
                        && let Err(rollback) = self.files.commit_codex_model_catalog(
                            &revision,
                            before.bytes.as_deref(),
                            true,
                        )
                    {
                        return Err(Error::new(ErrorCode::RollbackFailed)
                            .with_source(rollback)
                            .with_related(&error));
                    }
                    return Err(error);
                }
            }
        }
        if migrate_codex_history {
            if let Err(error) = self
                .files
                .migrate_codex_history(originals[0].bytes.as_deref())
            {
                if let Some((_, revision)) = completed.first() {
                    self.files
                        .commit(
                            plan.tool,
                            plan.document,
                            revision,
                            originals[0].bytes.as_deref(),
                            true,
                        )
                        .map_err(|rollback| {
                            Error::new(ErrorCode::RollbackFailed)
                                .with_source(rollback)
                                .with_related(&error)
                        })?;
                }
                return Err(error);
            }
        }
        Ok(Applied {
            tool: plan.tool,
            operation: plan.operation,
            path,
            changed,
            backup_at,
        })
    }
    fn store(&self, plan: Plan, migrate_codex_history: bool) -> Result<()> {
        let mut plans = self.plans.lock().map_err(|_| Error::new(ErrorCode::Busy))?;
        plans.retain(|_, p| p.plan.expires_at >= now());
        if plans.len() >= 8 {
            plans.pop_first();
        }
        plans.insert(
            plan.token.clone(),
            PreparedPlan {
                migrate_codex_history,
                plan,
                additional_files: Vec::new(),
                codex_model_catalog: None,
            },
        );
        Ok(())
    }
}
fn source_revision(tool: Tool, source: &Source) -> Result<String> {
    let mut hash = Sha256::new();
    for value in [
        &source.key_id,
        &source.label,
        &source.credential,
        &source.gateway_url,
    ] {
        hash.update((value.len() as u64).to_le_bytes());
        hash.update(value.as_bytes());
    }
    if matches!(tool, Tool::Claude | Tool::ClaudeDesktop) {
        let bytes = serde_json::to_vec(&source.models)
            .map_err(|error| Error::new(ErrorCode::InvalidConfig).with_source(error))?;
        hash.update(bytes);
    }
    Ok(format!("{:x}", hash.finalize()))
}
#[cfg(target_arch = "wasm32")]
fn now() -> u64 {
    unsafe extern "C" { fn unix_millis() -> f64; }
    // Date.now() from the WebAssembly host.
    unsafe { unix_millis() as u64 }
}
#[cfg(not(target_arch = "wasm32"))]
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|t| t.as_millis() as u64)
        .unwrap_or(0)
}
