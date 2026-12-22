//! Stable encrypted Agent context and route hints. No vendor parsers or path algorithms.
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const UNKNOWN_AGENT: &str = "UNKNOWN";
pub const AGENT_DIRECTORY_MAPPING_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ClientOperatingSystem {
    Macos,
    Windows,
    Linux,
    #[default]
    #[serde(other)]
    Unknown,
}

impl ClientOperatingSystem {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Macos => "MACOS",
            Self::Windows => "WINDOWS",
            Self::Linux => "LINUX",
            Self::Unknown => "UNKNOWN",
        }
    }

    pub fn is_unknown(&self) -> bool {
        *self == Self::Unknown
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CwdExtractionStatus {
    Extracted,
    Recovered,
    Missing,
    Blocked,
    NotApplicable,
    #[serde(other)]
    Unknown,
}

impl CwdExtractionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Extracted => "EXTRACTED",
            Self::Recovered => "RECOVERED",
            Self::Missing => "MISSING",
            Self::Blocked => "BLOCKED",
            Self::NotApplicable => "NOT_APPLICABLE",
            Self::Unknown => "UNKNOWN",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentRequestContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_thread: Option<CodexThreadContext>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub remote_tool_calls: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub remote_tool_sessions: BTreeSet<String>,
    pub source: String,
    // Caller version is ledger metadata, not part of the supplier identity context.
    #[serde(skip)]
    pub source_version: Option<String>,
    #[serde(skip)]
    pub coding_agent: bool,
    #[serde(default, skip_serializing_if = "ClientOperatingSystem::is_unknown")]
    pub client_operating_system: ClientOperatingSystem,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_shell: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub real_cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub real_home: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub real_plan_directory: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plan_recovery_blocked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd_extraction_status: Option<CwdExtractionStatus>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cwd_recovery_blocked: bool,
}

impl Default for AgentRequestContext {
    fn default() -> Self {
        Self {
            codex_thread: None,
            remote_tool_calls: BTreeSet::new(),
            remote_tool_sessions: BTreeSet::new(),
            source: UNKNOWN_AGENT.to_string(),
            source_version: None,
            coding_agent: false,
            client_operating_system: Default::default(),
            command_shell: None,
            real_cwd: None,
            real_home: None,
            real_plan_directory: None,
            plan_recovery_blocked: false,
            cwd_extraction_status: None,
            cwd_recovery_blocked: false,
        }
    }
}

impl AgentRequestContext {
    pub fn is_empty(&self) -> bool {
        self.source == UNKNOWN_AGENT
            && self.real_cwd.is_none()
            && self.real_home.is_none()
            && self.real_plan_directory.is_none()
            && self.client_operating_system.is_unknown()
            && self.cwd_extraction_status.is_none()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DirectoryMappingDescriptor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_home: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_plan_directory: Option<String>,
}

impl DirectoryMappingDescriptor {
    pub fn is_empty(&self) -> bool {
        self.virtual_cwd.is_none()
            && self.virtual_home.is_none()
            && self.virtual_plan_directory.is_none()
    }
}

/// Caller lineage is a routing hint, never an account or entitlement grant.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodexThreadContext {
    pub thread_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_started_at_unix_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_turn_id: Option<String>,
    pub guardian: bool,
    #[serde(default)]
    pub warmup: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_response_id: Option<String>,
}
