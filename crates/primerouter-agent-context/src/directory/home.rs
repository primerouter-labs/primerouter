use super::{
    home_root, identity_key, is_claude_native_source, is_codex_native_source,
    request::CwdEvidence, windows_path,
};
use serde_json::Value;

pub(super) fn extract(
    source: &str,
    body: Option<&Value>,
    real_plan_directory: Option<&str>,
    real_cwd: Option<&str>,
) -> Option<String> {
    let structured = match body {
        Some(body) if is_claude_native_source(source) => {
            extract_claude(body, real_plan_directory)
        }
        Some(body) if is_codex_native_source(source) => extract_codex(body),
        Some(body) if source == "ANTIGRAVITY" => extract_antigravity(body),
        _ => CwdEvidence::Missing,
    };
    let cwd_home = real_cwd.and_then(home_root);
    match structured {
        CwdEvidence::Root(home) => {
            if let Some(cwd) = real_cwd
                && windows_path(&home) != windows_path(cwd)
            {
                return cwd_home;
            }
            Some(home)
        }
        CwdEvidence::Missing => cwd_home,
        CwdEvidence::Blocked => cwd_home,
    }
}

fn include_home(result: &mut CwdEvidence, candidate: Option<String>) {
    let Some(home) = candidate else {
        return;
    };
    match result {
        CwdEvidence::Blocked => {}
        CwdEvidence::Missing => *result = CwdEvidence::Root(home),
        CwdEvidence::Root(current) => {
            if identity_key(current) != identity_key(&home) {
                *result = CwdEvidence::Blocked;
            }
        }
    }
}

fn extract_claude(body: &Value, real_plan_directory: Option<&str>) -> CwdEvidence {
    let mut result = CwdEvidence::Missing;
    if let Some(safeguards) = body.get("safeguards").and_then(Value::as_array) {
        for entry in safeguards {
            let classifier = entry.get("classifier_context").unwrap_or(entry);
            if let Some(home_dir) = classifier.get("home_dir").and_then(Value::as_str) {
                include_home(&mut result, home_root(home_dir));
            }
            if let Some(user_settings) = classifier
                .pointer("/rule_roots/userSettings")
                .and_then(Value::as_str)
            {
                include_home(&mut result, home_root(user_settings));
            }
        }
    }
    if let Some(plan) = real_plan_directory {
        include_home(&mut result, home_root(plan));
    }
    result
}

fn extract_codex(body: &Value) -> CwdEvidence {
    let mut result = CwdEvidence::Missing;
    for text in collect_codex_instruction_texts(body) {
        extract_codex_skills_instructions_home(text, &mut result);
    }
    result
}

fn collect_codex_instruction_texts(body: &Value) -> Vec<&str> {
    let mut texts = Vec::new();
    let root = body
        .get("response")
        .filter(|v| v.is_object())
        .unwrap_or(body);
    for key in ["instructions", "system"] {
        if let Some(value) = root.get(key) {
            push_text_values(value, &mut texts);
        }
    }
    for key in ["input", "messages"] {
        if let Some(items) = root.get(key).and_then(Value::as_array) {
            for item in items {
                if matches!(
                    item.get("role").and_then(Value::as_str),
                    Some("system" | "developer" | "user")
                ) && let Some(content) = item.get("content")
                {
                    push_text_values(content, &mut texts);
                }
            }
        }
    }
    texts
}

fn extract_codex_skills_instructions_home(text: &str, result: &mut CwdEvidence) {
    let mut rest = text;
    while let Some(start) = rest.find("<skills_instructions>") {
        let after_open = &rest[start + "<skills_instructions>".len()..];
        let Some(end) = after_open.find("</skills_instructions>") else {
            break;
        };
        let block = &after_open[..end];
        let mut root_section = false;
        for line in block.lines() {
            let trimmed = line.trim();
            if trimmed == "### Skill roots" {
                root_section = true;
                continue;
            } else if trimmed.starts_with("### ") {
                root_section = false;
            }
            if root_section
                && let Some((alias, value)) = trimmed
                    .strip_prefix("- `")
                    .and_then(|s| s.split_once("` = `"))
                    .and_then(|(alias, val)| val.strip_suffix('`').map(|v| (alias, v)))
                && alias
                    .strip_prefix('r')
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                && is_codex_home_skill_root(value)
            {
                include_home(result, home_root(value));
            }
        }
        let mut cursor = block;
        while let Some(pos) = cursor.find("(file: ") {
            let after = &cursor[pos + "(file: ".len()..];
            let Some(close) = after.find(')') else {
                break;
            };
            let reference = after[..close].trim();
            if is_codex_home_skill_file(reference) {
                include_home(result, home_root(reference));
            }
            cursor = &after[close + 1..];
        }
        rest = &after_open[end + "</skills_instructions>".len()..];
    }
}

fn is_codex_home_skill_root(path: &str) -> bool {
    let norm = path.trim().replace('\\', "/");
    let trimmed = norm.trim_end_matches('/');
    let lower = if windows_path(path) {
        trimmed.to_ascii_lowercase()
    } else {
        trimmed.to_owned()
    };
    lower.ends_with("/.codex/skills/.system")
        || lower.ends_with("/.codex/skills")
        || lower.ends_with("/.agents/skills/.system")
        || lower.ends_with("/.agents/skills")
}

fn is_codex_home_skill_file(path: &str) -> bool {
    let norm = path.trim().replace('\\', "/");
    let lower = if windows_path(path) {
        norm.to_ascii_lowercase()
    } else {
        norm
    };
    lower.contains("/.codex/skills/") || lower.contains("/.agents/skills/")
}

fn extract_antigravity(body: &Value) -> CwdEvidence {
    let mut result = CwdEvidence::Missing;
    let mut texts = Vec::new();
    for pointer in ["/request/systemInstruction/parts", "/systemInstruction/parts"] {
        if let Some(parts) = body.pointer(pointer).and_then(Value::as_array) {
            for part in parts {
                if let Some(text) = part.get("text").and_then(Value::as_str) {
                    texts.push(text);
                }
            }
        }
    }
    if let Some(system) = body.get("system") {
        push_text_values(system, &mut texts);
    }
    if let Some(messages) = body.get("messages").and_then(Value::as_array) {
        for msg in messages {
            if matches!(
                msg.get("role").and_then(Value::as_str),
                Some("system" | "developer")
            ) && let Some(content) = msg.get("content")
            {
                push_text_values(content, &mut texts);
            }
        }
    }
    for text in texts {
        let mut rest = text;
        while let Some(start) = rest.find("<user_information>") {
            let after_open = &rest[start + "<user_information>".len()..];
            let Some(end) = after_open.find("</user_information>") else {
                break;
            };
            let block = &after_open[..end];
            for line in block.lines() {
                let trimmed = line.trim();
                if let Some(path) = trimmed
                    .strip_prefix("App Data Directory:")
                    .or_else(|| trimmed.strip_prefix("Artifact Directory Path:"))
                {
                    include_home(&mut result, home_root(path.trim()));
                }
            }
            rest = &after_open[end + "</user_information>".len()..];
        }
    }
    result
}

fn push_text_values<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
    match value {
        Value::String(text) => out.push(text.as_str()),
        Value::Array(items) => {
            for item in items {
                if matches!(
                    item.get("type").and_then(Value::as_str),
                    Some("text" | "input_text")
                ) && let Some(text) = item.get("text").and_then(Value::as_str)
                {
                    out.push(text);
                }
            }
        }
        _ => {}
    }
}
