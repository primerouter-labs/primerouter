//! Shared transport preparation for buffered and streaming completion attempts.

use super::AttestedWorkerCompletionUpstreamAdapter;
use crate::application::config::AttestedWorkerConfig;
use crate::application::upstream_signal::UpstreamSignalObserver;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error::{AttestedWorkerError, AttestedWorkerResult};
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;
use crate::domain::upstream_signal::UpstreamRequestPurpose;
use crate::infrastructure::http_transport::UpstreamHttpClient;
use crate::infrastructure::moderation_result::RelayModerationResultReporter;
use crate::ports::completion::UpstreamCompletionStream;
use futures_util::StreamExt;
use std::sync::Arc;
use tonic::transport::Channel;

/// The common lifetime of a bound attempt, including all returned stream polls.
pub(super) struct PreparedExecution {
    pub(super) http_client: UpstreamHttpClient,
    _active: crate::application::observation::ResourceGuard,
}

struct ExecutionStream {
    inner: std::pin::Pin<
        Box<dyn futures_util::Stream<Item = AttestedWorkerResult<bytes::Bytes>> + Send>,
    >,
    _execution: PreparedExecution,
}

impl futures_util::Stream for ExecutionStream {
    type Item = AttestedWorkerResult<bytes::Bytes>;
    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.get_mut().inner.as_mut().poll_next(cx)
    }
}

impl PreparedExecution {
    pub(super) fn retain_stream(
        self,
        mut stream: UpstreamCompletionStream,
    ) -> UpstreamCompletionStream {
        stream.chunks = Box::pin(ExecutionStream {
            inner: stream.chunks,
            _execution: self,
        });
        stream
    }
}

impl AttestedWorkerCompletionUpstreamAdapter {
    pub(super) fn prepare_execution(
        &self,
        route: AttestedWorkerUpstreamRoute,
        credential: &StoredPartnerCredential,
        completion: CompletionRequest,
        purpose: UpstreamRequestPurpose,
    ) -> AttestedWorkerResult<(CompletionRequest, PreparedExecution)> {
        if credential.is_cpa_oauth() || completion.cpa_passthrough() {
            credential.validate_egress_route(&route)?;
            credential.effective_proxy()?;
            let http_client = UpstreamHttpClient::new(
                &self.config,
                self.relay_channel.clone(),
                route,
                credential.llm_provider_id.clone(),
                None,
            )
            .with_credential_scope(credential)
            .with_signal_observer(self.signal_observer(purpose, &completion)?);
            return Ok((
                completion,
                PreparedExecution {
                    http_client,
                    _active: crate::application::observation::ResourceGuard::new(
                        "completion_execution",
                    ),
                },
            ));
        }
        let mut request =
            crate::application::observation::observe_sync("request.configuration_bind", || {
                crate::infrastructure::compatibility::bind_request(completion)
            })?;
        if request.selected_account().is_none() {
            let upstream_operation =
                crate::infrastructure::provider::dispatch::resolve_upstream_operation(
                    credential, &request,
                )?;
            request.bind_account(credential, upstream_operation);
        }
        let http_client = prepare_client(
            &self.config,
            self.relay_channel.clone(),
            route,
            credential,
            &request,
            purpose,
        )?
        .with_signal_observer(self.signal_observer(purpose, &request)?);
        Ok((
            request,
            PreparedExecution {
                http_client,
                _active: crate::application::observation::ResourceGuard::new(
                    "completion_execution",
                ),
            },
        ))
    }

    fn signal_observer(
        &self,
        purpose: UpstreamRequestPurpose,
        completion: &CompletionRequest,
    ) -> AttestedWorkerResult<Option<UpstreamSignalObserver>> {
        if purpose != UpstreamRequestPurpose::UserRequest {
            return Ok(None);
        }
        Ok(UpstreamSignalObserver::new(
            completion.request_id(),
            completion
                .wire
                .body_json
                .clone()
                .or_else(|| {
                    completion
                        .source()
                        .body_json
                        .as_ref()
                        .map(|s| primerouter_compat_contract::source::SourceText::from(s.clone()))
                })
                .unwrap_or_default(),
            Arc::new(RelayModerationResultReporter::new(
                self.config.clone(),
                self.relay_channel.clone(),
                self.signer.clone(),
            )),
            crate::infrastructure::provider::error_identity::signal_interpreter(completion)?,
        ))
    }
}

/// The existing HTTP execution preparation is shared by ordinary completion and
/// Responses HTTP alternatives; each adapter retains its concrete read/write loop.
pub(crate) fn prepare_client(
    config: &AttestedWorkerConfig,
    relay_channel: Channel,
    route: AttestedWorkerUpstreamRoute,
    credential: &StoredPartnerCredential,
    completion: &CompletionRequest,
    purpose: UpstreamRequestPurpose,
) -> AttestedWorkerResult<UpstreamHttpClient> {
    credential.validate_egress_route(&route)?;
    credential.validate_fingerprint(completion.request_fingerprint.as_ref())?;
    let proxy = credential.effective_proxy()?.cloned();
    let client = UpstreamHttpClient::new(
        config,
        relay_channel,
        route,
        credential.llm_provider_id.clone(),
        proxy,
    )
    .with_proxy_fence(
        credential.credential_registration_id(),
        credential.runtime_config_revision(),
    )
    .with_api_key_execution(
        completion
            .request_fingerprint
            .as_ref()
            .and_then(|context| context.execution.as_ref()),
    );
    let client = if purpose == UpstreamRequestPurpose::UserRequest {
        client.with_network_context(credential, completion.request_id())?
    } else {
        client
    };
    client
        .with_credential_scope(credential)
        .with_outbound_observer(completion, credential)
}

pub(super) fn classify_error(
    client: &UpstreamHttpClient,
    error: AttestedWorkerError,
) -> AttestedWorkerError {
    match client.signal_observer() {
        Some(observer) => observer.classify_error(error),
        None => error,
    }
}

/// Classify later read failures with the same observer used for request setup.
/// This does not inspect chunks or attach another raw usage/content observer.
pub(super) fn classify_stream_errors(
    client: &UpstreamHttpClient,
    mut completion: UpstreamCompletionStream,
) -> UpstreamCompletionStream {
    if let Some(observer) = client.signal_observer().cloned() {
        completion.chunks = Box::pin(
            completion
                .chunks
                .map(move |chunk| chunk.map_err(|error| observer.classify_error(error))),
        );
    }
    completion
}
