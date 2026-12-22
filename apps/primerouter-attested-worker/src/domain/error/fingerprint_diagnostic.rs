use super::AttestedWorkerError;
use serde::Serialize;

/// Backend-only compatibility failure context. Never serialize this into a receipt.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FingerprintDiagnostic {
    schema_version: u8,
    host_operation: &'static str,
    host_site: String,
    host_message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    requested_operation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    module_operation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    module_site: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    module_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    module_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failure_kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fingerprint_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wasm_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    abi_version: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bundle_set_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bundle_revision: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    schema_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    schema_revision: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selector: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    gate_violations: Vec<primerouter_compat_contract::GateViolation>,
}

impl FingerprintDiagnostic {
    pub(super) fn new(
        operation: &'static str,
        site: &'static std::panic::Location<'static>,
        message: &str,
    ) -> Self {
        Self {
            schema_version: 1,
            host_operation: operation,
            host_site: format!("{}:{}:{}", site.file(), site.line(), site.column()),
            host_message: message.to_string(),
            requested_operation: None,
            module_operation: None,
            module_site: None,
            module_code: None,
            module_message: None,
            failure_kind: None,
            fingerprint_sha256: None,
            wasm_sha256: None,
            abi_version: None,
            bundle_set_id: None,
            bundle_revision: None,
            schema_sha256: None,
            schema_revision: None,
            selector: None,
            gate_violations: Vec::new(),
        }
    }
}

impl AttestedWorkerError {
    #[track_caller]
    fn fingerprint_diagnostic_mut(&mut self) -> Option<&mut FingerprintDiagnostic> {
        let site = std::panic::Location::caller();
        match self {
            Self::Runtime {
                operation,
                reason,
                fingerprint_diagnostic,
                ..
            } => {
                let diagnostic = fingerprint_diagnostic.get_or_insert_with(|| {
                    Box::new(FingerprintDiagnostic::new(operation, site, reason))
                });
                diagnostic.host_message = reason.clone();
                Some(diagnostic)
            }
            Self::ObservedTransport { source, .. } => source.fingerprint_diagnostic_mut(),
            _ => None,
        }
    }

    #[track_caller]
    pub(crate) fn with_fingerprint_module_diagnostic(
        mut self,
        operation: &str,
        kind: &'static str,
        fingerprint_sha256: &str,
        wasm_sha256: &str,
    ) -> Self {
        if let Some(diagnostic) = self.fingerprint_diagnostic_mut() {
            diagnostic.requested_operation = Some(operation.to_string());
            diagnostic.failure_kind = Some(kind);
            diagnostic.fingerprint_sha256 = Some(fingerprint_sha256.to_string());
            diagnostic.wasm_sha256 = Some(wasm_sha256.to_string());
        }
        self
    }

    #[track_caller]
    pub(crate) fn with_fingerprint_failure(
        mut self,
        failure: &primerouter_compat_contract::Failure,
    ) -> Self {
        if let Some(diagnostic) = self.fingerprint_diagnostic_mut() {
            diagnostic.module_operation = Some(failure.operation.clone());
            diagnostic.module_site = failure
                .operation
                .split_once('@')
                .map(|(_, site)| site.to_string());
            diagnostic.module_code = Some(failure.code.clone());
            diagnostic.module_message = Some(failure.message.clone());
            diagnostic.gate_violations = failure.gate_violations.clone();
        }
        self
    }

    #[track_caller]
    pub(crate) fn with_fingerprint_configuration(
        mut self,
        abi_version: u32,
        bundle_set_id: &str,
        bundle_revision: u64,
        schema: Option<(&str, u64)>,
        selector: Option<&serde_json::Value>,
    ) -> Self {
        if let Some(diagnostic) = self.fingerprint_diagnostic_mut() {
            diagnostic.abi_version = Some(abi_version);
            diagnostic.bundle_set_id = Some(bundle_set_id.to_string());
            diagnostic.bundle_revision = Some(bundle_revision);
            if let Some((sha256, revision)) = schema {
                diagnostic.schema_sha256 = Some(sha256.to_string());
                diagnostic.schema_revision = Some(revision);
            }
            diagnostic.selector = selector.cloned();
        }
        self
    }

    pub(crate) fn fingerprint_diagnostic(&self) -> Option<String> {
        match self {
            Self::Runtime {
                fingerprint_diagnostic: Some(diagnostic),
                ..
            } => Some(
                serde_json::to_string(diagnostic)
                    .expect("compatibility diagnostics contain JSON-serializable metadata"),
            ),
            Self::ObservedTransport { source, .. } => source.fingerprint_diagnostic(),
            _ => {
                let mut source = std::error::Error::source(self);
                while let Some(error) = source {
                    if let Some(error) = error.downcast_ref::<Self>() {
                        return error.fingerprint_diagnostic();
                    }
                    source = error.source();
                }
                None
            }
        }
    }

    pub(crate) fn internal_diagnostic(&self) -> String {
        self.fingerprint_diagnostic()
            .unwrap_or_else(|| self.to_string())
    }
}
