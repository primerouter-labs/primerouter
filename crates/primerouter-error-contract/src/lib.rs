//! Stable error identities and explicit, safe failure records. No product catalogue.

extern crate self as primerouter_error_contract;
pub use primerouter_error_derive::{ApiStatus, ErrorContract};
pub use serde_json::Value;
use std::{collections::BTreeMap, error::Error, sync::Arc};

use serde::{Deserialize, Serialize};
use std::fmt::{Display, Formatter};

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", try_from = "RemoteErrorIdentityWire")]
pub struct RemoteErrorIdentity {
    error_code: String,
    biz_code: i32,
    http_code: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    protocol_code: Option<String>,
    message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteErrorIdentityWire {
    error_code: String,
    biz_code: i32,
    http_code: u16,
    #[serde(default)]
    protocol_code: Option<String>,
    message: String,
}

impl TryFrom<RemoteErrorIdentityWire> for RemoteErrorIdentity {
    type Error = RemoteErrorIdentityError;

    fn try_from(value: RemoteErrorIdentityWire) -> Result<Self, Self::Error> {
        Self::new(
            value.error_code,
            value.biz_code,
            value.http_code,
            value.protocol_code,
            value.message,
        )
    }
}

impl RemoteErrorIdentity {
    pub fn new(
        error_code: String,
        biz_code: i32,
        http_code: u16,
        protocol_code: Option<String>,
        message: String,
    ) -> Result<Self, RemoteErrorIdentityError> {
        let error_code = required_text("errorCode", error_code)?;
        if !is_canonical_error_code(&error_code) {
            return Err(RemoteErrorIdentityError::invalid(
                "errorCode",
                "must use canonical SCREAMING_SNAKE_CASE",
            ));
        }
        if biz_code <= 0 {
            return Err(RemoteErrorIdentityError::invalid(
                "bizCode",
                "must be positive",
            ));
        }
        if !(100..=599).contains(&http_code) {
            return Err(RemoteErrorIdentityError::invalid(
                "httpCode",
                "must be between 100 and 599",
            ));
        }
        let protocol_code = optional_text("protocolCode", protocol_code)?;
        let message = required_text("message", message)?;
        Ok(Self {
            error_code,
            biz_code,
            http_code,
            protocol_code,
            message,
        })
    }

    pub fn from_optional(
        error_code: Option<String>,
        biz_code: Option<i32>,
        http_code: Option<u16>,
        protocol_code: Option<String>,
        message: Option<String>,
    ) -> Result<Self, RemoteErrorIdentityError> {
        Self::new(
            error_code.ok_or_else(|| RemoteErrorIdentityError::missing("errorCode"))?,
            biz_code.ok_or_else(|| RemoteErrorIdentityError::missing("bizCode"))?,
            http_code.ok_or_else(|| RemoteErrorIdentityError::missing("httpCode"))?,
            protocol_code,
            message.ok_or_else(|| RemoteErrorIdentityError::missing("message"))?,
        )
    }

    pub fn from_wire(
        error_code: String,
        biz_code: i32,
        http_code: u32,
        protocol_code: Option<String>,
        message: String,
    ) -> Result<Self, RemoteErrorIdentityError> {
        let http_code = u16::try_from(http_code).map_err(|_| {
            RemoteErrorIdentityError::invalid("httpCode", "must be between 100 and 599")
        })?;
        Self::new(error_code, biz_code, http_code, protocol_code, message)
    }

    pub fn error_code(&self) -> &str {
        &self.error_code
    }

    pub fn biz_code(&self) -> i32 {
        self.biz_code
    }

    pub fn http_code(&self) -> u16 {
        self.http_code
    }

    pub fn protocol_code(&self) -> Option<&str> {
        self.protocol_code.as_deref()
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct RemoteErrorIdentityError {
    field: &'static str,
    reason: &'static str,
    missing: bool,
}

impl RemoteErrorIdentityError {
    pub fn invalid(field: &'static str, reason: &'static str) -> Self {
        Self {
            field,
            reason,
            missing: false,
        }
    }

    pub fn missing(field: &'static str) -> Self {
        Self {
            field,
            reason: "is missing",
            missing: true,
        }
    }

    pub fn is_missing(&self) -> bool {
        self.missing
    }
}

impl Display for RemoteErrorIdentityError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "remote error identity field {} is invalid: {}",
            self.field, self.reason
        )
    }
}

impl std::error::Error for RemoteErrorIdentityError {}

fn required_text(field: &'static str, value: String) -> Result<String, RemoteErrorIdentityError> {
    if value.is_empty() || value.trim().is_empty() {
        Err(RemoteErrorIdentityError::invalid(
            field,
            "must not be blank",
        ))
    } else if value != value.trim() {
        Err(RemoteErrorIdentityError::invalid(
            field,
            "must not contain surrounding whitespace",
        ))
    } else {
        Ok(value)
    }
}

fn optional_text(
    field: &'static str,
    value: Option<String>,
) -> Result<Option<String>, RemoteErrorIdentityError> {
    value.map(|value| required_text(field, value)).transpose()
}

pub fn is_canonical_error_code(value: &str) -> bool {
    if value.is_empty() || value.len() > 128 {
        return false;
    }
    let bytes = value.as_bytes();
    if !bytes[0].is_ascii_uppercase()
        || !bytes
            .last()
            .is_some_and(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
    {
        return false;
    }
    let mut previous_underscore = false;
    for byte in bytes {
        if *byte == b'_' {
            if previous_underscore {
                return false;
            }
            previous_underscore = true;
        } else if byte.is_ascii_uppercase() || byte.is_ascii_digit() {
            previous_underscore = false;
        } else {
            return false;
        }
    }
    true
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiStatusDescriptor {
    pub http_code: u16,
    pub biz_code: i32,
    pub error_code: &'static str,
    pub message: &'static str,
}

impl ApiStatusDescriptor {
    pub const fn new(
        http_code: u16,
        biz_code: i32,
        error_code: &'static str,
        message: &'static str,
    ) -> Self {
        assert!(http_code >= 100 && http_code <= 599, "invalid HTTP code");
        assert!(biz_code > 0, "invalid business code");
        assert!(
            !error_code.is_empty() && !message.is_empty(),
            "empty error descriptor"
        );
        Self {
            http_code,
            biz_code,
            error_code,
            message,
        }
    }
}

pub trait ApiStatus: Copy {
    fn descriptor(self) -> ApiStatusDescriptor;

    fn http_code(self) -> u16 {
        self.descriptor().http_code
    }

    fn biz_code(self) -> i32 {
        self.descriptor().biz_code
    }

    fn is_success(self) -> bool {
        false
    }

    fn error_code(self) -> &'static str {
        self.descriptor().error_code
    }

    fn message(self) -> &'static str {
        self.descriptor().message
    }
}

impl ApiStatusDescriptor {
    /// Only declared descriptors construct local identities. Remote input uses the checked wire reader.
    pub fn identity(self) -> RemoteErrorIdentity {
        RemoteErrorIdentity {
            error_code: self.error_code.into(),
            biz_code: self.biz_code,
            http_code: self.http_code,
            protocol_code: None,
            message: self.message.into(),
        }
    }
}

pub type ErrorParameters = BTreeMap<String, Value>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationContext {
    pub operation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_id: Option<String>,
}

impl OperationContext {
    pub fn new(operation: impl Into<String>) -> Self {
        Self {
            operation: operation.into(),
            phase: None,
            request_id: None,
            attempt_id: None,
        }
    }
}

/// Durable/IPC contract. Source Display strings, URLs, credentials and private paths are never
/// copied here automatically. Parameters are explicitly declared safe values, not diagnostic text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailureRecord {
    pub identity: RemoteErrorIdentity,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: ErrorParameters,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contexts: Vec<OperationContext>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub causes: Vec<FailureRecord>,
}

impl FailureRecord {
    pub fn new(identity: RemoteErrorIdentity) -> Self {
        Self {
            identity,
            params: BTreeMap::new(),
            contexts: Vec::new(),
            causes: Vec::new(),
        }
    }

    pub fn context(mut self, context: OperationContext) -> Self {
        self.contexts.push(context);
        self
    }

    /// A new business conclusion keeps its own identity and the original attempts as causes.
    pub fn caused_by(mut self, cause: FailureRecord) -> Self {
        self.causes.push(cause);
        self
    }
}

pub trait ErrorContract {
    fn identity(&self) -> RemoteErrorIdentity;

    fn parameters(&self) -> ErrorParameters {
        BTreeMap::new()
    }

    fn failure_record(&self) -> FailureRecord {
        FailureRecord {
            identity: self.identity(),
            params: self.parameters(),
            contexts: Vec::new(),
            causes: Vec::new(),
        }
    }
}

impl ErrorContract for RemoteErrorIdentity {
    fn identity(&self) -> RemoteErrorIdentity {
        self.clone()
    }
}

impl ErrorContract for FailureRecord {
    fn identity(&self) -> RemoteErrorIdentity {
        self.identity.clone()
    }
    fn parameters(&self) -> ErrorParameters {
        self.params.clone()
    }
    fn failure_record(&self) -> FailureRecord {
        self.clone()
    }
}

/// Local cause ownership, deliberately not serializable. A known typed cause also carries its
/// durable safe record; an external library failure retains its real std::error::Error chain.
#[derive(Debug, Clone)]
pub struct ErrorCause {
    source: Option<Arc<dyn Error + Send + Sync>>,
    detail: String,
    record: Option<Box<FailureRecord>>,
}

impl ErrorCause {
    pub fn source(error: impl Error + Send + Sync + 'static) -> Self {
        Self {
            detail: error.to_string(),
            source: Some(Arc::new(error)),
            record: None,
        }
    }

    pub fn with_detail(
        detail: impl Into<String>,
        error: impl Error + Send + Sync + 'static,
    ) -> Self {
        Self {
            detail: detail.into(),
            source: Some(Arc::new(error)),
            record: None,
        }
    }

    pub fn typed(error: impl Error + ErrorContract + Send + Sync + 'static) -> Self {
        let record = error.failure_record();
        Self {
            detail: error.to_string(),
            source: Some(Arc::new(error)),
            record: Some(Box::new(record)),
        }
    }

    /// A local validation explanation has no invented external source or inferred business identity.
    pub fn message(detail: impl Into<String>) -> Self {
        Self {
            detail: detail.into(),
            source: None,
            record: None,
        }
    }

    pub fn record(&self) -> Option<&FailureRecord> {
        self.record.as_deref()
    }
    pub fn detail(&self) -> &str {
        &self.detail
    }
    pub fn original(&self) -> Option<&(dyn Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &(dyn Error + 'static))
    }
}

impl Display for ErrorCause {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

impl Error for ErrorCause {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.original()
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorParameterDefinition {
    pub name: &'static str,
    #[serde(rename = "type")]
    pub value_type: &'static str,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorDefinition {
    #[serde(flatten)]
    pub status: ApiStatusDescriptor,
    pub params: &'static [ErrorParameterDefinition],
    pub source: ErrorSource,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct ErrorSource {
    pub path: &'static str,
    pub line: u32,
}

pub trait ErrorCatalog {
    const DEFINITIONS: &'static [ErrorDefinition];
    /// Safe parameter declarations attached to an existing owner, never a second identity definition.
    const REFERENCES: &'static [ErrorDefinition] = &[];
}

/// Build-time validation shared by declarations; the private aggregator checks cross-repo uniqueness.
pub const fn validate_definitions(definitions: &[ErrorDefinition]) {
    let mut i = 0;
    while i < definitions.len() {
        let mut j = i + 1;
        while j < definitions.len() {
            assert!(
                definitions[i].status.biz_code != definitions[j].status.biz_code,
                "duplicate business code"
            );
            j += 1;
        }
        i += 1;
    }
}

/// Only explicitly supported primitive parameter types cross the public error boundary.
pub trait ErrorParameter {
    const TYPE: &'static str;
    fn to_value(&self) -> Value;
}
macro_rules! parameter {
    ($ty:ty, $kind:literal) => {
        impl ErrorParameter for $ty {
            const TYPE: &'static str = $kind;
            fn to_value(&self) -> Value {
                Value::from(self.clone())
            }
        }
    };
}
parameter!(String, "string");
parameter!(&str, "string");
parameter!(bool, "boolean");
parameter!(i32, "integer");
parameter!(i64, "integer");
parameter!(u16, "integer");
parameter!(u32, "integer");
parameter!(u64, "integer");
parameter!(usize, "integer");
parameter!(f64, "number");
impl<T: ErrorParameter> ErrorParameter for Option<T> {
    const TYPE: &'static str = T::TYPE;
    fn to_value(&self) -> Value {
        self.as_ref().map_or(Value::Null, ErrorParameter::to_value)
    }
}

/// Add orchestration context without replacing the error's identity or flattening its causes.
#[derive(Debug)]
pub struct ContextualError<E> {
    error: E,
    context: OperationContext,
}

pub trait ErrorContractExt: ErrorContract + Sized {
    fn at_operation(self, context: OperationContext) -> ContextualError<Self> {
        ContextualError {
            error: self,
            context,
        }
    }
}
impl<E: ErrorContract> ErrorContractExt for E {}
impl<E: ErrorContract> ErrorContract for ContextualError<E> {
    fn identity(&self) -> RemoteErrorIdentity {
        self.error.identity()
    }
    fn parameters(&self) -> ErrorParameters {
        self.error.parameters()
    }
    fn failure_record(&self) -> FailureRecord {
        self.error.failure_record().context(self.context.clone())
    }
}
impl<E: Display> Display for ContextualError<E> {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.context.operation, self.error)
    }
}
impl<E: Error + 'static> Error for ContextualError<E> {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&self.error)
    }
}
