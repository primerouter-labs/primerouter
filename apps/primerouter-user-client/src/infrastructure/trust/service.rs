use super::*;

pub(crate) fn load_tee_registry(
    config: &ClientServiceConfig,
) -> UserClientResult<ClientTeeRegistry> {
    let registry_url = format!(
        "{}/tee/registry",
        config.relay_service_url.trim_end_matches('/')
    );
    let registry_response = get_json_from_relay(config, &registry_url)?;
    let registry_response: TeeRegistryResponse =
        decode_api_response(&registry_response, "TEE registry")?;
    Ok(ClientTeeRegistry {
        available: registry_response.available,
        registry_json: registry_response.registry_json,
        release_sequence: registry_response.release_sequence,
        bundle_sha256: registry_response.bundle_sha256,
        signing_key_id: registry_response.signing_key_id,
        published_at: registry_response.published_at,
    })
}

pub(crate) fn prepare_completion_route(
    config: &ClientServiceConfig,
    request: &PrepareRelayCompletionRoute,
) -> UserClientResult<PreparedRelayCompletionRoute> {
    let prepare_url = format!(
        "{}/relay/completion-routes",
        config.relay_service_url.trim_end_matches('/'),
    );
    let request = serde_json::to_vec(request).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::CompletionRouteRequestSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let prepare_body = post_json_to_relay(config, &prepare_url, &request)?;
    decode_api_response(&prepare_body, "completion route")
}

pub(crate) fn list_upstream_files(
    config: &ClientServiceConfig,
    query: Option<&str>,
) -> UserClientResult<serde_json::Value> {
    let mut url = format!(
        "{}/client/upstream-files",
        config.relay_service_url.trim_end_matches('/'),
    );
    if let Some(raw_query) = query.filter(|q| !q.is_empty()) {
        let mut forwarded = Vec::new();
        for pair in raw_query.split('&') {
            if let Some((key, value)) = pair.split_once('=')
                && matches!(key, "purpose" | "limit" | "after" | "order")
                && !value.is_empty()
            {
                forwarded.push(format!("{key}={value}"));
            }
        }
        if !forwarded.is_empty() {
            url.push('?');
            url.push_str(&forwarded.join("&"));
        }
    }
    let body = get_json_from_relay(config, &url)?;
    decode_api_response(&body, "upstream files")
}

pub(crate) fn prepare_upstream_file_upload(
    config: &ClientServiceConfig,
    request: &crate::domain::provider_api::PrepareUpstreamFileUploadRequest,
) -> UserClientResult<PreparedRelayCompletionRoute> {
    let prepare_url = format!(
        "{}/client/upstream-files/prepare-upload",
        config.relay_service_url.trim_end_matches('/'),
    );
    let payload = serde_json::to_vec(request).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::CompletionRouteRequestSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let body = post_json_to_relay(config, &prepare_url, &payload)?;
    decode_api_response(&body, "upstream file upload route")
}

pub(crate) fn prepare_upstream_file_access(
    config: &ClientServiceConfig,
    file_id: &str,
    request: &crate::domain::provider_api::PrepareUpstreamFileAccessRequest,
) -> UserClientResult<PreparedRelayCompletionRoute> {
    let prepare_url = format!(
        "{}/client/upstream-files/{file_id}/prepare-access",
        config.relay_service_url.trim_end_matches('/'),
    );
    let payload = serde_json::to_vec(request).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::CompletionRouteRequestSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let body = post_json_to_relay(config, &prepare_url, &payload)?;
    decode_api_response(&body, "upstream file access route")
}

pub(crate) fn prepare_realtime_route_grpc(
    config: &ClientServiceConfig,
    request: &PrepareRelayRealtimeRoute,
) -> UserClientResult<PreparedRelayRealtimeRoute> {
    let runtime = primerouter_transport::grpc::channel::transport_runtime().map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::RealtimeRouteRuntimeInitializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let traceparent = w3c_traceparent_from_uuid_v7(&request.request_id).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::RealtimeTraceparentConstructionFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    runtime.block_on(async {
        let tracked =
            primerouter_transport::grpc::channel::connect_tracked(config.relay_grpc_target.clone())
                .await
                .map_err(|error| {
                    UserClientError::new(
                        UserClientApiStatus::RealtimeRouteGrpcConnectFailed,
                        error.to_string(),
                    )
                    .with_source(error)
                })?;
        let mut client = UserRealtimeServiceClient::new(tracked.channel);
        let mut grpc_request = Request::new(PrepareRealtimeRouteRequest {
            codex_thread_json: request
                .codex_thread
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .map_err(|error| {
                    UserClientError::new(
                        UserClientApiStatus::CompletionRouteRequestSerializationFailed,
                        error.to_string(),
                    )
                    .with_source(error)
                })?
                .unwrap_or_default(),
            request_id: request.request_id.clone(),
            cached_tee_registry_sha256: request.cached_tee_registry_sha256.clone(),
            provider_code: request.provider_code.clone(),
            provider_pinned: request.provider_pinned,
            candidate_provider_codes: request.candidate_provider_codes.clone(),
            model: request.model.clone(),
            nonce_b64: request.nonce_b64.clone(),
            cache_session_key: request
                .cache_session_key
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or("")
                .to_string(),
            route_scopes: Vec::new(),
            route_selection_mode: primerouter_core::relay::RouteSelectionMode::Smart
                .as_str()
                .to_string(),
            reasoning_effort: request.reasoning_effort.clone().unwrap_or_default(),
            reasoning_intent_json: request
                .reasoning_intent
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .map_err(|error| {
                    UserClientError::new(
                        UserClientApiStatus::CompletionRouteRequestSerializationFailed,
                        error.to_string(),
                    )
                    .with_source(error)
                })?
                .unwrap_or_default(),
            inbound_operation: request.inbound_operation.as_wire_name().to_string(),
            client_request_source: request.client_request_source.as_str().to_string(),
            client_request_source_version: request.client_request_source_version.clone(),
            user_client_json: request.user_client_json.clone(),
            client_operating_system: request.client_operating_system.as_str().to_string(),
            service_tier: request.service_tier.clone().unwrap_or_default(),
            fallback_from_model: request.fallback_from_model.clone().unwrap_or_default(),
        });
        insert_optional_ascii_metadata(
            &mut grpc_request,
            "user-api-key",
            config.client_api_key.as_str(),
        );
        insert_optional_ascii_metadata(&mut grpc_request, "traceparent", &traceparent);
        insert_optional_ascii_metadata(
            &mut grpc_request,
            "x-primerouter-tee-profile",
            config.attestation_verifier.tee_profile().as_wire_name(),
        );
        let response = client
            .prepare_realtime_route(grpc_request)
            .await
            .map_err(|status| {
                if RemoteGrpcBizError::from_status(&status).is_none()
                    && is_grpc_transport_status(&status)
                {
                    primerouter_transport::grpc::channel::retire_unresponsive(
                        &config.relay_grpc_target,
                        tracked.generation,
                    );
                    realtime_route_grpc_transport_error(status, "failed to prepare realtime route")
                } else {
                    relay_grpc_status_error(&status, "failed to prepare realtime route")
                }
            })?
            .into_inner();
        let attestation_document = serde_json::from_str(&response.attestation_document_json)
            .map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::RealtimeRouteAttestationInvalid,
                    error.to_string(),
                )
                .with_source(error)
            })?;
        Ok(PreparedRelayRealtimeRoute {
            request_id: response.request_id,
            provider_code: response.provider_code,
            model: response.model,
            route_token: response.route_token,
            attested_worker_tee_profile: primerouter_trust::TeeProfile::from_wire_name(
                &response.tee_profile,
            )
            .map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::RealtimeRouteTeeProfileInvalid,
                    error.to_string(),
                )
                .with_source(error)
            })?,
            attested_worker_version: response.attested_worker_version,
            worker_git_commit: response.worker_git_commit,
            cpa_version: response.cpa_version,
            cpa_git_commit: response.cpa_git_commit,
            cpa_binary_sha256: response.cpa_binary_sha256,
            attestation_document,
            tee_registry_sha256: response.tee_registry_sha256,
            tee_registry_json: (!response.tee_registry_json.is_empty())
                .then_some(response.tee_registry_json),
        })
    })
}

pub(crate) fn load_release_history_page_grpc(
    config: &ClientServiceConfig,
    query: &ClientTrustReleaseHistoryQuery,
) -> UserClientResult<ClientTrustReleaseHistoryPage> {
    use crate::domain::trust::ClientTrustReleaseHistoryItem;
    let runtime = primerouter_transport::grpc::channel::transport_runtime().map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::RealtimeRouteRuntimeInitializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    runtime.block_on(async {
        let mut retried = false;
        let response = loop {
            let tracked = primerouter_transport::grpc::channel::connect_tracked(
                config.relay_grpc_target.clone(),
            )
            .await
            .map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::RealtimeRouteGrpcConnectFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?;
            let mut client = UserRealtimeServiceClient::new(tracked.channel);
            let mut grpc_request = Request::new(GetTrustReleaseHistoryPageRequest {
                kind: query.kind.as_wire_name().to_string(),
                status: query
                    .status
                    .map(|status| status.as_wire_name().to_string())
                    .unwrap_or_default(),
                page_no: query.page_no,
                page_size: query.page_size,
            });
            insert_optional_ascii_metadata(
                &mut grpc_request,
                "user-api-key",
                config.client_api_key.as_str(),
            );
            match client.get_trust_release_history_page(grpc_request).await {
                Ok(response) => break response.into_inner(),
                Err(status)
                    if RemoteGrpcBizError::from_status(&status).is_none()
                        && is_grpc_transport_status(&status) =>
                {
                    primerouter_transport::grpc::channel::retire_unresponsive(
                        &config.relay_grpc_target,
                        tracked.generation,
                    );
                    if !retried {
                        retried = true;
                        continue;
                    }
                    return Err(realtime_route_grpc_transport_error(
                        status,
                        "failed to load trust release history page",
                    ));
                }
                Err(status) => {
                    return Err(relay_grpc_status_error(
                        &status,
                        "failed to load trust release history page",
                    ));
                }
            }
        };
        let items = response
            .items
            .into_iter()
            .map(|item| {
                let kind = crate::domain::trust::TrustReleaseHistoryKind::from_wire_name(&item.kind)
                    .ok_or_else(|| {
                        UserClientError::new(
                            UserClientApiStatus::TeeRegistryInvalid,
                            format!("unsupported trust release kind `{}`", item.kind),
                        )
                    })?;
                let status =
                    crate::domain::trust::TrustReleaseStatus::from_wire_name(&item.status)
                        .ok_or_else(|| {
                            UserClientError::new(
                                UserClientApiStatus::TeeRegistryInvalid,
                                format!("unsupported trust release status `{}`", item.status),
                            )
                        })?;
                Ok(ClientTrustReleaseHistoryItem {
                    kind,
                    release_id: item.release_id,
                    version: item.version,
                    release_sequence: (item.release_sequence > 0).then_some(item.release_sequence),
                    git_commit: (!item.git_commit.trim().is_empty()).then_some(item.git_commit),
                    digest: item.digest,
                    registry_sha256: (!item.registry_sha256.trim().is_empty())
                        .then_some(item.registry_sha256),
                    status,
                    timestamp_unix_millis: item.timestamp_unix_millis,
                    issued_at_unix_millis: (item.issued_at_unix_millis > 0)
                        .then_some(item.issued_at_unix_millis),
                    published_at_unix_millis: (item.published_at_unix_millis > 0)
                        .then_some(item.published_at_unix_millis),
                })
            })
            .collect::<UserClientResult<Vec<_>>>()?;
        Ok(ClientTrustReleaseHistoryPage {
            items,
            total: response.total,
            page_no: response.page_no,
            page_size: response.page_size,
            total_pages: response.total_pages,
        })
    })
}

fn realtime_route_grpc_transport_error(status: tonic::Status, context: &str) -> UserClientError {
    UserClientError::new(
        UserClientApiStatus::RealtimeRouteGrpcConnectFailed,
        format!("{context}; {}", grpc_transport_evidence(&status)),
    )
    .with_source(status)
}
