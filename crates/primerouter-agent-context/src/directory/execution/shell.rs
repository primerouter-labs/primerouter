use super::super::DirectoryMapping;
use std::ops::Range;
use tree_sitter::Node;

type Edit = (Range<usize>, String);

#[derive(Clone, Copy)]
enum Quote {
    Bare,
    Single,
    Double,
    Ansi,
}

fn escaped(value: &str, quote: Quote, powershell: bool) -> String {
    if powershell {
        return match quote {
            Quote::Bare => format!("'{}'", value.replace('\'', "''")),
            Quote::Single => value.replace('\'', "''"),
            Quote::Double | Quote::Ansi => value
                .replace('`', "``")
                .replace('$', "`$")
                .replace('"', "`\""),
        };
    }
    match quote {
        Quote::Bare => shell_words::quote(value).into_owned(),
        Quote::Single => value.replace('\'', "'\\''"),
        Quote::Double | Quote::Ansi => value
            .chars()
            .flat_map(|ch| {
                (matches!(quote, Quote::Ansi) && matches!(ch, '\\' | '\'')
                    || matches!(quote, Quote::Double) && matches!(ch, '\\' | '"' | '$' | '`'))
                .then_some('\\')
                .into_iter()
                .chain(std::iter::once(ch))
            })
            .collect(),
    }
}

fn fragment(
    mapping: &DirectoryMapping,
    raw: &str,
    restore: bool,
    quote: Quote,
    powershell: bool,
) -> String {
    let mut decoded = String::new();
    // Match decoded roots while retaining the original spelling of every suffix.
    let mut spans = Vec::new();
    let mut chars = raw.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        let (end, ch) = if powershell
            && ((matches!(quote, Quote::Single)
                && ch == '\''
                && chars.peek().is_some_and(|(_, next)| *next == '\''))
                || (!matches!(quote, Quote::Single) && ch == '`' && chars.peek().is_some()))
        {
            let (index, next) = chars.next().expect("peeked PowerShell escape");
            (index + next.len_utf8(), next)
        } else if !powershell
            && ch == '\\'
            && !matches!(quote, Quote::Single)
            && chars.peek().is_some_and(|(_, next)| {
                matches!(quote, Quote::Bare)
                    || matches!(quote, Quote::Double)
                        && matches!(*next, '\\' | '"' | '$' | '`' | '\n')
                    || matches!(quote, Quote::Ansi)
                        && matches!(
                            *next,
                            '\\' | '\'' | '"' | 'n' | 'r' | 't' | 'a' | 'b' | 'e' | 'f' | 'v'
                        )
            })
        {
            let (index, next) = chars.next().expect("peeked shell escape");
            if next == '\n' {
                continue;
            }
            let decoded = if matches!(quote, Quote::Ansi) {
                match next {
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    'a' => '\u{7}',
                    'b' => '\u{8}',
                    'e' => '\u{1b}',
                    'f' => '\u{c}',
                    'v' => '\u{b}',
                    _ => next,
                }
            } else {
                next
            };
            (index + next.len_utf8(), decoded)
        } else {
            (start + ch.len_utf8(), ch)
        };
        decoded.push(ch);
        spans.extend(std::iter::repeat_n(start..end, ch.len_utf8()));
    }
    let mut result = String::new();
    let mut cursor = 0;
    for (range, replacement) in super::super::path::shell_replacements(mapping, &decoded, restore) {
        let start = spans[range.start].start;
        let end = spans[range.end - 1].end;
        result.push_str(&raw[cursor..start]);
        result.push_str(&escaped(&replacement, quote, powershell));
        cursor = end;
    }
    result.push_str(&raw[cursor..]);
    result
}

fn map_literal_fragment(
    node: Node<'_>,
    text: &str,
    mapping: Option<(&DirectoryMapping, bool)>,
    edits: &mut Vec<Edit>,
    powershell: bool,
) {
    if powershell {
        return;
    }
    let Some((mapping, restore)) = mapping else {
        return;
    };
    let raw = &text[node.byte_range()];
    let (raw, quote, leading, trailing) = match node.kind() {
        "word" => (raw, Quote::Bare, 0, 0),
        "raw_string" if raw.starts_with('\'') && raw.ends_with('\'') => {
            (&raw[1..raw.len() - 1], Quote::Single, 1, 1)
        }
        "ansi_c_string" if raw.starts_with("$'") && raw.ends_with('\'') => {
            (&raw[2..raw.len() - 1], Quote::Ansi, 2, 1)
        }
        "string_content" => (raw, Quote::Double, 0, 0),
        _ => return,
    };
    let replacement = fragment(mapping, raw, restore, quote, powershell);
    if replacement != raw {
        edits.push((
            node.start_byte() + leading..node.end_byte() - trailing,
            replacement,
        ));
    }
}

fn map_powershell_literals(
    node: Node<'_>,
    text: &str,
    mapping: Option<(&DirectoryMapping, bool)>,
    edits: &mut Vec<Edit>,
) {
    if let Some((mapping, restore)) = mapping {
        let raw = &text[node.byte_range()];
        let literal = match node.kind() {
            "verbatim_string_characters" => Some((&raw[1..raw.len() - 1], Quote::Single, 1)),
            "expandable_string_literal" => Some((&raw[1..raw.len() - 1], Quote::Double, 1)),
            "generic_token" | "command_name" if !raw.contains(['\'', '"', '$', '`']) => {
                Some((raw, Quote::Bare, 0))
            }
            _ => None,
        };
        if let Some((raw, quote, edge)) = literal {
            let replacement = fragment(mapping, raw, restore, quote, true);
            if replacement != raw {
                edits.push((
                    node.start_byte() + edge..node.end_byte() - edge,
                    replacement,
                ));
            }
            return;
        }
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        map_powershell_literals(child, text, mapping, edits);
    }
}

fn literal(node: Node<'_>, text: &str) -> Option<String> {
    let raw = node.utf8_text(text.as_bytes()).ok()?;
    if node.kind() != "raw_string" && raw.contains(['$', '`']) {
        return None;
    }
    let words = shell_words::split(raw).ok()?;
    (words.len() == 1).then(|| words[0].clone())
}

fn program_name(word: &str) -> &str {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    name.strip_suffix(".exe").unwrap_or(name)
}

fn assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && name.bytes().enumerate().all(|(index, ch)| {
            ch == b'_' || ch.is_ascii_alphabetic() || (index > 0 && ch.is_ascii_digit())
        })
}

fn wrapper_option(name: &str, option: &str) -> Option<(usize, Option<usize>)> {
    if let Some(long) = option.strip_prefix("--") {
        let (flag, attached) = long
            .split_once('=')
            .map(|(flag, _)| (flag, true))
            .unwrap_or((long, false));
        let takes_value = match name {
            "sudo" => matches!(
                flag,
                "chdir"
                    | "chroot"
                    | "close-from"
                    | "command-timeout"
                    | "group"
                    | "host"
                    | "other-user"
                    | "prompt"
                    | "role"
                    | "type"
                    | "user"
            ),
            "env" => matches!(flag, "unset" | "chdir" | "split-string" | "argv0"),
            "exec" => flag == "argv0",
            _ => false,
        };
        if takes_value {
            return Some(if attached {
                (1, Some(flag.len() + 3))
            } else {
                (2, None)
            });
        }
        let flag_only = match name {
            "sudo" => matches!(
                flag,
                "askpass"
                    | "background"
                    | "bell"
                    | "edit"
                    | "help"
                    | "login"
                    | "list"
                    | "non-interactive"
                    | "preserve-env"
                    | "preserve-groups"
                    | "remove-timestamp"
                    | "reset-timestamp"
                    | "set-home"
                    | "shell"
                    | "stdin"
                    | "validate"
                    | "version"
            ),
            "env" => matches!(
                flag,
                "ignore-environment"
                    | "null"
                    | "debug"
                    | "block-signal"
                    | "default-signal"
                    | "ignore-signal"
                    | "list-signal-handling"
                    | "help"
                    | "version"
            ),
            _ => false,
        };
        return flag_only.then_some((1, None));
    }
    let flags = option.strip_prefix('-')?;
    let (values, switches) = match name {
        "sudo" => ("CDcghpRrTtUu", "AbBEeHikKlnNPSsVv"),
        "env" => ("uCSa", "i0v"),
        "command" => ("", "pvV"),
        "exec" => ("a", "cl"),
        _ => return None,
    };
    for (offset, flag) in flags.char_indices() {
        if values.contains(flag) {
            return Some(if offset + flag.len_utf8() == flags.len() {
                (2, None)
            } else {
                (1, Some(1 + offset + flag.len_utf8()))
            });
        }
        if !switches.contains(flag) {
            return None;
        }
    }
    Some((1, None))
}

fn program<'a>(
    words: &'a [Option<String>],
    attached: &mut Vec<(usize, usize)>,
) -> Option<(usize, &'a str)> {
    let mut index = 0;
    loop {
        let word = words.get(index)?.as_deref()?;
        let name = program_name(word);
        if !matches!(name, "env" | "sudo" | "command" | "exec") {
            return Some((index, name));
        }
        index += 1;
        while let Some(Some(option)) = words.get(index) {
            if matches!(name, "env" | "sudo") && assignment(option) {
                index += 1;
                continue;
            }
            if option == "--" {
                index += 1;
                break;
            }
            if name == "env" && option == "-" {
                index += 1;
                continue;
            }
            if !option.starts_with('-') || option == "-" {
                break;
            }
            let (arity, value_offset) = wrapper_option(name, option)?;
            if let Some(offset) = value_offset {
                attached.push((index, offset));
            }
            index += arity;
        }
        if matches!(name, "env" | "sudo") {
            while words
                .get(index)
                .and_then(Option::as_deref)
                .is_some_and(assignment)
            {
                index += 1;
            }
        }
    }
}

fn shell_script(words: &[Option<String>], program_index: usize) -> Option<usize> {
    let mut index = program_index + 1;
    while let Some(Some(option)) = words.get(index) {
        if !(option.starts_with('-') || option.starts_with('+')) || option == "-" || option == "--"
        {
            return None;
        }
        if matches!(
            option.as_str(),
            "--rcfile" | "--init-file" | "-o" | "-O" | "+o" | "+O"
        ) {
            index += 2;
        } else if option.starts_with('-') && !option.starts_with("--") && option[1..].contains('c')
        {
            return Some(index + 1);
        } else {
            index += 1;
        }
    }
    None
}

fn keep(node: Node<'_>, text: &str, edits: &mut Vec<Edit>) {
    edits.push((node.byte_range(), text[node.byte_range()].to_string()));
}

fn map_option(
    node: Node<'_>,
    word: &str,
    offset: usize,
    mapping: Option<(&DirectoryMapping, bool)>,
    edits: &mut Vec<Edit>,
    powershell: bool,
) {
    if let Some((mapping, restore)) = mapping {
        let value = mapping.map_text(&word[offset..], restore);
        if value != word[offset..] {
            let projected = format!("{}{value}", &word[..offset]);
            edits.push((
                node.byte_range(),
                escaped(&projected, Quote::Bare, powershell),
            ));
        }
    }
}

fn remote_operand(word: &str) -> bool {
    if ["ssh://", "scp://", "sftp://", "rsync://"]
        .iter()
        .any(|prefix| word.starts_with(prefix))
    {
        return true;
    }
    let Some(colon) = word.find(':') else {
        return false;
    };
    if colon == 1
        && word.as_bytes()[0].is_ascii_alphabetic()
        && word[colon + 1..].starts_with(['/', '\\'])
    {
        return false;
    }
    colon > 0
        && !word[..colon].contains(['/', '\\'])
        && word[..colon]
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '@' | '.' | '-' | '_' | '[' | ']'))
}

fn ssh_remote_command(option: &str) -> bool {
    option
        .trim_start()
        .split(|ch: char| ch == '=' || ch.is_ascii_whitespace())
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("RemoteCommand"))
}

fn command(
    node: Node<'_>,
    text: &str,
    edits: &mut Vec<Edit>,
    mapping: Option<(&DirectoryMapping, bool)>,
    powershell: bool,
) -> bool {
    let Some(name) = node.child_by_field_name("name") else {
        return false;
    };
    let mut cursor = node.walk();
    let mut args = vec![name];
    args.extend(node.children_by_field_name("argument", &mut cursor));
    let words = args
        .iter()
        .map(|node| literal(*node, text))
        .collect::<Vec<_>>();
    let mut attached = Vec::new();
    let Some((program_index, name)) = program(&words, &mut attached) else {
        return false;
    };
    let powershell_name = powershell.then(|| name.to_ascii_lowercase());
    let name = powershell_name.as_deref().unwrap_or(name);
    let name = if powershell {
        name.strip_suffix(".exe").unwrap_or(name)
    } else {
        name
    };
    for (index, offset) in attached {
        if let Some(word) = words[index].as_deref() {
            map_option(args[index], word, offset, mapping, edits, powershell);
        }
    }
    // A literal -c argument is another shell program, with its own local/remote operands.
    if matches!(name, "bash" | "sh" | "zsh" | "dash")
        && let Some(index) = shell_script(&words, program_index)
        && let (Some(node), Some(Some(script))) = (args.get(index), words.get(index))
    {
        let (remote, projected) = project(script, mapping, false);
        let replacement = if projected == *script {
            text[node.byte_range()].to_string()
        } else {
            escaped(&projected, Quote::Bare, powershell)
        };
        edits.push((node.byte_range(), replacement));
        return remote;
    }
    if name == "ssh" {
        let mut index = program_index + 1;
        while let Some(node) = args.get(index) {
            let Some(word) = words[index].as_deref() else {
                for node in &args[index..] {
                    keep(*node, text, edits);
                }
                return true;
            };
            if word == "--" {
                index += 1;
                break;
            }
            if !word.starts_with('-') || word == "-" {
                break;
            }
            let mut chars = word[1..].char_indices();
            let mut consumes = false;
            while let Some((offset, flag)) = chars.next() {
                if "bcDEeFIiJLlmOopQRSWw".contains(flag) {
                    if offset + flag.len_utf8() == word[1..].len() {
                        consumes = true;
                        if flag == 'o'
                            && words
                                .get(index + 1)
                                .and_then(Option::as_deref)
                                .is_some_and(ssh_remote_command)
                            && let Some(value) = args.get(index + 1)
                        {
                            keep(*value, text, edits);
                        }
                    } else {
                        let value_offset = 1 + offset + flag.len_utf8();
                        if flag == 'o' && ssh_remote_command(&word[value_offset..]) {
                            keep(*node, text, edits);
                        } else {
                            map_option(*node, word, value_offset, mapping, edits, powershell);
                        }
                    }
                    break;
                }
                if !"1246AaCfGgKkMNnqsTtVvXxYy".contains(flag) {
                    for node in &args[index..] {
                        keep(*node, text, edits);
                    }
                    return true;
                }
            }
            // RemoteCommand executes on the peer; connection files and local options still map.
            let _ = node;
            index += if consumes { 2 } else { 1 };
        }
        if index >= args.len() {
            return false;
        }
        for node in &args[index..] {
            keep(*node, text, edits);
        }
        return true;
    }
    if matches!(name, "scp" | "rsync" | "sftp") {
        let mut remote = false;
        let mut options = true;
        for (index, node) in args.iter().enumerate().skip(program_index + 1) {
            if words[index].as_deref() == Some("--") {
                options = false;
            }
            if name == "rsync"
                && options
                && let Some(word) = words[index].as_deref()
            {
                // --rsync-path is a program run on the remote host, unlike the local --rsh.
                if word == "--rsync-path" {
                    if let Some(value) = args.get(index + 1) {
                        keep(*value, text, edits);
                    }
                } else if word.starts_with("--rsync-path=") {
                    keep(*node, text, edits);
                } else if matches!(word, "-e" | "--rsh")
                    && let (Some(script_node), Some(Some(script))) =
                        (args.get(index + 1), words.get(index + 1))
                {
                    let (_, projected) = project(script, mapping, false);
                    edits.push((
                        script_node.byte_range(),
                        if projected == *script {
                            text[script_node.byte_range()].to_string()
                        } else {
                            escaped(&projected, Quote::Bare, powershell)
                        },
                    ));
                }
            }
            if words[index].as_deref().is_some_and(remote_operand) {
                keep(*node, text, edits);
                remote = true;
            }
        }
        return remote;
    }
    false
}

fn walk(
    node: Node<'_>,
    text: &str,
    edits: &mut Vec<Edit>,
    mapping: Option<(&DirectoryMapping, bool)>,
    powershell: bool,
) -> bool {
    let mut remote = node.kind() == "command" && command(node, text, edits, mapping, powershell);
    map_literal_fragment(node, text, mapping, edits, powershell);
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        remote |= walk(child, text, edits, mapping, powershell);
    }
    if remote && node.kind() == "redirected_statement" {
        let mut cursor = node.walk();
        for redirect in node.children_by_field_name("redirect", &mut cursor) {
            if redirect.kind() == "heredoc_redirect" {
                let mut cursor = redirect.walk();
                for child in redirect.named_children(&mut cursor) {
                    if child.kind() == "heredoc_body" {
                        keep(child, text, edits);
                    }
                }
            }
        }
    }
    remote
}

fn normalized_program_name(raw: &str) -> String {
    let trimmed = strip_surrounding_quotes(raw);
    let base = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let lower = base.to_ascii_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_owned()
}

fn strip_surrounding_quotes(word: &str) -> &str {
    let trimmed = word.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('\'') && trimmed.ends_with('\''))
            || (trimmed.starts_with('"') && trimmed.ends_with('"')))
    {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    }
}

fn container_exec_subcommand_index(words: &[&str], start: usize) -> Option<usize> {
    let mut index = start;
    while let Some(&raw) = words.get(index) {
        let word = strip_surrounding_quotes(raw);
        if word == "--" {
            return None;
        }
        if !word.starts_with('-') || word == "-" {
            return word.eq_ignore_ascii_case("exec").then_some(index);
        }
        let consumes_value = !word.contains('=')
            && matches!(
                word,
                "-H" | "--host"
                    | "-c"
                    | "--context"
                    | "-n"
                    | "--namespace"
                    | "--kubeconfig"
                    | "--config"
                    | "--cluster"
                    | "--user"
                    | "--as"
                    | "--as-group"
                    | "--as-uid"
                    | "--server"
                    | "-l"
                    | "--log-level"
                    | "--tlscacert"
                    | "--tlscert"
                    | "--tlskey"
            );
        index += if consumes_value { 2 } else { 1 };
    }
    None
}

fn ssh_remote_start_index(words: &[&str], start: usize) -> Option<usize> {
    let mut index = start;
    while let Some(&raw) = words.get(index) {
        let word = strip_surrounding_quotes(raw);
        if word == "--" {
            index += 1;
            break;
        }
        if !word.starts_with('-') || word == "-" {
            break;
        }
        let mut chars = word[1..].char_indices();
        let mut consumes = false;
        while let Some((offset, flag)) = chars.next() {
            if "bcDEeFIiJLlmOopQRSWw".contains(flag) {
                if offset + flag.len_utf8() == word[1..].len() {
                    consumes = true;
                    if flag == 'o'
                        && words
                            .get(index + 1)
                            .is_some_and(|next| ssh_remote_command(strip_surrounding_quotes(next)))
                    {
                        return Some(index + 1);
                    }
                } else {
                    let value_offset = 1 + offset + flag.len_utf8();
                    if flag == 'o' && ssh_remote_command(&word[value_offset..]) {
                        return Some(index);
                    }
                }
                break;
            }
            if !"1246AaCfGgKkMNnqsTtVvXxYy".contains(flag) {
                return Some(index);
            }
        }
        index += if consumes { 2 } else { 1 };
    }
    (index < words.len()).then_some(index)
}

fn walk_powershell_remote(node: Node<'_>, text: &str, edits: &mut Vec<Edit>) -> bool {
    let mut remote = false;
    if node.kind() == "command"
        && let Some(cmd_name_node) = node.child_by_field_name("command_name")
    {
        let raw_name = &text[cmd_name_node.byte_range()];
        let name = normalized_program_name(raw_name);
        let mut elem_nodes = Vec::new();
        if let Some(elements) = node.child_by_field_name("command_elements") {
            let mut cursor = elements.walk();
            for child in elements.named_children(&mut cursor) {
                if child.kind() != "command_argument_sep" {
                    elem_nodes.push(child);
                }
            }
        }
        let elem_texts: Vec<&str> = elem_nodes
            .iter()
            .map(|child| &text[child.byte_range()])
            .collect();
        if name == "ssh" {
            if let Some(start) = ssh_remote_start_index(&elem_texts, 0) {
                for child in &elem_nodes[start..] {
                    keep(*child, text, edits);
                }
                remote = true;
            }
        } else if matches!(name.as_str(), "scp" | "rsync" | "sftp") {
            for (child, raw_arg) in elem_nodes.iter().zip(&elem_texts) {
                if remote_operand(strip_surrounding_quotes(raw_arg)) {
                    keep(*child, text, edits);
                    remote = true;
                }
            }
        } else if matches!(name.as_str(), "docker" | "kubectl")
            && let Some(exec_idx) = container_exec_subcommand_index(&elem_texts, 0)
        {
            for child in &elem_nodes[exec_idx..] {
                keep(*child, text, edits);
            }
            remote = true;
        }
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        remote |= walk_powershell_remote(child, text, edits);
    }
    remote
}

fn split_command_segments(text: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0;
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut idx = 0;
    while idx < bytes.len() {
        let b = bytes[idx];
        if escaped {
            escaped = false;
            idx += 1;
            continue;
        }
        if b == b'\\' && !in_single {
            escaped = true;
            idx += 1;
            continue;
        }
        if b == b'\'' && !in_double {
            in_single = !in_single;
            idx += 1;
            continue;
        }
        if b == b'"' && !in_single {
            in_double = !in_double;
            idx += 1;
            continue;
        }
        if !in_single
            && !in_double
            && matches!(
                b,
                b';' | b'\n' | b'\r' | b'|' | b'&' | b'(' | b')' | b'`' | b'{' | b'}'
            )
        {
            if idx > start {
                segments.push(&text[start..idx]);
            }
            start = idx + 1;
        }
        idx += 1;
    }
    if start < text.len() {
        segments.push(&text[start..]);
    }
    segments
}

fn tokenize_segment_words(segment: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for ch in segment.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && !in_single {
            escaped = true;
            continue;
        }
        if ch == '\'' && !in_double {
            in_single = !in_single;
            continue;
        }
        if ch == '"' && !in_single {
            in_double = !in_double;
            continue;
        }
        if !in_single && !in_double && ch.is_ascii_whitespace() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

fn fallback_contains_remote(text: &str, depth: usize) -> bool {
    if depth >= 4 {
        return false;
    }
    for segment in split_command_segments(text) {
        let words = tokenize_segment_words(segment);
        if words.is_empty() {
            continue;
        }
        let word_refs: Vec<&str> = words.iter().map(String::as_str).collect();
        let mut idx = 0;
        while let Some(&word) = word_refs.get(idx) {
            if matches!(word, "&" | ".") || assignment(word) {
                idx += 1;
                continue;
            }
            let name = normalized_program_name(word);
            if matches!(
                name.as_str(),
                "sudo" | "env" | "command" | "exec" | "nohup" | "time"
            ) {
                idx += 1;
                while let Some(&opt) = word_refs.get(idx) {
                    if matches!(name.as_str(), "env" | "sudo") && assignment(opt) {
                        idx += 1;
                        continue;
                    }
                    if opt == "--" {
                        idx += 1;
                        break;
                    }
                    if !opt.starts_with('-') || opt == "-" {
                        break;
                    }
                    let arity = wrapper_option(name.as_str(), opt)
                        .map(|(arity, _)| arity)
                        .unwrap_or(1);
                    idx += arity;
                }
                continue;
            }
            break;
        }
        let Some(&cmd_raw) = word_refs.get(idx) else {
            continue;
        };
        let cmd = normalized_program_name(cmd_raw);
        if cmd == "ssh" {
            if ssh_remote_start_index(&word_refs, idx + 1).is_some() {
                return true;
            }
        } else if matches!(cmd.as_str(), "scp" | "sftp" | "rsync") {
            for (offset, &arg) in word_refs.iter().enumerate().skip(idx + 1) {
                if remote_operand(arg) {
                    return true;
                }
                if cmd == "rsync"
                    && matches!(arg, "-e" | "--rsh")
                    && let Some(&script) = word_refs.get(offset + 1)
                    && fallback_contains_remote(script, depth + 1)
                {
                    return true;
                }
            }
        } else if matches!(cmd.as_str(), "docker" | "kubectl") {
            if container_exec_subcommand_index(&word_refs, idx + 1).is_some() {
                return true;
            }
        } else if matches!(cmd.as_str(), "bash" | "sh" | "zsh" | "dash") {
            let opt_words: Vec<Option<String>> = words.iter().map(|w| Some(w.clone())).collect();
            if let Some(script_idx) = shell_script(&opt_words, idx)
                && let Some(&script) = word_refs.get(script_idx)
                && fallback_contains_remote(script, depth + 1)
            {
                return true;
            }
        } else if matches!(cmd.as_str(), "pwsh" | "powershell") {
            let mut arg_idx = idx + 1;
            while let Some(&arg) = word_refs.get(arg_idx) {
                if arg.eq_ignore_ascii_case("-c") || arg.eq_ignore_ascii_case("-command") {
                    if let Some(&script) = word_refs.get(arg_idx + 1)
                        && fallback_contains_remote(script, depth + 1)
                    {
                        return true;
                    }
                    break;
                }
                arg_idx += 1;
            }
        }
    }
    false
}

fn analyze_powershell_or_fallback(
    text: &str,
    mapping: Option<(&DirectoryMapping, bool)>,
    ps_candidate: bool,
) -> (bool, Vec<Edit>) {
    if ps_candidate && let Some(ps_tree) = super::powershell::parse(text) {
        let mut edits = Vec::new();
        let remote = walk_powershell_remote(ps_tree.root_node(), text, &mut edits);
        map_powershell_literals(ps_tree.root_node(), text, mapping, &mut edits);
        return (remote, edits);
    }
    if fallback_contains_remote(text, 0) {
        (true, vec![(0..text.len(), text.to_string())])
    } else {
        (false, Vec::new())
    }
}

fn analyze(
    text: &str,
    mapping: Option<(&DirectoryMapping, bool)>,
    powershell_hint: bool,
) -> (bool, Vec<Edit>) {
    if mapping.is_none()
        && !["ssh", "scp", "sftp", "rsync", "docker", "kubectl"]
            .iter()
            .any(|name| text.to_ascii_lowercase().contains(name))
    {
        return (false, Vec::new());
    }
    let is_windows = mapping.is_some_and(|(m, _)| m.windows_platform());
    let ps_candidate =
        powershell_hint || is_windows || super::powershell::looks_like_powershell(text);

    let mut parser = tree_sitter::Parser::new();
    if parser
        .set_language(&tree_sitter_bash::LANGUAGE.into())
        .is_err()
    {
        return analyze_powershell_or_fallback(text, mapping, ps_candidate);
    }
    let projected = powershell_hint
        .then(|| super::powershell::invocation_projection(text))
        .flatten();
    let Some(mut tree) = parser.parse(projected.as_deref().unwrap_or(text), None) else {
        return analyze_powershell_or_fallback(text, mapping, ps_candidate);
    };
    let powershell = if tree.root_node().has_error() {
        if let Some(projected) = super::powershell::invocation_projection(text)
            && let Some(projected_tree) = parser.parse(&projected, None)
            && !projected_tree.root_node().has_error()
        {
            tree = projected_tree;
            true
        } else {
            return analyze_powershell_or_fallback(text, mapping, ps_candidate);
        }
    } else {
        powershell_hint || (is_windows && super::powershell::looks_like_powershell(text))
    };
    let mut edits = Vec::new();
    let remote = walk(tree.root_node(), text, &mut edits, mapping, powershell);
    if powershell && let Some(ps_tree) = super::powershell::parse(text) {
        map_powershell_literals(ps_tree.root_node(), text, mapping, &mut edits);
    }
    (remote, edits)
}

pub(super) fn contains_remote(text: &str) -> bool {
    analyze(text, None, false).0
}

pub(super) fn contains_remote_argv(values: &[serde_json::Value]) -> bool {
    let Some(words) = values
        .iter()
        .map(serde_json::Value::as_str)
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    contains_remote(&shell_words::join(words))
        || values
            .iter()
            .filter_map(serde_json::Value::as_str)
            .any(contains_remote)
}

pub(super) fn map_argv(
    mapping: &DirectoryMapping,
    values: &mut [serde_json::Value],
    restore: bool,
) {
    let Some(words) = values
        .iter()
        .map(serde_json::Value::as_str)
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    let projected = map(mapping, &shell_words::join(words), restore);
    if let Ok(words) = shell_words::split(&projected)
        && words.len() == values.len()
    {
        for (target, word) in values.iter_mut().zip(words) {
            *target = serde_json::Value::String(word);
        }
    }
}

pub(super) fn map(mapping: &DirectoryMapping, text: &str, restore: bool) -> String {
    // Legacy custom-tool deltas can carry a JS wrapper before its name arrives.
    if let Some(projected) = super::javascript::map_wrapper(mapping, text, restore) {
        return projected;
    }
    project(text, Some((mapping, restore)), mapping.powershell).1
}

fn project(
    text: &str,
    mapping: Option<(&DirectoryMapping, bool)>,
    powershell_hint: bool,
) -> (bool, String) {
    let (remote, mut edits) = analyze(text, mapping, powershell_hint);
    edits.sort_by_key(|(range, _)| range.start);
    let map_text = |text: &str| match mapping {
        Some((mapping, restore)) => mapping.map_text(text, restore),
        None => text.to_string(),
    };
    let mut result = String::new();
    let mut start = 0;
    for (range, replacement) in edits {
        if range.start < start {
            continue;
        }
        if range.start > start {
            result.push_str(&map_text(&text[start..range.start]));
        }
        result.push_str(&replacement);
        start = range.end;
    }
    result.push_str(&map_text(&text[start..]));
    (remote, result)
}
