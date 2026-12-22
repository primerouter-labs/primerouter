//! Shared request admission and explicit SDK research diagnostics.

mod admission;
mod diagnostic;
mod release;
mod request;
mod request_json;
mod schema;

pub use diagnostic::{
    BoundPublicRequestValidationError, PUBLIC_REQUEST_DIAGNOSTIC_PARAMETERS,
    PublicRequestDiagnostic, PublicRequestValidationError, RequestValidationLayer,
    SdkRequestDiagnostics,
};
pub use release::{PublicProtocolRelease, verify_public_protocol_release};
pub use request::{
    AdmittedPublicRequest, PublicCompletionEndpoint, admit_owned_public_request_with_contract,
    admit_public_request, admit_public_request_with_contract, validate_raw_json_model_binding,
};
pub use request_json::RequestJson;
pub use schema::{
    MAX_PUBLIC_CONTRACT_BYTES, PUBLIC_PROTOCOL_CONTRACT_JSON, PublicProtocolContract,
    baseline_public_contract,
};
