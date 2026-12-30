use primerouter_core::responses_websocket::{ResponsesItemKind, ToolOutputKind};
use serde::Serialize;
use serde_json::{Map, Value};

// Opaque media cannot be counted exactly without provider preprocessing.
const MEDIA_BLOCK_TOKEN_RESERVE: usize = 4096;

#[derive(Debug, Serialize)]
pub(crate) struct TokenCountEstimate {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) object: Option<&'static str>,
    pub(crate) input_tokens: usize,
}

pub(crate) fn input_projection(body: &Value) -> (String, usize) {
    let mut input = Map::new();
    let mut media = 0;
    if let Some(instructions) = body.get("instructions") {
        input.insert("instructions".into(), instructions.clone());
    }
    if let Some(content) = body.get("input") {
        input.insert("input".into(), content_projection(content, &mut media));
    }
    if let Some(system) = body.get("system") {
        input.insert("system".into(), content_projection(system, &mut media));
    }
    if let Some(messages) = body.get("messages").and_then(Value::as_array) {
        input.insert(
            "messages".into(),
            Value::Array(
                messages
                    .iter()
                    .map(|message| {
                        let mut message = message.clone();
                        if let Some(content) = message.get_mut("content") {
                            *content = content_projection(content, &mut media);
                        }
                        message
                    })
                    .collect(),
            ),
        );
    }
    if let Some(tools) = body.get("tools") {
        input.insert("tools".into(), tools.clone());
    }
    (
        Value::Object(input).to_string(),
        media.saturating_mul(MEDIA_BLOCK_TOKEN_RESERVE),
    )
}

fn content_projection(value: &Value, media: &mut usize) -> Value {
    let Value::Array(blocks) = value else {
        return value.clone();
    };
    Value::Array(
        blocks
            .iter()
            .map(|block| {
                let mut block = block.clone();
                let Some(object) = block.as_object_mut() else {
                    return block;
                };
                match object.get("type").and_then(Value::as_str) {
                    Some("image") => {
                        object.remove("source");
                        *media = media.saturating_add(1);
                    }
                    Some("input_image" | "image_url") => {
                        object.remove("image_url");
                        object.remove("file_id");
                        *media = media.saturating_add(1);
                    }
                    Some("input_file") => {
                        object.remove("file_data");
                        object.remove("file_url");
                        object.remove("file_id");
                        *media = media.saturating_add(1);
                    }
                    Some("document") => {
                        match object
                            .get("source")
                            .and_then(|source| source.get("type"))
                            .and_then(Value::as_str)
                        {
                            Some("base64" | "url") => {
                                object.remove("source");
                                *media = media.saturating_add(1);
                            }
                            Some("content") => {
                                if let Some(content) = object
                                    .get_mut("source")
                                    .and_then(|source| source.get_mut("content"))
                                {
                                    *content = content_projection(content, media);
                                }
                            }
                            _ => {}
                        }
                    }
                    Some("tool_result") => {
                        if let Some(content) = object.get_mut("content") {
                            *content = content_projection(content, media);
                        }
                    }
                    None => {
                        for field in ["content", "output"] {
                            if let Some(content) = object.get_mut(field) {
                                *content = content_projection(content, media);
                            }
                        }
                    }
                    Some("thinking") => {
                        object.remove("signature");
                    }
                    Some("redacted_thinking") => {
                        object.remove("data");
                    }
                    Some(raw_kind) => match ResponsesItemKind::parse(raw_kind) {
                        ResponsesItemKind::Message
                        | ResponsesItemKind::ToolOutput(
                            ToolOutputKind::FunctionCallOutput
                            | ToolOutputKind::CustomToolCallOutput,
                        ) => {
                            for field in ["content", "output"] {
                                if let Some(content) = object.get_mut(field) {
                                    *content = content_projection(content, media);
                                }
                            }
                        }
                        ResponsesItemKind::ImageGenerationCall => {
                            if object.remove("result").is_some_and(|value| !value.is_null()) {
                                *media = media.saturating_add(1);
                            }
                        }
                        ResponsesItemKind::Reasoning
                        | ResponsesItemKind::Compaction
                        | ResponsesItemKind::ContextCompaction => {
                            object.remove("encrypted_content");
                            object.remove("encryptedContent");
                        }
                        _ => {}
                    },
                }
                block
            })
            .collect(),
    )
}
