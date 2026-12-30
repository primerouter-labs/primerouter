use primerouter_compat_contract::operation;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::OnceLock;

pub const PUBLIC_PROTOCOL_CONTRACT_JSON: &str = include_str!("../schemas/public-v1.json");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ContractDocument {
    schema_version: u32,
    contracts: BTreeMap<String, Value>,
}

pub const MAX_PUBLIC_CONTRACT_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const SUPPORTED_OPERATIONS: &[&str] = &[
    operation::OPENAI_RESPONSES,
    operation::OPENAI_RESPONSES_COMPACT,
    operation::OPENAI_RESPONSES_INPUT_TOKENS,
    operation::OPENAI_ALPHA_SEARCH,
    operation::OPENAI_CHAT_COMPLETIONS,
    operation::OPENAI_COMPLETIONS,
    operation::OPENAI_IMAGES_GENERATIONS,
    operation::OPENAI_IMAGES_EDITS,
    operation::OPENAI_AUDIO_SPEECH,
    operation::OPENAI_AUDIO_TRANSCRIPTIONS,
    operation::OPENAI_AUDIO_TRANSLATIONS,
    operation::OPENAI_FILES,
    operation::CLAUDE_MESSAGES,
    operation::CLAUDE_COUNT_TOKENS,
    operation::OPENAI_RESPONSES_WEBSOCKET,
    operation::GOOGLE_GENERATE_CONTENT,
    operation::GOOGLE_STREAM_GENERATE_CONTENT,
    operation::GOOGLE_INTERACTIONS,
    operation::GOOGLE_MODELS,
];

#[derive(Debug)]
pub struct PublicProtocolContract {
    hash: String,
    /// The SDK validators serve only the explicit diagnostic operation, never admission, and
    /// compiling them costs tens of MiB. They are built from `payload` on first diagnostic use.
    sdk_validators: OnceLock<BTreeMap<String, jsonschema::Validator>>,
    payload: Cow<'static, str>,
    sdk_property_names: BTreeSet<String>,
}

impl PartialEq for PublicProtocolContract {
    fn eq(&self, other: &Self) -> bool {
        self.hash == other.hash
    }
}
impl Eq for PublicProtocolContract {}

impl PublicProtocolContract {
    pub fn compile(payload: &str) -> Result<Arc<Self>, String> {
        let contract = Self::load(Cow::Owned(payload.to_string()), true)?;
        // The release gate compiles every contract now instead of at first diagnostic use.
        contract.validators()?;
        Ok(contract)
    }

    /// Worker loads a release-selected document without duplicating release
    /// schema/operation gates. Resource isolation remains; the SDK validators are not
    /// compiled until a diagnostic asks for them.
    /// Other consumers retain the strict `compile` entry point.
    pub fn load_published(payload: &str) -> Result<Arc<Self>, String> {
        Self::load(Cow::Owned(payload.to_string()), false)
    }

    /// The built-in contract, checked as a release but with the validators left uncompiled.
    pub(crate) fn load_embedded() -> Result<Arc<Self>, String> {
        Self::load(Cow::Borrowed(PUBLIC_PROTOCOL_CONTRACT_JSON), true)
    }

    fn load(payload: Cow<'static, str>, verify_release: bool) -> Result<Arc<Self>, String> {
        if payload.len() > MAX_PUBLIC_CONTRACT_BYTES {
            return Err("public contract exceeds size limit".into());
        }
        let contracts = Self::contracts(&payload, verify_release)?;
        let mut sdk_property_names = BTreeSet::new();
        for (operation, schema) in &contracts {
            if verify_release && !SUPPORTED_OPERATIONS.contains(&operation.as_str()) {
                return Err("unsupported public operation".into());
            }
            validate_schema_resources(schema, schema, 0)?;
            collect_property_names(schema, &mut sdk_property_names);
        }
        Ok(Arc::new(Self {
            hash: format!("{:x}", Sha256::digest(payload.as_bytes())),
            sdk_validators: OnceLock::new(),
            payload,
            sdk_property_names,
        }))
    }

    fn contracts(payload: &str, verify_release: bool) -> Result<BTreeMap<String, Value>, String> {
        if verify_release {
            let document: ContractDocument =
                serde_json::from_str(payload).map_err(|_| "invalid public contract JSON")?;
            if document.schema_version != 1
                || document.contracts.len() != SUPPORTED_OPERATIONS.len()
            {
                return Err("unsupported public contract document".into());
            }
            Ok(document.contracts)
        } else {
            let document: Value =
                serde_json::from_str(payload).map_err(|_| "invalid public contract JSON")?;
            serde_json::from_value::<BTreeMap<String, Value>>(document["contracts"].clone())
                .map_err(|_| "public contracts must be an object".to_string())
        }
    }

    fn validators(&self) -> Result<&BTreeMap<String, jsonschema::Validator>, String> {
        if let Some(validators) = self.sdk_validators.get() {
            return Ok(validators);
        }
        let mut validators = BTreeMap::new();
        for (operation, schema) in Self::contracts(&self.payload, false)? {
            let validator = jsonschema::validator_for(&schema)
                .map_err(|_| format!("invalid {operation} contract"))?;
            validators.insert(operation, validator);
        }
        Ok(self.sdk_validators.get_or_init(|| validators))
    }
    pub fn hash(&self) -> &str {
        &self.hash
    }
    /// Shared admission is deliberately independent of the SDK document. Signed SDK
    /// updates cannot introduce new request rejection rules. Conversion, authorization,
    /// moderation and transport resource policies remain with their actual consumers.
    pub fn validate_envelope(
        &self,
        operation: &str,
        body: &Value,
    ) -> Result<(), crate::PublicRequestValidationError> {
        crate::admission::validate_envelope(operation, body, self.hash())
    }

    pub fn validate_envelope_projection(
        &self,
        operation: &str,
        body: &crate::RequestJson<'_>,
    ) -> Result<(), crate::PublicRequestValidationError> {
        crate::admission::validate_envelope_projection(operation, body, self.hash())
    }

    /// Explicit research/diagnostic operation; never called by request admission.
    /// Findings contain rule locations, not request values or library error messages.
    pub fn diagnose_sdk_request(
        &self,
        operation: &str,
        body: &Value,
    ) -> crate::SdkRequestDiagnostics {
        let validators = self
            .validators()
            .expect("the published public contract compiles");
        crate::diagnostic::diagnose_sdk_request(
            operation,
            body,
            self.hash(),
            validators.get(operation),
            &self.sdk_property_names,
        )
    }
}

fn collect_property_names(schema: &Value, names: &mut BTreeSet<String>) {
    match schema {
        Value::Object(object) => {
            if let Some(properties) = object.get("properties").and_then(Value::as_object) {
                names.extend(properties.keys().cloned());
            }
            for child in object.values() {
                collect_property_names(child, names);
            }
        }
        Value::Array(children) => {
            for child in children {
                collect_property_names(child, names);
            }
        }
        _ => {}
    }
}

fn validate_schema_resources(value: &Value, root: &Value, depth: usize) -> Result<(), String> {
    if depth > 128 {
        return Err("public contract nesting exceeds limit".into());
    }
    match value {
        Value::Object(object) => {
            if object.contains_key("$dynamicRef") || object.contains_key("$recursiveRef") {
                return Err("public contracts require draft-07 references".into());
            }
            if let Some(reference) = object.get("$ref") {
                let fragment = reference
                    .as_str()
                    .and_then(|text| text.strip_prefix('#'))
                    .ok_or("public contracts must use local references")?;
                if !fragment.is_empty() && !fragment.starts_with('/') {
                    return Err("public contracts require JSON pointer references".into());
                }
                if root.pointer(fragment).is_none() {
                    return Err("public contract reference does not exist".into());
                }
            }
            if object.get("$schema").is_some_and(|value| {
                value.as_str() != Some("http://json-schema.org/draft-07/schema#")
            }) {
                return Err("public contracts require draft-07 schemas".into());
            }
            if object.contains_key("$id") {
                return Err("public contracts cannot redefine resource origins".into());
            }
            for child in object.values() {
                validate_schema_resources(child, root, depth + 1)?;
            }
        }
        Value::Array(items) => {
            for child in items {
                validate_schema_resources(child, root, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn baseline_public_contract() -> Arc<PublicProtocolContract> {
    static CONTRACT: OnceLock<Arc<PublicProtocolContract>> = OnceLock::new();
    CONTRACT
        .get_or_init(|| {
            PublicProtocolContract::load_embedded()
                .expect("generated public contract must be a valid release")
        })
        .clone()
}
