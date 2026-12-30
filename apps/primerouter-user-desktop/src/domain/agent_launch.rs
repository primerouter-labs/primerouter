use crate::domain::tool_config::{Error, ErrorCode, Result, Source, Tool, claude_desktop, render};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;
use uuid::Uuid;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Agent {
    ClaudeCode,
    ClaudeDesktop,
    CodexApp,
    CodexCli,
}

impl Agent {
    pub(crate) fn tool(self) -> Tool {
        match self {
            Self::ClaudeCode => Tool::Claude,
            Self::ClaudeDesktop => Tool::ClaudeDesktop,
            Self::CodexApp | Self::CodexCli => Tool::Codex,
        }
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::ClaudeDesktop => "claude-desktop",
            Self::CodexApp => "codex-app",
            Self::CodexCli => "codex-cli",
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Request {
    pub credential: String,
    pub agent: Agent,
    pub program_title: String,
    #[serde(default)]
    pub pick_if_missing: bool,
    #[serde(default)]
    pub force_pick: bool,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum LaunchStatus {
    Launched,
    NotInstalled,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Launched {
    pub agent: Agent,
    pub status: LaunchStatus,
}

pub(crate) struct ClaudeDesktopFiles {
    pub profile_id: Uuid,
    pub desktop_config: Vec<u8>,
    pub meta: Vec<u8>,
    pub profile: Vec<u8>,
}

pub(crate) fn claude_desktop_profile_id(source: &Source) -> Uuid {
    Uuid::new_v5(
        &Uuid::NAMESPACE_URL,
        format!("primerouter:claude-desktop:{}", source.key_id).as_bytes(),
    )
}

pub(crate) fn claude_desktop_files(
    source: &Source,
    existing_desktop_config: Option<&[u8]>,
    existing_meta: Option<&[u8]>,
    existing_profile: Option<&[u8]>,
) -> Result<ClaudeDesktopFiles> {
    let profile_id = claude_desktop_profile_id(source);

    let mut desktop_config = claude_desktop::object(existing_desktop_config)?;
    desktop_config["deploymentMode"] =
        json!(claude_desktop::ClaudeDesktopDeploymentMode::ThirdParty.as_str());

    let mut meta = claude_desktop::object(existing_meta)?;
    claude_desktop::register(&mut meta, profile_id, &source.label)?;
    meta["appliedId"] = json!(profile_id);

    // Claude Desktop seals `inferenceGatewayApiKey` in-place via safeStorage on
    // launch. Parsing the existing JSON object preserves non-gateway settings
    // while refreshing gateway URL, plaintext key, and model catalog cleanly.
    let existing = claude_desktop::object(existing_profile)?;
    let profile = claude_desktop::gateway(source, existing, Some(true))?;

    Ok(ClaudeDesktopFiles {
        profile_id,
        desktop_config: pretty_json_bytes(&desktop_config)?,
        meta: pretty_json_bytes(&meta)?,
        profile: pretty_json_bytes(&profile)?,
    })
}

fn pretty_json_bytes(value: &serde_json::Value) -> Result<Vec<u8>> {
    let mut text = serde_json::to_string_pretty(value)
        .map_err(|error| Error::new(ErrorCode::InvalidConfig).with_source(error))?;
    text.push('\n');
    Ok(text.into_bytes())
}

pub(crate) fn configuration(
    agent: Agent,
    source: &Source,
    original: Option<&[u8]>,
    profile: &Path,
    managed_catalog_path: Option<&str>,
) -> Result<Vec<u8>> {
    let connected = render::connect(
        source,
        agent.tool(),
        original,
        false,
        None,
        Some(true),
        managed_catalog_path,
    )?;
    match agent {
        Agent::CodexApp | Agent::CodexCli => {
            // Connecting only registers the provider. A fresh isolated instance must
            // also select it, rather than booting the built-in OpenAI provider.
            let id = render::codex_provider_id(source);
            let active = render::switch_codex(
                Some(&connected.bytes),
                source,
                &id,
                false,
                false,
                None,
                None,
                managed_catalog_path,
            )?;
            let mut document = render::codex(Some(&active.bytes))?;
            // The config value takes precedence over a shell-loaded
            // CODEX_SQLITE_HOME in the desktop bootstrap.
            document["sqlite_home"] =
                toml_edit::value(profile.join("sqlite").to_string_lossy().as_ref());
            if document
                .get("model")
                .and_then(|item| item.as_str())
                .is_none_or(is_auxiliary_model)
                && let Some(model) = default_model(source, agent)
            {
                document["model"] = toml_edit::value(model);
            }
            Ok(document.to_string().into_bytes())
        }
        Agent::ClaudeCode => {
            let mut document: serde_json::Value = serde_json::from_slice(&connected.bytes)
                .map_err(|error| Error::new(ErrorCode::InvalidConfig).with_source(error))?;
            if document
                .get("model")
                .and_then(serde_json::Value::as_str)
                .is_none_or(is_auxiliary_model)
                && let Some(model) = default_model(source, agent)
            {
                document["model"] = serde_json::json!(model);
            }
            serde_json::to_vec_pretty(&document)
                .map_err(|error| Error::new(ErrorCode::InvalidConfig).with_source(error))
        }
        Agent::ClaudeDesktop => Err(Error::new(ErrorCode::InvalidConfig)),
    }
}

fn is_auxiliary_model(model_id: &str) -> bool {
    model_id.trim().eq_ignore_ascii_case("codex-auto-review")
}

fn default_model(source: &Source, agent: Agent) -> Option<&str> {
    let interactive = |model: &&crate::domain::tool_config::Model| !is_auxiliary_model(&model.id);
    use primerouter_user_client::operation;
    match agent {
        Agent::CodexApp | Agent::CodexCli => source
            .models
            .iter()
            .find(|model| {
                interactive(model)
                    && model
                        .reasoning_capabilities
                        .contains_key(operation::OPENAI_RESPONSES)
            })
            .or_else(|| {
                source.models.iter().find(|model| {
                    model
                        .reasoning_capabilities
                        .contains_key(operation::OPENAI_RESPONSES)
                })
            })
            .or_else(|| source.models.iter().find(interactive))
            .or_else(|| source.models.first())
            .map(|model| model.id.as_str()),
        Agent::ClaudeCode => source
            .models
            .iter()
            .find(|model| {
                interactive(model)
                    && model.id.to_ascii_lowercase().starts_with("claude-")
                    && model
                        .reasoning_capabilities
                        .contains_key(operation::CLAUDE_MESSAGES)
            })
            .or_else(|| {
                source.models.iter().find(|model| {
                    interactive(model)
                        && model
                            .reasoning_capabilities
                            .contains_key(operation::CLAUDE_MESSAGES)
                })
            })
            .or_else(|| {
                source.models.iter().find(|model| {
                    model
                        .reasoning_capabilities
                        .contains_key(operation::CLAUDE_MESSAGES)
                })
            })
            .map(|model| model.id.as_str()),
        Agent::ClaudeDesktop => None,
    }
}
