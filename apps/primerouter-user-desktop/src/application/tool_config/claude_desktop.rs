use super::*;
use domain::claude_desktop as desktop;
use domain::providers::{Action, Catalog, Request, SettingsFile};
use serde_json::{Value, json};

const TOOL: Tool = Tool::ClaudeDesktop;

impl ToolConfigService {
    pub(super) fn desktop_providers(&self, connection_name: String) -> Result<Catalog> {
        let file = self.files.read(TOOL, Document::Primary)?;
        let meta = desktop::object(file.bytes.as_deref())?;
        let normal = self.files.read(TOOL, Document::DesktopConfig)?;
        let mode = desktop::object(normal.bytes.as_deref())?;
        let third_party = desktop::ClaudeDesktopDeploymentMode::from_config(&mode)
            == Some(desktop::ClaudeDesktopDeploymentMode::ThirdParty);
        let mut providers = vec![desktop::official(!third_party)];
        let mut write_model_catalog = None;
        for (id, name) in desktop::profiles(&meta)? {
            let document = Document::DesktopProfile(id);
            let profile = self.files.read(TOOL, document)?;
            let value = desktop::object(profile.bytes.as_deref())?;
            let active = third_party && meta["appliedId"] == id.to_string();
            if active {
                write_model_catalog = Some(desktop::has_model_catalog(&value));
            }
            let mut row = desktop::provider(id, name, &value, active);
            row.configuration = Some(SettingsFile {
                path: profile.path,
                revision: profile.revision,
                backup_at: self
                    .files
                    .backup(TOOL, document)?
                    .map(|backup| backup.created_at),
            });
            providers.push(row);
        }
        Ok(Catalog {
            tool: TOOL,
            connection_name,
            path: file.path,
            revision: file.revision,
            providers,
            backup_at: self
                .files
                .backup(TOOL, Document::Connections)?
                .map(|b| b.created_at),
            write_model_catalog,
            settings: Vec::new(),
            codex_settings: None,
        })
    }

    pub(super) fn desktop_preview(&self, request: Request) -> Result<Preview> {
        let source = self.source.resolve(&request.credential)?;
        let meta_file = self.files.read(TOOL, Document::Primary)?;
        let mut meta = desktop::object(meta_file.bytes.as_deref())?;
        let profiles = desktop::profiles(&meta)?;
        let mut writes = Vec::new();
        let mut changes = Vec::new();
        let operation;
        if let Action::Edit { text } = &request.action {
            let Document::DesktopProfile(id) = request.document else {
                return Err(Error::new(ErrorCode::InvalidConfig));
            };
            if !profiles.iter().any(|(profile, _)| *profile == id) {
                return Err(Error::new(ErrorCode::FileChanged));
            }
            let file = self.files.read(TOOL, request.document)?;
            if file.revision != request.expected_revision {
                return Err(Error::at(ErrorCode::FileChanged, &file.path));
            }
            let rendered = domain::render::edit(TOOL, file.bytes.as_deref(), text.clone())?;
            changes = rendered.changes;
            writes.push(FileWrite {
                document: request.document,
                expected_revision: file.revision,
                replacement: Some(rendered.bytes),
                restore: false,
            });
            operation = Operation::Edit;
        } else {
            if request.document != Document::Primary
                || request.expected_revision != meta_file.revision
            {
                return Err(Error::at(ErrorCode::FileChanged, &meta_file.path));
            }
            match &request.action {
                Action::Connect {
                    write_model_catalog,
                    ..
                } => {
                    let id = Uuid::new_v5(
                        &Uuid::NAMESPACE_URL,
                        format!("primerouter:claude-desktop:{}", source.key_id).as_bytes(),
                    );
                    let document = Document::DesktopProfile(id);
                    let file = self.files.read(TOOL, document)?;
                    let profile = desktop::gateway(
                        &source,
                        desktop::object(file.bytes.as_deref())?,
                        *write_model_catalog,
                    )?;
                    desktop::register(&mut meta, id, &source.label)?;
                    Self::desktop_json_write(&mut writes, &mut changes, document, file, &profile)?;
                    Self::desktop_json_write(
                        &mut writes,
                        &mut changes,
                        Document::Primary,
                        meta_file,
                        &meta,
                    )?;
                    operation = Operation::Connect;
                }
                Action::WriteModelCatalog { enabled } => {
                    let normal = self.files.read(TOOL, Document::DesktopConfig)?;
                    let normal_value = desktop::object(normal.bytes.as_deref())?;
                    if desktop::ClaudeDesktopDeploymentMode::from_config(&normal_value)
                        != Some(desktop::ClaudeDesktopDeploymentMode::ThirdParty)
                    {
                        return Err(Error::new(ErrorCode::InvalidConfig));
                    }
                    let applied_id = meta["appliedId"]
                        .as_str()
                        .ok_or_else(|| Error::new(ErrorCode::InvalidConfig))?;
                    let id = desktop::profile_id(applied_id)?;
                    if !profiles.iter().any(|(profile, _)| *profile == id) {
                        return Err(Error::new(ErrorCode::FileChanged));
                    }
                    let document = Document::DesktopProfile(id);
                    let file = self.files.read(TOOL, document)?;
                    let profile = desktop::apply_model_catalog(
                        &source,
                        desktop::object(file.bytes.as_deref())?,
                        *enabled,
                    )?;
                    Self::desktop_json_write(&mut writes, &mut changes, document, file, &profile)?;
                    operation = Operation::Edit;
                }
                Action::Switch { id, .. } | Action::Delete { id } => {
                    let id = desktop::profile_id(id)?;
                    if !profiles.iter().any(|(profile, _)| *profile == id) {
                        return Err(Error::new(ErrorCode::FileChanged));
                    }
                    let normal = self.files.read(TOOL, Document::DesktopConfig)?;
                    let normal_value = desktop::object(normal.bytes.as_deref())?;
                    if matches!(request.action, Action::Delete { .. }) {
                        if desktop::ClaudeDesktopDeploymentMode::from_config(&normal_value)
                            == Some(desktop::ClaudeDesktopDeploymentMode::ThirdParty)
                            && meta["appliedId"] == id.to_string()
                        {
                            return Err(Error::new(ErrorCode::InvalidConfig));
                        }
                        meta["entries"]
                            .as_array_mut()
                            .expect("profiles read the array")
                            .retain(|entry| entry["id"] != id.to_string());
                        if meta["appliedId"] == id.to_string() {
                            meta.as_object_mut()
                                .expect("object is parsed")
                                .remove("appliedId");
                        }
                        let document = Document::DesktopProfile(id);
                        let profile = self.files.read(TOOL, document)?;
                        changes.push(Change {
                            field: profile.path,
                            before: Some(domain::ConfigDiffLabel::Profile.as_str().into()),
                            after: None,
                            secret: false,
                        });
                        writes.push(FileWrite {
                            document,
                            expected_revision: profile.revision,
                            replacement: None,
                            restore: false,
                        });
                        Self::desktop_json_write(
                            &mut writes,
                            &mut changes,
                            Document::Primary,
                            meta_file,
                            &meta,
                        )?;
                        operation = Operation::Delete;
                    } else {
                        let selected = self.files.read(TOOL, Document::DesktopProfile(id))?;
                        if selected.bytes.is_none() {
                            return Err(Error::at(ErrorCode::InvalidConfig, &selected.path));
                        }
                        desktop::object(selected.bytes.as_deref())?;
                        // Include the selected profile in the frozen write set, so a change
                        // between preview and apply cannot silently switch different credentials.
                        writes.push(FileWrite {
                            document: Document::DesktopProfile(id),
                            expected_revision: selected.revision,
                            replacement: selected.bytes,
                            restore: false,
                        });
                        meta["appliedId"] = json!(id);
                        Self::desktop_json_write(
                            &mut writes,
                            &mut changes,
                            Document::Primary,
                            meta_file,
                            &meta,
                        )?;
                        self.desktop_mode(
                            &mut writes,
                            &mut changes,
                            normal,
                            normal_value,
                            desktop::ClaudeDesktopDeploymentMode::ThirdParty,
                        )?;
                        operation = Operation::Switch;
                    }
                }
                Action::Official => {
                    let normal = self.files.read(TOOL, Document::DesktopConfig)?;
                    let value = desktop::object(normal.bytes.as_deref())?;
                    self.desktop_mode(
                        &mut writes,
                        &mut changes,
                        normal,
                        value,
                        desktop::ClaudeDesktopDeploymentMode::FirstParty,
                    )?;
                    operation = Operation::Switch;
                }
                _ => return Err(Error::new(ErrorCode::InvalidConfig)),
            }
        }
        self.desktop_prepare(&source, operation, writes, changes)
    }

    fn desktop_mode(
        &self,
        writes: &mut Vec<FileWrite>,
        changes: &mut Vec<Change>,
        normal: Snapshot,
        mut value: Value,
        mode: desktop::ClaudeDesktopDeploymentMode,
    ) -> Result<()> {
        value["deploymentMode"] = json!(mode.as_str());
        Self::desktop_json_write(writes, changes, Document::DesktopConfig, normal, &value)?;
        let third_party = self.files.read(TOOL, Document::DesktopThirdParty)?;
        let mut value = desktop::object(third_party.bytes.as_deref())?;
        value["deploymentMode"] = json!(mode.as_str());
        Self::desktop_json_write(
            writes,
            changes,
            Document::DesktopThirdParty,
            third_party,
            &value,
        )
    }

    fn desktop_json_write(
        writes: &mut Vec<FileWrite>,
        changes: &mut Vec<Change>,
        document: Document,
        file: Snapshot,
        value: &Value,
    ) -> Result<()> {
        let text = serde_json::to_string_pretty(value)
            .map_err(|error| Error::new(ErrorCode::InvalidConfig).with_source(error))?;
        let rendered = domain::render::edit(TOOL, file.bytes.as_deref(), text + "\n")?;
        for mut change in rendered.changes {
            change.field = format!("{}: {}", file.path, change.field);
            changes.push(change);
        }
        writes.push(FileWrite {
            document,
            expected_revision: file.revision,
            replacement: Some(rendered.bytes),
            restore: false,
        });
        Ok(())
    }

    fn desktop_prepare(
        &self,
        source: &Source,
        operation: Operation,
        mut writes: Vec<FileWrite>,
        changes: Vec<Change>,
    ) -> Result<Preview> {
        let mut changed_documents = Vec::new();
        for write in &writes {
            if self.files.read(TOOL, write.document)?.bytes != write.replacement {
                changed_documents.push(write.document);
            }
        }
        let changed = !changed_documents.is_empty();
        // Browser undo tracks the complete write set in IndexedDB.
        #[cfg(not(target_arch = "wasm32"))]
        if changed && operation != Operation::Restore {
            let journal = self.files.read(TOOL, Document::Connections)?;
            let bytes = serde_json::to_vec(&desktop::Undo {
                operation_id: domain::render::fresh_id(),
                documents: changed_documents,
            })
            .map_err(|error| Error::new(ErrorCode::InvalidConfig).with_source(error))?;
            writes.push(FileWrite {
                document: Document::Connections,
                expected_revision: journal.revision,
                replacement: Some(bytes),
                restore: false,
            });
        }
        let first = writes.remove(0);
        let path = self.files.path(TOOL, first.document);
        let token = domain::render::fresh_id().to_string();
        let backup_at = self
            .files
            .backup(TOOL, Document::Connections)?
            .map(|b| b.created_at);
        self.store(
            Plan {
                token: token.clone(),
                key_id: source.key_id.clone(),
                tool: TOOL,
                document: first.document,
                operation,
                expected_revision: first.expected_revision,
                replacement: first.replacement,
                source_revision: if operation == Operation::Connect {
                    Some(source_revision(TOOL, source)?)
                } else {
                    None
                },
                expires_at: now() + 120000,
            },
            false,
        )?;
        self.plans
            .lock()
            .map_err(|_| Error::new(ErrorCode::Busy))?
            .get_mut(&token)
            .expect("newly prepared plan")
            .additional_files = writes;
        Ok(Preview {
            token,
            tool: TOOL,
            operation,
            path,
            changes,
            has_changes: changed,
            backup_at,
        })
    }

    pub(super) fn desktop_restore(&self, source: Source, document: Document) -> Result<Preview> {
        if document != Document::Primary {
            return Err(Error::new(ErrorCode::InvalidConfig));
        }
        let journal = self.files.read(TOOL, Document::Connections)?;
        let undo: desktop::Undo = serde_json::from_slice(
            journal
                .bytes
                .as_deref()
                .ok_or_else(|| Error::new(ErrorCode::BackupMissing))?,
        )
        .map_err(|error| Error::new(ErrorCode::InvalidBackup).with_source(error))?;
        let mut writes = Vec::new();
        let mut changes = Vec::new();
        for document in undo
            .documents
            .into_iter()
            .rev()
            .chain([Document::Connections])
        {
            let file = self.files.read(TOOL, document)?;
            let backup = self
                .files
                .backup(TOOL, document)?
                .ok_or_else(|| Error::at(ErrorCode::BackupMissing, &file.path))?;
            if file.revision != backup.after_revision {
                return Err(Error::at(ErrorCode::RestoreConflict, &file.path));
            }
            changes.push(Change {
                field: file.path,
                before: Some(domain::ConfigDiffLabel::Current.as_str().into()),
                after: Some(domain::ConfigDiffLabel::Backup.as_str().into()),
                secret: false,
            });
            writes.push(FileWrite {
                document,
                expected_revision: file.revision,
                replacement: backup.before,
                restore: true,
            });
        }
        self.desktop_prepare(&source, Operation::Restore, writes, changes)
    }
}
