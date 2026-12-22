use super::DirectoryMapping;
use serde_json::{Map, Value};
use std::collections::BTreeSet;

mod javascript;
mod powershell;
mod shell;

#[derive(Default)]
pub(super) struct ExecutionScopes {
    pub remote_calls: BTreeSet<String>,
    pub remote_sessions: BTreeSet<String>,
}

pub(super) struct Invocation<'a> {
    pub name: String,
    pub id: Option<&'a str>,
    pub field: &'static str,
    pub arguments: &'a Value,
    pub container: Option<&'static str>,
}

pub(super) fn invocation(object: &Map<String, Value>) -> Option<Invocation<'_>> {
    if let Some(call) = object.get("functionCall").and_then(Value::as_object) {
        let name = call.get("name")?.as_str()?.to_string();
        let arguments = call.get("args")?;
        return Some(Invocation {
            name,
            arguments,
            field: "args",
            container: Some("functionCall"),
            id: ["id", "callId", "call_id"]
                .into_iter()
                .find_map(|key| call.get(key).and_then(Value::as_str)),
        });
    }
    let kind = object.get("type").and_then(Value::as_str);
    let (name, arguments, field, container) = match kind {
        Some("function_call") => (
            object.get("name")?,
            object.get("arguments")?,
            "arguments",
            None,
        ),
        Some("custom_tool_call") => (object.get("name")?, object.get("input")?, "input", None),
        Some("tool_use") => (object.get("name")?, object.get("input")?, "input", None),
        Some("function") => {
            let function = object.get("function")?;
            (
                function.get("name")?,
                function.get("arguments")?,
                "arguments",
                Some("function"),
            )
        }
        _ => return None,
    };
    let name = name.as_str()?;
    let name = object
        .get("namespace")
        .and_then(Value::as_str)
        .map(|namespace| format!("{namespace}.{name}"))
        .unwrap_or_else(|| name.to_string());
    Some(Invocation {
        name,
        arguments,
        field,
        container,
        id: ["call_id", "callId", "id"]
            .into_iter()
            .find_map(|key| object.get(key).and_then(Value::as_str)),
    })
}

fn remote_name(name: &str) -> bool {
    let parts = name
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    parts.iter().enumerate().any(|(index, part)| {
        (part.eq_ignore_ascii_case("ssh") || part.eq_ignore_ascii_case("sftp"))
            && (parts.len() == 1
                || parts.get(index + 1).is_some_and(|next| {
                    matches!(
                        next.to_ascii_lowercase().as_str(),
                        "exec"
                            | "execute"
                            | "run"
                            | "command"
                            | "read"
                            | "write"
                            | "upload"
                            | "download"
                            | "connect"
                            | "disconnect"
                            | "list"
                    )
                }))
    })
}

fn session(value: &Value) -> Option<String> {
    ["session_id", "sessionId"]
        .into_iter()
        .find_map(|key| value.get(key))
        .and_then(|value| match value {
            Value::String(value) => Some(value.clone()),
            Value::Number(value) => Some(value.to_string()),
            _ => None,
        })
        .filter(|value| !value.is_empty())
}

pub(super) fn decoded(value: &Value) -> Value {
    value
        .as_str()
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_else(|| value.clone())
}

fn remote_arguments(name: &str, value: &Value, sessions: &BTreeSet<String>) -> bool {
    let value = decoded(value);
    if remote_name(name) || session(&value).is_some_and(|id| sessions.contains(&id)) {
        return true;
    }
    let target = [
        "host",
        "hostname",
        "ssh_host",
        "server",
        "server_id",
        "connection_id",
        "connectionId",
    ]
    .into_iter()
    .any(|key| {
        value
            .get(key)
            .is_some_and(|value| value.as_str().is_some_and(|text| !text.trim().is_empty()))
    });
    target
        && [
            "command",
            "cmd",
            "commands",
            "script",
            "path",
            "remote_path",
            "remotePath",
        ]
        .into_iter()
        .any(|key| value.get(key).is_some())
}

fn has_remote_command(value: &Value, sessions: &BTreeSet<String>) -> bool {
    let value = decoded(value);
    match value {
        Value::String(text) => {
            // Parse a recognized tool wrapper as JavaScript. Applying Shell's
            // unknown-command fallback to JS can turn mkdirSync into rsync
            // evidence and leave the associated local result unmapped.
            javascript::wrapper_contains_remote(&text, sessions).unwrap_or_else(|| {
                shell::contains_remote(&text) || javascript::contains_remote(&text, sessions)
            })
        }
        Value::Object(object) => object.iter().any(|(key, value)| {
            command_field(key)
                && match value {
                    Value::String(text) => shell::contains_remote(text),
                    Value::Array(values) => shell::contains_remote_argv(values),
                    _ => false,
                }
        }),
        _ => false,
    }
}

pub(super) fn result_id(object: &Map<String, Value>) -> Option<&str> {
    if let Some(response) = object.get("functionResponse").and_then(Value::as_object) {
        return ["id", "callId", "call_id"]
            .into_iter()
            .find_map(|key| response.get(key).and_then(Value::as_str));
    }
    match object.get("type").and_then(Value::as_str) {
        Some(
            "function_result"
            | "custom_tool_result"
            | "function_call_output"
            | "custom_tool_call_output",
        ) => object
            .get("callId")
            .or_else(|| object.get("call_id"))
            .and_then(Value::as_str),
        Some("tool_result") => object.get("tool_use_id").and_then(Value::as_str),
        _ if object.get("role").and_then(Value::as_str) == Some("tool") => {
            object.get("tool_call_id").and_then(Value::as_str)
        }
        _ => None,
    }
}

fn collect_conversation_items<'a>(root: &'a Value, items: &mut Vec<&'a Value>) {
    for field in ["input", "messages", "output", "choices"] {
        for item in root
            .get(field)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            items.push(item);
            for block in item
                .get("content")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                items.push(block);
            }
            for call in item
                .get("tool_calls")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                items.push(call);
            }
            if let Some(message) = item.get("message") {
                for call in message
                    .get("tool_calls")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    items.push(call);
                }
            }
        }
    }
    for content in root
        .get("contents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        items.push(content);
        for part in content
            .get("parts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            items.push(part);
        }
    }
    for candidate in root
        .get("candidates")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        items.push(candidate);
        for part in candidate
            .pointer("/content/parts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            items.push(part);
        }
    }
}

fn conversation_items(body: &Value) -> Vec<&Value> {
    let mut items = Vec::new();
    collect_conversation_items(body, &mut items);
    for wrapper in ["request", "response"] {
        if let Some(inner) = body.get(wrapper).filter(|value| value.is_object()) {
            collect_conversation_items(inner, &mut items);
        }
    }
    if body.get("type").is_some()
        || body.get("functionCall").is_some()
        || body.get("functionResponse").is_some()
    {
        items.push(body);
    }
    items
}

impl ExecutionScopes {
    pub fn collect(body: &Value, sessions: &BTreeSet<String>) -> Self {
        let mut scopes = Self {
            remote_sessions: sessions.clone(),
            ..Self::default()
        };
        scopes.observe(body);
        scopes
    }

    pub fn observe(&mut self, body: &Value) {
        let items = conversation_items(body);
        // Wire conversations are ordered. A remote terminal's result can identify
        // a session used by later write_stdin calls in the same history.
        for item in items {
            let Some(object) = item.as_object() else {
                continue;
            };
            if let Some(call) = invocation(object) {
                if (remote_arguments(&call.name, call.arguments, &self.remote_sessions)
                    || has_remote_command(call.arguments, &self.remote_sessions))
                    && let Some(id) = call.id
                {
                    self.remote_calls.insert(id.to_string());
                }
            } else if result_id(object).is_some_and(|id| self.remote_calls.contains(id)) {
                let output = object
                    .get("output")
                    .or_else(|| object.get("content"))
                    .or_else(|| {
                        object
                            .get("functionResponse")
                            .and_then(|response| response.get("response"))
                    });
                if let Some(id) = output.and_then(|value| session(&decoded(value))) {
                    self.remote_sessions.insert(id);
                }
            }
        }
    }
}

fn command_field(key: &str) -> bool {
    matches!(key, "command" | "cmd" | "commands" | "script" | "chars")
}

fn local_connection_file(key: &str) -> bool {
    matches!(
        key,
        "identity_file"
            | "identityFile"
            | "private_key_path"
            | "privateKeyPath"
            | "known_hosts"
            | "knownHosts"
            | "ssh_config"
            | "sshConfig"
            | "local_path"
            | "localPath"
            | "local_file"
            | "localFile"
            | "local_directory"
            | "localDirectory"
    )
}

pub(super) fn map_arguments(
    mapping: &DirectoryMapping,
    name: &str,
    value: &mut Value,
    restore: bool,
    scopes: &ExecutionScopes,
) {
    if let Some(text) = value.as_str() {
        if let Ok(mut decoded) = serde_json::from_str::<Value>(text) {
            let original = decoded.clone();
            map_arguments(mapping, name, &mut decoded, restore, scopes);
            if original != decoded {
                let leading = text.len() - text.trim_start().len();
                let trailing = text.trim_end().len();
                *value = Value::String(format!(
                    "{}{}{}",
                    &text[..leading],
                    serde_json::to_string(&decoded).expect("JSON value"),
                    &text[trailing..]
                ));
            }
        } else if !remote_arguments(name, value, &scopes.remote_sessions) {
            *value = Value::String(if name.rsplit('.').next() == Some("exec") {
                javascript::map(mapping, text, restore, &scopes.remote_sessions)
            } else {
                shell::map(mapping, text, restore)
            });
        }
        return;
    }
    let remote = remote_arguments(name, value, &scopes.remote_sessions);
    if let Some(object) = value.as_object_mut() {
        for (key, value) in object {
            if remote {
                if local_connection_file(key) {
                    mapping.map_json_scoped(value, restore, scopes);
                }
            } else if command_field(key) {
                match value {
                    Value::String(text) => *text = shell::map(mapping, text, restore),
                    Value::Array(values) => shell::map_argv(mapping, values, restore),
                    _ => mapping.map_json_scoped(value, restore, scopes),
                }
            } else {
                mapping.map_json_scoped(value, restore, scopes);
            }
        }
    } else {
        mapping.map_json_scoped(value, restore, scopes);
    }
}

pub(super) fn remote_sessions(body: &Value) -> BTreeSet<String> {
    ExecutionScopes::collect(body, &BTreeSet::new()).remote_sessions
}
