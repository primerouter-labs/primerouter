use super::codex::CodexThreadAlgorithms;
use super::{
    AgentRequestContext, CwdExtractionStatus, UNKNOWN_AGENT, is_claude_native_source,
    is_codex_native_source, valid_root,
};
use crate::rules::AgentRuleDocument;
use primerouter_compat_contract::agent::CodexThreadContext;
use quick_xml::{Reader, events::Event};
use serde_json::Value;
use std::collections::BTreeMap;

fn header_source_with_rules(
    headers: &BTreeMap<String, String>,
    rules: &AgentRuleDocument,
) -> (String, Option<String>, bool) {
    let get = |name: &str| {
        headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim().to_string())
            .unwrap_or_default()
    };
    let ua = get("user-agent");
    let originator = get("originator");
    let Ok(compiled) = rules.compiled_rules() else {
        return (UNKNOWN_AGENT.to_string(), None, true);
    };
    let mut matched = compiled.iter().filter(|rule| {
        rule.enabled
            && ((!ua.is_empty() && rule.ua.iter().any(|regex| regex.is_match(&ua)))
                || (!originator.is_empty()
                    && rule
                        .originators
                        .iter()
                        .any(|regex| regex.is_match(&originator))))
    });
    let rule = matched.next();
    if matched.next().is_some() {
        (UNKNOWN_AGENT.to_string(), None, true)
    } else {
        let Some(rule) = rule else {
            return (UNKNOWN_AGENT.to_string(), None, false);
        };
        let versions: std::collections::BTreeSet<_> = rule
            .ua
            .iter()
            .flat_map(|regex| regex.captures_iter(&ua))
            .chain(
                rule.originators
                    .iter()
                    .flat_map(|regex| regex.captures_iter(&originator)),
            )
            .filter_map(|captures| captures.name("version").map(|version| version.as_str()))
            .filter(|version| {
                !version.is_empty()
                    && version.as_bytes()[0].is_ascii_digit()
                    && version.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'+')
                    })
            })
            .collect();
        let version =
            (versions.len() == 1).then(|| versions.into_iter().next().unwrap().to_string());
        (rule.source.clone(), version, false)
    }
}

#[derive(Default)]
pub(super) enum CwdEvidence {
    #[default]
    Missing,
    Root(String),
    Blocked,
}

impl CwdEvidence {
    pub(super) fn include(&mut self, root: Option<String>) {
        match (&*self, root) {
            (Self::Blocked, _) | (_, None) => *self = Self::Blocked,
            (Self::Root(current), Some(root)) if *current != root => *self = Self::Blocked,
            (Self::Missing, Some(root)) => *self = Self::Root(root),
            _ => {}
        }
    }
    pub(super) fn replace_if_announced(&mut self, next: Self) {
        if !matches!(next, Self::Missing) {
            *self = next;
        }
    }
}

pub(super) fn context(
    headers: &BTreeMap<String, String>,
    body: Option<&Value>,
) -> AgentRequestContext {
    context_with_rules(headers, body, &AgentRuleDocument::baseline())
}

pub(super) fn context_with_rules(
    headers: &BTreeMap<String, String>,
    body: Option<&Value>,
    document: &AgentRuleDocument,
) -> AgentRequestContext {
    let os = crate::platform::from_headers(headers);
    if document.validate().is_err() {
        return AgentRequestContext {
            client_operating_system: os,
            cwd_recovery_blocked: true,
            cwd_extraction_status: Some(CwdExtractionStatus::Blocked),
            ..Default::default()
        };
    }
    let (source, source_version, conflict) = header_source_with_rules(headers, document);
    let mut evidence = CwdEvidence::Missing;
    let mut coding_agent = false;
    let rule = document.compiled_rules().ok().and_then(|rules| {
        rules
            .iter()
            .find(|rule| rule.source == source && rule.enabled)
    });
    if let Some(rule) = rule {
        coding_agent = rule.coding_agent;
    }
    if let Some(rule) = rule
        && let Some(body) = body
    {
        evidence = super::extract::extract(body, &rule.cwd);
    }
    let plan = if is_claude_native_source(&source) {
        body.map(super::plan::extract).unwrap_or_default()
    } else {
        CwdEvidence::Missing
    };
    let command_shell = match (&evidence, body, rule) {
        (CwdEvidence::Root(cwd), Some(body), Some(rule)) if !conflict => {
            super::extract::command_shell(body, &rule.cwd, cwd)
        }
        _ => None,
    };
    let cwd_extraction_status = Some(if conflict || matches!(evidence, CwdEvidence::Blocked) {
        CwdExtractionStatus::Blocked
    } else if source == UNKNOWN_AGENT {
        CwdExtractionStatus::NotApplicable
    } else if matches!(evidence, CwdEvidence::Root(_)) {
        CwdExtractionStatus::Extracted
    } else {
        CwdExtractionStatus::Missing
    });
    let cwd_recovery_blocked = conflict || matches!(evidence, CwdEvidence::Blocked);
    let real_cwd = match evidence {
        CwdEvidence::Root(root) => Some(root),
        _ => None,
    };
    let real_plan_directory = match &plan {
        CwdEvidence::Root(root) => Some(root.clone()),
        _ => None,
    };
    let real_home = if !conflict {
        super::home::extract(
            &source,
            body,
            real_plan_directory.as_deref(),
            real_cwd.as_deref(),
        )
    } else {
        None
    };
    AgentRequestContext {
        codex_thread: is_codex_native_source(&source)
            .then(|| body.and_then(|body| CodexThreadContext::from_request(headers, body)))
            .flatten(),
        remote_tool_calls: body
            .map(|body| {
                super::execution::ExecutionScopes::collect(body, &Default::default()).remote_calls
            })
            .unwrap_or_default(),
        remote_tool_sessions: body
            .map(super::execution::remote_sessions)
            .unwrap_or_default(),
        real_plan_directory,
        plan_recovery_blocked: matches!(plan, CwdEvidence::Blocked),
        cwd_extraction_status,
        source,
        source_version,
        coding_agent,
        client_operating_system: os,
        command_shell,
        cwd_recovery_blocked,
        real_cwd,
        real_home,
    }
}

pub(super) fn xml_environment(text: &str, tag: &str, value_tag: &str) -> CwdEvidence {
    xml_environment_field(text, tag, value_tag, valid_root)
}

pub(super) fn xml_environment_field(
    text: &str,
    tag: &str,
    value_tag: &str,
    normalize: fn(&str) -> Option<String>,
) -> CwdEvidence {
    let text = text.trim();
    if !text.starts_with(&format!("<{tag}>")) {
        return CwdEvidence::Missing;
    }
    let mut reader = Reader::from_str(text);
    let mut depth: usize = 0;
    let mut roots = 0;
    let mut result = CwdEvidence::Missing;
    loop {
        match reader.read_event() {
            Ok(Event::Start(event)) => {
                if depth == 0 && event.name().as_ref() != tag.as_bytes() {
                    return CwdEvidence::Blocked;
                }
                if depth == 0 {
                    roots += 1;
                    if roots > 1 {
                        return CwdEvidence::Blocked;
                    }
                }
                if depth == 1 && event.name().as_ref() == value_tag.as_bytes() {
                    let Ok(raw) = reader.read_text(event.name()) else {
                        return CwdEvidence::Blocked;
                    };
                    let Ok(decoded) = raw.decode() else {
                        return CwdEvidence::Blocked;
                    };
                    if decoded.contains('<') {
                        return CwdEvidence::Blocked;
                    }
                    let Ok(value) = quick_xml::escape::unescape(&decoded) else {
                        return CwdEvidence::Blocked;
                    };
                    result.include(normalize(&value));
                    continue;
                }
                depth += 1;
            }
            Ok(Event::End(_)) => {
                let Some(value) = depth.checked_sub(1) else {
                    return CwdEvidence::Blocked;
                };
                depth = value;
            }
            Ok(Event::Empty(event))
                if depth == 1 && event.name().as_ref() == value_tag.as_bytes() =>
            {
                return CwdEvidence::Blocked;
            }
            Ok(Event::DocType(_) | Event::Decl(_) | Event::PI(_)) => return CwdEvidence::Blocked,
            Ok(Event::Text(event)) if depth == 0 => {
                if event.decode().is_err()
                    || event.decode().is_ok_and(|value| !value.trim().is_empty())
                {
                    return CwdEvidence::Blocked;
                }
            }
            Ok(Event::Eof) => {
                return if depth == 0 {
                    result
                } else {
                    CwdEvidence::Blocked
                };
            }
            Err(_) => return CwdEvidence::Blocked,
            _ => {}
        }
    }
}
