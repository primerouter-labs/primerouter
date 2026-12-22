use super::execution::{ExecutionScopes, invocation, result_id};
use crate::automatic_context::{open_length, split};
use serde_json::Value;
use std::collections::BTreeSet;
use std::ops::Range;

fn local_listing(arguments: &Value) -> bool {
    let Some(command) = arguments.get("command").and_then(Value::as_str) else {
        return false;
    };
    let command = command.trim();
    if command.contains([
        '\n', '\r', ';', '|', '&', '<', '>', '$', '`', '(', ')', '*', '?', '[', ']', '{', '}', '~',
        '#', '!',
    ]) {
        return false;
    }
    let Ok(words) = shell_words::split(command) else {
        return false;
    };
    matches!(
        words.first().map(String::as_str),
        Some("ls" | "/bin/ls" | "pwd" | "/bin/pwd" | "/usr/bin/pwd")
    ) && words
        .iter()
        .skip(1)
        // With shell expressions excluded, decoded relative operands remain local.
        .all(|word| !word.is_empty() && !word.chars().any(char::is_control))
}

fn native_plan(text: &str) -> bool {
    let text = text.trim_start();
    let Some(length) = open_length(text) else {
        return false;
    };
    text[length..].trim_start().starts_with(
        "Plan mode is active. The user indicated that they do not want you to execute yet -- you MUST NOT make any edits",
    )
}

fn budget(text: &str) -> bool {
    let normalized = text.replace("\r\n", "\n");
    let text = normalized.trim();
    open_length(text)
        .and_then(|length| text[length..].trim().strip_prefix("<total_tokens>"))
        .and_then(|value| value.strip_suffix(" tokens left</total_tokens>\n</system-reminder>"))
        .is_some_and(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
}

fn suffix(text: &str) -> Option<Range<usize>> {
    let parts = split(text);
    for (index, (_, part)) in parts.iter().enumerate() {
        if !native_plan(part)
            || parts[index + 1..]
                .iter()
                .any(|(closed, part)| !closed || !budget(part))
        {
            continue;
        }
        let start = part.as_ptr() as usize - text.as_ptr() as usize;
        // A native harness reminder is a separate trailing envelope, not an
        // example within a file's text or an inline fragment of command output.
        if start == 0 || text[..start].ends_with("\n\n") {
            return Some(start..start + part.len());
        }
    }
    None
}

fn locations(body: &Value) -> Vec<(String, Range<usize>)> {
    let scopes = ExecutionScopes::collect(body, &BTreeSet::new());
    let mut local = BTreeSet::new();
    let mut output = Vec::new();
    for (index, message) in body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        for (block_index, block) in message["content"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let Some(object) = block.as_object() else {
                continue;
            };
            if message["role"] == "assistant"
                && let Some(call) = invocation(object)
                && call.name == "Bash"
                && local_listing(call.arguments)
                && let Some(id) = call.id
                && !scopes.remote_calls.contains(id)
            {
                local.insert(id.to_string());
            }
            if message["role"] != "user" || !result_id(object).is_some_and(|id| local.contains(id))
            {
                continue;
            }
            let pointer = format!("/messages/{index}/content/{block_index}/content");
            if let Some(text) = block["content"].as_str() {
                if let Some(range) = suffix(text) {
                    output.push((pointer, range));
                }
            } else if let Some(blocks) = block["content"].as_array() {
                // File/data blocks preceding the suffix are never scanned.
                if let Some((position, last)) = blocks.iter().enumerate().next_back()
                    && last["type"] == "text"
                    && let Some(text) = last["text"].as_str()
                    && let Some(range) = suffix(text)
                {
                    output.push((format!("{pointer}/{position}/text"), range));
                }
            }
        }
    }
    output
}

pub(super) fn reminders(body: &Value) -> Vec<&str> {
    locations(body)
        .into_iter()
        .filter_map(|(pointer, range)| body.pointer(&pointer)?.as_str()?.get(range))
        .collect()
}
