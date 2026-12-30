use serde::{Deserialize, Serialize};
pub(crate) mod claude_desktop;
pub(crate) mod config_editor;
pub(crate) mod providers;
pub(crate) mod render;

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Tool {
    Codex,
    Claude,
    ClaudeDesktop,
}
impl Tool {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::ClaudeDesktop => "claude-desktop",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ConfigDiffLabel {
    Current,
    Backup,
    Profile,
}

impl ConfigDiffLabel {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Current => "CURRENT",
            Self::Backup => "BACKUP",
            Self::Profile => "PROFILE",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DesktopCapabilityOperation {
    ClaudeMessages,
}

impl DesktopCapabilityOperation {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ClaudeMessages => "claude.messages",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DesktopReasoningEffort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl DesktopReasoningEffort {
    pub(crate) const ORDERED: &'static [Self] = &[
        Self::Low,
        Self::Medium,
        Self::High,
        Self::Xhigh,
        Self::Max,
    ];

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            "xhigh" => Some(Self::Xhigh),
            "max" => Some(Self::Max),
            _ => None,
        }
    }

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Document {
    Primary,
    Connections,
    DesktopConfig,
    DesktopThirdParty,
    DesktopProfile(uuid::Uuid),
}
impl Document {
    pub(crate) fn validate(self, tool: Tool) -> Result<()> {
        if matches!(
            self,
            Self::DesktopConfig | Self::DesktopThirdParty | Self::DesktopProfile(_)
        ) && tool != Tool::ClaudeDesktop
        {
            return Err(Error::new(ErrorCode::InvalidConfig));
        }
        if self == Self::Connections && tool == Tool::Codex {
            return Err(Error::new(ErrorCode::InvalidConfig));
        }
        Ok(())
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Model {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub max_input_tokens: u64,
    pub supports_image_input: bool,
    pub sort_order: i32,
    pub reasoning: Option<bool>,
    pub supported_reasoning_efforts: Vec<String>,
    pub reasoning_capabilities: std::collections::BTreeMap<String, ReasoningCapability>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReasoningCapability {
    pub supports_reasoning: Option<bool>,
    pub can_disable_reasoning: Option<bool>,
    pub efforts_configured: bool,
    pub supported_efforts: Vec<String>,
    pub default_effort: Option<String>,
    pub accepts_default: bool,
}
pub(crate) struct Source {
    pub key_id: String,
    pub label: String,
    pub credential: String,
    pub gateway_url: String,
    pub can_import: bool,
    pub models: Vec<Model>,
}
#[derive(Debug, Clone, Copy, primerouter_error_contract::ApiStatus)]
pub(crate) enum ErrorCode {
    #[api_status(
        http = 400,
        biz = 312001,
        code = "USER_DESKTOP_TOOL_CONFIG_FORBIDDEN",
        message = "Tool configuration forbidden"
    )]
    Forbidden,
    #[api_status(
        http = 400,
        biz = 312002,
        code = "USER_DESKTOP_TOOL_CONFIG_SOURCE_UNAVAILABLE",
        message = "Tool configuration source unavailable"
    )]
    SourceUnavailable,
    #[api_status(
        http = 400,
        biz = 312003,
        code = "USER_DESKTOP_TOOL_CONFIG_INVALID_CONFIG",
        message = "Tool configuration invalid config"
    )]
    InvalidConfig,
    #[api_status(
        http = 400,
        biz = 312004,
        code = "USER_DESKTOP_TOOL_CONFIG_INVALID_BACKUP",
        message = "Tool configuration invalid backup"
    )]
    InvalidBackup,
    #[api_status(
        http = 400,
        biz = 312005,
        code = "USER_DESKTOP_TOOL_CONFIG_OWNERSHIP_CONFLICT",
        message = "Tool configuration ownership conflict"
    )]
    OwnershipConflict,
    #[api_status(
        http = 400,
        biz = 312006,
        code = "USER_DESKTOP_TOOL_CONFIG_OFFICIAL_LOGIN_UNSAFE",
        message = "Tool configuration official login unsafe"
    )]
    OfficialLoginUnsafe,
    #[api_status(
        http = 400,
        biz = 312007,
        code = "USER_DESKTOP_TOOL_CONFIG_FILE_CHANGED",
        message = "Tool configuration file changed"
    )]
    FileChanged,
    #[api_status(
        http = 400,
        biz = 312009,
        code = "USER_DESKTOP_TOOL_CONFIG_SYMLINK",
        message = "Tool configuration symlink"
    )]
    Symlink,
    #[api_status(
        http = 400,
        biz = 312010,
        code = "USER_DESKTOP_TOOL_CONFIG_IO",
        message = "Tool configuration io"
    )]
    Io,
    #[api_status(
        http = 400,
        biz = 312011,
        code = "USER_DESKTOP_TOOL_CONFIG_BUSY",
        message = "Tool configuration busy"
    )]
    Busy,
    #[api_status(
        http = 400,
        biz = 312012,
        code = "USER_DESKTOP_TOOL_CONFIG_PREVIEW_EXPIRED",
        message = "Tool configuration preview expired"
    )]
    PreviewExpired,
    #[api_status(
        http = 400,
        biz = 312013,
        code = "USER_DESKTOP_TOOL_CONFIG_BACKUP_MISSING",
        message = "Tool configuration backup missing"
    )]
    BackupMissing,
    #[api_status(
        http = 400,
        biz = 312014,
        code = "USER_DESKTOP_TOOL_CONFIG_RESTORE_CONFLICT",
        message = "Tool configuration restore conflict"
    )]
    RestoreConflict,
    #[api_status(
        http = 400,
        biz = 312015,
        code = "USER_DESKTOP_TOOL_CONFIG_ROLLBACK_FAILED",
        message = "Tool configuration rollback failed"
    )]
    RollbackFailed,
    #[api_status(
        http = 400,
        biz = 312016,
        code = "USER_DESKTOP_TOOL_CONFIG_NO_CLAUDE_MODELS",
        message = "No Claude models are available for this platform Key"
    )]
    NoClaudeModels,
}
#[derive(Debug, Clone)]
pub(crate) struct Error {
    pub code: ErrorCode,
    pub path: Option<String>,
    source: Option<primerouter_error_contract::ErrorCause>,
    causes: Vec<primerouter_error_contract::FailureRecord>,
}
impl Error {
    pub(crate) fn new(code: ErrorCode) -> Self {
        Self {
            code,
            path: None,
            source: None,
            causes: Vec::new(),
        }
    }
    pub(crate) fn at(code: ErrorCode, path: &str) -> Self {
        Self {
            code,
            path: Some(path.into()),
            source: None,
            causes: Vec::new(),
        }
    }
    pub(crate) fn with_source(
        mut self,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        use primerouter_error_contract::ErrorContract;
        let known = &source as &(dyn std::error::Error + 'static);
        if let Some(cause) = known.downcast_ref::<Self>() {
            self.causes.push(cause.failure_record());
        }
        self.source = Some(primerouter_error_contract::ErrorCause::source(source));
        self
    }
    pub(crate) fn with_related(
        mut self,
        cause: &impl primerouter_error_contract::ErrorContract,
    ) -> Self {
        self.causes.push(cause.failure_record());
        self
    }
}
pub(crate) type Result<T> = std::result::Result<T, Error>;
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Change {
    pub field: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub secret: bool,
}
pub(crate) struct Rendered {
    pub bytes: Vec<u8>,
    pub changes: Vec<Change>,
}
pub(crate) struct Snapshot {
    pub path: String,
    pub bytes: Option<Vec<u8>>,
    pub revision: String,
}
pub(crate) struct Committed {
    pub backup_at: Option<u64>,
    pub revision: String,
}
pub(crate) struct Backup {
    pub created_at: u64,
    pub before: Option<Vec<u8>>,
    pub after_revision: String,
}
#[derive(Clone, Copy, Serialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Operation {
    Connect,
    Restore,
    Switch,
    Edit,
    Delete,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Preview {
    pub token: String,
    pub tool: Tool,
    pub operation: Operation,
    pub path: String,
    pub changes: Vec<Change>,
    pub has_changes: bool,
    pub backup_at: Option<u64>,
}
pub(crate) struct Plan {
    pub token: String,
    pub key_id: String,
    pub tool: Tool,
    pub document: Document,
    pub operation: Operation,
    pub expected_revision: String,
    pub replacement: Option<Vec<u8>>,
    pub source_revision: Option<String>,
    pub expires_at: u64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Applied {
    pub tool: Tool,
    pub operation: Operation,
    pub path: String,
    pub changed: bool,
    pub backup_at: Option<u64>,
}

impl primerouter_error_contract::ErrorContract for Error {
    fn identity(&self) -> primerouter_error_contract::RemoteErrorIdentity {
        self.code.descriptor_value().identity()
    }
    fn parameters(&self) -> primerouter_error_contract::ErrorParameters {
        let mut params = primerouter_error_contract::ErrorParameters::new();
        if let Some(path) = &self.path {
            params.insert("path".into(), path.clone().into());
        }
        params
    }
    fn failure_record(&self) -> primerouter_error_contract::FailureRecord {
        let mut record = primerouter_error_contract::FailureRecord::new(self.identity());
        record.params = self.parameters();
        record.causes = self.causes.clone();
        record
    }
}
impl serde::Serialize for Error {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        primerouter_error_contract::ErrorContract::failure_record(self).serialize(serializer)
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.code.descriptor_value().message)
    }
}
impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_ref()
            .map(|source| source as &(dyn std::error::Error + 'static))
    }
}

const PATH_PARAMETERS: &[primerouter_error_contract::ErrorParameterDefinition] =
    &[primerouter_error_contract::ErrorParameterDefinition {
        name: "path",
        value_type: "string",
    }];
impl primerouter_error_contract::ErrorCatalog for Error {
    const DEFINITIONS: &'static [primerouter_error_contract::ErrorDefinition] = &[];
    const REFERENCES: &'static [primerouter_error_contract::ErrorDefinition] = &[
        primerouter_error_contract::ErrorDefinition {
            status: ErrorCode::Forbidden.descriptor_value(),
            params: PATH_PARAMETERS,
            source: primerouter_error_contract::ErrorSource {
                path: file!(),
                line: line!(),
            },
        },
        primerouter_error_contract::ErrorDefinition {
            status: ErrorCode::SourceUnavailable.descriptor_value(),
            params: PATH_PARAMETERS,
            source: primerouter_error_contract::ErrorSource {
                path: file!(),
                line: line!(),
            },
        },
        primerouter_error_contract::ErrorDefinition {
            status: ErrorCode::InvalidConfig.descriptor_value(),
            params: PATH_PARAMETERS,
            source: primerouter_error_contract::ErrorSource {
                path: file!(),
                line: line!(),
            },
        },
        primerouter_error_contract::ErrorDefinition {
            status: ErrorCode::InvalidBackup.descriptor_value(),
            params: PATH_PARAMETERS,
            source: primerouter_error_contract::ErrorSource {
                path: file!(),
                line: line!(),
            },
        },
        primerouter_error_contract::ErrorDefinition {
            status: ErrorCode::OwnershipConflict.descriptor_value(),
            params: PATH_PARAMETERS,
            source: primerouter_error_contract::ErrorSource {
                path: file!(),
                line: line!(),
            },
        },
        primerouter_error_contract::ErrorDefinition {
            status: ErrorCode::OfficialLoginUnsafe.descriptor_value(),
            params: PATH_PARAMETERS,
            source: primerouter_error_contract::ErrorSource {
                path: file!(),
                line: line!(),
            },
        },
        primerouter_error_contract::ErrorDefinition {
            status: ErrorCode::FileChanged.descriptor_value(),
            params: PATH_PARAMETERS,
            source: primerouter_error_contract::ErrorSource {
                path: file!(),
                line: line!(),
            },
        },
        primerouter_error_contract::ErrorDefinition {
            status: ErrorCode::Symlink.descriptor_value(),
            params: PATH_PARAMETERS,
            source: primerouter_error_contract::ErrorSource {
                path: file!(),
                line: line!(),
            },
        },
        primerouter_error_contract::ErrorDefinition {
            status: ErrorCode::Io.descriptor_value(),
            params: PATH_PARAMETERS,
            source: primerouter_error_contract::ErrorSource {
                path: file!(),
                line: line!(),
            },
        },
        primerouter_error_contract::ErrorDefinition {
            status: ErrorCode::Busy.descriptor_value(),
            params: PATH_PARAMETERS,
            source: primerouter_error_contract::ErrorSource {
                path: file!(),
                line: line!(),
            },
        },
        primerouter_error_contract::ErrorDefinition {
            status: ErrorCode::PreviewExpired.descriptor_value(),
            params: PATH_PARAMETERS,
            source: primerouter_error_contract::ErrorSource {
                path: file!(),
                line: line!(),
            },
        },
        primerouter_error_contract::ErrorDefinition {
            status: ErrorCode::BackupMissing.descriptor_value(),
            params: PATH_PARAMETERS,
            source: primerouter_error_contract::ErrorSource {
                path: file!(),
                line: line!(),
            },
        },
        primerouter_error_contract::ErrorDefinition {
            status: ErrorCode::RestoreConflict.descriptor_value(),
            params: PATH_PARAMETERS,
            source: primerouter_error_contract::ErrorSource {
                path: file!(),
                line: line!(),
            },
        },
        primerouter_error_contract::ErrorDefinition {
            status: ErrorCode::RollbackFailed.descriptor_value(),
            params: PATH_PARAMETERS,
            source: primerouter_error_contract::ErrorSource {
                path: file!(),
                line: line!(),
            },
        },
        primerouter_error_contract::ErrorDefinition {
            status: ErrorCode::NoClaudeModels.descriptor_value(),
            params: PATH_PARAMETERS,
            source: primerouter_error_contract::ErrorSource {
                path: file!(),
                line: line!(),
            },
        },
    ];
}
