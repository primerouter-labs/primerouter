//! Shared wire operation, protocol, and channel identifiers across PrimeRouter bounded contexts.
use serde::{Deserialize, Serialize};

pub mod operation {
    pub const OPENAI_CHAT_COMPLETIONS: &str = "openai.chat_completions";
    pub const OPENAI_COMPLETIONS: &str = "openai.completions";
    pub const OPENAI_RESPONSES: &str = "openai.responses";
    pub const OPENAI_RESPONSES_WEBSOCKET: &str = "openai.responses.websocket";
    pub const OPENAI_ALPHA_SEARCH: &str = "openai.alpha_search";
    pub const OPENAI_RESPONSES_INPUT_TOKENS: &str = "openai.responses_input_tokens";
    pub const OPENAI_IMAGES_GENERATIONS: &str = "openai.images_generations";
    pub const OPENAI_IMAGES_EDITS: &str = "openai.images_edits";
    pub const OPENAI_MODELS: &str = "openai.models";

    pub const CHATGPT_CODEX_RESPONSES: &str = "chatgpt.codex_responses";
    pub const CHATGPT_WHAM_USAGE: &str = "chatgpt.wham_usage";

    pub const CLAUDE_MESSAGES: &str = "claude.messages";
    pub const CLAUDE_COUNT_TOKENS: &str = "claude.count_tokens";
    pub const CLAUDE_MODELS: &str = "claude.models";
    pub const CLAUDE_ORGANIZATIONS: &str = "claude.organizations";
    pub const CLAUDE_OAUTH_USAGE: &str = "claude.oauth_usage";

    pub const ANTIGRAVITY_STREAM_GENERATE_CONTENT: &str = "antigravity.stream_generate_content";
    pub const ANTIGRAVITY_GENERATE_CONTENT: &str = "antigravity.generate_content";
    pub const ANTIGRAVITY_LOAD_CODE_ASSIST: &str = "antigravity.load_code_assist";
    pub const ANTIGRAVITY_FETCH_AVAILABLE_MODELS: &str = "antigravity.fetch_available_models";
    pub const ANTIGRAVITY_RETRIEVE_USER_QUOTA_SUMMARY: &str =
        "antigravity.retrieve_user_quota_summary";
    pub const ANTIGRAVITY_FETCH_USER_INFO: &str = "antigravity.fetch_user_info";
    pub const ANTIGRAVITY_USERINFO: &str = "antigravity.userinfo";
}

pub mod channel {
    pub const CODEX: &str = "codex";
    pub const CLAUDE_OAUTH: &str = "claude_oauth";
    pub const ANTIGRAVITY_OAUTH: &str = "antigravity_oauth";
    pub const PROTOCOL_API_KEY: &str = "protocol_api_key";
}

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
            channel::CODEX => Some(Self::Codex),
            channel::CLAUDE_OAUTH => Some(Self::ClaudeOauth),
            channel::ANTIGRAVITY_OAUTH => Some(Self::AntigravityOauth),
            channel::PROTOCOL_API_KEY | "api_key" => Some(Self::ApiKey),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Codex => channel::CODEX,
            Self::ClaudeOauth => channel::CLAUDE_OAUTH,
            Self::AntigravityOauth => channel::ANTIGRAVITY_OAUTH,
            Self::ApiKey => channel::PROTOCOL_API_KEY,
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

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetTransportKind {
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
