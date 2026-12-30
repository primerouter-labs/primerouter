//! Shared wire operation, protocol, and channel identifiers across PrimeRouter bounded contexts.
pub use primerouter_compat_contract::protocol::{
    ChannelKind, HttpMethod, ProviderId, ReasoningEffort, ServiceTier, ServingMode,
    TargetTransportKind, ThinkingMode, WireProtocol,
};

pub mod operation {
    pub use primerouter_compat_contract::operation::{
        ANTIGRAVITY_FETCH_AVAILABLE_MODELS, ANTIGRAVITY_FETCH_USER_INFO,
        ANTIGRAVITY_GENERATE_CONTENT, ANTIGRAVITY_LOAD_CODE_ASSIST,
        ANTIGRAVITY_RETRIEVE_USER_QUOTA_SUMMARY, ANTIGRAVITY_STREAM_GENERATE_CONTENT,
        ANTIGRAVITY_USERINFO, CHATGPT_CODEX_RESPONSES, CHATGPT_WHAM_USAGE, CLAUDE_COUNT_TOKENS,
        CLAUDE_MESSAGES, CLAUDE_MODELS, CLAUDE_OAUTH_USAGE, CLAUDE_ORGANIZATIONS,
        GOOGLE_GENERATE_CONTENT, GOOGLE_INTERACTIONS, GOOGLE_MODELS,
        GOOGLE_STREAM_GENERATE_CONTENT, OPENAI_ALPHA_SEARCH, OPENAI_AUDIO_SPEECH,
        OPENAI_AUDIO_TRANSCRIPTIONS, OPENAI_AUDIO_TRANSLATIONS, OPENAI_CHAT_COMPLETIONS,
        OPENAI_COMPLETIONS, OPENAI_FILES, OPENAI_IMAGES_EDITS, OPENAI_IMAGES_GENERATIONS,
        OPENAI_MODELS, OPENAI_RESPONSES, OPENAI_RESPONSES_COMPACT, OPENAI_RESPONSES_INPUT_TOKENS,
        OPENAI_RESPONSES_WEBSOCKET,
    };
}

pub mod channel {
    use super::ChannelKind;

    pub const CODEX: &str = ChannelKind::Codex.as_str();
    pub const CLAUDE_OAUTH: &str = ChannelKind::ClaudeOauth.as_str();
    pub const ANTIGRAVITY_OAUTH: &str = ChannelKind::AntigravityOauth.as_str();
    pub const PROTOCOL_API_KEY: &str = ChannelKind::ApiKey.as_str();
}
