//! Browser adapter. Only the host can persist the proposed file changes.
use crate::application::tool_config::ToolConfigService;
use crate::domain::tool_config::{
    self as config, Backup, Committed, Document, Error, ErrorCode, Result, Snapshot, Source, Tool,
    render,
};
use crate::ports::tool_config::{ConfigFiles, SourceResolver};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Input {
    tool: Tool,
    key_id: String,
    label: String,
    credential: String,
    gateway_url: String,
    models: Vec<config::Model>,
    catalog: Option<String>,
    files: BTreeMap<String, String>,
    command: Command,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Command {
    Catalog,
    Editor {
        request: config::config_editor::Request,
    },
    Plan {
        request: config::providers::Request,
    },
}
struct Files {
    input: Input,
    writes: Mutex<Vec<Value>>,
    needs_catalog: std::sync::atomic::AtomicBool,
}
impl Files {
    fn snapshot(&self, path: String) -> Snapshot {
        use sha2::{Digest, Sha256};
        let text = self.input.files.get(&path);
        let revision = text
            .map(|t| format!("{:x}", Sha256::digest(t.as_bytes())))
            .unwrap_or_else(|| "missing".into());
        Snapshot {
            path,
            revision,
            bytes: text.map(|s| s.as_bytes().to_vec()),
        }
    }
    fn propose(&self, path: String, revision: &str, bytes: Option<&[u8]>) -> Result<Committed> {
        let text = bytes
            .map(std::str::from_utf8)
            .transpose()
            .map_err(|_| Error::new(ErrorCode::InvalidConfig))?;
        self.writes
            .lock()
            .map_err(|_| Error::new(ErrorCode::Busy))?
            .push(json!({"filename":path,"after":text}));
        Ok(Committed {
            revision: revision.into(),
            backup_at: None,
        })
    }
}
impl ConfigFiles for Files {
    fn path(&self, tool: Tool, doc: Document) -> String {
        match (tool, doc) {
            (Tool::Codex, Document::Primary) => "config.toml".into(),
            (Tool::Claude, Document::Primary) => "settings.json".into(),
            (Tool::Claude, Document::Connections) => "primerouter-claude-connections.json".into(),
            (Tool::ClaudeDesktop, Document::Primary) => "configLibrary/_meta.json".into(),
            (_, Document::DesktopProfile(id)) => format!("configLibrary/{id}.json"),
            (_, Document::DesktopConfig) => "Claude/claude_desktop_config.json".into(),
            (_, Document::DesktopThirdParty) => "claude_desktop_config.json".into(),
            _ => unreachable!(),
        }
    }
    fn read(&self, tool: Tool, doc: Document) -> Result<Snapshot> {
        Ok(self.snapshot(self.path(tool, doc)))
    }
    fn codex_model_catalog_path(&self) -> String {
        render::CODEX_MODEL_CATALOG_FILENAME.into()
    }
    fn read_codex_model_catalog(&self) -> Result<Snapshot> {
        Ok(self.snapshot(self.codex_model_catalog_path()))
    }
    fn backup(&self, _: Tool, _: Document) -> Result<Option<Backup>> {
        Ok(None)
    }
    fn commit(
        &self,
        tool: Tool,
        doc: Document,
        revision: &str,
        bytes: Option<&[u8]>,
        _: bool,
    ) -> Result<Committed> {
        self.propose(self.path(tool, doc), revision, bytes)
    }
    fn commit_codex_model_catalog(
        &self,
        revision: &str,
        bytes: Option<&[u8]>,
        _: bool,
    ) -> Result<Committed> {
        self.propose(self.codex_model_catalog_path(), revision, bytes)
    }
    fn migrate_codex_history(&self, _: Option<&[u8]>) -> Result<()> {
        Err(Error::new(ErrorCode::Forbidden))
    }
}
impl SourceResolver for Files {
    fn resolve(&self, _: &str) -> Result<Source> {
        let i = &self.input;
        Ok(Source {
            key_id: i.key_id.clone(),
            label: i.label.clone(),
            credential: i.credential.clone(),
            gateway_url: i.gateway_url.clone(),
            models: i.models.clone(),
            can_import: true,
        })
    }
    fn resolve_codex_model_catalog_json(&self, _: &str) -> Result<String> {
        self.input.catalog.clone().ok_or_else(|| {
            self.needs_catalog
                .store(true, std::sync::atomic::Ordering::Relaxed);
            Error::new(ErrorCode::SourceUnavailable)
        })
    }
}

pub(crate) fn manage(mut input: Input) -> Result<Value> {
    let operation = std::mem::replace(&mut input.command, Command::Catalog);
    let tool = input.tool;
    let files = Arc::new(Files {
        input,
        needs_catalog: Default::default(),
        writes: Mutex::new(Vec::new()),
    });
    let service = ToolConfigService::new(files.clone(), files.clone());
    let credential = &files.input.credential;
    match operation {
        Command::Catalog => {
            let mut catalog = json!(service.providers(credential, tool)?);
            if tool == Tool::Codex {
                let data = files.read(tool, Document::Primary)?;
                catalog["officialLogin"] =
                    json!(render::browser_official_login(data.bytes.as_deref())?);
            }
            let id = &files.input.key_id;
            let current_id = match tool {
                Tool::Codex => format!("primerouter-{id}"),
                Tool::Claude => format!("connection-primerouter-{id}"),
                Tool::ClaudeDesktop => uuid::Uuid::new_v5(
                    &uuid::Uuid::NAMESPACE_URL,
                    format!("primerouter:claude-desktop:{id}").as_bytes(),
                )
                .to_string(),
            };
            catalog["currentKey"] = json!(
                catalog["providers"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|p| p["active"] == true && p["id"] == current_id)
            );
            Ok(catalog)
        }
        Command::Editor { request } => Ok(json!(service.edit_config(request)?)),
        Command::Plan { request } => {
            let preview = service.preview_provider(request);
            if files
                .needs_catalog
                .load(std::sync::atomic::Ordering::Relaxed)
            {
                return Ok(json!({"needsCatalog":true}));
            }
            let preview = preview?;
            service.apply(&preview.token, credential)?;
            let writes = files
                .writes
                .lock()
                .map_err(|_| Error::new(ErrorCode::Busy))?;
            Ok(json!({"preview":preview,"writes":*writes}))
        }
    }
}
