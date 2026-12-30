//! Terminal receipt rules shared by completion delivery and realtime turns.
//!
//! The caller supplies the receipt outcome selected by the authoritative facts snapshot.
//! These functions neither observe converted content nor mutate or consume facts.

use crate::domain::error::{AttestedWorkerApiStatus, AttestedWorkerRuntimeStatus};
use primerouter_trust::{UsageReceiptOutcome, UsageReceiptOutcomeStatus};

/// Exhausting delivery without an observed terminal never establishes success.
pub(crate) fn completion_outcome(observed: Option<UsageReceiptOutcome>) -> UsageReceiptOutcome {
    observed.unwrap_or_else(|| {
        let status =
            AttestedWorkerApiStatus::Runtime(AttestedWorkerRuntimeStatus::UsageOutcomeMissing);
        UsageReceiptOutcome {
            status: UsageReceiptOutcomeStatus::Incomplete,
            error_code: Some(status.error_code().to_string()),
            biz_code: Some(status.biz_code()),
            http_code: Some(status.http_code()),
            message: Some(status.message().to_string()),
            diagnostic: None,
            upstream_error_code: None,
            upstream_status_code: None,
            error_event_emitted: false,
            terminal_event: Some(
                crate::domain::usage_receipt::ReceiptTerminalEvent::OutcomeMissing
                    .as_str()
                    .to_string(),
            ),
        }
    })
}

/// Apply signature coverage after facts have resolved upstream/platform precedence.
/// Internal diagnostics travel through backend evidence, never signed/public outcomes.
pub(crate) fn receipt_outcome_for_signature(
    mut outcome: UsageReceiptOutcome,
) -> UsageReceiptOutcome {
    outcome.diagnostic = None;
    outcome
}
