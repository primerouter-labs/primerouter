use super::*;
use crate::domain::completion_request::CompletionRequest;
use primerouter_compat_contract::auxiliary::ImageMultipartPart;

pub(super) fn validate_multipart_image_permission(
    body: &[u8],
    content_type: &str,
    request: &CompletionRequest,
) -> AttestedWorkerResult<()> {
    let mut fields = serde_json::Map::new();
    for part in parse_multipart_form_data(body, content_type)? {
        if part.filename.is_none() && matches!(part.name.as_str(), "model" | "size") {
            let value = std::str::from_utf8(part.body).map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::ProtocolSchemaRequestJsonInvalid,
                    "validate image permission",
                    error,
                )
            })?;
            if part.name == "model" && value != request.model().as_str() {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                    "validate multipart image model binding",
                    "every multipart model value must match the bound execution model",
                ));
            }
            fields.insert(part.name, Value::String(value.to_string()));
        }
    }
    crate::domain::completion_ingress::validate_image_permission(
        &Value::Object(fields),
        request.model(),
        request.request_fingerprint.as_ref(),
    )
}

pub(super) fn validate_multipart_image_prompt(
    body: &[u8],
    content_type: &str,
) -> AttestedWorkerResult<()> {
    let mut found = false;
    for part in parse_multipart_form_data(body, content_type)? {
        if part.name == "prompt" && part.filename.is_none() {
            let prompt = std::str::from_utf8(part.body).map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::ProtocolSchemaRequestJsonInvalid,
                    "validate image prompt",
                    error,
                )
            })?;
            crate::domain::completion_ingress::validate_image_prompt(&json!({"prompt": prompt}))?;
            found = true;
        }
    }
    if !found {
        crate::domain::completion_ingress::validate_image_prompt(&json!({}))?;
    }
    Ok(())
}

/// Parse multipart once into zero-copy source-backed ABI v1 `ImageMultipartPart`s.
/// Binary file parts stay owned by the inbound `bytes::Bytes` buffer via `SourceText::base64`.
pub(super) fn codex_image_edit_parts_from_multipart(
    body: &bytes::Bytes,
    content_type: &str,
    request: &CompletionRequest,
) -> AttestedWorkerResult<Vec<ImageMultipartPart>> {
    validate_multipart_image_prompt(body, content_type)?;
    validate_multipart_image_permission(body, content_type, request)?;
    let mut parts = Vec::new();
    for part in parse_multipart_form_data(body, content_type)? {
        let data = if part.filename.is_some() {
            SourceText::base64(body.slice_ref(part.body))
        } else {
            let text = String::from_utf8_lossy(part.body).into_owned();
            if part.name == "model" && !text.trim().is_empty() && text != request.model().as_str() {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                    "validate multipart image model binding",
                    "multipart model differs from the bound execution model",
                ));
            }
            SourceText::from(text)
        };
        parts.push(ImageMultipartPart {
            name: part.name,
            filename: part.filename,
            content_type: part.content_type,
            data,
        });
    }
    Ok(parts)
}

pub(super) fn multipart_image_metadata(
    body: &[u8],
    content_type: &str,
    fallback_model: &str,
) -> AttestedWorkerResult<Value> {
    let mut object = serde_json::Map::new();
    object.insert(
        "model".to_string(),
        Value::String(fallback_model.to_string()),
    );
    let mut image_count = 0_u64;
    for part in parse_multipart_form_data(body, content_type)? {
        if part.filename.is_some() {
            if part.name == "image" || part.name.starts_with("image[") {
                image_count = image_count.saturating_add(1);
            }
            continue;
        }
        let value = String::from_utf8_lossy(part.body).trim().to_string();
        if value.is_empty() {
            continue;
        }
        match part.name.as_str() {
            "model" | "size" | "quality" | "background" | "output_format" | "style"
            | "input_fidelity" => {
                object.insert(part.name, Value::String(value));
            }
            "n" | "output_compression" | "partial_images" => {
                if let Ok(parsed) = value.parse::<u64>() {
                    object.insert(part.name, Value::Number(parsed.into()));
                }
            }
            _ => {}
        }
    }
    if image_count > 0 {
        object.insert(
            "images".to_string(),
            Value::Array((0..image_count).map(|_| Value::Null).collect()),
        );
    }
    Ok(Value::Object(object))
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct MultipartPart<'a> {
    pub(crate) name: String,
    pub(crate) filename: Option<String>,
    pub(crate) content_type: Option<String>,
    /// The part's bytes, borrowed from the request body: a file is not copied to be looked at.
    pub(crate) body: &'a [u8],
}

pub(crate) fn parse_multipart_form_data<'a>(
    body: &'a [u8],
    content_type: &str,
) -> AttestedWorkerResult<Vec<MultipartPart<'a>>> {
    let boundary = multipart_boundary(content_type).ok_or_else(|| {
        crate::domain::error::AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::MultipartBoundaryParameterMissing,
            "validate provider request",
            "multipart boundary is required",
        )
    })?;
    let marker = format!("--{boundary}").into_bytes();
    let delimiter = {
        let mut value = b"\r\n".to_vec();
        value.extend_from_slice(&marker);
        value
    };
    let mut parts = Vec::new();
    let mut cursor = find_bytes(body, &marker)
        .map(|index| index + marker.len())
        .ok_or_else(|| {
            crate::domain::error::AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::MultipartBoundaryValueMissing,
                "validate provider request",
                "multipart boundary is missing",
            )
        })?;

    loop {
        if body
            .get(cursor..)
            .is_some_and(|remaining| remaining.starts_with(b"--"))
        {
            break;
        }
        if body
            .get(cursor..)
            .is_some_and(|remaining| remaining.starts_with(b"\r\n"))
        {
            cursor += 2;
        }
        let Some(next_relative) = body
            .get(cursor..)
            .and_then(|remaining| find_bytes(remaining, &delimiter))
        else {
            break;
        };
        let next = cursor + next_relative;
        let section = &body[cursor..next];
        cursor = next + delimiter.len();
        if section.is_empty() {
            continue;
        }
        let Some(headers_end) = find_bytes(section, b"\r\n\r\n") else {
            return Err(crate::domain::error::AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::MultipartPartInvalid,
                "validate provider request",
                "invalid multipart part",
            ));
        };
        let headers = std::str::from_utf8(&section[..headers_end]).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::OpenAiMultipartHeadersUtf8Invalid,
                "decode OpenAI multipart part headers",
                error,
            )
        })?;
        let payload = &section[headers_end + 4..];
        let Some(disposition) = multipart_header_value(headers, "content-disposition") else {
            continue;
        };
        let name = multipart_disposition_param(disposition, "name").unwrap_or_default();
        let filename = multipart_disposition_param(disposition, "filename");
        let content_type = multipart_header_value(headers, "content-type").map(str::to_string);
        parts.push(MultipartPart {
            name,
            filename,
            content_type,
            body: payload,
        });
    }

    Ok(parts)
}

pub(super) fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

pub(super) fn multipart_boundary(content_type: &str) -> Option<String> {
    for part in content_type.split(';').skip(1) {
        let Some((key, value)) = part.trim().split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("boundary") {
            return Some(value.trim().trim_matches('"').to_string())
                .filter(|value| !value.is_empty());
        }
    }
    None
}

pub(super) fn multipart_header_value<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then(|| value.trim())
            .filter(|value| !value.is_empty())
    })
}

pub(super) fn multipart_disposition_param(disposition: &str, name: &str) -> Option<String> {
    for part in disposition.split(';').skip(1) {
        let (key, value) = part.trim().split_once('=')?;
        if key.trim().eq_ignore_ascii_case(name) {
            return Some(value.trim().trim_matches('"').to_string())
                .filter(|value| !value.is_empty());
        }
    }
    None
}
