use crate::domain::error::{AttestedWorkerError, AttestedWorkerErrorKind};
use crate::domain::error_classifier::{
    ErrorClassifier, FAILURE_DECISION_TRAILER_BIN, MAX_AUDIT_UPSTREAM_BODY_BYTES,
    truncate_utf8_bytes,
};
use primerouter_proto::attested_worker::EncryptedPartnerCredentialResponse;
use tonic::{Code, Status};

pub(crate) fn fingerprint_failure_chunk(
    request_id: &str,
    error: &AttestedWorkerError,
) -> Option<primerouter_proto::attested_worker::EncryptedCompletionChunk> {
    let diagnostic = error.fingerprint_diagnostic()?;
    let mut decision = ErrorClassifier::classify_worker_error(error);
    decision.diagnostic = truncate_utf8_bytes(&diagnostic, MAX_AUDIT_UPSTREAM_BODY_BYTES);
    Some(
        primerouter_proto::attested_worker::EncryptedCompletionChunk {
            request_id: request_id.to_string(),
            terminal_failure: Some(decision.to_proto()),
            ..Default::default()
        },
    )
}

pub(crate) fn attested_worker_error_to_status(error: AttestedWorkerError) -> Status {
    crate::application::observation::failure("rpc.boundary", &error);
    let kind = error.kind();
    let decision = ErrorClassifier::classify_worker_error(&error);

    let mut status = Status::new(
        attested_worker_error_kind_to_code(kind),
        decision.safe_message.as_str(),
    );
    insert_metadata(
        &mut status,
        "awesome-error-code",
        &decision.canonical_error_code,
    );
    insert_metadata(
        &mut status,
        "awesome-biz-code",
        &decision.canonical_biz_code.to_string(),
    );
    insert_metadata(
        &mut status,
        "awesome-http-code",
        &decision.canonical_http_code.to_string(),
    );
    insert_metadata(&mut status, "awesome-grpc-code", kind.as_str());
    insert_metadata(&mut status, "awesome-error-message", &decision.safe_message);
    let encoded = decision.encode_trailer_bytes();
    status.metadata_mut().insert_bin(
        FAILURE_DECISION_TRAILER_BIN,
        tonic::metadata::MetadataValue::from_bytes(&encoded),
    );
    status
}

pub(crate) fn attested_worker_error_to_provision_response(
    error: AttestedWorkerError,
) -> EncryptedPartnerCredentialResponse {
    let decision = ErrorClassifier::classify_worker_error(&error);
    EncryptedPartnerCredentialResponse {
        successful: false,
        failure: Some(decision.to_proto()),
        ..Default::default()
    }
}

fn insert_metadata(status: &mut Status, name: &'static str, value: &str) {
    if let Ok(value) = tonic::metadata::MetadataValue::try_from(value) {
        status.metadata_mut().insert(name, value);
    }
}

fn attested_worker_error_kind_to_code(kind: AttestedWorkerErrorKind) -> Code {
    match kind {
        AttestedWorkerErrorKind::InvalidArgument => Code::InvalidArgument,
        AttestedWorkerErrorKind::NotFound => Code::NotFound,
        AttestedWorkerErrorKind::FailedPrecondition => Code::FailedPrecondition,
        AttestedWorkerErrorKind::Unauthenticated => Code::Unauthenticated,
        AttestedWorkerErrorKind::PermissionDenied => Code::PermissionDenied,
        AttestedWorkerErrorKind::ResourceExhausted => Code::ResourceExhausted,
        AttestedWorkerErrorKind::Unavailable => Code::Unavailable,
        AttestedWorkerErrorKind::Internal => Code::Internal,
    }
}
