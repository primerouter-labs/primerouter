use crate::diagnostic::{
    PublicRequestDiagnostic, PublicRequestValidationError, RequestValidationLayer,
};
use crate::schema::SUPPORTED_OPERATIONS;
use primerouter_compat_contract::operation;
use serde_json::Value;

fn operation_omits_body_model(operation: &str) -> bool {
    matches!(
        operation,
        operation::OPENAI_FILES
            | operation::GOOGLE_GENERATE_CONTENT
            | operation::GOOGLE_STREAM_GENERATE_CONTENT
            | operation::GOOGLE_MODELS
    )
}

/// Only fields consumed to select a route and response transport belong here.
/// SDK-required nested fields and capability enums are not admission policy.
pub(crate) fn validate_envelope(
    operation: &str,
    body: &Value,
    schema_digest: &str,
) -> Result<(), PublicRequestValidationError> {
    let fail = |path: &str, rule: &str| {
        PublicRequestValidationError::new(PublicRequestDiagnostic::new(
            operation,
            path,
            rule,
            "request-envelope-v1",
            schema_digest,
            RequestValidationLayer::Envelope,
        ))
    };
    if !SUPPORTED_OPERATIONS.contains(&operation) {
        return Err(fail("", "operation"));
    }
    let object = body.as_object().ok_or_else(|| fail("", "type"))?;
    let websocket = operation == operation::OPENAI_RESPONSES_WEBSOCKET;
    if websocket {
        let event = object
            .get("type")
            .ok_or_else(|| fail("/type", "required"))?;
        let event = event.as_str().ok_or_else(|| fail("/type", "type"))?;
        if event.trim().is_empty() {
            return Err(fail("/type", "minLength"));
        }
    }
    // Both native response.create and the Client wrapper are parsed by the WS
    // handlers. Session model inheritance is resolved before admitting a turn.
    let (object, prefix) = if websocket {
        object
            .get("response")
            .and_then(Value::as_object)
            .map(|object| (object, "/response"))
            .unwrap_or((object, ""))
    } else {
        (object, "")
    };
    if !operation_omits_body_model(operation) {
        if operation == operation::GOOGLE_INTERACTIONS {
            let model_or_agent = object
                .get("model")
                .map(|value| ("/model", value))
                .or_else(|| object.get("agent").map(|value| ("/agent", value)));
            let (field_path, target) = model_or_agent.ok_or_else(|| fail("/model", "required"))?;
            let target = target.as_str().ok_or_else(|| fail(field_path, "type"))?;
            if target.trim().is_empty() {
                return Err(fail(field_path, "minLength"));
            }
        } else {
            let model_path = format!("{prefix}/model");
            let model = object
                .get("model")
                .ok_or_else(|| fail(&model_path, "required"))?;
            let model = model.as_str().ok_or_else(|| fail(&model_path, "type"))?;
            if model.trim().is_empty() {
                return Err(fail(&model_path, "minLength"));
            }
        }
    }
    // Null already means non-streaming at both consumers. Do not coerce strings
    // or numbers into a transport choice, and never rewrite the admitted body.
    if let Some(stream) = object.get("stream")
        && !stream.is_boolean()
        && !stream.is_null()
    {
        return Err(fail(&format!("{prefix}/stream"), "type"));
    }
    if operation == operation::OPENAI_AUDIO_SPEECH
        && let Some(stream_format) = object.get("stream_format")
        && !stream_format.is_string()
        && !stream_format.is_null()
    {
        return Err(fail("/stream_format", "type"));
    }
    Ok(())
}

/// The same envelope policy over borrowed JSON. Opaque children remain raw JSON.
pub(crate) fn validate_envelope_projection(
    operation: &str,
    body: &crate::RequestJson<'_>,
    schema_digest: &str,
) -> Result<(), PublicRequestValidationError> {
    let fail = |path: &str, rule: &str| {
        PublicRequestValidationError::new(PublicRequestDiagnostic::new(
            operation,
            path,
            rule,
            "request-envelope-v1",
            schema_digest,
            RequestValidationLayer::Envelope,
        ))
    };
    if !SUPPORTED_OPERATIONS.contains(&operation) {
        return Err(fail("", "operation"));
    }
    if !body.is_object() {
        return Err(fail("", "type"));
    }
    let websocket = operation == operation::OPENAI_RESPONSES_WEBSOCKET;
    if websocket {
        let event = body.get("type").ok_or_else(|| fail("/type", "required"))?;
        let event = event.as_str().ok_or_else(|| fail("/type", "type"))?;
        if event.trim().is_empty() {
            return Err(fail("/type", "minLength"));
        }
    }
    let response = websocket
        .then(|| body.get("response"))
        .flatten()
        .filter(|value| value.is_object());
    let (body, prefix) = response
        .as_ref()
        .map(|body| (body, "/response"))
        .unwrap_or((body, ""));
    if !operation_omits_body_model(operation) {
        if operation == operation::GOOGLE_INTERACTIONS {
            let model_or_agent = body
                .get("model")
                .map(|value| ("/model", value))
                .or_else(|| body.get("agent").map(|value| ("/agent", value)));
            let (field_path, target) = model_or_agent.ok_or_else(|| fail("/model", "required"))?;
            let target = target.as_str().ok_or_else(|| fail(field_path, "type"))?;
            if target.trim().is_empty() {
                return Err(fail(field_path, "minLength"));
            }
        } else {
            let model_path = format!("{prefix}/model");
            let model = body
                .get("model")
                .ok_or_else(|| fail(&model_path, "required"))?;
            let model = model.as_str().ok_or_else(|| fail(&model_path, "type"))?;
            if model.trim().is_empty() {
                return Err(fail(&model_path, "minLength"));
            }
        }
    }
    if let Some(stream) = body.get("stream")
        && stream.as_bool().is_none()
        && !stream.is_null()
    {
        return Err(fail(&format!("{prefix}/stream"), "type"));
    }
    if operation == operation::OPENAI_AUDIO_SPEECH
        && let Some(stream_format) = body.get("stream_format")
        && stream_format.as_str().is_none()
        && !stream_format.is_null()
    {
        return Err(fail("/stream_format", "type"));
    }
    Ok(())
}
