use super::event_tags;
use super::path::windows_variant;
use super::{
    boundary_with_context, han_prose_boundary, normalized_suffix, path_suffix_end, right_boundary,
    root_starts_with, text_right_boundary,
};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
struct CodeFence {
    marker: char,
    len: usize,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) struct ProseStreamState {
    at_line_start: bool,
    fence: Option<CodeFence>,
}

impl Default for ProseStreamState {
    fn default() -> Self {
        Self {
            at_line_start: true,
            fence: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum FenceLine {
    NotFence,
    Incomplete,
    Open(CodeFence),
    Close,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(super) enum AssistantProseScope {
    None,
    Envelope,
    Content,
    Part,
    GeminiContent,
    Audio,
    Text,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum ObjectKind {
    None,
    Message,
    Text,
    OutputText,
    Refusal,
    ContentBlockStart,
    OutputItemEvent,
    ContentPartEvent,
    OutputTextDone,
    RefusalDone,
    AudioTranscriptDone,
    Other,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ObjectProseMeta {
    kind: ObjectKind,
    assistant_role: bool,
    has_index: bool,
    non_prose_gemini_part: bool,
}

impl ObjectProseMeta {
    pub(super) fn from_object(object: &Map<String, Value>) -> Self {
        let kind = match object.get("type").and_then(Value::as_str) {
            None => ObjectKind::None,
            Some(event_tags::MESSAGE) => ObjectKind::Message,
            Some(event_tags::TEXT) => ObjectKind::Text,
            Some(event_tags::OUTPUT_TEXT) => ObjectKind::OutputText,
            Some(event_tags::REFUSAL) => ObjectKind::Refusal,
            Some(event_tags::CONTENT_BLOCK_START) => ObjectKind::ContentBlockStart,
            Some(
                event_tags::RESPONSE_OUTPUT_ITEM_ADDED | event_tags::RESPONSE_OUTPUT_ITEM_DONE,
            ) => ObjectKind::OutputItemEvent,
            Some(
                event_tags::RESPONSE_CONTENT_PART_ADDED | event_tags::RESPONSE_CONTENT_PART_DONE,
            ) => ObjectKind::ContentPartEvent,
            Some(event_tags::RESPONSE_OUTPUT_TEXT_DONE) => ObjectKind::OutputTextDone,
            Some(event_tags::RESPONSE_REFUSAL_DONE) => ObjectKind::RefusalDone,
            Some(event_tags::RESPONSE_AUDIO_TRANSCRIPT_DONE) => ObjectKind::AudioTranscriptDone,
            Some(_) => ObjectKind::Other,
        };
        let assistant_role = is_assistant_role(object);
        let has_index = object.contains_key("index");
        let non_prose_gemini_part = object.contains_key("functionCall")
            || object.contains_key("functionResponse")
            || object.contains_key("executableCode")
            || object.contains_key("codeExecutionResult");
        Self {
            kind,
            assistant_role,
            has_index,
            non_prose_gemini_part,
        }
    }

    pub(super) fn child_scope(
        self,
        key: &str,
        child: &Value,
        scope: AssistantProseScope,
    ) -> AssistantProseScope {
        match scope {
            AssistantProseScope::Envelope => match key {
                "response" if child.is_object() => AssistantProseScope::Envelope,
                "output" | "choices" | "candidates"
                    if self.kind == ObjectKind::None && child.is_array() =>
                {
                    AssistantProseScope::Envelope
                }
                "item" if self.kind == ObjectKind::OutputItemEvent => AssistantProseScope::Envelope,
                "message" if child.is_object() => AssistantProseScope::Envelope,
                "delta" if self.kind == ObjectKind::None && self.has_index && child.is_object() => {
                    AssistantProseScope::Envelope
                }
                "part" if self.kind == ObjectKind::ContentPartEvent => AssistantProseScope::Part,
                "content_block" if self.kind == ObjectKind::ContentBlockStart => {
                    AssistantProseScope::Part
                }
                "text" if self.kind == ObjectKind::OutputTextDone => AssistantProseScope::Text,
                "refusal" if self.kind == ObjectKind::RefusalDone => AssistantProseScope::Text,
                "transcript" if self.kind == ObjectKind::AudioTranscriptDone => {
                    AssistantProseScope::Text
                }
                "content" => {
                    if let Some(child_obj) = child.as_object()
                        && child_obj.contains_key("parts")
                        && is_assistant_role(child_obj)
                    {
                        AssistantProseScope::GeminiContent
                    } else if matches!(self.kind, ObjectKind::None | ObjectKind::Message)
                        && self.assistant_role
                    {
                        match child {
                            Value::String(_) => AssistantProseScope::Text,
                            Value::Array(_) => AssistantProseScope::Content,
                            _ => AssistantProseScope::None,
                        }
                    } else {
                        AssistantProseScope::None
                    }
                }
                "refusal"
                    if matches!(self.kind, ObjectKind::None | ObjectKind::Message)
                        && self.assistant_role =>
                {
                    AssistantProseScope::Text
                }
                "audio"
                    if matches!(self.kind, ObjectKind::None | ObjectKind::Message)
                        && self.assistant_role
                        && child.is_object() =>
                {
                    AssistantProseScope::Audio
                }
                _ => AssistantProseScope::None,
            },
            AssistantProseScope::Content => match (self.kind, key) {
                (ObjectKind::Text | ObjectKind::OutputText, "text") => AssistantProseScope::Text,
                (ObjectKind::Refusal, "refusal") => AssistantProseScope::Text,
                _ => AssistantProseScope::None,
            },
            AssistantProseScope::Part => match self.kind {
                ObjectKind::Text | ObjectKind::OutputText if key == "text" => {
                    AssistantProseScope::Text
                }
                ObjectKind::Refusal if key == "refusal" => AssistantProseScope::Text,
                ObjectKind::None if key == "text" && !self.non_prose_gemini_part => {
                    AssistantProseScope::Text
                }
                _ => AssistantProseScope::None,
            },
            AssistantProseScope::GeminiContent => {
                if key == "parts" && self.assistant_role {
                    AssistantProseScope::Part
                } else {
                    AssistantProseScope::None
                }
            }
            AssistantProseScope::Audio => {
                if key == "transcript" {
                    AssistantProseScope::Text
                } else {
                    AssistantProseScope::None
                }
            }
            AssistantProseScope::None | AssistantProseScope::Text => AssistantProseScope::None,
        }
    }
}

fn is_assistant_role(object: &Map<String, Value>) -> bool {
    object
        .get("role")
        .and_then(Value::as_str)
        .is_none_or(|role| matches!(role, "assistant" | "model"))
}

fn classify_fence_line(
    line: &str,
    complete_line: bool,
    finish: bool,
    active_fence: Option<CodeFence>,
) -> FenceLine {
    let content = line.strip_suffix('\n').unwrap_or(line);
    let after_indent = content.trim_start_matches([' ', '\t']);

    match active_fence {
        None => {
            if after_indent.is_empty() {
                return if complete_line || finish {
                    FenceLine::NotFence
                } else {
                    FenceLine::Incomplete
                };
            }
            let first = after_indent.as_bytes()[0];
            if first != b'`' && first != b'~' {
                return FenceLine::NotFence;
            }
            let run = after_indent
                .bytes()
                .take_while(|&byte| byte == first)
                .count();
            let rest = &after_indent[run..];
            if run < 3 {
                return if rest.is_empty() && !complete_line && !finish {
                    FenceLine::Incomplete
                } else {
                    FenceLine::NotFence
                };
            }
            if first == b'`' && rest.contains('`') {
                // CommonMark: backtick fence info strings cannot contain backticks,
                // so a single-line span like ```survey-site``` stays prose.
                return FenceLine::NotFence;
            }
            if !complete_line && !finish {
                return FenceLine::Incomplete;
            }
            FenceLine::Open(CodeFence {
                marker: first as char,
                len: run,
            })
        }
        Some(open) => {
            if after_indent.is_empty() {
                return if complete_line || finish {
                    FenceLine::NotFence
                } else {
                    FenceLine::Incomplete
                };
            }
            let marker = open.marker as u8;
            if after_indent.as_bytes()[0] != marker {
                return FenceLine::NotFence;
            }
            let run = after_indent
                .bytes()
                .take_while(|&byte| byte == marker)
                .count();
            let rest = &after_indent[run..];
            if run < open.len {
                return if rest.is_empty() && !complete_line && !finish {
                    FenceLine::Incomplete
                } else {
                    FenceLine::NotFence
                };
            }
            let trailing = rest.trim_start_matches([' ', '\t', '\r']);
            if !trailing.is_empty() {
                return FenceLine::NotFence;
            }
            if !complete_line && !finish {
                return FenceLine::Incomplete;
            }
            FenceLine::Close
        }
    }
}

fn basename_right_boundary(text: &str, index: usize) -> bool {
    let rest = &text[index..];
    match rest.chars().next() {
        None => true,
        Some('.') => rest[1..].chars().next().is_none_or(|ch| {
            (!ch.is_alphanumeric() || han_prose_boundary(ch))
                && !matches!(ch, '_' | '-' | '/' | '\\')
        }),
        Some(ch) => {
            (!ch.is_alphanumeric() || han_prose_boundary(ch))
                && !matches!(ch, '_' | '-' | '/' | '\\')
        }
    }
}

fn find_partial_line_cut(
    text: &str,
    start: usize,
    variants: &[(String, String)],
    basename: Option<&str>,
    left_context: &str,
) -> usize {
    for (rel_index, _) in text[start..].char_indices() {
        let index = start + rel_index;
        if !boundary_with_context(text, index, left_context, true) {
            continue;
        }
        let suffix = &text[index..];
        if variants
            .iter()
            .any(|(root, _)| root_starts_with(root, suffix))
        {
            return index;
        }
        // A final period may be prose punctuation or the start of
        // a sibling name such as project.git in the next chunk.
        if variants.iter().any(|(root, _)| {
            root_starts_with(suffix, root) && text.get(index + root.len()..) == Some(".")
        }) {
            return index;
        }
        if let Some((root, _)) = variants.iter().find(|(root, target)| {
            windows_variant(root) != windows_variant(target)
                && root_starts_with(suffix, root)
                && text_right_boundary(text, index + root.len())
        }) {
            let end = path_suffix_end(
                text,
                index,
                index + root.len(),
                text.len(),
                root,
                left_context,
            );
            if end == text.len() {
                return index;
            }
        }
        if let Some(virtual_base) = basename
            && (virtual_base.starts_with(suffix) || suffix.strip_prefix(virtual_base) == Some("."))
        {
            return index;
        }
    }
    text.len()
}

#[allow(clippy::too_many_arguments)]
fn replace_segment(
    text: &str,
    start: usize,
    end: usize,
    variants: &[(String, String)],
    basename: Option<(&str, &str)>,
    left_context: &str,
    sentence_boundary: bool,
    output: &mut String,
) {
    let mut cursor = start;
    for (rel_index, _) in text[start..end].char_indices() {
        let index = start + rel_index;
        if index < cursor {
            continue;
        }
        if !boundary_with_context(text, index, left_context, sentence_boundary) {
            continue;
        }
        // Layer 1: full root path variants always take precedence.
        if let Some((from, to)) = variants.iter().find(|(from, _)| {
            index + from.len() <= end
                && root_starts_with(&text[index..], from)
                && if sentence_boundary {
                    text_right_boundary(text, index + from.len())
                } else {
                    right_boundary(text, index + from.len())
                }
        }) {
            output.push_str(&text[cursor..index]);
            output.push_str(to);
            cursor = index + from.len();
            if windows_variant(from) != windows_variant(to) {
                let suffix_end = path_suffix_end(text, index, cursor, end, from, left_context);
                output.push_str(&normalized_suffix(&text[cursor..suffix_end]));
                cursor = suffix_end;
            }
            continue;
        }
        // Layer 2: bare virtual workspace basename in prose outside fenced code blocks.
        if let Some((virtual_base, real_base)) = basename
            && index + virtual_base.len() <= end
            && text[index..].starts_with(virtual_base)
            && basename_right_boundary(text, index + virtual_base.len())
        {
            output.push_str(&text[cursor..index]);
            output.push_str(real_base);
            cursor = index + virtual_base.len();
        }
    }
    output.push_str(&text[cursor..end]);
}

pub(super) fn restore_prose_prefix(
    text: &str,
    variants: &[(String, String)],
    basename: (&str, &str),
    finish: bool,
    left_context: &str,
    state: &mut ProseStreamState,
) -> (String, String, String) {
    let mut output = String::new();
    let mut pos = 0;

    while pos < text.len() {
        let line_end = text[pos..].find('\n').map(|offset| pos + offset + 1);
        let seg_end = line_end.unwrap_or(text.len());
        let complete_line = line_end.is_some();

        if state.at_line_start {
            match classify_fence_line(&text[pos..seg_end], complete_line, finish, state.fence) {
                FenceLine::Incomplete => break,
                FenceLine::Open(fence) => {
                    replace_segment(
                        text,
                        pos,
                        seg_end,
                        variants,
                        None,
                        left_context,
                        true,
                        &mut output,
                    );
                    state.fence = Some(fence);
                    state.at_line_start = complete_line;
                    pos = seg_end;
                    continue;
                }
                FenceLine::Close => {
                    output.push_str(&text[pos..seg_end]);
                    state.fence = None;
                    state.at_line_start = complete_line;
                    pos = seg_end;
                    continue;
                }
                FenceLine::NotFence => {}
            }
        }

        let active_basename = state.fence.is_none().then_some(basename);
        if complete_line || finish {
            replace_segment(
                text,
                pos,
                seg_end,
                variants,
                active_basename,
                left_context,
                true,
                &mut output,
            );
            if complete_line {
                state.at_line_start = true;
            } else if seg_end > pos {
                state.at_line_start = false;
            }
            pos = seg_end;
        } else {
            let cut = find_partial_line_cut(
                text,
                pos,
                variants,
                active_basename.map(|(virtual_base, _)| virtual_base),
                left_context,
            );
            if cut > pos {
                replace_segment(
                    text,
                    pos,
                    cut,
                    variants,
                    active_basename,
                    left_context,
                    true,
                    &mut output,
                );
                state.at_line_start = false;
            }
            pos = cut;
            break;
        }
    }

    let next_left_context = text[..pos]
        .chars()
        .rev()
        .chain(left_context.chars().rev())
        .take(3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    (output, text[pos..].to_string(), next_left_context)
}
