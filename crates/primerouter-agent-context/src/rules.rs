use crate::directory::{UNKNOWN_AGENT, valid_agent_id};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use serde_json_path::JsonPath;
use std::collections::BTreeSet;
use std::sync::OnceLock;

pub const AGENT_RULE_SCHEMA_VERSION: u32 = 1;
pub const AGENT_RULE_CAPABILITY: &str = "agent-rules-v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentRuleDocument {
    pub schema_version: u32,
    pub rules: Vec<AgentRule>,
    #[serde(skip)]
    compiled: OnceLock<Result<Vec<CompiledAgentRule>, &'static str>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentRule {
    pub source: String,
    pub display_name: String,
    pub enabled: bool,
    pub coding_agent: bool,
    pub user_agent_regexes: Vec<String>,
    pub originator_regexes: Vec<String>,
    pub cwd: CwdExtractionRules,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CwdExtractionRules {
    pub extractors: Vec<CwdExtractor>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ExtractionAction {
    Set,
    Clear,
    Check,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ExtractionFormat {
    Value,
    Text,
    Xml,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CwdExtractor {
    pub selectors: Vec<String>,
    pub action: ExtractionAction,
    pub format: ExtractionFormat,
    #[serde(default)]
    pub scope: ExtractionScope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_regex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xml_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xml_value: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtractionScope {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts_with: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equals: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<ExtractionBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_with: Option<String>,
    #[serde(default)]
    pub first_section_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtractionBlock {
    pub start: String,
    pub end: String,
}

#[derive(Debug, Clone)]
pub(crate) struct CompiledAgentRule {
    pub source: String,
    pub coding_agent: bool,
    pub enabled: bool,
    pub ua: Vec<Regex>,
    pub originators: Vec<Regex>,
    pub cwd: Vec<CompiledExtractor>,
}

#[derive(Debug, Clone)]
pub(crate) struct CompiledExtractor {
    pub rule: CwdExtractor,
    pub selectors: Vec<JsonPath>,
    pub capture: Option<Regex>,
}

impl AgentRuleDocument {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.compiled_rules().map(|_| ())
    }

    pub(crate) fn compiled_rules(&self) -> Result<&[CompiledAgentRule], &'static str> {
        self.compiled
            .get_or_init(|| self.compile())
            .as_ref()
            .map(Vec::as_slice)
            .map_err(|error| *error)
    }

    fn compile(&self) -> Result<Vec<CompiledAgentRule>, &'static str> {
        if self.schema_version != AGENT_RULE_SCHEMA_VERSION || self.rules.is_empty() {
            return Err("Unsupported Agent rule schema or rule count");
        }
        let mut sources = BTreeSet::new();
        self.rules
            .iter()
            .map(|rule| {
                if !valid_agent_id(&rule.source)
                    || rule.source == UNKNOWN_AGENT
                    || !sources.insert(&rule.source)
                    || !safe(&rule.display_name, false)
                {
                    return Err("Agent identifier/display name must be valid and unique");
                }
                if rule.enabled
                    && rule.user_agent_regexes.is_empty()
                    && rule.originator_regexes.is_empty()
                {
                    return Err("Enabled Agent needs a header rule");
                }
                let ua = compile_headers(&rule.user_agent_regexes)?;
                let originators = compile_headers(&rule.originator_regexes)?;
                let cwd = {
                    let value = &rule.cwd;
                    let compiled = value
                        .extractors
                        .iter()
                        .map(|item| {
                            if item.selectors.is_empty() {
                                return Err("Invalid selector count");
                            }
                            let selectors = item
                                .selectors
                                .iter()
                                .map(|query| {
                                    if !safe(query, false) || !portable_selector(query) {
                                        return Err("Unsupported JSONPath selector");
                                    }
                                    JsonPath::parse(query).map_err(|_| "Invalid JSONPath selector")
                                })
                                .collect::<Result<Vec<_>, _>>()?;
                            let scope = &item.scope;
                            if item.format == ExtractionFormat::Value
                                && (item.action == ExtractionAction::Clear
                                    || scope.starts_with.is_some()
                                    || scope.equals.is_some()
                                    || scope.before.is_some()
                                    || scope.block.is_some()
                                    || scope.ends_with.is_some()
                                    || scope.first_section_only
                                    || item.capture_regex.is_some()
                                    || item.xml_root.is_some()
                                    || item.xml_value.is_some())
                            {
                                return Err(
                                    "VALUE extraction accepts only SET/CHECK and JSON selectors",
                                );
                            }
                            if item.format != ExtractionFormat::Xml
                                && (item.xml_root.is_some() || item.xml_value.is_some())
                                || item.format == ExtractionFormat::Xml
                                    && item.capture_regex.is_some()
                            {
                                return Err("Extraction contains unused format parameters");
                            }
                            for value in [
                                &scope.starts_with,
                                &scope.equals,
                                &scope.before,
                                &scope.ends_with,
                            ]
                            .into_iter()
                            .flatten()
                            {
                                if !safe(value, true) {
                                    return Err("Invalid extraction scope");
                                }
                            }
                            if scope.block.as_ref().is_some_and(|block| {
                                !safe(&block.start, true) || !safe(&block.end, true)
                            }) {
                                return Err("Invalid extraction block");
                            }
                            let capture = item
                                .capture_regex
                                .as_deref()
                                .map(|value| compile_regex(value, false))
                                .transpose()?;
                            if item.action != ExtractionAction::Clear
                                && item.format == ExtractionFormat::Text
                                && capture.as_ref().is_none_or(|regex| {
                                    !regex.capture_names().any(|name| name == Some("cwd"))
                                })
                            {
                                return Err("Text extraction needs a named cwd capture");
                            }
                            if item.format == ExtractionFormat::Xml
                                && [item.xml_root.as_deref(), item.xml_value.as_deref()]
                                    .iter()
                                    .any(|tag| tag.is_none_or(|tag| !valid_tag(tag)))
                            {
                                return Err("XML extraction needs valid root/value tags");
                            }
                            if item.action == ExtractionAction::Clear
                                && scope.equals.is_none()
                                && scope.starts_with.is_none()
                            {
                                return Err(
                                    "Directory removal requires an explicit declaration marker",
                                );
                            }
                            Ok(CompiledExtractor {
                                rule: item.clone(),
                                selectors,
                                capture,
                            })
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    compiled
                };
                Ok(CompiledAgentRule {
                    source: rule.source.clone(),
                    coding_agent: rule.coding_agent,
                    enabled: rule.enabled,
                    ua,
                    originators,
                    cwd,
                })
            })
            .collect()
    }

    pub fn baseline() -> Self {
        serde_json::from_str(include_str!("rules/baseline-v1.json"))
            .expect("reviewed Agent rule baseline")
    }
}

impl Default for AgentRuleDocument {
    fn default() -> Self {
        Self::baseline()
    }
}

fn compile_headers(values: &[String]) -> Result<Vec<Regex>, &'static str> {
    values
        .iter()
        .map(|value| compile_regex(value, true))
        .collect()
}

fn portable_selector(query: &str) -> bool {
    static SELECTOR: OnceLock<Regex> = OnceLock::new();
    let regex = SELECTOR.get_or_init(|| {
        let field = r"[A-Za-z_][A-Za-z0-9_]*";
        let literal = r#"(?:'[^'\\\r\n]*'|"[^"\\\r\n]*"|true|false|null|0|[1-9][0-9]{0,14})"#;
        let comparison = format!(r"@\.{field} *(?:==|!=) *{literal}");
        Regex::new(&format!(r#"\A\$(?:\.{field}|\[(?:\*|0|[1-9][0-9]{{0,8}}|'[^'\\\r\n]+'|"[^"\\\r\n]+"|\?\( *{comparison}(?: *(?:&&|\|\|) *{comparison})* *\))\])*\z"#)).expect("portable JSONPath grammar")
    });
    regex.is_match(query)
}

fn compile_regex(value: &str, insensitive: bool) -> Result<Regex, &'static str> {
    if !safe(value, false) {
        return Err("Invalid regular expression");
    }
    let mut normalized = String::new();
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            normalized.push(character);
            continue;
        }
        let escaped = characters
            .next()
            .ok_or("Unsupported regular expression escape")?;
        let replacement = match escaped {
            'd' => Some("[0-9]"),
            'D' => Some("[^0-9]"),
            'w' => Some("[A-Za-z0-9_]"),
            'W' => Some("[^A-Za-z0-9_]"),
            's' => Some(r"[\t\n\f\r ]"),
            'S' => Some(r"[^\t\n\f\r ]"),
            'b' => Some(r"(?-u:\b)"),
            'B' => Some(r"(?-u:\B)"),
            value if "nrtfavAzx\\.*+?()[]{}|^$/-".contains(value) => None,
            _ => return Err("Unsupported regular expression escape"),
        };
        if let Some(replacement) = replacement {
            normalized.push_str(replacement);
        } else {
            normalized.push('\\');
            normalized.push(escaped);
        }
    }
    RegexBuilder::new(&normalized)
        .case_insensitive(insensitive)
        .build()
        .map_err(|_| "Unsupported or invalid regular expression")
}

fn valid_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
fn safe(value: &str, multiline: bool) -> bool {
    !value.trim().is_empty()
        && !value
            .chars()
            .any(|c| c.is_control() && !(multiline && matches!(c, '\n' | '\r')))
}
