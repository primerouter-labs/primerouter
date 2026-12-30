//! Strict ABI v1 wire protocol, channel, serving, reasoning, and tool enums.
use crate::operation;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireProtocol {
    AnthropicMessages,
    OpenAiChatCompletions,
    OpenAiResponses,
    GeminiCcpa,
}

impl WireProtocol {
    pub fn parse_operation(op: &str) -> Option<Self> {
        match op.trim() {
            operation::CLAUDE_MESSAGES | operation::CLAUDE_COUNT_TOKENS => {
                Some(Self::AnthropicMessages)
            }
            operation::OPENAI_CHAT_COMPLETIONS => Some(Self::OpenAiChatCompletions),
            operation::OPENAI_RESPONSES
            | operation::OPENAI_RESPONSES_WEBSOCKET
            | operation::OPENAI_RESPONSES_INPUT_TOKENS
            | operation::CHATGPT_CODEX_RESPONSES => Some(Self::OpenAiResponses),
            operation::ANTIGRAVITY_STREAM_GENERATE_CONTENT
            | operation::ANTIGRAVITY_GENERATE_CONTENT => Some(Self::GeminiCcpa),
            _ => None,
        }
    }

    pub const fn default_operation(self) -> &'static str {
        match self {
            Self::AnthropicMessages => operation::CLAUDE_MESSAGES,
            Self::OpenAiChatCompletions => operation::OPENAI_CHAT_COMPLETIONS,
            Self::OpenAiResponses => operation::OPENAI_RESPONSES,
            Self::GeminiCcpa => operation::ANTIGRAVITY_STREAM_GENERATE_CONTENT,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    Codex,
    ClaudeOauth,
    AntigravityOauth,
    ApiKey,
}

impl ChannelKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "codex" => Some(Self::Codex),
            "claude_oauth" => Some(Self::ClaudeOauth),
            "antigravity_oauth" => Some(Self::AntigravityOauth),
            "protocol_api_key" | "api_key" => Some(Self::ApiKey),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::ClaudeOauth => "claude_oauth",
            Self::AntigravityOauth => "antigravity_oauth",
            Self::ApiKey => "protocol_api_key",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderId {
    OpenAi,
    Anthropic,
    Google,
    Antigravity,
    Compatible,
}

impl ProviderId {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "openai" | "open_ai" => Some(Self::OpenAi),
            "anthropic" => Some(Self::Anthropic),
            "google" => Some(Self::Google),
            "antigravity" => Some(Self::Antigravity),
            "compatible" => Some(Self::Compatible),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Google => "google",
            Self::Antigravity => "antigravity",
            Self::Compatible => "compatible",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetTransportKind {
    #[default]
    Http,
    WebSocket,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServingMode {
    OpenAiApi,
    CodexOauth,
    ClaudeApi,
    ClaudeOauth,
    AntigravityOauth,
    Compatible,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientSurface {
    #[default]
    Cli,
    Desktop,
}

impl ClientSurface {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Desktop => "desktop",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cli" => Some(Self::Cli),
            "desktop" => Some(Self::Desktop),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlatformKey {
    MacosArm64,
    MacosX64,
    WindowsX64,
    LinuxX64,
    LinuxArm64,
}

impl PlatformKey {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MacosArm64 => "macos-arm64",
            Self::MacosX64 => "macos-x64",
            Self::WindowsX64 => "windows-x64",
            Self::LinuxX64 => "linux-x64",
            Self::LinuxArm64 => "linux-arm64",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "macos-arm64" => Some(Self::MacosArm64),
            "macos-x64" => Some(Self::MacosX64),
            "windows-x64" => Some(Self::WindowsX64),
            "linux-x64" => Some(Self::LinuxX64),
            "linux-arm64" => Some(Self::LinuxArm64),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceTier {
    Standard,
    Fast,
    Ultrafast,
    Priority,
}

impl ServiceTier {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Fast => "fast",
            Self::Ultrafast => "ultrafast",
            Self::Priority => "priority",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "standard" | "default" => Some(Self::Standard),
            "fast" => Some(Self::Fast),
            "ultrafast" => Some(Self::Ultrafast),
            "priority" => Some(Self::Priority),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HttpMethod {
    Get,
    Post,
    Delete,
}

impl HttpMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Delete => "DELETE",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BodyCompression {
    Gzip,
    Zstd,
}

impl BodyCompression {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Gzip => "gzip",
            Self::Zstd => "zstd",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningEffort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
    Disabled,
}

pub type CanonicalReasoningEffort = ReasoningEffort;

impl ReasoningEffort {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" => Some(Self::None),
            "minimal" => Some(Self::Minimal),
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            "xhigh" => Some(Self::Xhigh),
            "max" => Some(Self::Max),
            "disabled" => Some(Self::Disabled),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
            Self::Disabled => "disabled",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ThinkingMode {
    Disabled,
    Adaptive {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display: Option<String>,
    },
    Enabled {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        budget_tokens: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display: Option<String>,
    },
    BetweenTools {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolChoiceKind {
    Function,
    Custom,
    ToolSearch,
    WebSearch,
    ImageGeneration,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AllowedToolsMode {
    Auto,
    Required,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolChoiceReference {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    pub kind: ToolChoiceKind,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ToolChoice {
    Auto,
    None,
    Required,
    Specific {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        namespace: Option<String>,
        kind: ToolChoiceKind,
    },
    AllowedSet {
        tools: Vec<ToolChoiceReference>,
        mode: AllowedToolsMode,
    },
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AntigravitySearchApiProvider {
    #[default]
    EnterpriseWebSearch,
    GoogleGemini,
}

impl AntigravitySearchApiProvider {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "API_PROVIDER_GOOGLE_GEMINI" | "GOOGLE_GEMINI" => Some(Self::GoogleGemini),
            "ENTERPRISE_WEB_SEARCH" | "API_PROVIDER_ENTERPRISE_WEB_SEARCH" => {
                Some(Self::EnterpriseWebSearch)
            }
            _ => None,
        }
    }

    pub const fn as_api_provider_str(self) -> &'static str {
        match self {
            Self::EnterpriseWebSearch => "ENTERPRISE_WEB_SEARCH",
            Self::GoogleGemini => "API_PROVIDER_GOOGLE_GEMINI",
        }
    }
}
