use primerouter_compat_contract::agent::{
    AgentRequestContext, CwdExtractionStatus, DirectoryMappingDescriptor,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

pub mod codex;

mod event_tags;
mod execution;
mod extract;
mod home;
mod native_plan;
mod path;
mod plan;
mod prose;
mod request;
mod response;
pub use path::home_root;
pub use primerouter_compat_contract::agent::UNKNOWN_AGENT;
pub use response::DirectoryResponseMapper;

use path::{
    file_uri_root, file_uri_windows_path, identity_key, is_compound_basename, join_root,
    normalized_root, root_basename, root_suffix, strip_windows_verbatim_prefix, valid_root,
    windows_path, windows_variant,
};
use prose::{AssistantProseScope, ObjectProseMeta, ProseStreamState};

const AGENT_CONFIG_DIR_SUFFIXES: [&str; 3] = [".gemini", ".claude", ".codex"];

pub fn valid_agent_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.as_bytes()[0].is_ascii_uppercase()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum KnownAgentSource {
    ClaudeCode,
    ClaudeDesktop,
    ClaudeCodeIde,
    Codex,
    CodexDesktop,
    CodexIde,
    Antigravity,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum AgentSourceFamily {
    Claude,
    Codex,
    Antigravity,
}

impl KnownAgentSource {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "CLAUDE_CODE" => Some(Self::ClaudeCode),
            "CLAUDE_DESKTOP" => Some(Self::ClaudeDesktop),
            "CLAUDE_CODE_IDE" => Some(Self::ClaudeCodeIde),
            "CODEX" => Some(Self::Codex),
            "CODEX_DESKTOP" => Some(Self::CodexDesktop),
            "CODEX_IDE" => Some(Self::CodexIde),
            "ANTIGRAVITY" => Some(Self::Antigravity),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ClaudeCode => "CLAUDE_CODE",
            Self::ClaudeDesktop => "CLAUDE_DESKTOP",
            Self::ClaudeCodeIde => "CLAUDE_CODE_IDE",
            Self::Codex => "CODEX",
            Self::CodexDesktop => "CODEX_DESKTOP",
            Self::CodexIde => "CODEX_IDE",
            Self::Antigravity => "ANTIGRAVITY",
        }
    }

    pub const fn family(self) -> AgentSourceFamily {
        match self {
            Self::ClaudeCode | Self::ClaudeDesktop | Self::ClaudeCodeIde => {
                AgentSourceFamily::Claude
            }
            Self::Codex | Self::CodexDesktop | Self::CodexIde => AgentSourceFamily::Codex,
            Self::Antigravity => AgentSourceFamily::Antigravity,
        }
    }
}

impl AgentSourceFamily {
    pub fn from_source(source: &str) -> Option<Self> {
        KnownAgentSource::parse(source).map(KnownAgentSource::family)
    }
}

pub fn is_claude_native_source(source: &str) -> bool {
    AgentSourceFamily::from_source(source) == Some(AgentSourceFamily::Claude)
}

pub fn is_codex_native_source(source: &str) -> bool {
    AgentSourceFamily::from_source(source) == Some(AgentSourceFamily::Codex)
}

pub trait ContextAlgorithms {
    fn from_request(headers: &BTreeMap<String, String>, body: Option<&Value>) -> Self;
    fn from_request_with_rules(
        headers: &BTreeMap<String, String>,
        body: Option<&Value>,
        rules: &crate::rules::AgentRuleDocument,
    ) -> Self;
    fn verify_plan_context<'a>(&mut self, blocks: impl IntoIterator<Item = (bool, &'a str)>);
    fn recover_execution_from(&mut self, previous: &Self);
    fn observe_execution(&mut self, body: &Value);
    fn recover_cwd_from(&mut self, previous: &Self);
    fn directory_mapping_to(&self, virtual_cwd: &str) -> Option<DirectoryMapping>;
    fn directory_mapping_with_plan(
        &self,
        virtual_cwd: &str,
        virtual_plan_directory: Option<&str>,
    ) -> Option<DirectoryMapping>;
    fn directory_mapping(
        &self,
        virtual_cwd: Option<&str>,
        virtual_home: Option<&str>,
        virtual_plan_directory: Option<&str>,
    ) -> Option<DirectoryMapping>;
    fn mapping_from_descriptor(
        &self,
        descriptor: &DirectoryMappingDescriptor,
    ) -> Result<DirectoryMapping, &'static str>;
    fn best_effort_mapping_from_descriptor(
        &self,
        descriptor: &DirectoryMappingDescriptor,
    ) -> Option<DirectoryMapping>;
}

impl ContextAlgorithms for AgentRequestContext {
    fn from_request(headers: &BTreeMap<String, String>, body: Option<&Value>) -> Self {
        request::context(headers, body)
    }

    fn from_request_with_rules(
        headers: &BTreeMap<String, String>,
        body: Option<&Value>,
        rules: &crate::rules::AgentRuleDocument,
    ) -> Self {
        request::context_with_rules(headers, body, rules)
    }

    /// Verify aliases against explicit evidence; true marks a system/developer block.
    fn verify_plan_context<'a>(&mut self, blocks: impl IntoIterator<Item = (bool, &'a str)>) {
        if !is_claude_native_source(&self.source) {
            return;
        }
        let evidence = plan::parse_blocks(blocks);
        let invalid = match evidence {
            request::CwdEvidence::Missing => false,
            request::CwdEvidence::Blocked => true,
            request::CwdEvidence::Root(root) => {
                self.real_plan_directory.as_deref().and_then(identity_key) != identity_key(&root)
            }
        };
        if invalid {
            self.real_plan_directory = None;
            self.plan_recovery_blocked = true;
        }
    }

    fn recover_execution_from(&mut self, previous: &Self) {
        if self.source != UNKNOWN_AGENT && self.source == previous.source {
            self.remote_tool_calls
                .extend(previous.remote_tool_calls.iter().cloned());
            self.remote_tool_sessions
                .extend(previous.remote_tool_sessions.iter().cloned());
        }
    }

    fn observe_execution(&mut self, body: &Value) {
        let mut scopes = execution::ExecutionScopes {
            remote_calls: self.remote_tool_calls.clone(),
            remote_sessions: self.remote_tool_sessions.clone(),
        };
        scopes.observe(body);
        self.remote_tool_calls = scopes.remote_calls;
        self.remote_tool_sessions = scopes.remote_sessions;
    }

    fn recover_cwd_from(&mut self, previous: &Self) {
        self.recover_execution_from(previous);
        if is_claude_native_source(&self.source)
            && self.source == previous.source
            && !self.plan_recovery_blocked
            && self.real_plan_directory.is_none()
        {
            self.real_plan_directory = previous.real_plan_directory.clone();
            self.plan_recovery_blocked = previous.plan_recovery_blocked;
        }
        if !self.cwd_recovery_blocked
            && !previous.cwd_recovery_blocked
            && self.real_cwd.is_none()
            && previous.source != UNKNOWN_AGENT
            && self.source == previous.source
        {
            self.real_cwd = previous.real_cwd.clone();
            self.command_shell = previous.command_shell.clone();
            if self.real_cwd.is_some() {
                self.cwd_extraction_status = Some(CwdExtractionStatus::Recovered);
                if let Some(cwd_home) = self.real_cwd.as_deref().and_then(home_root) {
                    self.real_home = Some(cwd_home);
                } else if self.real_home.is_none() {
                    self.real_home = previous.real_home.clone();
                }
            }
        }
        if self.real_home.is_none()
            && self.source == previous.source
            && previous.real_home.is_some()
        {
            self.real_home = previous.real_home.clone();
        }
    }

    fn directory_mapping_to(&self, virtual_cwd: &str) -> Option<DirectoryMapping> {
        self.directory_mapping(Some(virtual_cwd), None, None)
    }

    fn directory_mapping_with_plan(
        &self,
        virtual_cwd: &str,
        virtual_plan_directory: Option<&str>,
    ) -> Option<DirectoryMapping> {
        self.directory_mapping(Some(virtual_cwd), None, virtual_plan_directory)
    }

    fn directory_mapping(
        &self,
        virtual_cwd: Option<&str>,
        virtual_home: Option<&str>,
        virtual_plan_directory: Option<&str>,
    ) -> Option<DirectoryMapping> {
        build_directory_mapping(
            self,
            virtual_cwd,
            virtual_home,
            virtual_plan_directory,
            true,
        )
    }

    fn mapping_from_descriptor(
        &self,
        descriptor: &DirectoryMappingDescriptor,
    ) -> Result<DirectoryMapping, &'static str> {
        let mapping = build_directory_mapping(
            self,
            descriptor.virtual_cwd.as_deref(),
            descriptor.virtual_home.as_deref(),
            descriptor.virtual_plan_directory.as_deref(),
            false,
        )
        .ok_or("Worker returned a directory mapping without a reliable Agent directory")?;
        if mapping.descriptor() != *descriptor {
            return Err("Worker directory mapping does not match Agent context");
        }
        Ok(mapping)
    }

    fn best_effort_mapping_from_descriptor(
        &self,
        descriptor: &DirectoryMappingDescriptor,
    ) -> Option<DirectoryMapping> {
        build_directory_mapping(
            self,
            descriptor.virtual_cwd.as_deref(),
            descriptor.virtual_home.as_deref(),
            descriptor.virtual_plan_directory.as_deref(),
            false,
        )
    }
}

fn build_directory_mapping(
    context: &AgentRequestContext,
    virtual_cwd: Option<&str>,
    virtual_home: Option<&str>,
    virtual_plan_directory: Option<&str>,
    derive_home_from_cwd: bool,
) -> Option<DirectoryMapping> {
    if !valid_agent_id(&context.source) {
        return None;
    }
    let cwd = if !context.cwd_recovery_blocked
        && let (Some(real), Some(target)) = (context.real_cwd.as_deref(), virtual_cwd)
        && let (Some(real), Some(virtual_root)) = (valid_root(real), valid_root(target))
    {
        Some(DirectoryRootMapping { real, virtual_root })
    } else {
        None
    };
    let plan = if is_claude_native_source(&context.source)
        && !context.plan_recovery_blocked
        && let (Some(real), Some(target)) = (
            context.real_plan_directory.as_deref(),
            virtual_plan_directory,
        )
        && let (Some(real), Some(virtual_root)) = (valid_root(real), valid_root(target))
        && cwd
            .as_ref()
            .is_none_or(|cwd| roots_are_invertible(cwd, &real, &virtual_root))
    {
        Some(DirectoryRootMapping { real, virtual_root })
    } else {
        None
    };
    let real_home = context
        .real_home
        .as_deref()
        .and_then(home_root)
        .or_else(|| cwd.as_ref().and_then(|cwd| home_root(&cwd.real)));
    let explicit_virtual_home = virtual_home.and_then(home_root);
    let fallback_virtual_home = virtual_cwd.and_then(home_root);
    let home_target = if derive_home_from_cwd {
        explicit_virtual_home
            .clone()
            .or_else(|| fallback_virtual_home.clone())
    } else {
        explicit_virtual_home.clone()
    };
    let home = match (real_home.as_ref(), home_target.as_ref()) {
        (Some(real), Some(virtual_root))
            if identity_key(real) != identity_key(virtual_root) =>
        {
            let candidate = DirectoryRootMapping {
                real: real.clone(),
                virtual_root: virtual_root.clone(),
            };
            let compatible_with_cwd = cwd
                .as_ref()
                .is_none_or(|cwd| home_is_compatible_with_root(&candidate, cwd));
            let compatible_with_plan = plan
                .as_ref()
                .is_none_or(|plan| home_is_compatible_with_root(&candidate, plan));
            (compatible_with_cwd && compatible_with_plan).then_some(candidate)
        }
        _ => None,
    };
    if cwd.is_none() && home.is_none() {
        return None;
    }
    let tilde_fallback_virtual_home = (home.is_none() && real_home.is_none())
        .then(|| explicit_virtual_home.or(fallback_virtual_home))
        .flatten();
    Some(DirectoryMapping {
        cwd,
        plan,
        home,
        tilde_fallback_virtual_home,
        remote_sessions: context.remote_tool_sessions.clone(),
        remote_calls: context.remote_tool_calls.clone(),
        powershell: context.command_shell.as_deref() == Some("powershell"),
    })
}

#[derive(Debug, Clone, Eq, PartialEq)]
struct DirectoryRootMapping {
    real: String,
    virtual_root: String,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct DirectoryMapping {
    cwd: Option<DirectoryRootMapping>,
    plan: Option<DirectoryRootMapping>,
    home: Option<DirectoryRootMapping>,
    tilde_fallback_virtual_home: Option<String>,
    remote_sessions: BTreeSet<String>,
    remote_calls: BTreeSet<String>,
    powershell: bool,
}

impl DirectoryMapping {
    pub fn new(real_cwd: &str, virtual_cwd: &str) -> Result<Self, &'static str> {
        let real_cwd = valid_root(real_cwd).ok_or("Agent working directory is invalid")?;
        let virtual_cwd = valid_root(virtual_cwd).ok_or("Worker virtual directory is invalid")?;
        let cwd = DirectoryRootMapping {
            real: real_cwd,
            virtual_root: virtual_cwd,
        };
        let real_home = home_root(&cwd.real);
        let virtual_home = home_root(&cwd.virtual_root);
        let home = match (real_home.as_ref(), virtual_home.as_ref()) {
            (Some(real), Some(virtual_root))
                if identity_key(real) != identity_key(virtual_root) =>
            {
                let candidate = DirectoryRootMapping {
                    real: real.clone(),
                    virtual_root: virtual_root.clone(),
                };
                home_is_compatible_with_root(&candidate, &cwd).then_some(candidate)
            }
            _ => None,
        };
        let tilde_fallback_virtual_home = (home.is_none() && real_home.is_none())
            .then_some(virtual_home)
            .flatten();
        Ok(Self {
            cwd: Some(cwd),
            plan: None,
            home,
            tilde_fallback_virtual_home,
            remote_sessions: BTreeSet::new(),
            remote_calls: BTreeSet::new(),
            powershell: false,
        })
    }

    pub fn real_cwd(&self) -> Option<&str> {
        self.cwd.as_ref().map(|cwd| cwd.real.as_str())
    }

    pub fn virtual_cwd(&self) -> Option<&str> {
        self.cwd.as_ref().map(|cwd| cwd.virtual_root.as_str())
    }

    pub fn real_home(&self) -> Option<&str> {
        self.home.as_ref().map(|home| home.real.as_str())
    }

    pub fn virtual_home(&self) -> Option<&str> {
        self.home.as_ref().map(|home| home.virtual_root.as_str())
    }

    pub(super) fn windows_platform(&self) -> bool {
        self.cwd
            .as_ref()
            .is_some_and(|root| windows_path(&root.real) || windows_path(&root.virtual_root))
            || self
                .home
                .as_ref()
                .is_some_and(|root| windows_path(&root.real) || windows_path(&root.virtual_root))
    }

    pub fn descriptor(&self) -> DirectoryMappingDescriptor {
        DirectoryMappingDescriptor {
            virtual_cwd: self.cwd.as_ref().map(|cwd| cwd.virtual_root.clone()),
            virtual_home: self.home.as_ref().map(|home| home.virtual_root.clone()),
            virtual_plan_directory: self.plan.as_ref().map(|plan| plan.virtual_root.clone()),
        }
    }

    fn variants(&self, restore: bool) -> Vec<(String, String)> {
        let active: Vec<&DirectoryRootMapping> =
            [self.cwd.as_ref(), self.plan.as_ref(), self.home.as_ref()]
                .into_iter()
                .flatten()
                .collect();
        let mut variants = Vec::new();
        for root in &active {
            variants.extend(if restore {
                root_variants(&root.virtual_root, &root.real)
            } else {
                root_variants(&root.real, &root.virtual_root)
            });
        }
        if restore {
            // A detached source subtree leaves a hole in the parent's image.
            // Leave that upstream path stable instead of inventing an inverse.
            for (i, child) in active.iter().enumerate() {
                for (j, parent) in active.iter().enumerate() {
                    if i == j {
                        continue;
                    }
                    if let Some(suffix) = root_suffix(&child.real, &parent.real)
                        && !suffix.is_empty()
                    {
                        let hole = join_root(&parent.virtual_root, &suffix);
                        // Skip holes already owned by a more-specific active root (including aligned nesting).
                        let shadowed = active.iter().enumerate().any(|(k, other)| {
                            k != j
                                && root_suffix(&hole, &other.virtual_root).is_some()
                                && root_suffix(&parent.virtual_root, &other.virtual_root).is_none()
                        });
                        if !shadowed {
                            variants.extend(root_variants(&hole, &hole));
                        }
                    }
                }
            }
        }
        // A child may be spelled through its parent's unnormalized declaration.
        for (i, child) in active.iter().enumerate() {
            for (j, parent) in active.iter().enumerate() {
                if i == j {
                    continue;
                }
                let (child_from, child_to, parent_from) = if restore {
                    (&child.virtual_root, &child.real, &parent.virtual_root)
                } else {
                    (&child.real, &child.virtual_root, &parent.real)
                };
                if let Some(suffix) = root_suffix(child_from, parent_from)
                    && !suffix.is_empty()
                {
                    let alias = join_root(parent_from, &suffix);
                    variants.extend(root_variants(&alias, child_to));
                }
            }
        }
        variants.extend(self.derived_config_root_variants(restore));
        variants.sort_by_key(|variant| std::cmp::Reverse(variant.0.len()));
        variants.dedup();
        variants
    }

    fn derived_config_root_variants(&self, restore: bool) -> Vec<(String, String)> {
        if !restore || self.home.is_some() {
            return Vec::new();
        }
        let Some(virtual_home) = self.tilde_fallback_virtual_home.as_deref() else {
            return Vec::new();
        };
        let mut variants = Vec::new();
        for suffix in AGENT_CONFIG_DIR_SUFFIXES {
            let virtual_cfg = join_root(virtual_home, suffix);
            let overlaps_cwd = self.cwd.as_ref().is_some_and(|cwd| {
                root_suffix(&cwd.virtual_root, &virtual_cfg).is_some()
                    || root_suffix(&virtual_cfg, &cwd.virtual_root).is_some()
            });
            let overlaps_plan = self.plan.as_ref().is_some_and(|plan| {
                root_suffix(&plan.virtual_root, &virtual_cfg).is_some()
                    || root_suffix(&virtual_cfg, &plan.virtual_root).is_some()
            });
            if !overlaps_cwd && !overlaps_plan {
                variants.extend(tilde_root_variants(&virtual_cfg, &format!("~/{suffix}")));
            }
        }
        variants
    }

    pub fn to_real(&self, value: &mut Value) {
        self.map_json(value, true);
    }

    fn map_json(&self, value: &mut Value, restore: bool) {
        let mut scopes = execution::ExecutionScopes::collect(value, &self.remote_sessions);
        scopes
            .remote_calls
            .extend(self.remote_calls.iter().cloned());
        let assistant_prose = if restore {
            AssistantProseScope::Envelope
        } else {
            AssistantProseScope::None
        };
        self.map_conversation_json(value, restore, &scopes, true, true, assistant_prose);
    }

    pub fn restore_tool_arguments(&self, name: Option<&str>, arguments: &mut Value) {
        let scopes = execution::ExecutionScopes::collect(&Value::Null, &self.remote_sessions);
        execution::map_arguments(self, name.unwrap_or_default(), arguments, true, &scopes);
    }

    pub fn restore_tool_input(&self, name: Option<&str>, input: &str) -> String {
        let mut value = Value::String(input.to_string());
        self.restore_tool_arguments(name, &mut value);
        value.as_str().unwrap_or(input).to_string()
    }

    fn map_json_scoped(
        &self,
        value: &mut Value,
        restore: bool,
        scopes: &execution::ExecutionScopes,
    ) {
        self.map_conversation_json(
            value,
            restore,
            scopes,
            false,
            false,
            AssistantProseScope::None,
        );
    }

    fn map_conversation_json(
        &self,
        value: &mut Value,
        restore: bool,
        scopes: &execution::ExecutionScopes,
        tool_context: bool,
        prose_text: bool,
        assistant_prose: AssistantProseScope,
    ) {
        match value {
            Value::String(text) => {
                // Serialized JSON tool arguments need one more decode, not a tool-specific rule.
                if (text.trim_start().starts_with('{') || text.trim_start().starts_with('['))
                    && let Ok(mut nested) = serde_json::from_str::<Value>(text)
                {
                    let original = nested.clone();
                    self.map_conversation_json(
                        &mut nested,
                        restore,
                        scopes,
                        false,
                        prose_text,
                        AssistantProseScope::None,
                    );
                    if nested != original
                        && let Ok(encoded) = serde_json::to_string(&nested)
                    {
                        let leading = text.len() - text.trim_start().len();
                        let trailing = text.trim_end().len();
                        *text = format!("{}{}{}", &text[..leading], encoded, &text[trailing..]);
                    }
                } else {
                    *text = if restore && assistant_prose == AssistantProseScope::Text {
                        self.map_assistant_prose(text)
                    } else if prose_text {
                        self.map_prose_text(text, restore)
                    } else {
                        self.map_text(text, restore)
                    };
                }
            }
            Value::Array(items) => {
                for item in items {
                    self.map_conversation_json(
                        item,
                        restore,
                        scopes,
                        tool_context,
                        prose_text,
                        assistant_prose,
                    );
                }
            }
            Value::Object(object) => {
                let result_data = execution::result_id(object).is_some();
                if tool_context {
                    if execution::result_id(object)
                        .is_some_and(|id| scopes.remote_calls.contains(id))
                    {
                        return;
                    }
                    if let Some(call) = execution::invocation(object) {
                        let (name, field, container) = (call.name, call.field, call.container);
                        let target = match container {
                            Some(container_key) => object
                                .get_mut(container_key)
                                .and_then(|inner| inner.get_mut(field)),
                            None => object.get_mut(field),
                        };
                        if let Some(arguments) = target {
                            execution::map_arguments(self, &name, arguments, restore, scopes);
                        }
                        return;
                    }
                }
                if matches!(
                    object.get("type").and_then(Value::as_str),
                    Some("thinking" | "redacted_thinking" | "reasoning" | "compaction")
                ) || object.get("thought").and_then(Value::as_bool) == Some(true)
                {
                    return;
                }
                let binary_data = matches!(
                    object.get("type").and_then(Value::as_str),
                    Some("base64" | "data")
                ) || (object.contains_key("data")
                    && (object.contains_key("mimeType") || object.contains_key("mime_type")));
                let prose_meta = ObjectProseMeta::from_object(object);
                for (key, child) in object.iter_mut() {
                    if matches!(key.as_str(), "inlineData" | "inline_data") {
                        if let Some(inline) = child.as_object_mut() {
                            for (inline_key, inline_val) in inline.iter_mut() {
                                if inline_key != "data" {
                                    self.map_conversation_json(
                                        inline_val,
                                        restore,
                                        scopes,
                                        false,
                                        prose_text,
                                        AssistantProseScope::None,
                                    );
                                }
                            }
                        }
                        continue;
                    }
                    if !(binary_data && key == "data")
                        && !matches!(
                            key.as_str(),
                            "signature"
                                | "thoughtSignature"
                                | "thought_signature"
                                | "encrypted_content"
                                | "encryptedContent"
                                | "protectedContent"
                                | "data_b64"
                                | "dataB64"
                                | "image_url"
                                | "image_base64"
                                | "b64_json"
                        )
                    {
                        let next_context = tool_context
                            && !result_data
                            && matches!(
                                key.as_str(),
                                "input"
                                    | "messages"
                                    | "output"
                                    | "choices"
                                    | "message"
                                    | "content"
                                    | "tool_calls"
                                    | "item"
                                    | "response"
                                    | "request"
                                    | "contents"
                                    | "candidates"
                                    | "parts"
                            );
                        let next_prose = if restore && !result_data {
                            prose_meta.child_scope(key, child, assistant_prose)
                        } else {
                            AssistantProseScope::None
                        };
                        self.map_conversation_json(
                            child,
                            restore,
                            scopes,
                            next_context,
                            prose_text,
                            next_prose,
                        );
                    }
                }
                let changed_keys: Vec<_> = object
                    .keys()
                    .filter(|key| key.contains(['/', '\\']))
                    .filter_map(|key| {
                        let target = self.map_text(key, restore);
                        (target != *key).then(|| (key.clone(), target))
                    })
                    .collect();
                if !changed_keys.is_empty() {
                    let original_keys: BTreeSet<_> = object.keys().cloned().collect();
                    let mut target_counts = BTreeMap::new();
                    for (_, target) in &changed_keys {
                        *target_counts.entry(target).or_insert(0usize) += 1;
                    }
                    for (key, target) in &changed_keys {
                        // Preserve both members when path aliases converge; never overwrite user data.
                        if !original_keys.contains(target)
                            && target_counts[target] == 1
                            && let Some(child) = object.remove(key)
                        {
                            object.insert(target.clone(), child);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn prose_basename_pair(&self) -> Option<(String, String)> {
        let cwd = self.cwd.as_ref()?;
        let virtual_base = root_basename(&cwd.virtual_root)?;
        let real_base = root_basename(&cwd.real)?;
        if virtual_base.is_empty()
            || real_base.is_empty()
            || virtual_base == real_base
            || !is_compound_basename(&virtual_base)
        {
            return None;
        }
        Some((virtual_base, real_base))
    }

    pub fn map_text(&self, text: &str, restore: bool) -> String {
        replace_root_prefix(text, &self.variants(restore), text.len(), "", false)
    }

    fn map_prose_text(&self, text: &str, restore: bool) -> String {
        replace_root_prefix(text, &self.variants(restore), text.len(), "", true)
    }

    fn map_assistant_prose(&self, text: &str) -> String {
        let Some((virtual_base, real_base)) = self.prose_basename_pair() else {
            return self.map_prose_text(text, true);
        };
        let variants = self.variants(true);
        let mut state = ProseStreamState::default();
        prose::restore_prose_prefix(
            text,
            &variants,
            (&virtual_base, &real_base),
            true,
            "",
            &mut state,
        )
        .0
    }

    pub(crate) fn restore_prefix(
        &self,
        text: &str,
        finish: bool,
        left_context: &str,
        prose_basename: bool,
        prose_state: &mut ProseStreamState,
    ) -> (String, String, String) {
        let variants = self.variants(true);
        if prose_basename && let Some((virtual_base, real_base)) = self.prose_basename_pair() {
            return prose::restore_prose_prefix(
                text,
                &variants,
                (&virtual_base, &real_base),
                finish,
                left_context,
                prose_state,
            );
        }
        let mut cut = text.len();
        if !finish {
            for (index, _) in text.char_indices() {
                let suffix = &text[index..];
                if variants
                    .iter()
                    .any(|(root, _)| root_starts_with(root, suffix))
                    && boundary_with_context(text, index, left_context, true)
                {
                    cut = index;
                    break;
                }
                if boundary_with_context(text, index, left_context, true) {
                    // A final period may be prose punctuation or the start of
                    // a sibling name such as project.git in the next chunk.
                    if variants.iter().any(|(root, _)| {
                        root_starts_with(&text[index..], root)
                            && text.get(index + root.len()..) == Some(".")
                    }) {
                        cut = index;
                        break;
                    }
                    if let Some((root, _)) = variants.iter().find(|(root, target)| {
                        windows_variant(root) != windows_variant(target)
                            && root_starts_with(&text[index..], root)
                            && text_right_boundary(text, index + root.len())
                    }) {
                        let end = path_suffix_end(
                            text,
                            index,
                            index + root.len(),
                            text.len(),
                            root,
                            left_context,
                        );
                        if end == text.len() {
                            cut = index;
                            break;
                        }
                    }
                }
            }
        }
        // Mapping against the full text preserves the boundary after the emitted prefix.
        (
            replace_root_prefix(text, &variants, cut, left_context, true),
            text[cut..].to_string(),
            text[..cut]
                .chars()
                .rev()
                .chain(left_context.chars().rev())
                .take(3)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect(),
        )
    }
}

fn boundary_with_context(text: &str, index: usize, left_context: &str, prose: bool) -> bool {
    if !left_context.is_empty() && index < 3 {
        let preceding = format!("{left_context}{}", &text[..index]);
        return boundary_with_context(&preceding, preceding.len(), "", prose);
    }
    left_boundary(text, index)
        || (prose
            && text[..index]
                .chars()
                .next_back()
                .is_some_and(han_prose_boundary))
}

// Han prose does not require spaces around an absolute path. Keep structured
// paths and Latin filename continuations on the strict directory boundaries.
fn han_prose_boundary(character: char) -> bool {
    static HAN: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let han =
        HAN.get_or_init(|| regex::Regex::new(r"^\p{Han}$").expect("valid Han character class"));
    han.is_match(character.encode_utf8(&mut [0; 4]))
}

fn left_boundary(text: &str, index: usize) -> bool {
    // A Unix-looking suffix inside another Windows drive is not the announced root.
    let bytes = text.as_bytes();
    if index >= 2
        && bytes[index - 1] == b':'
        && bytes[index - 2].is_ascii_alphabetic()
        && text[..index - 2]
            .chars()
            .next_back()
            .is_none_or(|ch| !ch.is_alphanumeric() && !matches!(ch, '_' | '-' | '.' | '/' | '\\'))
    {
        return false;
    }
    text[..index]
        .chars()
        .next_back()
        .is_none_or(|ch| !ch.is_alphanumeric() && !matches!(ch, '_' | '-' | '.' | '/' | '\\'))
}

fn right_boundary(text: &str, index: usize) -> bool {
    text[index..]
        .chars()
        .next()
        .is_none_or(|ch| !ch.is_alphanumeric() && !matches!(ch, '_' | '-' | '.'))
}

fn text_right_boundary(text: &str, index: usize) -> bool {
    right_boundary(text, index)
        || text[index..].chars().next().is_some_and(han_prose_boundary)
        || text[index..].strip_prefix('.').is_some_and(|rest| {
            rest.chars().next().is_none_or(|ch| {
                ch.is_whitespace() || matches!(ch, '<' | '>' | ')' | ']' | '}' | '\'' | '"' | '`')
            })
        })
}

fn root_starts_with(text: &str, root: &str) -> bool {
    text.get(..root.len()).is_some_and(|prefix| {
        if windows_variant(text)
            || windows_variant(root)
            || file_uri_windows_path(text)
            || file_uri_windows_path(root)
        {
            prefix.eq_ignore_ascii_case(root)
        } else {
            prefix == root
        }
    })
}

fn root_variants(from: &str, to: &str) -> Vec<(String, String)> {
    let (Some(normalized_from), Some(normalized_to)) = (normalized_root(from), normalized_root(to))
    else {
        return Vec::new();
    };
    let cross_platform = windows_path(from) != windows_path(to);
    // Forward slashes are native Windows path separators and need no extra JS/JSON escaping.
    let target = if cross_platform && windows_path(to) {
        normalized_to.replace('\\', "/")
    } else {
        normalized_to
    };
    let file_uri_target = file_uri_root(&target);
    let mut roots = Vec::new();
    for source in [from, normalized_from.as_str()] {
        roots.push((source.to_string(), target.clone()));
        roots.push((file_uri_root(source), file_uri_target.clone()));
        if windows_path(source) {
            let backward = source.replace('/', "\\");
            roots.push((source.replace('\\', "/"), target.replace('\\', "/")));
            roots.push((backward.clone(), target.clone()));
            roots.push((format!(r"\\?\{backward}"), target.clone()));
        }
    }
    let mut variants = Vec::new();
    for (mut source, mut target) in roots {
        if source.contains('/') {
            variants.push((source.replace('/', "\\/"), target.replace('/', "\\/")));
        }
        variants.push((source.clone(), target.clone()));
        for _ in 0..2 {
            if let (Ok(from), Ok(to)) = (
                serde_json::to_string(&source),
                serde_json::to_string(&target),
            ) {
                source = from[1..from.len() - 1].to_string();
                target = to[1..to.len() - 1].to_string();
                variants.push((source.clone(), target.clone()));
            }
        }
    }
    variants.sort_by_key(|variant| std::cmp::Reverse(variant.0.len()));
    variants.dedup();
    variants
}

fn path_suffix_end(
    text: &str,
    start: usize,
    root_end: usize,
    limit: usize,
    source_root: &str,
    left_context: &str,
) -> usize {
    let preceding = if start == 0 {
        left_context
    } else {
        &text[..start]
    };
    let allow_spaces =
        (start == 0 && left_context.is_empty()) || preceding.ends_with(['\'', '"', '`', '>']);
    let whole_path = start == 0 && left_context.is_empty();
    // Encoded Windows separators must match the root's escape depth; Unix \n/\r/\t are text escapes.
    let root = strip_windows_verbatim_prefix(source_root).as_bytes();
    let backslashes = if root.len() > 3 && root[0].is_ascii_alphabetic() && root[1] == b':' {
        let count = root[2..].iter().take_while(|ch| **ch == b'\\').count();
        if count > 0 && root.get(2 + count) != Some(&b'/') {
            count
        } else if root[2] == b'/' {
            1
        } else {
            0
        }
    } else {
        0
    };
    let mut end = root_end;
    if !text[root_end..limit].starts_with(['/', '\\']) {
        return end;
    }
    while end < limit {
        let rest = &text[end..limit];
        let ch = rest.chars().next().unwrap();
        if ch == ' ' && allow_spaces {
            let next = rest.trim_start();
            if next.starts_with(['/', '\\']) || windows_variant(next) {
                break;
            }
        }
        if ch == '\\' {
            if rest.starts_with("\\/") {
                end += 2;
                continue;
            }
            // A forward-root path inside text can be followed by code's JSON escapes.
            // Whole decoded path values remain native paths, including folders named n/r/t.
            if !whole_path
                && root.len() > 3
                && root[1] == b':'
                && root[2] == b'/'
                && escaped_control_boundary(rest)
            {
                break;
            }
            let count = rest.bytes().take_while(|ch| *ch == b'\\').count();
            if backslashes == 0 || count < backslashes {
                break;
            }
            end += count / backslashes * backslashes;
            continue;
        }
        if ch.is_alphanumeric()
            || matches!(
                ch,
                '/' | '_'
                    | '-'
                    | '.'
                    | '@'
                    | '$'
                    | '~'
                    | '+'
                    | '='
                    | ':'
                    | '%'
                    | '!'
                    | '#'
                    | '['
                    | ']'
                    | '('
                    | ')'
            )
            || (!ch.is_ascii() && !ch.is_control() && !ch.is_whitespace())
            || (allow_spaces && ch == ' ')
        {
            end += ch.len_utf8();
        } else {
            break;
        }
    }
    end
}

fn escaped_control_boundary(text: &str) -> bool {
    let remainder = text.trim_start_matches('\\');
    if let Some(unicode) = remainder.strip_prefix('u') {
        return unicode.len() >= 4 && unicode.as_bytes()[..4].iter().all(u8::is_ascii_hexdigit);
    }
    let mut chars = remainder.chars();
    if !chars
        .next()
        .is_some_and(|ch| matches!(ch, 'n' | 'r' | 't' | 'b' | 'f'))
    {
        return false;
    }
    chars
        .next()
        .is_none_or(|ch| !ch.is_alphanumeric() && !matches!(ch, '_' | '.'))
}

fn normalized_suffix(suffix: &str) -> String {
    let mut output = String::new();
    let mut separator = false;
    for ch in suffix.chars() {
        if matches!(ch, '/' | '\\') {
            if !separator {
                output.push('/');
            }
            separator = true;
        } else {
            output.push(ch);
            separator = false;
        }
    }
    output
}

fn replace_root_prefix(
    text: &str,
    variants: &[(String, String)],
    cut: usize,
    left_context: &str,
    sentence_boundary: bool,
) -> String {
    let mut result = String::new();
    let mut cursor = 0;
    for (index, _) in text[..cut].char_indices() {
        if index < cursor {
            continue;
        }
        if !boundary_with_context(text, index, left_context, sentence_boundary) {
            continue;
        }
        if let Some((from, to)) = variants.iter().find(|(from, _)| {
            index + from.len() <= cut
                && root_starts_with(&text[index..], from)
                && if sentence_boundary {
                    text_right_boundary(text, index + from.len())
                } else {
                    right_boundary(text, index + from.len())
                }
        }) {
            result.push_str(&text[cursor..index]);
            result.push_str(to);
            cursor = index + from.len();
            if windows_variant(from) != windows_variant(to) {
                let end = path_suffix_end(text, index, cursor, cut, from, left_context);
                result.push_str(&normalized_suffix(&text[cursor..end]));
                cursor = end;
            }
        }
    }
    result.push_str(&text[cursor..cut]);
    result
}

fn roots_are_invertible(a: &DirectoryRootMapping, b_real: &str, b_virtual: &str) -> bool {
    let same_real = identity_key(b_real) == identity_key(&a.real);
    let same_target = identity_key(b_virtual) == identity_key(&a.virtual_root);
    if same_real || same_target {
        return same_real && same_target;
    }
    // Nested targets must lie entirely inside the hole left by the source child.
    for (child, parent, real_child, real_parent) in [
        (b_virtual, a.virtual_root.as_str(), b_real, a.real.as_str()),
        (a.virtual_root.as_str(), b_virtual, a.real.as_str(), b_real),
    ] {
        if let Some(suffix) = root_suffix(child, parent) {
            let parent = normalized_root(real_parent).unwrap();
            let projected = join_root(&parent, &suffix);
            return root_suffix(real_child, real_parent).is_some()
                && root_suffix(&projected, real_child).is_some();
        }
    }
    true
}

fn home_is_compatible_with_root(home: &DirectoryRootMapping, other: &DirectoryRootMapping) -> bool {
    let same_real = identity_key(&home.real) == identity_key(&other.real);
    let same_virtual = identity_key(&home.virtual_root) == identity_key(&other.virtual_root);
    if same_real || same_virtual {
        return same_real && same_virtual;
    }
    // Home may enclose `other` (with hole preservation on restore) or be disjoint,
    // but `home` must never be strictly nested inside `other` on either side.
    root_suffix(&home.real, &other.real).is_none()
        && root_suffix(&home.virtual_root, &other.virtual_root).is_none()
}

fn tilde_root_variants(from: &str, tilde_target: &str) -> Vec<(String, String)> {
    let Some(normalized_from) = normalized_root(from) else {
        return Vec::new();
    };
    let mut roots = Vec::new();
    for source in [from, normalized_from.as_str()] {
        roots.push(source.to_string());
        roots.push(file_uri_root(source));
        if windows_path(source) {
            let backward = source.replace('/', "\\");
            roots.push(source.replace('\\', "/"));
            roots.push(backward.clone());
            roots.push(format!(r"\\?\{backward}"));
        }
    }
    let mut variants = Vec::new();
    for mut source in roots {
        let mut target = tilde_target.to_string();
        if source.contains('/') {
            variants.push((source.replace('/', "\\/"), target.replace('/', "\\/")));
        }
        variants.push((source.clone(), target.clone()));
        for _ in 0..2 {
            if let (Ok(escaped_from), Ok(escaped_to)) = (
                serde_json::to_string(&source),
                serde_json::to_string(&target),
            ) {
                source = escaped_from[1..escaped_from.len() - 1].to_string();
                target = escaped_to[1..escaped_to.len() - 1].to_string();
                variants.push((source.clone(), target.clone()));
            }
        }
    }
    variants.sort_by_key(|variant| std::cmp::Reverse(variant.0.len()));
    variants.dedup();
    variants
}
