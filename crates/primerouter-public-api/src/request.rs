use primerouter_compat_contract::operation;
use serde_json::Value;

use crate::{PublicProtocolContract, baseline_public_contract};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicCompletionEndpoint {
    Responses,
    ChatCompletions,
    ClaudeMessages,
    Completions,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdmittedPublicRequest {
    endpoint: PublicCompletionEndpoint,
    model: String,
    stream: bool,
    body: Arc<Value>,
    contract: Arc<PublicProtocolContract>,
}

impl AdmittedPublicRequest {
    pub fn endpoint(&self) -> PublicCompletionEndpoint {
        self.endpoint
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn stream(&self) -> bool {
        self.stream
    }

    pub fn body(&self) -> &Value {
        &self.body
    }
    pub fn shared_body(&self) -> Arc<Value> {
        Arc::clone(&self.body)
    }
    pub fn contract(&self) -> &Arc<PublicProtocolContract> {
        &self.contract
    }
}

pub fn admit_public_request(
    endpoint: PublicCompletionEndpoint,
    body: &Value,
) -> Result<AdmittedPublicRequest, crate::PublicRequestValidationError> {
    admit_public_request_with_contract(endpoint, body, baseline_public_contract())
}

pub fn admit_public_request_with_contract(
    endpoint: PublicCompletionEndpoint,
    body: &Value,
    contract: Arc<PublicProtocolContract>,
) -> Result<AdmittedPublicRequest, crate::PublicRequestValidationError> {
    admit_owned_public_request_with_contract(endpoint, body.clone(), contract)
}

/// Transfer the already parsed body into the immutable admitted request.
pub fn admit_owned_public_request_with_contract(
    endpoint: PublicCompletionEndpoint,
    body: Value,
    contract: Arc<PublicProtocolContract>,
) -> Result<AdmittedPublicRequest, crate::PublicRequestValidationError> {
    let operation = match endpoint {
        PublicCompletionEndpoint::Responses => operation::OPENAI_RESPONSES,
        PublicCompletionEndpoint::ChatCompletions => operation::OPENAI_CHAT_COMPLETIONS,
        PublicCompletionEndpoint::ClaudeMessages => operation::CLAUDE_MESSAGES,
        PublicCompletionEndpoint::Completions => operation::OPENAI_COMPLETIONS,
    };
    contract.validate_envelope(operation, &body)?;
    let model = body["model"]
        .as_str()
        .expect("admitted envelope has a string model")
        .to_string();
    let stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
    Ok(AdmittedPublicRequest {
        endpoint,
        model,
        stream,
        body: Arc::new(body),
        contract,
    })
}

/// Validate every top-level model occurrence without rebuilding the JSON body.
/// Other fields, including nested model keys and duplicate extension keys, are
/// consumed only as JSON syntax. Callers retain the original bytes unchanged.
pub fn validate_raw_json_model_binding(
    raw_json: &str,
    bound_model: &str,
) -> Result<(), serde_json::Error> {
    use serde::de::DeserializeSeed;

    let mut deserializer = serde_json::Deserializer::from_str(raw_json);
    RawModelBinding { bound_model }.deserialize(&mut deserializer)?;
    deserializer.end()
}

struct RawModelBinding<'a> {
    bound_model: &'a str,
}

impl<'de> serde::de::DeserializeSeed<'de> for RawModelBinding<'_> {
    type Value = ();

    fn deserialize<D>(self, deserializer: D) -> Result<(), D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_map(self)
    }
}

impl<'de> serde::de::Visitor<'de> for RawModelBinding<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON object with the bound top-level model")
    }

    fn visit_map<M>(self, mut map: M) -> Result<(), M::Error>
    where
        M: serde::de::MapAccess<'de>,
    {
        use serde::de::Error;

        if self.bound_model.trim().is_empty() {
            return Err(M::Error::custom("bound model must be non-empty"));
        }
        let mut found_model = false;
        while let Some(key) = map.next_key::<String>()? {
            if key == "model" {
                let model = map.next_value::<String>()?;
                if model != self.bound_model {
                    return Err(M::Error::custom(
                        "top-level model differs from the bound model",
                    ));
                }
                found_model = true;
            } else {
                map.next_value::<serde::de::IgnoredAny>()?;
            }
        }
        if !found_model {
            return Err(M::Error::custom("top-level model is required"));
        }
        Ok(())
    }
}
