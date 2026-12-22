use crate::domain::credential::StoredPartnerCredential;
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;
use crate::ports::account_probe::{PartnerLlmAccountProbe, PartnerLlmAccountProbePort};

pub(crate) async fn probe_partner_llm_account(
    account_probe: &dyn PartnerLlmAccountProbePort,
    credential: &StoredPartnerCredential,
    upstream_route: AttestedWorkerUpstreamRoute,
    request_fingerprint: Option<&RequestFingerprintContext>,
    progress: Option<&dyn crate::ports::probe_progress::ProbeProgress>,
) -> PartnerLlmAccountProbe {
    account_probe
        .probe_stored_partner_llm_account(upstream_route, credential, request_fingerprint, progress)
        .await
}
