//! Authoritative, strictly typed OpenAI Responses WebSocket protocol vocabulary.
//! Parsed ONCE at ingress; zero raw string comparisons anywhere downstream.

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum ResponsesClientFrameType {
    ResponseCreate,
    ResponseInterrupt,
    ResponseAppend,
    Unknown(String),
}

impl ResponsesClientFrameType {
    /// Parse `"type"` on a JSON object. An omitted `"type"` on an object defaults
    /// to `ResponseCreate` (OpenAI Responses WS compatibility); empty/non-string
    /// returns `None`.
    pub fn from_wire(raw_type: Option<&str>, is_json_object: bool) -> Option<Self> {
        match raw_type.map(str::trim).filter(|s| !s.is_empty()) {
            Some("response.create") => Some(Self::ResponseCreate),
            Some("response.interrupt") => Some(Self::ResponseInterrupt),
            Some("response.append") => Some(Self::ResponseAppend),
            Some(other) => Some(Self::Unknown(other.to_string())),
            None if is_json_object => Some(Self::ResponseCreate),
            None => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ResponsesCompletedKind {
    /// `"response.completed"` or `"response.done"`
    Completed,
    /// `"response.incomplete"` (e.g. `max_output_tokens`; valid OpenAI response snapshot & ID)
    Incomplete,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum RollbackReason {
    Failed,
    Cancelled,
    ProtocolError,
    CleanEof,
    TransportError,
    LocalPrewarm,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum TerminalOutcome {
    /// Authoritative response snapshot produced — commits staged turn into `CommittedHistory`.
    Completed(ResponsesCompletedKind),
    /// Turn did not produce a committed baseline — restores exact pre-turn `CommittedHistory`.
    Rollback(RollbackReason),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ResponsesTerminalEvent {
    Completed,
    Done,
    Incomplete,
    Failed,
    Cancelled,
}

impl ResponsesTerminalEvent {
    pub fn as_wire_type(self) -> &'static str {
        match self {
            Self::Completed => "response.completed",
            Self::Done => "response.done",
            Self::Incomplete => "response.incomplete",
            Self::Failed => "response.failed",
            Self::Cancelled => "response.cancelled",
        }
    }

    pub fn from_response_status(status: Option<&str>) -> Self {
        match status.map(str::trim) {
            Some("failed") => Self::Failed,
            Some("incomplete") => Self::Incomplete,
            Some("cancelled" | "canceled") => Self::Cancelled,
            Some("done") => Self::Done,
            _ => Self::Completed,
        }
    }

    pub fn outcome(self) -> TerminalOutcome {
        match self {
            Self::Completed | Self::Done => {
                TerminalOutcome::Completed(ResponsesCompletedKind::Completed)
            }
            Self::Incomplete => TerminalOutcome::Completed(ResponsesCompletedKind::Incomplete),
            Self::Failed => TerminalOutcome::Rollback(RollbackReason::Failed),
            Self::Cancelled => TerminalOutcome::Rollback(RollbackReason::Cancelled),
        }
    }

    pub fn is_completed_or_done(self) -> bool {
        matches!(self, Self::Completed | Self::Done)
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ResponsesServerEventKind {
    ResponseCreated,
    ResponseInProgress,
    ResponseQueued,
    OutputItemAdded,
    OutputItemDone,
    OutputTextDelta,
    /// Streaming reasoning text or reasoning summary delta.
    ReasoningDelta,
    /// Any other streaming token/argument/output delta (`*.delta`, `response.output*`).
    OutputDelta,
    Terminal(ResponsesTerminalEvent),
    Error,
    /// Non-output informational event (e.g. `response.content_part.added`, `rate_limits.updated`).
    Other,
}

pub type ResponsesStreamEventKind = ResponsesServerEventKind;

impl ResponsesServerEventKind {
    pub fn parse(raw: &str) -> Option<Self> {
        let kind = raw.trim();
        if kind.is_empty() {
            return None;
        }
        Some(match kind {
            "response.created" => Self::ResponseCreated,
            "response.in_progress" => Self::ResponseInProgress,
            "response.queued" => Self::ResponseQueued,
            "response.output_item.added" => Self::OutputItemAdded,
            "response.output_item.done" => Self::OutputItemDone,
            "response.output_text.delta" => Self::OutputTextDelta,
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                Self::ReasoningDelta
            }
            "response.completed" => Self::Terminal(ResponsesTerminalEvent::Completed),
            "response.done" => Self::Terminal(ResponsesTerminalEvent::Done),
            "response.incomplete" => Self::Terminal(ResponsesTerminalEvent::Incomplete),
            "response.failed" => Self::Terminal(ResponsesTerminalEvent::Failed),
            "response.cancelled" | "response.canceled" => {
                Self::Terminal(ResponsesTerminalEvent::Cancelled)
            }
            "error" => Self::Error,
            _ if kind.contains(".delta")
                || kind.starts_with("response.output_text")
                || kind.starts_with("response.output") =>
            {
                Self::OutputDelta
            }
            _ => Self::Other,
        })
    }

    /// True iff this event may be held in `OutputGate::Buffering` prior to the first
    /// streamed token/terminal so pre-output recovery remains transparent to the client.
    pub fn is_bufferable_early(self) -> bool {
        matches!(
            self,
            Self::ResponseCreated
                | Self::ResponseInProgress
                | Self::ResponseQueued
                | Self::OutputItemAdded
                | Self::OutputItemDone
                | Self::Other
        )
    }

    pub fn is_terminal_or_error(self) -> bool {
        matches!(self, Self::Terminal(_) | Self::Error)
    }

    pub fn terminal_event(self) -> Option<ResponsesTerminalEvent> {
        match self {
            Self::Terminal(event) => Some(event),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ToolCallKind {
    ToolCall,
    FunctionCall,
    LocalShellCall,
    ToolSearchCall,
    CustomToolCall,
    McpToolCall,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ToolOutputKind {
    FunctionCallOutput,
    ToolSearchOutput,
    CustomToolCallOutput,
    McpToolCallOutput,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ResponsesItemKind {
    Message,
    Reasoning,
    ToolCall(ToolCallKind),
    ToolOutput(ToolOutputKind),
    ItemReference,
    AdditionalTools,
    Compaction,
    ContextCompaction,
    CompactionTrigger,
    WebSearchCall,
    ImageGenerationCall,
    Other,
}

impl ResponsesItemKind {
    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "message" => Self::Message,
            "reasoning" => Self::Reasoning,
            "tool_call" => Self::ToolCall(ToolCallKind::ToolCall),
            "function_call" => Self::ToolCall(ToolCallKind::FunctionCall),
            "local_shell_call" => Self::ToolCall(ToolCallKind::LocalShellCall),
            "tool_search_call" => Self::ToolCall(ToolCallKind::ToolSearchCall),
            "custom_tool_call" => Self::ToolCall(ToolCallKind::CustomToolCall),
            "mcp_tool_call" => Self::ToolCall(ToolCallKind::McpToolCall),
            "function_call_output" => Self::ToolOutput(ToolOutputKind::FunctionCallOutput),
            "tool_search_output" => Self::ToolOutput(ToolOutputKind::ToolSearchOutput),
            "custom_tool_call_output" => Self::ToolOutput(ToolOutputKind::CustomToolCallOutput),
            "mcp_tool_call_output" => Self::ToolOutput(ToolOutputKind::McpToolCallOutput),
            "item_reference" => Self::ItemReference,
            "additional_tools" => Self::AdditionalTools,
            "compaction" => Self::Compaction,
            "context_compaction" => Self::ContextCompaction,
            "compaction_trigger" => Self::CompactionTrigger,
            "web_search_call" => Self::WebSearchCall,
            "image_generation_call" => Self::ImageGenerationCall,
            _ => Self::Other,
        }
    }

    pub const fn as_str(self) -> Option<&'static str> {
        match self {
            Self::Message => Some("message"),
            Self::Reasoning => Some("reasoning"),
            Self::ToolCall(ToolCallKind::ToolCall) => Some("tool_call"),
            Self::ToolCall(ToolCallKind::FunctionCall) => Some("function_call"),
            Self::ToolCall(ToolCallKind::LocalShellCall) => Some("local_shell_call"),
            Self::ToolCall(ToolCallKind::ToolSearchCall) => Some("tool_search_call"),
            Self::ToolCall(ToolCallKind::CustomToolCall) => Some("custom_tool_call"),
            Self::ToolCall(ToolCallKind::McpToolCall) => Some("mcp_tool_call"),
            Self::ToolOutput(ToolOutputKind::FunctionCallOutput) => Some("function_call_output"),
            Self::ToolOutput(ToolOutputKind::ToolSearchOutput) => Some("tool_search_output"),
            Self::ToolOutput(ToolOutputKind::CustomToolCallOutput) => {
                Some("custom_tool_call_output")
            }
            Self::ToolOutput(ToolOutputKind::McpToolCallOutput) => Some("mcp_tool_call_output"),
            Self::ItemReference => Some("item_reference"),
            Self::AdditionalTools => Some("additional_tools"),
            Self::Compaction => Some("compaction"),
            Self::ContextCompaction => Some("context_compaction"),
            Self::CompactionTrigger => Some("compaction_trigger"),
            Self::WebSearchCall => Some("web_search_call"),
            Self::ImageGenerationCall => Some("image_generation_call"),
            Self::Other => None,
        }
    }

    pub fn is_tool_call(self) -> bool {
        matches!(self, Self::ToolCall(_))
    }

    pub fn is_tool_output(self) -> bool {
        matches!(self, Self::ToolOutput(_))
    }

    /// Single authoritative predicate for retaining output items in replay transcripts.
    pub fn should_retain_in_replay(
        self,
        encrypted_content: Option<&str>,
        role: Option<MessageRole>,
        status: Option<ResponsesItemStatus>,
        has_content: bool,
        authoritative: bool,
    ) -> bool {
        let incomplete_status = matches!(
            status,
            Some(ResponsesItemStatus::InProgress | ResponsesItemStatus::Queued)
        );
        match self {
            Self::ToolCall(_) => !authoritative || !incomplete_status,
            Self::Reasoning => {
                encrypted_content.is_some_and(|v| !v.trim().is_empty())
                    && (!authoritative || !incomplete_status)
            }
            Self::Message => {
                authoritative
                    && has_content
                    && role == Some(MessageRole::Assistant)
                    && !incomplete_status
            }
            Self::ToolOutput(_)
            | Self::ItemReference
            | Self::AdditionalTools
            | Self::Compaction
            | Self::ContextCompaction
            | Self::CompactionTrigger
            | Self::WebSearchCall
            | Self::ImageGenerationCall
            | Self::Other => false,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ResponsesItemStatus {
    InProgress,
    Queued,
    Incomplete,
    Completed,
    Failed,
    Other,
}

impl ResponsesItemStatus {
    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "in_progress" => Self::InProgress,
            "queued" => Self::Queued,
            "incomplete" => Self::Incomplete,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum MessageRole {
    User,
    Assistant,
    System,
    Developer,
    Other,
}

pub type ResponsesMessageRole = MessageRole;

impl MessageRole {
    pub fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("user") {
            Self::User
        } else if trimmed.eq_ignore_ascii_case("assistant") {
            Self::Assistant
        } else if trimmed.eq_ignore_ascii_case("system") {
            Self::System
        } else if trimmed.eq_ignore_ascii_case("developer") {
            Self::Developer
        } else {
            Self::Other
        }
    }

    pub const fn as_str(self) -> Option<&'static str> {
        match self {
            Self::User => Some("user"),
            Self::Assistant => Some("assistant"),
            Self::System => Some("system"),
            Self::Developer => Some("developer"),
            Self::Other => None,
        }
    }
}
