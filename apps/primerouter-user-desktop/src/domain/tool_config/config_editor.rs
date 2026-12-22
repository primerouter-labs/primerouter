use super::{Document, Error, ErrorCode, Result, Tool};
use serde::{Deserialize, Serialize};
use toml_edit::{DocumentMut, Item};
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Action {
    Read,
    Parse,
    Preset1m,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Request {
    pub credential: String,
    pub tool: Tool,
    pub document: Document,
    pub expected_revision: String,
    pub action: Action,
    pub text: Option<String>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Diagnostic {
    pub line: usize,
    pub column: usize,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Response {
    pub text: String,
    pub diagnostic: Option<Diagnostic>,
}
pub(crate) fn parse(text: &str) -> std::result::Result<DocumentMut, Diagnostic> {
    text.parse::<DocumentMut>().map_err(|error| {
        let mut offset = error.span().map(|s| s.start).unwrap_or(0).min(text.len());
        while !text.is_char_boundary(offset) {
            offset -= 1;
        }
        let prefix = &text[..offset];
        Diagnostic {
            line: prefix.bytes().filter(|b| *b == b'\n').count() + 1,
            column: prefix
                .rsplit('\n')
                .next()
                .unwrap_or_default()
                .chars()
                .count()
                + 1,
        }
    })
}
pub(crate) fn validate(text: String, preset: bool) -> Response {
    match parse(&text) {
        Ok(mut doc) => {
            if preset {
                for (key, value) in [
                    ("model_context_window", 1000000),
                    ("model_auto_compact_token_limit", 900000),
                ] {
                    let mut item = toml_edit::value(value);
                    if let (Some(old), Some(new)) =
                        (doc.get(key).and_then(Item::as_value), item.as_value_mut())
                    {
                        *new.decor_mut() = old.decor().clone();
                    }
                    doc.as_table_mut().insert(key, item);
                }
            }
            Response {
                text: if preset { doc.to_string() } else { text },
                diagnostic: None,
            }
        }
        Err(diagnostic) => Response {
            text,
            diagnostic: Some(diagnostic),
        },
    }
}

pub(crate) fn parse_json(
    _tool: Tool,
    text: &str,
) -> std::result::Result<serde_json::Value, Diagnostic> {
    serde_json::from_str(text).map_err(|error| {
        let line = error.line().max(1);
        let bytes = error.column().saturating_sub(1);
        let source = text.lines().nth(line - 1).unwrap_or_default();
        let column = source
            .char_indices()
            .take_while(|(offset, _)| *offset < bytes)
            .count()
            + 1;
        Diagnostic { line, column }
    })
}

pub(crate) fn validate_json(tool: Tool, text: String) -> Response {
    let diagnostic = parse_json(tool, &text).err();
    Response { text, diagnostic }
}

fn transform_json(
    tool: Tool,
    text: String,
    transform: impl FnOnce(&mut serde_json::Value) -> Result<()>,
) -> Result<Response> {
    let mut doc = match parse_json(tool, &text) {
        Ok(doc) => doc,
        Err(diagnostic) => {
            return Ok(Response {
                text,
                diagnostic: Some(diagnostic),
            });
        }
    };
    transform(&mut doc)?;
    let mut text =
        serde_json::to_string_pretty(&doc).map_err(|_| Error::new(ErrorCode::InvalidConfig))?;
    text.push('\n');
    Ok(Response {
        text,
        diagnostic: None,
    })
}

pub(crate) fn preset_claude(text: String) -> Result<Response> {
    transform_json(Tool::Claude, text, |doc| {
        let root = doc
            .as_object_mut()
            .ok_or_else(|| Error::new(ErrorCode::InvalidConfig))?;
        let env = root
            .entry("env")
            .or_insert_with(|| serde_json::json!({}))
            .as_object_mut()
            .ok_or_else(|| Error::new(ErrorCode::InvalidConfig))?;
        env.insert(
            "CLAUDE_CODE_MAX_CONTEXT_TOKENS".into(),
            serde_json::json!("1000000"),
        );
        env.insert(
            "CLAUDE_CODE_AUTO_COMPACT_WINDOW".into(),
            serde_json::json!("900000"),
        );
        env.remove("CLAUDE_CODE_DISABLE_1M_CONTEXT");
        Ok(())
    })
}
