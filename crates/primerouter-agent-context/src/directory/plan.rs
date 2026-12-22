use super::{request::CwdEvidence, valid_root};
use crate::automatic_context::{is_quoted, open_length, split};
use serde_json::Value;

pub(super) fn parse_blocks<'a>(blocks: impl IntoIterator<Item = (bool, &'a str)>) -> CwdEvidence {
    let mut result = CwdEvidence::Missing;
    for (system, text) in blocks {
        reminder(text, &mut result, system);
    }
    result
}

pub(super) fn extract(body: &Value) -> CwdEvidence {
    let mut result = CwdEvidence::Missing;
    for key in ["system", "messages"] {
        let Some(value) = body.get(key) else { continue };
        if key == "system" {
            content(value, &mut result, true);
        } else if let Some(messages) = value.as_array() {
            for message in messages {
                if matches!(message["role"].as_str(), Some("user" | "system")) {
                    let mut next = CwdEvidence::Missing;
                    content(&message["content"], &mut next, message["role"] == "system");
                    result.replace_if_announced(next);
                }
            }
        }
    }
    for text in super::native_plan::reminders(body) {
        let nested = parse_blocks([(false, text)]);
        let configured = body["safeguards"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|entry| {
                entry
                    .pointer("/classifier_context/permission_mode")
                    .and_then(Value::as_str)
                    == Some("plan")
            })
            .filter_map(|entry| {
                entry
                    .pointer("/classifier_context/rule_roots/userSettings")
                    .and_then(Value::as_str)
            })
            .filter_map(valid_root)
            .map(|root| {
                let separator = if super::windows_path(&root) {
                    '\\'
                } else {
                    '/'
                };
                format!("{}{separator}plans", root.trim_end_matches(['/', '\\']))
            })
            .filter_map(|root| super::identity_key(&root))
            .collect::<std::collections::BTreeSet<_>>();
        match nested {
            CwdEvidence::Root(root)
                if configured.len() == 1
                    && super::identity_key(&root)
                        .is_some_and(|root| configured.contains(&root)) =>
            {
                match &result {
                    CwdEvidence::Root(current)
                        if super::identity_key(current) == super::identity_key(&root) => {}
                    _ => result.include(Some(root)),
                }
            }
            _ => result = CwdEvidence::Blocked,
        }
    }
    result
}

fn content(value: &Value, result: &mut CwdEvidence, system: bool) {
    if let Some(text) = value.as_str() {
        reminder(text, result, system);
    } else if let Some(blocks) = value.as_array() {
        for block in blocks {
            if block["type"] == "text"
                && let Some(text) = block["text"].as_str()
            {
                reminder(text, result, system);
            }
        }
    }
}

fn reminder(text: &str, result: &mut CwdEvidence, system: bool) {
    let mut prose_before_context = false;
    for (complete, part) in split(text) {
        let part = part.trim();
        if let Some(length) = open_length(part) {
            let body = &part[length..];
            let body = if complete {
                body.strip_suffix("</system-reminder>").unwrap_or(body)
            } else {
                body
            };
            plan_sections(body, result, complete && !prose_before_context);
        } else if system && !part.starts_with('<') {
            plan_sections(part, result, true);
            prose_before_context |= !part.is_empty() && !part.starts_with("# Environment\n");
        } else if !part.is_empty() {
            prose_before_context = true;
        }
    }
}

fn plan_sections(text: &str, result: &mut CwdEvidence, complete: bool) {
    let normalized = text.replace("\r\n", "\n");
    let text = normalized.trim_start();
    if !text.starts_with("Plan mode is active.")
        && !text.starts_with("## Re-entering Plan Mode")
        && !text.starts_with("# Environment\n")
        && !(text.starts_with("Called the Read tool with the following input: ")
            && text.contains("\nResult of calling the Read tool:\n"))
        && !(text.starts_with("A plan file exists from plan mode at: ")
            && text.contains("\n\nPlan contents:\n"))
    {
        return;
    }
    let mut starts = Vec::new();
    for prefix in ["Plan mode is active.", "## Re-entering Plan Mode"] {
        for (position, _) in text.match_indices(prefix) {
            if (position == 0 || text[..position].ends_with("\n\n")) && !is_quoted(text, position) {
                starts.push(position);
            }
        }
    }
    if starts.is_empty() && !text.starts_with("A plan file exists from plan mode at: ") {
        return;
    }
    if !complete {
        *result = CwdEvidence::Blocked;
        return;
    }
    for line in text.lines() {
        if let Some(path) = line.strip_prefix("A plan file exists from plan mode at: ") {
            result.include(plan_root(path));
        }
    }
    if starts.is_empty() {
        return;
    }
    starts.sort_unstable();
    starts.push(text.len());
    for range in starts.windows(2) {
        let section = &text[range[0]..range[1]];
        if split(section)
            .iter()
            .any(|(closed, part)| *closed || open_length(part.trim_start()).is_some())
        {
            *result = CwdEvidence::Blocked;
            return;
        }
        plan_info(section, result);
    }
}

fn plan_info(body: &str, result: &mut CwdEvidence) {
    let normalized = body.replace("\r\n", "\n");
    let declarations = [
        "No plan file exists yet. You should create your plan at ",
        "A plan file already exists at ",
        "You are returning to plan mode after having previously exited it. A plan file exists at ",
    ]
    .into_iter()
    .flat_map(|prefix| normalized.match_indices(prefix))
    .filter(|(position, _)| {
        (*position == 0 || normalized[..*position].ends_with('\n'))
            && !is_quoted(&normalized, *position)
    })
    .take(2)
    .count();
    if declarations > 1 {
        *result = CwdEvidence::Blocked;
        return;
    }
    if let Some(reentry) = normalized
        .trim()
        .strip_prefix("## Re-entering Plan Mode\n\n")
    {
        let path = reentry.lines().next()
            .and_then(|line| line.strip_prefix("You are returning to plan mode after having previously exited it. A plan file exists at "))
            .and_then(|line| line.strip_suffix(" from your previous planning session."));
        result.include(path.and_then(plan_root));
        return;
    }
    let path = normalized
        .split_once("\n## Plan File Info:\n")
        .filter(|(_, info)| !info.contains("\n## Plan File Info:\n"))
        .and_then(|(_, info)| info.lines().next())
        .and_then(|line| {
            line.strip_prefix("No plan file exists yet. You should create your plan at ")
                .and_then(|line| line.strip_suffix(" using the Write tool.")
                    .or_else(|| line.strip_suffix(" using the Write tool if you need to.")))
                .or_else(|| {
                    line.strip_prefix("A plan file already exists at ")
                        .and_then(|line| {
                            line.strip_suffix(
                                ". You can read it and make incremental edits using the Edit tool.",
                            ).or_else(|| line.strip_suffix(". You can read it and make incremental edits using the Edit tool if you need to."))
                        })
                })
        });
    result.include(path.and_then(plan_root));
}

fn plan_root(path: &str) -> Option<String> {
    let path = valid_root(path)?;
    let windows = super::windows_path(&path);
    let separator = path.rfind(|ch| ch == '/' || (windows && ch == '\\'))?;
    let (root, file) = (&path[..separator], &path[separator + 1..]);
    if !file.ends_with(".md") || file == ".md" {
        return None;
    }
    if root.is_empty() || (windows && root.len() == 2) {
        valid_root(&path[..separator + 1])
    } else {
        valid_root(root)
    }
}
