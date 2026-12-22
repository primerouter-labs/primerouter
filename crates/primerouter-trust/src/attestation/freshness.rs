use crate::error::{TrustError, TrustErrorCode, TrustResult};

use super::types::ATTESTATION_CLOCK_SKEW_SECONDS;

pub fn validate_attestation_freshness(
    issued_at_unix: u64,
    now_unix: u64,
    max_age_seconds: u64,
) -> TrustResult<()> {
    if issued_at_unix == 0 {
        return Err(TrustError::new(
            TrustErrorCode::AttestationIssuedAtMissing,
            "attestation document is missing issuedAtUnix",
        ));
    }
    if issued_at_unix > now_unix.saturating_add(ATTESTATION_CLOCK_SKEW_SECONDS) {
        return Err(TrustError::new(
            TrustErrorCode::AttestationIssuedAtInFuture,
            "attestation document issuedAtUnix is too far in the future",
        ));
    }
    if now_unix.saturating_sub(issued_at_unix) > max_age_seconds.max(1) {
        return Err(TrustError::new(
            TrustErrorCode::AttestationStale,
            "attestation document is stale",
        ));
    }
    Ok(())
}
