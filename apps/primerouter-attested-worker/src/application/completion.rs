//! Completion ingress use case; attempt routing and response delivery have separate owners.

mod attempt;
mod delivery;
mod framing;
pub(crate) mod ingress;
mod outcome;
pub(crate) mod policy;
pub(crate) mod receipt;
mod retry;
mod status;

use self::attempt::stream_request_response;
use self::ingress::{
    ensure_stream_start_matches_completion, read_completion_body, read_completion_start,
};
use self::policy::require_input_within_selected_limit;
use self::retry::SelectedCompletionRoute;
use crate::application::observation;
use crate::domain::completion_pipeline::BoundCompletionRequest;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::PartnerCredentialFence;
use crate::domain::enclave_attested_worker::EnclaveAttestedWorker;
use crate::domain::error::AttestedWorkerResult;
use crate::domain::relay_protocol::{RelayCompletionChunk, RelayCompletionFrame};
use crate::ports::account_status::SharedPartnerLlmAccountStatusReporter;
use crate::ports::completion::SharedCompletionUpstreamPort;
use crate::ports::credential::SharedPartnerCredentialRepository;
use crate::ports::moderation::SharedModerationResultReporter;
use std::time::Instant;
use tokio::sync::mpsc;

pub(crate) async fn receive_opened_completion_request(
    enclave: &EnclaveAttestedWorker,
    start_frame: &RelayCompletionFrame,
    session: &mut primerouter_trust::crypto::NoiseSession,
    frames: &mut ingress::CompletionFrames<'_>,
) -> AttestedWorkerResult<CompletionRequest> {
    let (start, sequence) = read_completion_start(enclave, start_frame, session, frames).await?;
    let body_length = usize::try_from(start.body_length).map_err(|error| {
        crate::domain::error::AttestedWorkerError::runtime(
            crate::domain::error::AttestedWorkerRuntimeStatus::CompletionRequestBodySizeExceeded,
            "read completion body length",
            error,
        )
    })?;
    let body = read_completion_body(
        &start_frame.request_id,
        sequence,
        body_length,
        session,
        frames,
    )
    .await?;
    enclave.completion_start_into_request(start, body)
}

pub(crate) async fn stream_opened_completion_response_frames(
    enclave_attested_worker: &EnclaveAttestedWorker,
    partner_credentials: SharedPartnerCredentialRepository,
    upstream: SharedCompletionUpstreamPort,
    moderation_reporter: SharedModerationResultReporter,
    status_reporter: SharedPartnerLlmAccountStatusReporter,
    start_frame: RelayCompletionFrame,
    session: primerouter_trust::crypto::NoiseSession,
    mut completion: CompletionRequest,
    upstream_route: crate::domain::upstream_route::AttestedWorkerUpstreamRoute,
    selected_llm_provider_channel_code: &str,
    selected_partner_llm_account_key: &str,
    selected_fence: PartnerCredentialFence,
    retry_receiver: mpsc::Receiver<RelayCompletionFrame>,
    sender: mpsc::Sender<AttestedWorkerResult<RelayCompletionChunk>>,
) -> AttestedWorkerResult<()> {
    let observed_request_id = start_frame.request_id.clone();
    observation::in_request(&observed_request_id, async {
        observation::route(
            &start_frame.llm_provider_code,
            &start_frame.model,
            selected_llm_provider_channel_code,
            selected_partner_llm_account_key,
            &selected_fence,
            &upstream_route,
        );
        if let Ok(policy) = crate::domain::worker_runtime_policy::current() {
            observation::configuration(
                &[("config_sha256", &policy.payload_sha256)],
                &[("config_revision", policy.revision)],
            );
        }
        let attested_worker_processing_started_at = Instant::now();
        observation::configuration(
            &[("public_contract_sha256", completion.public_contract_hash())],
            &[],
        );
        completion.public_contract = upstream
            .public_contract(completion.public_contract_hash())
            .await?;
        // Bind the decrypted source before ingress can reconstruct or project it.
        ensure_stream_start_matches_completion(&start_frame, &mut completion)?;
        completion.selected_cpa_channel =
            crate::domain::cpa::is_cpa_channel(selected_llm_provider_channel_code);
        let completion = upstream.bind_public_request(completion)?;
        let estimated_input_tokens = upstream.estimate_completion_input_tokens(&completion)?;
        require_input_within_selected_limit(
            estimated_input_tokens,
            start_frame.selected_max_input_tokens,
            completion.inbound_operation(),
        )?;
        let completion = BoundCompletionRequest::new(completion)?;
        let selection = SelectedCompletionRoute {
            channel_code: selected_llm_provider_channel_code.trim().to_string(),
            reasoning_source_key: start_frame.selected_reasoning_source_key.clone(),
            account_key: selected_partner_llm_account_key.trim().to_string(),
            fence: selected_fence,
            max_input_tokens: start_frame.selected_max_input_tokens,
            moderation_execution_mode: start_frame.selected_moderation_execution_mode,
            moderation_policy_version: start_frame.selected_moderation_policy_version,
            moderation_decision_id: start_frame.selected_moderation_decision_id,
            moderation_threshold_scheme_id: start_frame.selected_moderation_threshold_scheme_id,
            upstream_route,
            request_fingerprint: completion.request().request_fingerprint.clone(),
        };
        stream_request_response(
            enclave_attested_worker,
            partner_credentials,
            upstream,
            moderation_reporter,
            status_reporter,
            completion,
            session,
            selection,
            start_frame.moderation_session_key.clone(),
            estimated_input_tokens,
            retry_receiver,
            attested_worker_processing_started_at,
            sender,
        )
        .await
    })
    .await
}
