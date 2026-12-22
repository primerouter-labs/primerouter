use crate::domain::error::{UserClientApiStatus, UserClientError};
use primerouter_error_contract::{ErrorCatalog, ErrorDefinition, ErrorSource};
use primerouter_public_api::PublicRequestValidationError;

pub(crate) fn public_request_error(error: PublicRequestValidationError) -> UserClientError {
    let status = UserClientApiStatus::CompletionRouteHintInvalid;
    UserClientError::new(status, "validate request envelope").with_local_error(error.bind(status))
}

/// Parameter references enrich the existing status owner without redeclaring its identity.
pub(crate) struct PublicRequestErrorCatalog;
impl ErrorCatalog for PublicRequestErrorCatalog {
    const DEFINITIONS: &'static [ErrorDefinition] = &[];
    const REFERENCES: &'static [ErrorDefinition] = &[ErrorDefinition {
        status: UserClientApiStatus::CompletionRouteHintInvalid.descriptor_value(),
        params: primerouter_public_api::PUBLIC_REQUEST_DIAGNOSTIC_PARAMETERS,
        source: ErrorSource {
            path: file!(),
            line: line!(),
        },
    }];
}
const _: &[ErrorDefinition] = PublicRequestErrorCatalog::REFERENCES;
