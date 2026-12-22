use tree_sitter::{Node, Tree};

pub(super) fn parse(text: &str) -> Option<Tree> {
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_powershell::LANGUAGE.into())
        .ok()?;
    let tree = parser.parse(text, None)?;
    (!tree.root_node().has_error()).then_some(tree)
}

// Preserve byte positions so the existing local/SSH operand analysis can use
// the original command text after PowerShell invocation operators are parsed.
pub(super) fn invocation_projection(text: &str) -> Option<String> {
    let tree = parse(text)?;
    let mut projected = text.as_bytes().to_vec();
    let mut count = 0;
    mask(tree.root_node(), text, &mut projected, &mut count);
    (count > 0).then(|| String::from_utf8(projected).expect("ASCII operator replacement"))
}

fn mask(node: Node<'_>, text: &str, projected: &mut [u8], count: &mut usize) {
    if node.kind() == "command_invokation_operator" && matches!(&text[node.byte_range()], "&" | ".")
    {
        projected[node.start_byte()] = b' ';
        *count += 1;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        mask(child, text, projected, count);
    }
}

pub(super) fn looks_like_powershell(text: &str) -> bool {
    let bytes = text.as_bytes();
    if contains_ascii_ci(text, "$env:") || text.contains("@{") {
        return true;
    }
    if has_pipeline_var(bytes) {
        return true;
    }
    for prefix in [
        "get-", "set-", "new-", "remove-", "copy-", "move-", "invoke-",
    ] {
        if has_cmdlet_prefix(text, prefix) {
            return true;
        }
    }
    for cmdlet in [
        "select-object",
        "where-object",
        "foreach-object",
        "sort-object",
        "group-object",
        "measure-object",
        "test-path",
        "join-path",
        "resolve-path",
        "split-path",
        "out-file",
        "out-string",
        "write-host",
        "write-output",
        "write-error",
        "add-content",
        "clear-content",
        "start-process",
        "stop-process",
        "convertto-json",
        "convertfrom-json",
        "import-module",
    ] {
        if has_word_ci(text, cmdlet) {
            return true;
        }
    }
    false
}

fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return false;
    }
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

fn has_pipeline_var(bytes: &[u8]) -> bool {
    for idx in 0..bytes.len().saturating_sub(1) {
        if bytes[idx] == b'$' && bytes[idx + 1] == b'_' {
            let left_ok = idx == 0 || !is_ps_ident_char(bytes[idx - 1]);
            let right_ok = bytes
                .get(idx + 2)
                .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_');
            if left_ok && right_ok {
                return true;
            }
        }
    }
    false
}

fn has_cmdlet_prefix(text: &str, prefix: &str) -> bool {
    let h = text.as_bytes();
    let p = prefix.as_bytes();
    if p.is_empty() || h.len() <= p.len() {
        return false;
    }
    for idx in 0..h.len() - p.len() {
        if h[idx..idx + p.len()].eq_ignore_ascii_case(p) {
            let left_ok = idx == 0 || !is_ps_ident_char(h[idx - 1]);
            let right_ok = h[idx + p.len()].is_ascii_alphabetic();
            if left_ok && right_ok {
                return true;
            }
        }
    }
    false
}

fn has_word_ci(text: &str, word: &str) -> bool {
    let h = text.as_bytes();
    let w = word.as_bytes();
    if w.is_empty() || h.len() < w.len() {
        return false;
    }
    for idx in 0..=h.len() - w.len() {
        if h[idx..idx + w.len()].eq_ignore_ascii_case(w) {
            let left_ok = idx == 0 || !is_ps_ident_char(h[idx - 1]);
            let right_ok = idx + w.len() == h.len() || !is_ps_ident_char(h[idx + w.len()]);
            if left_ok && right_ok {
                return true;
            }
        }
    }
    false
}

fn is_ps_ident_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
}
