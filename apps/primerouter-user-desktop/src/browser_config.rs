//! Browser-only entry point. The caller supplies the selected document, never a filesystem path.
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::RefCell;

#[allow(dead_code)]
mod domain {
    pub(crate) mod tool_config;
}

#[allow(dead_code)]
mod application {
    pub(crate) mod tool_config;
}
#[allow(dead_code)]
mod ports {
    pub(crate) mod tool_config;
}
mod browser_files;

use domain::tool_config::{Model, ReasoningCapability, Source, Tool, claude_desktop, render};

#[derive(Deserialize)]
#[serde(remote = "Model", rename_all = "camelCase")]
struct ModelFields {
    id: String,
    name: String,
    provider: String,
    max_input_tokens: u64,
    supports_image_input: bool,
    sort_order: i32,
    reasoning: Option<bool>,
    supported_reasoning_efforts: Vec<String>,
    reasoning_capabilities: std::collections::BTreeMap<String, ReasoningCapability>,
}

impl<'de> Deserialize<'de> for Model {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        ModelFields::deserialize(deserializer)
    }
}

#[derive(Deserialize)]
#[serde(remote = "ReasoningCapability", rename_all = "camelCase")]
struct ReasoningCapabilityFields {
    supports_reasoning: Option<bool>,
    can_disable_reasoning: Option<bool>,
    efforts_configured: bool,
    supported_efforts: Vec<String>,
    default_effort: Option<String>,
    accepts_default: bool,
}

impl<'de> Deserialize<'de> for ReasoningCapability {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        ReasoningCapabilityFields::deserialize(deserializer)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    tool: Tool,
    key_id: String,
    label: String,
    credential: String,
    gateway_url: String,
    models: Vec<Model>,
    original: Option<String>,
    write_catalog: bool,
    standalone_web_search: Option<bool>,
    preserve_official_login: bool,
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum Operation {
    Profiles { meta: String },
    Manage(browser_files::Input),
    Preview(Request),
}

fn generate(request: Request) -> domain::tool_config::Result<Value> {
    let source = Source {
        key_id: request.key_id,
        label: request.label,
        credential: request.credential,
        gateway_url: request.gateway_url,
        can_import: true,
        models: request.models,
    };
    let original = request.original.as_deref().map(str::as_bytes);
    let tool = request.tool;
    let catalog = Some(request.write_catalog);
    let catalog_path = Some(render::CODEX_MODEL_CATALOG_FILENAME);
    let rendered = if tool == Tool::ClaudeDesktop {
        let profile = claude_desktop::gateway(&source, claude_desktop::object(original)?, catalog)?;
        render::edit(
            tool,
            original,
            serde_json::to_string_pretty(&profile).unwrap(),
        )?
    } else {
        let connected = render::connect(
            &source,
            tool,
            original,
            request.preserve_official_login,
            request.standalone_web_search,
            catalog,
            catalog_path,
        )?;
        if tool == Tool::Codex {
            // Codex resolves a relative catalog filename beside config.toml.
            let active = render::switch_codex(
                Some(&connected.bytes),
                &source,
                &render::codex_provider_id(&source),
                false,
                request.preserve_official_login,
                None,
                None,
                catalog_path,
            )?;
            render::edit(tool, original, String::from_utf8(active.bytes).unwrap())?
        } else {
            connected
        }
    };
    let fields: Vec<_> = rendered
        .changes
        .iter()
        .map(|change| &change.field)
        .collect();
    Ok(json!({"text": String::from_utf8(rendered.bytes).unwrap(), "fields": fields}))
}

// Each preview uses a fresh WASM instance. Only UTF-8 JSON crosses the memory boundary.
thread_local! {
    static BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
pub extern "C" fn allocate(len: usize) -> *mut u8 {
    BUFFER.with_borrow_mut(|buffer| {
        buffer.resize(len, 0);
        buffer.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn generate_config() -> usize {
    BUFFER.with_borrow_mut(|buffer| {
        let result = match serde_json::from_slice(buffer) {
            Ok(operation) => match operation {
                Operation::Profiles { meta } => claude_desktop::object(Some(meta.as_bytes()))
                    .and_then(|value| claude_desktop::profiles(&value))
                    .map(|profiles| {
                        json!(profiles.into_iter().map(|(id, _)| id).collect::<Vec<_>>())
                    }),
                Operation::Manage(input) => browser_files::manage(input),
                Operation::Preview(request) => generate(request),
            }
            .unwrap_or_else(|error| json!({"failure": error})),
            Err(_) => json!({"error": "InvalidRequest"}),
        };
        *buffer = serde_json::to_vec(&result).unwrap();
        buffer.len()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn result_ptr() -> *const u8 {
    BUFFER.with_borrow(|buffer| buffer.as_ptr())
}
