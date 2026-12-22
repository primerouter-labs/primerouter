use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::AttestedWorkerResult;
use primerouter_compat_contract::source::SourceText;
use primerouter_core::{CanonicalReasoningEffort, relay::RequestReasoningIntent};
use primerouter_public_api::RequestJson;
use serde_json::Value;

/// Original public selectors are facts of admission, independent of later bodies.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct OriginalCompletionIntent {
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<CanonicalReasoningEffort>,
    pub(crate) reasoning: RequestReasoningIntent,
}

impl OriginalCompletionIntent {
    pub(crate) fn from_projection(
        operation: AttestedWorkerProviderEndpoint,
        body: &RequestJson<'_>,
    ) -> AttestedWorkerResult<Self> {
        let reasoning = reasoning_from_projection(operation.wire_name(), body);
        Ok(Self {
            model: body
                .get("model")
                .and_then(|value| value.as_str())
                .map(|value| value.into_owned()),
            effort: crate::domain::completion_ingress::projected_reasoning_effort(operation, body)?,
            reasoning,
        })
    }
}

pub(crate) fn reasoning_from_projection(
    operation: &str,
    body: &RequestJson<'_>,
) -> RequestReasoningIntent {
    RequestReasoningIntent::from_json_projection(
        operation,
        |path| body.pointer(path).map(|value| value.to_value()),
        || {
            body.get("thinking")
                .and_then(|value| value.object_fields())
                .into_iter()
                .flatten()
                .map(|(key, value)| {
                    let scalar =
                        (!value.is_object() && !value.is_array()).then(|| value.to_value());
                    (key, scalar)
                })
                .collect()
        },
    )
}

/// Retain the validated selectors and shared source bytes, not a second full DOM.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PublicRequestAdmission {
    intent: OriginalCompletionIntent,
    stream: bool,
    raw_body: SourceText,
    store: Option<Value>,
    stream_field: Option<Value>,
    stream_include_usage: bool,
}

impl PublicRequestAdmission {
    pub(crate) fn from_projection(
        operation: AttestedWorkerProviderEndpoint,
        body: &RequestJson<'_>,
        raw_body: SourceText,
    ) -> AttestedWorkerResult<Self> {
        Ok(Self {
            intent: OriginalCompletionIntent::from_projection(operation, body)?,
            stream: body
                .get("stream")
                .and_then(|value| value.as_bool())
                .unwrap_or(false),
            raw_body,
            store: body.get("store").map(|value| value.to_value()),
            stream_field: body.get("stream").map(|value| value.to_value()),
            stream_include_usage: body
                .pointer("/stream_options/include_usage")
                .and_then(|value| value.as_bool())
                .unwrap_or(false),
        })
    }

    pub(crate) fn model(&self) -> &str {
        self.intent
            .model
            .as_deref()
            .expect("public admission has a model")
    }
    pub(crate) fn stream(&self) -> bool {
        self.stream
    }
    pub(crate) fn intent(&self) -> &OriginalCompletionIntent {
        &self.intent
    }
    pub(crate) fn raw_body(&self) -> &SourceText {
        &self.raw_body
    }
    pub(crate) fn store(&self) -> Option<&Value> {
        self.store.as_ref()
    }
    pub(crate) fn stream_field(&self) -> Option<&Value> {
        self.stream_field.as_ref()
    }
    pub(crate) fn stream_include_usage(&self) -> bool {
        self.stream_include_usage
    }
}
