use std::sync::Arc;

use crate::domain::enclave_attested_worker::EnclaveAttestedWorker;
use crate::domain::error::AttestedWorkerResult;
use crate::ports::credential::SharedPartnerCredentialRepository;
use crate::ports::realtime::{RealtimeInbound, RealtimeOutbound, SharedRealtimeSessionExecutor};

pub(crate) async fn execute_realtime_session(
    executor: SharedRealtimeSessionExecutor,
    enclave_attested_worker: EnclaveAttestedWorker,
    partner_credentials: SharedPartnerCredentialRepository,
    inbound: Box<dyn RealtimeInbound>,
    outbound: Arc<dyn RealtimeOutbound>,
    lease: crate::domain::lifecycle::Lease,
) -> AttestedWorkerResult<()> {
    executor
        .execute(
            enclave_attested_worker,
            partner_credentials,
            inbound,
            outbound,
            lease,
        )
        .await
}
