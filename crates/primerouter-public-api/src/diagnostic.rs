use jsonschema::{
    Validator,
    error::{ValidationError, ValidationErrorKind},
};
use primerouter_error_contract::{
    ApiStatus, ApiStatusDescriptor, ErrorContract, ErrorParameterDefinition, ErrorParameters,
    FailureRecord, OperationContext, RemoteErrorIdentity,
};
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeSet, error::Error, fmt};

const MAX_FINDINGS: usize = 64;
const MAX_INSPECTED_ERRORS: usize = 4096;
const MAX_DIAGNOSTIC_PATH_BYTES: usize = 1024;

/// Safe parameters attached to existing host error identities, not a new error catalogue.
pub const PUBLIC_REQUEST_DIAGNOSTIC_PARAMETERS: &[ErrorParameterDefinition] = &[
    ErrorParameterDefinition {
        name: "instancePath",
        value_type: "string",
    },
    ErrorParameterDefinition {
        name: "rule",
        value_type: "string",
    },
    ErrorParameterDefinition {
        name: "branch",
        value_type: "string",
    },
    ErrorParameterDefinition {
        name: "schemaDigest",
        value_type: "string",
    },
    ErrorParameterDefinition {
        name: "validationLayer",
        value_type: "string",
    },
];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestValidationLayer {
    Envelope,
    SdkDiagnostic,
}

impl RequestValidationLayer {
    fn as_str(self) -> &'static str {
        match self {
            Self::Envelope => "envelope",
            Self::SdkDiagnostic => "sdk_diagnostic",
        }
    }
}

/// Does not own the request instance, its values, a library error message, or a schema fragment.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicRequestDiagnostic {
    pub operation: String,
    pub instance_path: String,
    pub rule: String,
    pub branch: String,
    pub schema_digest: String,
    pub validation_layer: RequestValidationLayer,
}

impl PublicRequestDiagnostic {
    pub(crate) fn new(
        operation: &str,
        instance_path: &str,
        rule: &str,
        branch: &str,
        schema_digest: &str,
        validation_layer: RequestValidationLayer,
    ) -> Self {
        Self {
            operation: operation.into(),
            instance_path: instance_path.into(),
            rule: rule.into(),
            branch: branch.into(),
            schema_digest: schema_digest.into(),
            validation_layer,
        }
    }

    pub fn parameters(&self) -> ErrorParameters {
        [
            ("instancePath", self.instance_path.clone()),
            ("rule", self.rule.clone()),
            ("branch", self.branch.clone()),
            ("schemaDigest", self.schema_digest.clone()),
            ("validationLayer", self.validation_layer.as_str().into()),
        ]
        .into_iter()
        .map(|(key, value)| (key.into(), Value::String(value)))
        .collect()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicRequestValidationError {
    diagnostic: PublicRequestDiagnostic,
}

impl PublicRequestValidationError {
    pub(crate) fn new(diagnostic: PublicRequestDiagnostic) -> Self {
        Self { diagnostic }
    }

    pub fn diagnostic(&self) -> &PublicRequestDiagnostic {
        &self.diagnostic
    }

    /// The caller chooses its existing boundary identity; this crate never guesses
    /// whether an ingress, outbound or local routing failure occurred.
    pub fn bind(self, status: impl ApiStatus) -> BoundPublicRequestValidationError {
        BoundPublicRequestValidationError {
            status: status.descriptor(),
            source: self,
        }
    }
}

impl fmt::Display for PublicRequestValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let d = &self.diagnostic;
        write!(
            f,
            "{} {} at {}: rule={} branch={} schemaDigest={}",
            d.operation,
            d.validation_layer.as_str(),
            d.instance_path,
            d.rule,
            d.branch,
            d.schema_digest
        )
    }
}
impl Error for PublicRequestValidationError {}

/// An adapter into the single error contract, with the host's existing status.
#[derive(Clone, Debug)]
pub struct BoundPublicRequestValidationError {
    status: ApiStatusDescriptor,
    source: PublicRequestValidationError,
}

impl ErrorContract for BoundPublicRequestValidationError {
    fn identity(&self) -> RemoteErrorIdentity {
        self.status.identity()
    }
    fn parameters(&self) -> ErrorParameters {
        self.source.diagnostic.parameters()
    }
    fn failure_record(&self) -> FailureRecord {
        let d = &self.source.diagnostic;
        FailureRecord {
            identity: self.identity(),
            params: self.parameters(),
            contexts: vec![OperationContext {
                operation: d.operation.clone(),
                phase: Some(d.validation_layer.as_str().into()),
                request_id: None,
                attempt_id: None,
            }],
            causes: Vec::new(),
        }
    }
}
impl fmt::Display for BoundPublicRequestValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.source.fmt(f)
    }
}
impl Error for BoundPublicRequestValidationError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&self.source)
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SdkRequestDiagnostics {
    pub conforms: bool,
    pub findings: Vec<PublicRequestDiagnostic>,
    pub truncated: bool,
}

pub(crate) fn diagnose_sdk_request(
    operation: &str,
    body: &Value,
    schema_digest: &str,
    validator: Option<&Validator>,
    property_names: &BTreeSet<String>,
) -> SdkRequestDiagnostics {
    let Some(validator) = validator else {
        return SdkRequestDiagnostics {
            conforms: false,
            findings: vec![PublicRequestDiagnostic::new(
                operation,
                "",
                "operation",
                "",
                schema_digest,
                RequestValidationLayer::SdkDiagnostic,
            )],
            truncated: false,
        };
    };
    let mut collector = DiagnosticCollector {
        operation,
        body,
        schema_digest,
        property_names,
        findings: Vec::new(),
        inspected: 0,
        truncated: false,
    };
    for error in validator.iter_errors(body) {
        collector.collect(&error);
        if collector.truncated {
            break;
        }
    }
    let DiagnosticCollector {
        mut findings,
        mut truncated,
        ..
    } = collector;
    let conforms = findings.is_empty() && !truncated;
    // Specific leaf paths precede broad union failures, so /input is not the
    // sole explanation for a nested SDK mismatch. Branches remain identifiable.
    findings.sort_by(|a, b| {
        b.instance_path
            .matches('/')
            .count()
            .cmp(&a.instance_path.matches('/').count())
            .then(a.instance_path.cmp(&b.instance_path))
            .then(a.branch.cmp(&b.branch))
    });
    findings.dedup();
    truncated |= findings.len() > MAX_FINDINGS;
    findings.truncate(MAX_FINDINGS);
    SdkRequestDiagnostics {
        conforms,
        findings,
        truncated,
    }
}

struct DiagnosticCollector<'a> {
    operation: &'a str,
    body: &'a Value,
    schema_digest: &'a str,
    property_names: &'a BTreeSet<String>,
    findings: Vec<PublicRequestDiagnostic>,
    inspected: usize,
    truncated: bool,
}

impl DiagnosticCollector<'_> {
    fn collect(&mut self, error: &ValidationError<'_>) {
        if self.inspected >= MAX_INSPECTED_ERRORS {
            self.truncated = true;
            return;
        }
        self.inspected += 1;
        let branch = error.schema_path.to_string();
        let rule = match &error.kind {
            ValidationErrorKind::AnyOf { .. } => "anyOf",
            ValidationErrorKind::OneOfNotValid { .. }
            | ValidationErrorKind::OneOfMultipleValid { .. } => "oneOf",
            ValidationErrorKind::Required { .. } => "required",
            ValidationErrorKind::Type { .. } => "type",
            _ => branch
                .rsplit('/')
                .next()
                .filter(|rule| !rule.is_empty())
                .unwrap_or("schema"),
        };
        let mut path = error.instance_path.to_string();
        if let ValidationErrorKind::Required { property } = &error.kind
            && let Some(property) = property.as_str()
        {
            path.push('/');
            path.push_str(&property.replace('~', "~0").replace('/', "~1"));
        }
        self.findings.push(PublicRequestDiagnostic::new(
            self.operation,
            &safe_instance_path(&path, self.property_names, self.body),
            rule,
            &bounded_path(&branch),
            self.schema_digest,
            RequestValidationLayer::SdkDiagnostic,
        ));
        match &error.kind {
            ValidationErrorKind::AnyOf { context }
            | ValidationErrorKind::OneOfNotValid { context }
            | ValidationErrorKind::OneOfMultipleValid { context } => {
                for branch in context {
                    for child in branch {
                        self.collect(child);
                        if self.truncated {
                            return;
                        }
                    }
                }
            }
            ValidationErrorKind::PropertyNames { error } => self.collect(error),
            _ => {}
        }
    }
}

fn safe_instance_path(path: &str, property_names: &BTreeSet<String>, body: &Value) -> String {
    let mut safe = String::new();
    let mut parent = Some(body);
    for segment in path.split('/').skip(1) {
        safe.push('/');
        let decoded = segment.replace("~1", "/").replace("~0", "~");
        if property_names.contains(&decoded)
            || (parent.is_some_and(Value::is_array)
                && !segment.is_empty()
                && segment.bytes().all(|b| b.is_ascii_digit()))
        {
            safe.push_str(segment);
        } else {
            // SDK dictionaries may contain private caller-chosen property names.
            safe.push_str("<field>");
        }
        parent = parent.and_then(|value| match value {
            Value::Object(object) => object.get(&decoded),
            Value::Array(array) => segment
                .parse::<usize>()
                .ok()
                .and_then(|index| array.get(index)),
            _ => None,
        });
    }
    bounded_path(&safe)
}

fn bounded_path(path: &str) -> String {
    let mut end = path.len().min(MAX_DIAGNOSTIC_PATH_BYTES);
    while !path.is_char_boundary(end) {
        end -= 1;
    }
    path[..end].into()
}
