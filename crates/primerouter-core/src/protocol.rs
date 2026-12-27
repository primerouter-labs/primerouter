//! Shared wire operation, protocol, and channel identifiers across PrimeRouter bounded contexts.
pub use primerouter_compat_contract::protocol::{
    ChannelKind, HttpMethod, ProviderId, ReasoningEffort, ServiceTier, ServingMode,
    TargetTransportKind, ThinkingMode, WireProtocol,
};

pub mod operation {
    pub const OPENAI_CHAT_COMPLETIONS: &str = "openai.chat_completions";
    pub const OPENAI_COMPLETIONS: &str = "openai.completions";
    pub const OPENAI_RESPONSES: &str = "openai.responses";
    pub const OPENAI_RESPONSES_WEBSOCKET: &str = "openai.responses.websocket";
    pub const OPENAI_ALPHA_SEARCH: &str = "openai.alpha_search";
    pub const OPENAI_RESPONSES_INPUT_TOKENS: &str = "openai.responses_input_tokens";
    pub const OPENAI_IMAGES_GENERATIONS: &str = "openai.images_generations";
    pub const OPENAI_IMAGES_EDITS: &str = "openai.images_edits";
    pub const OPENAI_AUDIO_SPEECH: &str = "openai.audio_speech";
    pub const OPENAI_AUDIO_TRANSCRIPTIONS: &str = "openai.audio_transcriptions";
    pub const OPENAI_AUDIO_TRANSLATIONS: &str = "openai.audio_translations";
    pub const OPENAI_FILES: &str = "openai.files";
    pub const OPENAI_MODELS: &str = "openai.models";

    pub const GOOGLE_GENERATE_CONTENT: &str = "google.generate_content";
    pub const GOOGLE_STREAM_GENERATE_CONTENT: &str = "google.stream_generate_content";
    pub const GOOGLE_INTERACTIONS: &str = "google.interactions";
    pub const GOOGLE_MODELS: &str = "google.models";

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
