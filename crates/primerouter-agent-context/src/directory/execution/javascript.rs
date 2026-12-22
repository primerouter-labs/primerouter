use super::{DirectoryMapping, local_connection_file, remote_name, shell};
use std::collections::BTreeSet;
use std::ops::Range;
use tree_sitter::Node;

fn literal(raw: &str) -> Option<String> {
    if raw.starts_with('"') {
        return serde_json::from_str(raw).ok();
    }
    let body = if let Some(body) = raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        body
    } else {
        let body = raw.strip_prefix('`')?.strip_suffix('`')?;
        if body.contains("${") {
            return None;
        }
        body
    };
    let mut json = String::from("\"");
    let mut chars = body.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => json.push_str("\\\""),
            '\\' => match chars.next()? {
                '\'' => json.push('\''),
                '`' => json.push('`'),
                '\n' => {}
                'x' => {
                    let first = chars.next()?;
                    let second = chars.next()?;
                    if !first.is_ascii_hexdigit() || !second.is_ascii_hexdigit() {
                        return None;
                    }
                    json.push_str("\\u00");
                    json.push(first);
                    json.push(second);
                }
                next => {
                    json.push('\\');
                    json.push(next);
                }
            },
            '\n' => json.push_str("\\n"),
            '\r' => json.push_str("\\r"),
            '\t' => json.push_str("\\t"),
            _ => json.push(ch),
        }
    }
    json.push('"');
    serde_json::from_str(&json).ok()
}

fn quoted(value: &str, single: bool) -> String {
    let json = serde_json::to_string(value).expect("string serialization");
    if single {
        format!(
            "'{}'",
            json[1..json.len() - 1]
                .replace("\\\"", "\"")
                .replace('\'', "\\'")
        )
    } else {
        json
    }
}

fn key(pair: Node<'_>, text: &str) -> Option<String> {
    let key = pair.child_by_field_name("key")?;
    let raw = key.utf8_text(text.as_bytes()).ok()?;
    if key.kind() == "property_identifier" {
        Some(raw.to_string())
    } else {
        literal(raw)
    }
}

fn template_tag<'a>(node: Node<'_>, text: &'a str) -> Option<&'a str> {
    let call = node.parent()?;
    if call.kind() != "call_expression" || call.child_by_field_name("arguments")?.id() != node.id()
    {
        return None;
    }
    call.child_by_field_name("function")?
        .utf8_text(text.as_bytes())
        .ok()
}

fn command_value(mut node: Node<'_>, text: &str) -> bool {
    if node.kind() == "template_string" && template_tag(node, text).is_some() {
        node = node.parent().expect("tagged template parent");
    }
    node.parent()
        .filter(|parent| parent.kind() == "pair")
        .and_then(|pair| key(pair, text))
        .is_some_and(|key| super::command_field(&key))
}

fn template_body_safe(body: &str) -> bool {
    let mut chars = body.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' if chars.next().is_none() => return false,
            '`' => return false,
            '$' if chars.peek() == Some(&'{') => return false,
            _ => {}
        }
    }
    true
}

fn template(
    node: Node<'_>,
    text: &str,
    mapping: Option<(&DirectoryMapping, bool)>,
    edits: &mut Vec<(Range<usize>, String)>,
) -> bool {
    let raw = &text[node.byte_range()];
    let mut prefix = "__primerouter_js_value_".to_string();
    while raw.contains(&prefix)
        || mapping.is_some_and(|(mapping, restore)| {
            mapping
                .variants(restore)
                .iter()
                .any(|(_, target)| target.contains(&prefix))
        })
    {
        prefix.push('_');
    }
    let mut substitutions = Vec::new();
    // Shell parsing sees inert words; JavaScript expressions retain their exact source.
    let mut encoded = String::new();
    let mut start = node.start_byte();
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if child.kind() == "template_substitution" {
            encoded.push_str(&text[start..child.start_byte()]);
            let placeholder = format!("{prefix}{}__", substitutions.len());
            encoded.push_str(&placeholder);
            substitutions.push((placeholder, &text[child.byte_range()]));
            start = child.end_byte();
        }
    }
    encoded.push_str(&text[start..node.end_byte()]);
    if let Some(tag) = template_tag(node, text) {
        let body = &encoded[1..encoded.len() - 1];
        let remote = shell::contains_remote(body);
        if let Some((mapping, restore)) = mapping {
            let project = |value: &str| {
                if command_value(node, text) || remote {
                    shell::map(mapping, value, restore)
                } else {
                    mapping.map_text(value, restore)
                }
            };
            let mut projected = project(body);
            let cooked_matches = tag == "String.raw"
                || literal(&encoded).is_some_and(|cooked| {
                    literal(&format!("`{projected}`"))
                        .is_some_and(|value| value == project(&cooked))
                });
            let replacement =
                if projected != body && template_body_safe(&projected) && cooked_matches {
                    // Tags observe raw spellings as well as cooked strings; do not re-encode them.
                    for (placeholder, expression) in substitutions {
                        projected = projected.replace(&placeholder, expression);
                    }
                    format!("`{projected}`")
                } else {
                    raw.to_string()
                };
            edits.push((node.byte_range(), replacement));
        }
        return remote;
    }
    let Some(value) = literal(&encoded) else {
        edits.push((node.byte_range(), raw.to_string()));
        return false;
    };
    let remote = shell::contains_remote(&value);
    if let Some((mapping, restore)) = mapping {
        let projected = if command_value(node, text) || remote {
            shell::map(mapping, &value, restore)
        } else {
            mapping.map_text(&value, restore)
        };
        let replacement = if projected == value {
            raw.to_string()
        } else {
            let json = serde_json::to_string(&projected).expect("string serialization");
            let mut body = json[1..json.len() - 1]
                .replace("\\\"", "\"")
                .replace('`', "\\`")
                .replace("${", "\\${");
            for (placeholder, expression) in substitutions {
                body = body.replace(&placeholder, expression);
            }
            format!("`{body}`")
        };
        edits.push((node.byte_range(), replacement));
    }
    remote
}

fn tool_function(function: &str) -> bool {
    function.strip_prefix("tools.").is_some_and(|name| {
        !name.is_empty()
            && name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    })
}

fn argument_function<'a>(node: Node<'_>, text: &'a str) -> Option<&'a str> {
    node.parent()
        .filter(|parent| parent.kind() == "arguments")
        .and_then(|arguments| arguments.parent())
        .filter(|call| call.kind() == "call_expression")
        .and_then(|call| call.child_by_field_name("function"))
        .and_then(|function| function.utf8_text(text.as_bytes()).ok())
        .filter(|function| tool_function(function) || remote_name(function))
}

fn block_shadows(node: Node<'_>, text: &str, name: &str) -> bool {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).any(|child| {
        if child.kind() == "lexical_declaration" {
            let mut cursor = child.walk();
            child.named_children(&mut cursor).any(|binding| {
                binding
                    .child_by_field_name("name")
                    .is_some_and(|binding| binding.utf8_text(text.as_bytes()) == Ok(name))
            })
        } else {
            matches!(
                child.kind(),
                "function_declaration" | "generator_function_declaration" | "class_declaration"
            ) && child
                .child_by_field_name("name")
                .is_some_and(|binding| binding.utf8_text(text.as_bytes()) == Ok(name))
        }
    })
}

fn bound_argument_calls(node: Node<'_>, text: &str, name: &str, after: usize) -> (bool, bool) {
    if matches!(
        node.kind(),
        "function_declaration"
            | "function_expression"
            | "arrow_function"
            | "generator_function_declaration"
            | "generator_function"
            | "class_declaration"
            | "class"
            | "for_statement"
            | "for_in_statement"
            | "switch_statement"
            | "catch_clause"
    ) || (node.kind() == "statement_block" && block_shadows(node, text, name))
    {
        return (false, false);
    }
    if node.kind() == "identifier"
        && node.start_byte() >= after
        && node.utf8_text(text.as_bytes()) == Ok(name)
        && let Some(function) = argument_function(node, text)
    {
        return (true, remote_name(function));
    }
    let mut result = (false, false);
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        let (tool, remote) = bound_argument_calls(child, text, name, after);
        result.0 |= tool;
        result.1 |= remote;
    }
    result
}

fn object_argument_calls(node: Node<'_>, text: &str) -> (bool, bool) {
    if let Some(function) = argument_function(node, text) {
        return (true, remote_name(function));
    }
    // Follow a direct const binding through unshadowed blocks. Do not infer
    // ownership from an unused declaration or enter an uncalled function.
    let Some(binding) = node.parent().filter(|parent| {
        parent.kind() == "variable_declarator"
            && parent.child_by_field_name("value").map(|value| value.id()) == Some(node.id())
    }) else {
        return (false, false);
    };
    let Some(name) = binding
        .child_by_field_name("name")
        .filter(|name| name.kind() == "identifier")
        .and_then(|name| name.utf8_text(text.as_bytes()).ok())
    else {
        return (false, false);
    };
    let Some(scope) = binding
        .parent()
        .filter(|declaration| {
            declaration.kind() == "lexical_declaration"
                && declaration
                    .child(0)
                    .is_some_and(|kind| kind.kind() == "const")
        })
        .and_then(|declaration| declaration.parent())
        .filter(|scope| matches!(scope.kind(), "program" | "statement_block"))
    else {
        return (false, false);
    };
    let mut result = (false, false);
    let mut cursor = scope.walk();
    for child in scope.named_children(&mut cursor) {
        let (tool, remote) = bound_argument_calls(child, text, name, binding.end_byte());
        result.0 |= tool;
        result.1 |= remote;
    }
    result
}

fn remote_object(node: Node<'_>, text: &str, sessions: &BTreeSet<String>) -> bool {
    if node.kind() != "object" {
        return false;
    }
    // Target/session fields need an actual tool argument owner.
    let (tool, remote) = object_argument_calls(node, text);
    if remote {
        return true;
    }
    if !tool {
        return false;
    }
    let mut target = false;
    let mut operation = false;
    let mut cursor = node.walk();
    for pair in node.named_children(&mut cursor) {
        let Some(name) = key(pair, text) else {
            continue;
        };
        if matches!(name.as_str(), "session_id" | "sessionId")
            && let Some(raw) = pair
                .child_by_field_name("value")
                .and_then(|value| value.utf8_text(text.as_bytes()).ok())
            && let Ok(value) = serde_json::from_str::<serde_json::Value>(raw)
            && sessions.contains(
                &value
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| value.to_string()),
            )
        {
            return true;
        }
        if matches!(
            name.as_str(),
            "host"
                | "hostname"
                | "ssh_host"
                | "server"
                | "server_id"
                | "connection_id"
                | "connectionId"
        ) {
            target |= pair
                .child_by_field_name("value")
                .and_then(|value| value.utf8_text(text.as_bytes()).ok())
                .and_then(literal)
                .is_some_and(|value| !value.trim().is_empty());
        }
        operation |= matches!(
            name.as_str(),
            "command" | "cmd" | "commands" | "script" | "path" | "remote_path" | "remotePath"
        );
    }
    target && operation
}

fn walk(
    node: Node<'_>,
    text: &str,
    mapping: Option<(&DirectoryMapping, bool)>,
    edits: &mut Vec<(Range<usize>, String)>,
    sessions: &BTreeSet<String>,
) -> bool {
    let raw = node.utf8_text(text.as_bytes()).unwrap_or_default();
    if remote_object(node, text, sessions) {
        let mut cursor = node.walk();
        for pair in node.named_children(&mut cursor) {
            if let Some(value) = pair.child_by_field_name("value") {
                if key(pair, text)
                    .as_deref()
                    .is_some_and(local_connection_file)
                {
                    walk(value, text, mapping, edits, sessions);
                } else {
                    edits.push((
                        value.byte_range(),
                        value
                            .utf8_text(text.as_bytes())
                            .unwrap_or_default()
                            .to_string(),
                    ));
                }
            }
        }
        return true;
    }
    if node.kind() == "array" && command_value(node, text) {
        let mut cursor = node.walk();
        let values = node
            .named_children(&mut cursor)
            .map(|child| literal(child.utf8_text(text.as_bytes()).ok()?))
            .collect::<Option<Vec<_>>>();
        if let Some(values) = values {
            let mut values = values
                .into_iter()
                .map(serde_json::Value::String)
                .collect::<Vec<_>>();
            let remote = shell::contains_remote_argv(&values);
            if let Some((mapping, restore)) = mapping {
                let original = values.clone();
                shell::map_argv(mapping, &mut values, restore);
                edits.push((
                    node.byte_range(),
                    if original == values {
                        raw.to_string()
                    } else {
                        serde_json::to_string(&values).expect("string array")
                    },
                ));
            }
            return remote;
        }
        edits.push((node.byte_range(), raw.to_string()));
        return false;
    }
    if matches!(node.kind(), "string" | "template_string") {
        if node.kind() == "template_string" && template_tag(node, text).is_some() {
            return template(node, text, mapping, edits);
        }
        if let Some(value) = literal(raw) {
            let remote = shell::contains_remote(&value);
            if let Some((mapping, restore)) = mapping {
                let projected = if command_value(node, text) || remote {
                    shell::map(mapping, &value, restore)
                } else {
                    mapping.map_text(&value, restore)
                };
                edits.push((
                    node.byte_range(),
                    if projected != value {
                        quoted(&projected, raw.starts_with('\''))
                    } else {
                        raw.to_string()
                    },
                ));
            }
            return remote;
        }
        if node.kind() == "template_string" {
            return template(node, text, mapping, edits);
        }
        if ["ssh", "scp", "sftp", "rsync"]
            .iter()
            .any(|name| raw.contains(name))
        {
            edits.push((node.byte_range(), raw.to_string()));
            return true;
        }
        edits.push((node.byte_range(), raw.to_string()));
        return false;
    }
    let mut remote = false;
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        remote |= walk(child, text, mapping, edits, sessions);
    }
    remote
}

fn parse(text: &str) -> Option<tree_sitter::Tree> {
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_javascript::LANGUAGE.into())
        .ok()?;
    let tree = parser.parse(text, None)?;
    (!tree.root_node().has_error()).then_some(tree)
}

fn wrapper_call(node: Node<'_>, text: &str) -> bool {
    if node.kind() == "call_expression"
        && let Some(function) = node.child_by_field_name("function")
        && function.utf8_text(text.as_bytes()).is_ok_and(tool_function)
    {
        return true;
    }
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .any(|child| wrapper_call(child, text))
}

pub(super) fn map_wrapper(mapping: &DirectoryMapping, text: &str, restore: bool) -> Option<String> {
    if !text.contains("tools.") {
        return None;
    }
    let tree = parse(text)?;
    wrapper_call(tree.root_node(), text)
        .then(|| map(mapping, text, restore, &mapping.remote_sessions))
}

pub(super) fn wrapper_contains_remote(text: &str, sessions: &BTreeSet<String>) -> Option<bool> {
    let tree = parse(text)?;
    wrapper_call(tree.root_node(), text)
        .then(|| walk(tree.root_node(), text, None, &mut Vec::new(), sessions))
}

pub(super) fn contains_remote(text: &str, sessions: &BTreeSet<String>) -> bool {
    if ![
        "ssh",
        "scp",
        "sftp",
        "rsync",
        "host",
        "server",
        "session_id",
        "sessionId",
    ]
    .iter()
    .any(|word| text.contains(word))
    {
        return false;
    }
    parse(text).is_some_and(|tree| walk(tree.root_node(), text, None, &mut Vec::new(), sessions))
}

pub(super) fn map(
    mapping: &DirectoryMapping,
    text: &str,
    restore: bool,
    sessions: &BTreeSet<String>,
) -> String {
    let Some(tree) = parse(text) else {
        return text.to_string();
    };
    let mut edits = Vec::new();
    walk(
        tree.root_node(),
        text,
        Some((mapping, restore)),
        &mut edits,
        sessions,
    );
    edits.sort_by_key(|(range, _)| range.start);
    let mut result = String::new();
    let mut start = 0;
    for (range, replacement) in edits {
        if range.start < start {
            continue;
        }
        result.push_str(&mapping.map_text(&text[start..range.start], restore));
        result.push_str(&replacement);
        start = range.end;
    }
    result.push_str(&mapping.map_text(&text[start..], restore));
    result
}
