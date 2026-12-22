//! Export a declaration catalogue. The private aggregator supplies repository/revision/source hashes.
use primerouter_error_contract::{ApiStatus, ErrorCatalog, ErrorCause, ErrorContract};

#[derive(Debug, Clone, Copy, ApiStatus)]
enum ExampleStatus {
    #[api_status(
        http = 409,
        biz = 990001,
        code = "EXAMPLE_CONFLICT",
        message = "Operation conflicts with the current revision"
    )]
    Conflict,
}

#[derive(Debug, ErrorContract)]
enum ExampleError {
    #[error_contract(
        http = 409,
        biz = 990001,
        code = "EXAMPLE_CONFLICT",
        message = "Operation conflicts with the current revision"
    )]
    Conflict {
        #[error_param(name = "expectedRevision")]
        expected_revision: u64,
        #[error_source]
        cause: ErrorCause,
    },
    #[error_contract(status = ExampleStatus::Conflict)]
    Referenced(#[error_source] ErrorCause),
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let _ = ExampleError::Conflict {
        expected_revision: 1,
        cause: ErrorCause::message("local context"),
    }
    .failure_record();
    let _ = ExampleError::Referenced(ErrorCause::message("local context"));
    println!(
        "{}",
        serde_json::to_string_pretty(ExampleError::DEFINITIONS)?
    );
    Ok(())
}
