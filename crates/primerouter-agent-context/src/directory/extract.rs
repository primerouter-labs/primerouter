use super::{request::CwdEvidence, valid_root};
use crate::rules::{CompiledExtractor, ExtractionAction, ExtractionFormat};
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) fn command_shell(
    body: &Value,
    rules: &[CompiledExtractor],
    cwd: &str,
) -> Option<String> {
    let mut shells = std::collections::BTreeSet::new();
    for rule in rules.iter().filter(|rule| {
        rule.rule.format == ExtractionFormat::Xml && rule.rule.action == ExtractionAction::Set
    }) {
        for selector in &rule.selectors {
            let nodes = selector.query(body).all();
            for node in nodes {
                if !matches!(evaluate(node, rule), CwdEvidence::Root(root) if root == cwd) {
                    continue;
                }
                let tag = rule.rule.xml_root.as_deref()?;
                let texts: Vec<_> = match node {
                    Value::String(text) => vec![text.as_str()],
                    Value::Array(values) => values
                        .iter()
                        .filter(|value| {
                            matches!(value["type"].as_str(), Some("text" | "input_text"))
                        })
                        .filter_map(|value| value["text"].as_str())
                        .collect(),
                    _ => Vec::new(),
                };
                for text in texts {
                    match super::request::xml_environment_field(text, tag, "shell", |shell| {
                        let name = shell
                            .trim()
                            .rsplit(['/', '\\'])
                            .next()?
                            .to_ascii_lowercase();
                        match name.strip_suffix(".exe").unwrap_or(&name) {
                            "powershell" | "pwsh" => Some("powershell".to_string()),
                            "bash" | "sh" | "zsh" | "dash" | "fish" | "cmd" => Some(name),
                            _ => None,
                        }
                    }) {
                        CwdEvidence::Root(shell) => {
                            shells.insert(shell);
                        }
                        CwdEvidence::Blocked => return None,
                        CwdEvidence::Missing => {}
                    }
                }
            }
        }
    }
    (shells.len() == 1).then(|| shells.into_iter().next().unwrap())
}

pub(super) fn extract(body: &Value, rules: &[CompiledExtractor]) -> CwdEvidence {
    let mut selected: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (index, rule) in rules.iter().enumerate() {
        for selector in &rule.selectors {
            let nodes = selector.query(body).all();
            for node in nodes {
                let entry = selected.entry(node as *const Value as usize).or_default();
                if !entry.contains(&index) {
                    entry.push(index);
                }
            }
        }
    }
    // Initial declarations share a conflict group; later messages can update it.
    let mut groups = vec![Vec::new()];
    visit(body, &selected, &mut groups, 0, true);
    let mut result = CwdEvidence::Missing;
    for group in groups {
        let mut next = CwdEvidence::Missing;
        let mut checks = Vec::new();
        for (value, indices) in group {
            for index in indices {
                let rule = &rules[index];
                let evidence = evaluate(value, rule);
                if rule.rule.action == ExtractionAction::Check {
                    checks.push(evidence);
                } else {
                    match evidence {
                        CwdEvidence::Root(root) => next.include(Some(root)),
                        CwdEvidence::Blocked => next = CwdEvidence::Blocked,
                        CwdEvidence::Missing => {}
                    }
                }
            }
        }
        for check in checks {
            if matches!(next, CwdEvidence::Root(_)) || matches!(&result, CwdEvidence::Root(_)) {
                match check {
                    CwdEvidence::Root(root) => {
                        if matches!(next, CwdEvidence::Missing)
                            && let CwdEvidence::Root(previous) = &result
                        {
                            next.include(Some(previous.clone()));
                        }
                        next.include(Some(root));
                    }
                    CwdEvidence::Blocked => next = CwdEvidence::Blocked,
                    CwdEvidence::Missing => {}
                }
            }
        }
        result.replace_if_announced(next);
    }
    result
}

type EvidenceGroup<'a> = Vec<(&'a Value, Vec<usize>)>;

fn visit<'a>(
    value: &'a Value,
    selected: &BTreeMap<usize, Vec<usize>>,
    groups: &mut Vec<EvidenceGroup<'a>>,
    group: usize,
    envelope: bool,
) {
    if let Some(indices) = selected.get(&(value as *const Value as usize)) {
        groups[group].push((value, indices.clone()));
    }
    match value {
        Value::Array(values) => {
            for value in values {
                visit(value, selected, groups, group, false);
            }
        }
        Value::Object(values) => {
            const ORDER: [&str; 5] = ["system", "instructions", "messages", "input", "response"];
            for key in ORDER.into_iter().chain(
                values
                    .keys()
                    .filter(|key| !ORDER.contains(&key.as_str()))
                    .map(String::as_str),
            ) {
                let Some(value) = values.get(key) else {
                    continue;
                };
                if envelope
                    && matches!(key, "messages" | "input")
                    && let Some(messages) = value.as_array()
                {
                    if let Some(indices) = selected.get(&(value as *const Value as usize)) {
                        groups[group].push((value, indices.clone()));
                    }
                    for message in messages {
                        let id = groups.len();
                        groups.push(Vec::new());
                        visit(message, selected, groups, id, false);
                    }
                } else {
                    visit(
                        value,
                        selected,
                        groups,
                        group,
                        envelope && key == "response",
                    );
                }
            }
        }
        _ => {}
    }
}

fn evaluate(value: &Value, compiled: &CompiledExtractor) -> CwdEvidence {
    let rule = &compiled.rule;
    if rule.format == ExtractionFormat::Value {
        return match value.as_str() {
            Some(value) => valid_root(value)
                .map(CwdEvidence::Root)
                .unwrap_or(CwdEvidence::Blocked),
            None => CwdEvidence::Blocked,
        };
    }
    let texts: Vec<&str> = match value {
        Value::String(text) => vec![text],
        Value::Array(values) => values
            .iter()
            .filter(|value| {
                matches!(
                    value.get("type").and_then(Value::as_str),
                    Some("text" | "input_text")
                )
            })
            .filter_map(|value| value.get("text").and_then(Value::as_str))
            .collect(),
        _ => Vec::new(),
    };
    let mut result = CwdEvidence::Missing;
    for text in texts {
        let text = without_fences(text).replace("\r\n", "\n");
        let (text, stop) = match rule
            .scope
            .before
            .as_deref()
            .and_then(|marker| text.split_once(marker))
        {
            Some((before, _)) => (before, true),
            None => (text.as_str(), false),
        };
        let trimmed = text.trim();
        let applies = rule
            .scope
            .starts_with
            .as_deref()
            .is_none_or(|prefix| trimmed.starts_with(prefix))
            && rule
                .scope
                .equals
                .as_deref()
                .is_none_or(|literal| trimmed == literal);
        if !applies {
            if stop {
                break;
            } else {
                continue;
            }
        }
        if rule
            .scope
            .ends_with
            .as_deref()
            .is_some_and(|suffix| !trimmed.ends_with(suffix))
        {
            return CwdEvidence::Blocked;
        }
        if rule.action == ExtractionAction::Clear {
            return CwdEvidence::Blocked;
        }
        let scoped = if let Some(block) = &rule.scope.block {
            match block_ranges(text, &block.start, &block.end) {
                Ok(values) => values,
                Err(()) => return CwdEvidence::Blocked,
            }
        } else {
            vec![text]
        };
        for text in scoped {
            let text = if rule.scope.first_section_only {
                text.trim_start().split("\n\n").next().unwrap_or_default()
            } else {
                text
            };
            let evidence = if rule.format == ExtractionFormat::Xml {
                super::request::xml_environment(
                    text,
                    rule.xml_root.as_deref().unwrap_or_default(),
                    rule.xml_value.as_deref().unwrap_or_default(),
                )
            } else if let Some(regex) = &compiled.capture {
                let mut captured = CwdEvidence::Missing;
                for captures in regex.captures_iter(text) {
                    captured.include(
                        captures
                            .name("cwd")
                            .and_then(|value| valid_root(value.as_str())),
                    );
                }
                if matches!(captured, CwdEvidence::Missing)
                    && (rule.scope.starts_with.is_some() || rule.scope.block.is_some())
                {
                    CwdEvidence::Blocked
                } else {
                    captured
                }
            } else {
                CwdEvidence::Missing
            };
            match evidence {
                CwdEvidence::Root(root) => result.include(Some(root)),
                CwdEvidence::Blocked => return CwdEvidence::Blocked,
                CwdEvidence::Missing => {}
            }
        }
        if stop {
            break;
        }
    }
    result
}

fn without_fences(text: &str) -> String {
    let mut fenced = false;
    text.split_inclusive('\n')
        .map(|line| {
            if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
                fenced = !fenced;
                return "\n";
            }
            if fenced { "\n" } else { line }
        })
        .collect()
}

fn block_ranges<'a>(text: &'a str, start: &str, end: &str) -> Result<Vec<&'a str>, ()> {
    let mut values = Vec::new();
    let mut begin = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let marker = line.trim_end_matches(['\r', '\n']);
        if marker == start {
            if begin.is_some() {
                return Err(());
            }
            begin = Some(offset + line.len());
        } else if marker == end {
            values.push(&text[begin.take().ok_or(())?..offset]);
        }
        offset += line.len();
    }
    if begin.is_some() {
        return Err(());
    }
    Ok(values)
}
