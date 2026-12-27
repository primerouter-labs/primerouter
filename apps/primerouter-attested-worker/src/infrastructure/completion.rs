use crate::application::config::AttestedWorkerConfig;
use crate::application::observation;
use crate::domain::completion_pipeline::{AccountAttempt, InternalCompletionRequest};
use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error::AttestedWorkerResult;
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;
use crate::infrastructure::provider::dispatch;
use crate::ports::completion::{CompletionUpstreamPort, CompletionUpstreamStreamFuture};
use std::sync::Arc;
use tonic::transport::Channel;

pub(crate) mod transport;

#[derive(Clone)]
pub(crate) struct AttestedWorkerCompletionUpstreamAdapter {
    config: AttestedWorkerConfig,
    relay_channel: Channel,
    signer: crate::domain::enclave_attested_worker::EnclaveAttestedWorker,
}

impl AttestedWorkerCompletionUpstreamAdapter {
    fn complete_request<'a>(
        &'a self,
        route: AttestedWorkerUpstreamRoute,
        credential: &'a StoredPartnerCredential,
        completion: CompletionRequest,
        purpose: crate::domain::upstream_signal::UpstreamRequestPurpose,
    ) -> crate::ports::completion::CompletionUpstreamFuture<'a> {
        Box::pin(async move {
            let (request, execution) =
                self.prepare_execution(route, credential, completion, purpose)?;
            dispatch::complete(
                &self.config,
                &self.relay_channel,
                &execution.http_client,
                credential,
                request,
            )
            .await
            .map_err(|error| transport::classify_error(&execution.http_client, error))
        })
    }

    pub(crate) fn new(
        config: AttestedWorkerConfig,
        relay_channel: Channel,
        signer: crate::domain::enclave_attested_worker::EnclaveAttestedWorker,
    ) -> Self {
        crate::infrastructure::message_context::initialize();
        Self {
            config,
            relay_channel,
            signer,
        }
    }
}

impl CompletionUpstreamPort for AttestedWorkerCompletionUpstreamAdapter {
    fn estimate_completion_input_tokens(
        &self,
        request: &CompletionRequest,
    ) -> AttestedWorkerResult<usize> {
        use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint as Endpoint;
        if matches!(
            request.inbound_operation(),
            Endpoint::OpenAiAudioTranscriptions
                | Endpoint::OpenAiAudioTranslations
                | Endpoint::OpenAiFiles
                | Endpoint::OpenAiModels
                | Endpoint::ClaudeModels
                | Endpoint::GoogleModels
        ) {
            return Ok(0);
        }
        if request.cpa_passthrough() || request.inbound_operation().wire_protocol().is_none() {
            let total = request
                .wire
                .body_json
                .as_ref()
                .map(|body| {
                    crate::domain::cpa::extract_public_input_texts(body.as_str())
                        .into_iter()
                        .fold(0_usize, |acc, text| {
                            acc.saturating_add(crate::domain::token_estimator::estimate_text_tokens(
                                &text,
                            ))
                        })
                })
                .unwrap_or(0);
            return Ok(if request.cpa_passthrough() {
                total.max(1)
            } else {
                total
            });
        }
        // Project only content inputs. Credential, quota and observed-usage state
        // are neither sent to the module nor supplied by its estimate result.
        let protocol = request
            .inbound_operation()
            .wire_protocol()
            .unwrap_or(primerouter_compat_contract::WireProtocol::OpenAiResponses);
        let body = request
            .wire
            .body_json
            .clone()
            .or_else(|| {
                request
                    .source()
                    .body_json
                    .clone()
                    .map(primerouter_compat_contract::source::SourceText::from)
            })
            .unwrap_or_default();
        let input = primerouter_compat_contract::request::TokenEstimationInput {
            protocol,
            body,
            history: request.completion_history(),
            server_policy: request
                .server_completion_policy
                .as_ref()
                .map(|policy| policy.to_contract()),
        };
        let projection = crate::infrastructure::compatibility::invoke_typed::<
            primerouter_compat_contract::request::EstimateTokens,
        >(request, &input)?;
        Ok(crate::domain::token_estimator::estimate_projected_input_tokens(&projection))
    }

    fn prepare_attempt(
        &self,
        attempt: AccountAttempt,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = AttestedWorkerResult<AccountAttempt>> + Send + '_>,
    > {
        Box::pin(observation::observe(
            "request.prepare_attempt",
            async move { crate::infrastructure::completion_ingress::prepare_attempt(attempt) },
        ))
    }

    fn bind_public_request(
        &self,
        request: CompletionRequest,
    ) -> AttestedWorkerResult<CompletionRequest> {
        observation::observe_sync("request.canonicalize", || {
            crate::infrastructure::completion_ingress::bind_request(request)
        })
    }
    fn public_contract<'a>(
        &'a self,
        hash: &'a str,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = crate::domain::error::AttestedWorkerResult<
                        Arc<primerouter_public_api::PublicProtocolContract>,
                    >,
                > + Send
                + 'a,
        >,
    > {
        Box::pin(
            crate::infrastructure::protocol_schema_control::resolve_public_contract(
                &self.config,
                &self.relay_channel,
                hash,
            ),
        )
    }
    fn fingerprint_platform_snapshot(
        &self,
        request: &CompletionRequest,
    ) -> crate::domain::request_fingerprint::FingerprintPlatformSnapshot {
        crate::infrastructure::provider::fingerprint::request_platform_snapshot(request)
    }

    fn resolve_upstream_operation(
        &self,
        credential: &StoredPartnerCredential,
        completion: &CompletionRequest,
    ) -> crate::domain::error::AttestedWorkerResult<
        crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint,
    > {
        dispatch::resolve_upstream_operation(credential, completion)
    }

    fn complete_user<'a>(
        &'a self,
        route: AttestedWorkerUpstreamRoute,
        credential: &'a StoredPartnerCredential,
        attempt: AccountAttempt,
    ) -> crate::ports::completion::CompletionUpstreamFuture<'a> {
        self.complete_request(
            route,
            credential,
            attempt.into_request(),
            crate::domain::upstream_signal::UpstreamRequestPurpose::UserRequest,
        )
    }

    fn complete_internal<'a>(
        &'a self,
        route: AttestedWorkerUpstreamRoute,
        credential: &'a StoredPartnerCredential,
        request: &'a InternalCompletionRequest,
    ) -> crate::ports::completion::CompletionUpstreamFuture<'a> {
        self.complete_request(
            route,
            credential,
            request.request().clone(),
            request.purpose(),
        )
    }

    fn complete_internal_stream<'a>(
        &'a self,
        route: AttestedWorkerUpstreamRoute,
        credential: &'a StoredPartnerCredential,
        request: &'a InternalCompletionRequest,
    ) -> CompletionUpstreamStreamFuture<'a> {
        let completion = request.request().clone();
        let purpose = request.purpose();
        Box::pin(async move {
            let (request, execution) =
                self.prepare_execution(route, credential, completion, purpose)?;
            let result = dispatch::complete_stream(
                &self.config,
                &self.relay_channel,
                &execution.http_client,
                credential,
                request,
            )
            .await
            .map_err(|error| transport::classify_error(&execution.http_client, error))?;
            let result = transport::classify_stream_errors(&execution.http_client, result);
            Ok(execution.retain_stream(result))
        })
    }

    fn complete_user_stream<'a>(
        &'a self,
        route: AttestedWorkerUpstreamRoute,
        credential: &'a StoredPartnerCredential,
        attempt: AccountAttempt,
    ) -> CompletionUpstreamStreamFuture<'a> {
        let completion = attempt.into_request();
        Box::pin(async move {
            let (request, execution) = self.prepare_execution(
                route,
                credential,
                completion,
                crate::domain::upstream_signal::UpstreamRequestPurpose::UserRequest,
            )?;
            let result = dispatch::complete_stream(
                &self.config,
                &self.relay_channel,
                &execution.http_client,
                credential,
                request,
            )
            .await
            .map_err(|error| transport::classify_error(&execution.http_client, error))?;
            let result = transport::classify_stream_errors(&execution.http_client, result);
            Ok(execution.retain_stream(result))
        })
    }
}
