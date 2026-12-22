use super::*;
use crate::application::observation;
use crate::infrastructure::connection_metrics::ConnectionMetrics;
use crate::infrastructure::proxy_transport::{connect_proxy_endpoint, connect_proxy_over_stream};
use primerouter_transport::http::async_client::{
    ConnectorHttpError, send_http_stream_over_stream, send_https_stream_with_connector,
    verify_https_over_stream,
};
use primerouter_transport::ssrf;
use primerouter_transport::tls::ConnectionTimingObserver;
use std::sync::{Arc, Mutex};

impl UpstreamHttpClient {
    pub(crate) async fn open_route_stream(
        &self,
        url: &str,
    ) -> AttestedWorkerResult<(reqwest::Url, UpstreamRawStream, ConnectionMetrics)> {
        crate::application::observation::observe("upstream.route_open", async {
            self.validate_endpoint(url)?;
            let parsed = reqwest::Url::parse(url).map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamUrlInvalid,
                    "parse upstream route URL",
                    error,
                )
            })?;
            let host = parsed
                .host_str()
                .ok_or_else(|| {
                    AttestedWorkerError::runtime_message(
                        AttestedWorkerRuntimeStatus::PartnerUpstreamHostMissing,
                        "open upstream route",
                        "upstream host is missing",
                    )
                })?
                .trim_start_matches('[')
                .trim_end_matches(']');
            let port = parsed.port_or_known_default().ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamPortMissing,
                    "open upstream route",
                    "upstream port is missing",
                )
            })?;
            tracing::Span::current().record("target_host", host);
            tracing::Span::current().record("target_port", u64::from(port));
            if let Some(proxy) = &self.proxy {
                tracing::Span::current().record("proxy_id", proxy.proxy_id.as_str());
            }
            tracing::info!(name: "worker.observation", target: observation::TARGET,
                observation = "connection", stage = "upstream.route_open", state = "connecting",
                route_mode = ?self.route.mode, proxy_id = self.proxy.as_ref().map(|proxy| proxy.proxy_id.as_str()),
                target_host = host, target_port = u64::from(port), "Opening upstream route");
            if !self.custom_endpoint_policy.custom_endpoint
                && !matches!(parsed.scheme(), "https" | "wss")
            {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamSchemeInvalid,
                    "open upstream route",
                    "routed upstream requires verified TLS",
                ));
            }
            let validated_public_addrs = if self.enforces_public_ssrf() {
                Some(
                    ssrf::resolve_and_validate_public_addrs(
                        &parsed,
                        self.custom_endpoint_policy.allow_insecure_http,
                    )
                    .await
                    .map_err(|error| {
                        AttestedWorkerError::upstream_transport(&self.llm_provider_id, error)
                    })?,
                )
            } else {
                None
            };
            let diagnostics = ConnectionMetrics::new(
                host,
                port,
                self.proxy.as_ref().map(|proxy| proxy.proxy_id.as_str()),
            );
            let stream = if let Some(proxy) = self.proxy.as_ref() {
                let stream = if self.route.mode == AttestedWorkerUpstreamRouteMode::Partner {
                    if self.proxy_registration_id.is_empty()
                        || self.proxy_runtime_config_revision == 0
                    {
                        return Err(AttestedWorkerError::runtime_message(
                            AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
                            "open Partner proxy",
                            "proxy requires a current credential configuration fence",
                        ));
                    }
                    Box::new(
                        PartnerUpstreamStream::open_measured(
                            &self.attested_worker_config,
                            &self.relay_channel,
                            &self.route,
                            host,
                            port,
                            Some(
                                crate::infrastructure::partner_upstream::PartnerProxyTarget {
                                    proxy_id: Some(&proxy.proxy_id),
                                    credential_registration_id: &self.proxy_registration_id,
                                    runtime_config_revision: self.proxy_runtime_config_revision,
                                },
                            ),
                            diagnostics.clone(),
                        )
                        .await
                        .map_err(|error| {
                            error.into_partner_upstream_error(&self.llm_provider_id)
                        })?,
                    ) as ProxyStream
                } else {
                    let (endpoint, elapsed) = connect_proxy_endpoint(
                        proxy,
                        upstream_request_timeout(),
                        self.attested_worker_config.upstream.allow_private_addresses,
                    )
                    .await
                    .map_err(|error| {
                        AttestedWorkerError::proxy_unavailable(&proxy.display_name, error)
                    })?;
                    diagnostics.proxy_connected(elapsed);
                    let target_host = validated_public_addrs
                        .as_ref()
                        .and_then(|addrs| addrs.first())
                        .map(|addr| addr.ip().to_string());
                    connect_proxy_over_stream(
                        proxy,
                        target_host.as_deref().unwrap_or(host),
                        port,
                        endpoint,
                        upstream_request_timeout(),
                    )
                    .await
                    .map_err(|error| {
                        AttestedWorkerError::proxy_unavailable(&proxy.display_name, error)
                    })?
                };
                UpstreamRawStream::Right(stream)
            } else if self.route.mode == AttestedWorkerUpstreamRouteMode::Partner {
                if !self.diagnostic
                    && (self.proxy_registration_id.is_empty()
                        || self.proxy_runtime_config_revision == 0)
                {
                    return Err(AttestedWorkerError::runtime_message(
                        AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
                        "open Partner pipe",
                        "Partner pipe requires a current credential configuration fence",
                    ));
                }
                let binding_target = (!self.proxy_registration_id.is_empty()).then_some(
                    crate::infrastructure::partner_upstream::PartnerProxyTarget {
                        proxy_id: None,
                        credential_registration_id: &self.proxy_registration_id,
                        runtime_config_revision: self.proxy_runtime_config_revision,
                    },
                );
                UpstreamRawStream::Left(UpstreamDirectStream::Right(
                    PartnerUpstreamStream::open_measured(
                        &self.attested_worker_config,
                        &self.relay_channel,
                        &self.route,
                        host,
                        port,
                        binding_target,
                        diagnostics.clone(),
                    )
                    .await
                    .map_err(|error| error.into_partner_upstream_error(&self.llm_provider_id))?,
                ))
            } else if let Some(addrs) = validated_public_addrs.as_deref() {
                UpstreamRawStream::Left(UpstreamDirectStream::Left(
                    observation::observe(
                        "upstream.tcp.connect",
                        ssrf::connect_validated_tcp(addrs, upstream_request_timeout()),
                    )
                    .await
                    .map_err(|error| {
                        AttestedWorkerError::upstream_transport(&self.llm_provider_id, error)
                    })?,
                ))
            } else {
                let target = if host.contains(':') {
                    format!("[{host}]:{port}")
                } else {
                    format!("{host}:{port}")
                };
                UpstreamRawStream::Left(UpstreamDirectStream::Left(
                    observation::observe("upstream.tcp.connect", connect_upstream_tcp(&target)).await?,
                ))
            };
            Ok((parsed, stream, diagnostics))
        })
        .await
    }

    pub(crate) async fn probe_connection(
        &self,
        url: &str,
        profile: UpstreamTransportFingerprint,
    ) -> AttestedWorkerResult<UsageReceiptLatencyMetrics> {
        let started_at = Instant::now();
        let (parsed, stream, diagnostics) = self.open_route_stream(url).await?;
        if parsed.scheme() == "http" && self.custom_endpoint_policy.custom_endpoint {
            return Ok(diagnostics.finish_tls(Some(elapsed_millis(started_at))));
        }
        verify_https_over_stream(parsed, stream, profile, upstream_request_timeout())
            .await
            .map_err(|error| self.route_transport_error(error))?;
        Ok(diagnostics.finish_tls(Some(elapsed_millis(started_at))))
    }

    pub(super) async fn send_routed_stream(
        &self,
        request: UpstreamHttpRequest,
    ) -> AttestedWorkerResult<UpstreamHttpStreamingResponse> {
        observation::observe("upstream.http.send", async {
            let started_at = Instant::now();
            let url = request.url().to_string();
            self.validate_endpoint(&url)?;
            let parsed = reqwest::Url::parse(&url).map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamUrlInvalid,
                    "parse upstream route URL",
                    error,
                )
            })?;
            let host = parsed
                .host_str()
                .ok_or_else(|| {
                    AttestedWorkerError::runtime_message(
                        AttestedWorkerRuntimeStatus::PartnerUpstreamHostMissing,
                        "open upstream route",
                        "upstream host is missing",
                    )
                })?
                .trim_start_matches('[')
                .trim_end_matches(']');
            let port = parsed.port_or_known_default().ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamPortMissing,
                    "open upstream route",
                    "upstream port is missing",
                )
            })?;
            if !self.custom_endpoint_policy.custom_endpoint
                && !matches!(parsed.scheme(), "https" | "wss")
            {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamSchemeInvalid,
                    "open upstream route",
                    "routed upstream requires verified TLS",
                ));
            }
            if self.proxy.is_some()
                && self.route.mode == AttestedWorkerUpstreamRouteMode::Partner
                && (self.proxy_registration_id.is_empty()
                    || self.proxy_runtime_config_revision == 0)
            {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
                    "open Partner proxy",
                    "proxy requires a current credential configuration fence",
                ));
            }
            tracing::Span::current().record("target_host", host);
            tracing::Span::current().record("target_port", u64::from(port));
            if let Some(proxy) = &self.proxy {
                tracing::Span::current().record("proxy_id", proxy.proxy_id.as_str());
            }
            let timing = ConnectionTimingObserver::new(started_at);
            let opened_diagnostics: Arc<Mutex<Option<ConnectionMetrics>>> =
                Arc::new(Mutex::new(None));
            let connect_diagnostics = opened_diagnostics.clone();
            let connect_url = url.clone();
            let mut inner_request = self
                .scope_request_pool_partition(request.into_inner())
                .with_connection_timing(timing.clone());
            if !self.diagnostic {
                inner_request = inner_request.block_redirects(true);
            }
            let response = if parsed.scheme() == "http" {
                let (_parsed, stream, diagnostics) = self.open_route_stream(&connect_url).await?;
                *opened_diagnostics
                    .lock()
                    .unwrap_or_else(|error| error.into_inner()) = Some(diagnostics);
                send_http_stream_over_stream(
                    inner_request,
                    parsed.clone(),
                    stream,
                    upstream_request_timeout(),
                )
                .await
                .map_err(|error| self.route_transport_error(error))?
            } else {
                send_https_stream_with_connector(
                    inner_request,
                    parsed.clone(),
                    upstream_request_timeout(),
                    || {
                        let connect_diagnostics = connect_diagnostics.clone();
                        let connect_url = connect_url.clone();
                        async move {
                            let (_parsed, stream, diagnostics) =
                                self.open_route_stream(&connect_url).await?;
                            *connect_diagnostics
                                .lock()
                                .unwrap_or_else(|error| error.into_inner()) = Some(diagnostics);
                            Ok::<_, AttestedWorkerError>(stream)
                        }
                    },
                )
                .await
                .map_err(|error| match error {
                    ConnectorHttpError::Connect(error) => error,
                    ConnectorHttpError::Transport(error) => self.route_transport_error(error),
                })?
            };
            let diagnostics = opened_diagnostics
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .take()
                .unwrap_or_else(|| {
                    ConnectionMetrics::new(
                        host,
                        port,
                        self.proxy.as_ref().map(|proxy| proxy.proxy_id.as_str()),
                    )
                });
            let mut latency = diagnostics.finish_tls(timing.elapsed_millis());
            latency.attested_worker_upstream_headers_latency_millis =
                Some(elapsed_millis(started_at));
            tracing::info!(name: "worker.observation", target: observation::TARGET,
                observation = "upstream_headers", stage = "upstream.http.send",
                upstream_status_code = u64::from(response.status()), latency = %serde_json::json!(latency),
                "Received upstream HTTP response headers");
            Ok(UpstreamHttpStreamingResponse::new(
                response,
                latency,
                self.proxy.as_ref().map(|proxy| proxy.display_name.clone()),
            ))
        })
        .await
    }

    pub(super) async fn send_attested_worker_stream(
        &self,
        request: UpstreamHttpRequest,
    ) -> AttestedWorkerResult<UpstreamHttpStreamingResponse> {
        observation::observe("upstream.http.send", async {
            let started_at = Instant::now();
            let timing = ConnectionTimingObserver::new(started_at);
            let parsed = reqwest::Url::parse(request.url()).map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamUrlInvalid,
                    "parse upstream URL",
                    error,
                )
            })?;
            tracing::Span::current().record("target_host", parsed.host_str());
            tracing::Span::current()
                .record("target_port", parsed.port_or_known_default().map(u64::from));
            let diagnostics = ConnectionMetrics::new(
                parsed.host_str().unwrap_or_default(),
                parsed.port_or_known_default().unwrap_or(443),
                None,
            );
            let mut inner_request = self
                .scope_request_pool_partition(request.into_inner())
                .with_connection_timing(timing.clone());
            if !self.diagnostic {
                inner_request = inner_request.block_redirects(true);
            }
            if self.enforces_public_ssrf() {
                let validated_addrs = ssrf::resolve_and_validate_public_addrs(
                    &parsed,
                    self.custom_endpoint_policy.allow_insecure_http,
                )
                .await
                .map_err(|error| {
                    AttestedWorkerError::upstream_transport(&self.llm_provider_id, error)
                })?;
                let host = parsed
                    .host_str()
                    .unwrap_or_default()
                    .trim_start_matches('[')
                    .trim_end_matches(']');
                inner_request = inner_request.resolve_to_addrs(host, validated_addrs);
            }
            let response = send_streaming_http_request(inner_request, upstream_request_timeout())
                .await
                .map_err(|error| {
                    AttestedWorkerError::upstream_transport(&self.llm_provider_id, error)
                })?;
            let mut latency = diagnostics.finish_tls(timing.elapsed_millis());
            latency.attested_worker_upstream_headers_latency_millis =
                Some(elapsed_millis(started_at));
            tracing::info!(name: "worker.observation", target: observation::TARGET,
                observation = "upstream_headers", stage = "upstream.http.send",
                upstream_status_code = u64::from(response.status()), latency = %serde_json::json!(latency),
                "Received upstream HTTP response headers");
            Ok(UpstreamHttpStreamingResponse::new(response, latency, None))
        })
        .await
    }

    pub(super) fn route_transport_error(&self, error: TransportError) -> AttestedWorkerError {
        if let Some(identity) = error.route_unavailable_identity() {
            return AttestedWorkerError::partner_route_rejected(
                &self.llm_provider_id,
                identity.clone(),
            );
        }
        if let Some(proxy) = &self.proxy {
            return AttestedWorkerError::proxy_unavailable(&proxy.display_name, error);
        }
        AttestedWorkerError::upstream_transport(&self.llm_provider_id, error)
    }
}
