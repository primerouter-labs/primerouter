pub(super) fn windows_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
}

/// Strip raw or JSON-escaped Win32 verbatim extended-length prefixes
/// (`\\?\`, `\\\\?\\`, `\\\\\\\\?\\\\`) from a Windows root variant.
pub(super) fn strip_windows_verbatim_prefix(path: &str) -> &str {
    let bytes = path.as_bytes();
    let lead = bytes.iter().take_while(|&&b| b == b'\\').count();
    if lead >= 2 && lead % 2 == 0 && bytes.get(lead) == Some(&b'?') {
        let after_q = &bytes[lead + 1..];
        let mid = after_q.iter().take_while(|&&b| b == b'\\').count();
        if mid == lead / 2 {
            return &path[lead + 1 + mid..];
        }
    }
    path
}

pub(super) fn windows_variant(path: &str) -> bool {
    windows_path(strip_windows_verbatim_prefix(path))
}

pub(super) fn file_uri_root(path: &str) -> String {
    if windows_path(path) {
        format!("file:///{}", path.replace('\\', "/"))
    } else {
        format!("file://{path}")
    }
}

pub(super) fn file_uri_windows_path(path: &str) -> bool {
    path.strip_prefix("file:///").is_some_and(windows_path)
}

// Identity roots follow a lexical contract, not filesystem/symlink equivalence.
// Only declared roots are reduced; code/shell suffixes never pass through here.
pub(super) fn normalized_root(path: &str) -> Option<String> {
    let path = path.trim();
    if path.is_empty() || path.chars().any(char::is_control) {
        return None;
    }
    let windows = windows_path(path);
    if !windows && (!path.starts_with('/') || path.starts_with("//")) {
        return None;
    }
    let tail = if windows { &path[3..] } else { &path[1..] };
    let mut parts = Vec::new();
    for part in tail.split(|ch| ch == '/' || (windows && ch == '\\')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    let separator = if windows && path.as_bytes()[2] == b'\\' {
        "\\"
    } else {
        "/"
    };
    let prefix = if windows { &path[..2] } else { "" };
    Some(format!("{prefix}{separator}{}", parts.join(separator)))
}

pub(super) fn valid_root(path: &str) -> Option<String> {
    let normalized = normalized_root(path)?;
    // Volume-only roots have no directory component to distinguish identity
    // prefixes from separators in ordinary text (for example closing XML tags).
    if normalized == "/" || (windows_path(&normalized) && normalized.len() == 3) {
        return None;
    }
    let path = path.trim();
    let minimum = if windows_path(path) { 3 } else { 1 };
    let trimmed = path.trim_end_matches(|ch| ch == '/' || (minimum == 3 && ch == '\\'));
    Some(path[..trimmed.len().max(minimum)].to_string())
}

pub(super) fn join_root(root: &str, suffix: &str) -> String {
    let windows = windows_path(root);
    let root = root.trim_end_matches(|ch| ch == '/' || (windows && ch == '\\'));
    format!("{root}/{suffix}")
}

pub(super) fn root_basename(path: &str) -> Option<String> {
    let normalized = normalized_root(path)?;
    let tail = if windows_path(&normalized) {
        &normalized[3..]
    } else {
        &normalized[1..]
    };
    let last = tail
        .rsplit(|ch| ch == '/' || (windows_path(&normalized) && ch == '\\'))
        .find(|part| !part.is_empty())?;
    Some(last.to_string())
}

/// Restrict bare workspace basename restoration to low-collision compound identifiers
/// (such as `survey-site` or `cobalt_ledger`) so legacy single-word virtual directory
/// names never risk false replacements in natural-language prose.
pub(super) fn is_compound_basename(name: &str) -> bool {
    let mut segments = 0usize;
    for part in name.split(['-', '_']) {
        if part.len() < 2 || !part.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return false;
        }
        segments += 1;
    }
    segments >= 2
}

/// Extract a standard user home root (`C:\Users\<name>`, `/Users/<name>`, or
/// `/home/<name>`) from a directory path, excluding system/shared roots
/// (`/root`, `Public`, `Default`, `Default User`, `All Users`, `Shared`).
pub fn home_root(path: &str) -> Option<String> {
    let normalized = normalized_root(path)?;
    if windows_path(&normalized) {
        let drive = &normalized[..2];
        let sep = if normalized.as_bytes()[2] == b'\\' {
            '\\'
        } else {
            '/'
        };
        let mut parts = normalized[3..].split(|ch| ch == '/' || ch == '\\');
        let users = parts.next()?;
        let username = parts.next()?;
        if !users.eq_ignore_ascii_case("users") || username.is_empty() {
            return None;
        }
        if matches!(
            username.to_ascii_lowercase().as_str(),
            "public" | "default" | "default user" | "all users"
        ) {
            return None;
        }
        return Some(format!("{drive}{sep}{users}{sep}{username}"));
    }
    let mut parts = normalized[1..].split('/');
    let users = parts.next()?;
    let username = parts.next()?;
    if !matches!(users, "Users" | "home") || username.is_empty() || username == "Shared" {
        return None;
    }
    Some(format!("/{users}/{username}"))
}

pub(super) fn identity_key(path: &str) -> Option<String> {
    let path = normalized_root(path)?;
    Some(if windows_path(&path) {
        path.replace('\\', "/").to_ascii_lowercase()
    } else {
        path
    })
}

pub(super) fn root_suffix(child: &str, parent: &str) -> Option<String> {
    let child_key = identity_key(child)?;
    let parent_key = identity_key(parent)?;
    if child_key == parent_key {
        return Some(String::new());
    }
    let parent_key = parent_key.trim_end_matches('/');
    child_key.strip_prefix(parent_key)?.strip_prefix('/')?;
    // Preserve source casing in suffixes; only comparisons use the identity key.
    let child = normalized_root(child)?;
    let child = if windows_path(&child) {
        child.replace('\\', "/")
    } else {
        child
    };
    Some(child[parent_key.len() + 1..].to_string())
}

pub(super) fn shell_replacements(
    mapping: &super::DirectoryMapping,
    text: &str,
    restore: bool,
) -> Vec<(std::ops::Range<usize>, String)> {
    let variants = mapping.variants(restore);
    let mut edits = Vec::new();
    let mut cursor = 0;
    for (index, _) in text.char_indices() {
        if index < cursor || !super::left_boundary(text, index) {
            continue;
        }
        let Some((from, to)) = variants.iter().find(|(from, _)| {
            super::root_starts_with(&text[index..], from)
                && super::right_boundary(text, index + from.len())
        }) else {
            continue;
        };
        let root_end = index + from.len();
        let (end, replacement) = if windows_variant(from) != windows_variant(to) {
            let end = super::path_suffix_end(text, index, root_end, text.len(), from, "");
            (
                end,
                format!("{to}{}", super::normalized_suffix(&text[root_end..end])),
            )
        } else {
            (root_end, to.clone())
        };
        if replacement != text[index..end] {
            edits.push((index..end, replacement));
        }
        cursor = end;
    }
    edits
}
