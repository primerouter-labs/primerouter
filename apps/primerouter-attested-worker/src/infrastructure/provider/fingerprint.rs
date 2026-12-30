pub(crate) mod antigravity;
pub(crate) mod claude;
pub(crate) mod codex;
pub(crate) mod openai_platform;

use crate::domain::completion_request::CompletionRequest;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::fingerprint_bundle::{self, ActiveFingerprintBundle};
use crate::infrastructure::http_transport::EncodedHttpBody;
use primerouter_compat_contract::{
    BodyCompression, ChannelKind, ClientSurface, ConfiguredTransport, PlatformKey, ProviderId,
    RuntimeHeaderEncoding, RuntimeHeaderSlot, WireHeader as ContractWireHeader,
    WireHeaderOrderEntry,
    auxiliary::{
        AuxObserve, AuxiliaryOperation, ObserveOpInput, ObserveOpOutput, ResolvedEndpoint,
    },
    source::SourceText,
};
use primerouter_error_contract::ErrorCause;
use primerouter_transport::tls::{
    BtlsFingerprint, Http1Fingerprint, Http2Fingerprint, TlsBackend, TlsFingerprint,
    TransportFingerprint, TransportPoolFingerprint, TransportProtocol, WebSocketFingerprint,
    WebSocketMandatoryHeaders, WireHeader, WireHeaderSource,
};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;
use std::collections::BTreeMap;

fn header_error(message: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(
        AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
        "validate private Header reply",
        message,
    )
}

/// Serialize only non-credential headers. Actual authentication never enters WASM.
pub(crate) fn noncredential_wire_headers(headers: &HeaderMap) -> Vec<ContractWireHeader> {
    headers
        .iter()
        .filter(|(name, _)| !fingerprint_bundle::headers::credential_header(name.as_str()))
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|value| ContractWireHeader::new(name.as_str(), value))
        })
        .collect()
}

/// Convert WASM-rendered non-credential wire headers into a `HeaderMap`, enforcing the
/// TEE credential-header isolation fence.
pub(crate) fn headers_from_wire(
    wire_headers: &[ContractWireHeader],
) -> AttestedWorkerResult<HeaderMap> {
    let mut headers = HeaderMap::new();
    for field in wire_headers {
        if fingerprint_bundle::headers::credential_header(&field.name) {
            return Err(header_error(ErrorCause::message(
                "module returned a credential Header",
            )));
        }
        headers.append(
            HeaderName::from_bytes(field.name.as_bytes())?,
            HeaderValue::from_str(&field.value)?,
        );
    }
    Ok(headers)
}

/// Inject host secrets ONLY into WASM-declared runtime header slots (`Credential`, `Account`,
/// `ImageTurn`, `WebSession`) using fixed encodings (`Raw`, `Bearer`, `SessionCookie`).
pub(crate) fn bind_runtime_headers(
    transport: &ConfiguredTransport,
    credential: Option<&str>,
    account_id: Option<&str>,
    image_turn: Option<&str>,
    target: &mut HeaderMap,
) -> AttestedWorkerResult<()> {
    bind_runtime_headers_with_session(
        transport,
        credential,
        account_id,
        image_turn,
        None,
        None,
        target,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn bind_runtime_headers_with_session(
    transport: &ConfiguredTransport,
    credential: Option<&str>,
    account_id: Option<&str>,
    image_turn: Option<&str>,
    web_session_cookie: Option<&str>,
    organization_id: Option<&str>,
    target: &mut HeaderMap,
) -> AttestedWorkerResult<()> {
    for slot in &transport.runtime_headers {
        let is_cred_header = fingerprint_bundle::headers::credential_header(&slot.wire_name);
        let raw = match slot.slot {
            RuntimeHeaderSlot::Credential => {
                if !is_cred_header {
                    return Err(header_error(ErrorCause::message(
                        "credential slot must target a credential Header",
                    )));
                }
                credential.map(str::trim).unwrap_or_default()
            }
            RuntimeHeaderSlot::Account => {
                if is_cred_header {
                    return Err(header_error(ErrorCause::message(
                        "account slot cannot target a credential Header",
                    )));
                }
                account_id.map(str::trim).unwrap_or_default()
            }
            RuntimeHeaderSlot::ImageTurn => {
                if is_cred_header {
                    return Err(header_error(ErrorCause::message(
                        "image-turn slot cannot target a credential Header",
                    )));
                }
                image_turn.map(str::trim).unwrap_or_default()
            }
            RuntimeHeaderSlot::WebSession => {
                if !is_cred_header {
                    return Err(header_error(ErrorCause::message(
                        "web-session slot must target a credential Header",
                    )));
                }
                web_session_cookie.map(str::trim).unwrap_or_default()
            }
        };
        if raw.is_empty() {
            if slot.required {
                return Err(header_error(ErrorCause::message(format!(
                    "required runtime Header slot {:?} is missing",
                    slot.slot
                ))));
            }
            if slot.omit_empty {
                continue;
            }
        }
        let encoded = match slot.encoding {
            RuntimeHeaderEncoding::Raw => raw.to_string(),
            RuntimeHeaderEncoding::Bearer => format!("Bearer {raw}"),
            RuntimeHeaderEncoding::SessionCookie => match organization_id
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                Some(org_id) => format!("lastActiveOrg={org_id}; sessionKey={raw}"),
                None => format!("sessionKey={raw}"),
            },
        };
        let name = HeaderName::from_bytes(slot.wire_name.as_bytes())?;
        let value = HeaderValue::from_str(&encoded)?;
        target.insert(name, value);
    }
    Ok(())
}

/// Build an outbound `HeaderMap` from a `ResolvedEndpoint` (static headers + runtime slots).
pub(crate) fn headers_from_resolved(
    resolved: &ResolvedEndpoint,
    credential: Option<&str>,
    account_id: Option<&str>,
    image_turn: Option<&str>,
) -> AttestedWorkerResult<HeaderMap> {
    let mut headers = headers_from_wire(&resolved.static_headers)?;
    if let Some(transport) = resolved.transport.as_ref() {
        bind_runtime_headers(transport, credential, account_id, image_turn, &mut headers)?;
    }
    Ok(headers)
}

/// Compress a sealed `SourceText` body once with the requested `BodyCompression`.
pub(crate) fn compress_source_body(
    body: &SourceText,
    encoding: BodyCompression,
) -> AttestedWorkerResult<bytes::Bytes> {
    let raw_body = crate::infrastructure::http_transport::request_body_from_source(body);
    let compression_failed = |error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::CodexHttpRequestCompressionFailed,
            "compress HTTP request body",
            error,
        )
    };
    match encoding {
        BodyCompression::Zstd => {
            let mut encoder =
                zstd::stream::write::Encoder::new(Vec::new(), 3).map_err(compression_failed)?;
            for piece in raw_body.chunks() {
                std::io::Write::write_all(&mut encoder, &piece).map_err(compression_failed)?;
            }
            let bytes = encoder.finish().map_err(compression_failed)?;
            Ok(bytes::Bytes::from(bytes))
        }
        BodyCompression::Gzip => {
            let mut encoder = flate2::write::GzEncoder::new(
                Vec::new(),
                flate2::Compression::default(),
            );
            for piece in raw_body.chunks() {
                std::io::Write::write_all(&mut encoder, &piece).map_err(compression_failed)?;
            }
            let bytes = encoder.finish().map_err(compression_failed)?;
            Ok(bytes::Bytes::from(bytes))
        }
    }
}

/// Encode a sealed `SourceText` body applying the WASM-requested `BodyCompression` (if any),
/// reusing precompressed bytes attached to `request` when the source and encoding match.
pub(crate) fn encode_source_body_for_request(
    request: &CompletionRequest,
    body: &SourceText,
    encoding: Option<BodyCompression>,
) -> AttestedWorkerResult<EncodedHttpBody> {
    let precompressed = encoding.and_then(|enc| request.precompressed_body(body, enc));
    encode_source_body_with_precompressed(body, encoding, precompressed)
}

/// Encode a sealed `SourceText` body applying the WASM-requested `BodyCompression` (if any).
pub(crate) fn encode_source_body(
    body: &SourceText,
    encoding: Option<BodyCompression>,
) -> AttestedWorkerResult<EncodedHttpBody> {
    encode_source_body_with_precompressed(body, encoding, None)
}

fn encode_source_body_with_precompressed(
    body: &SourceText,
    encoding: Option<BodyCompression>,
    precompressed: Option<bytes::Bytes>,
) -> AttestedWorkerResult<EncodedHttpBody> {
    let parsed = primerouter_public_api::RequestJson::parse_source(body).ok();
    let sent_model = parsed
        .as_ref()
        .and_then(|json| json.get("model"))
        .and_then(|value| value.as_str())
        .map(|s| s.into_owned());
    let sent_speed = parsed
        .as_ref()
        .and_then(|json| json.get("speed"))
        .and_then(|value| value.as_str())
        .map(|s| s.into_owned());
    let sent_service_tier = parsed
        .as_ref()
        .and_then(crate::infrastructure::http_transport::observed_service_tier_from_json);
    let sent_service_tier_observed = parsed.as_ref().map(|_| true);
    let thinking = parsed
        .as_ref()
        .map(|json| {
            let control = |key: &str| json.get(key).map(|value| value.to_value());
            crate::infrastructure::http_transport::observed_thinking(&serde_json::json!({
                "thinking": control("thinking"),
                "enable_thinking": control("enable_thinking"),
                "thinking_budget": control("thinking_budget"),
            }))
        })
        .unwrap_or_default();
    match encoding {
        None => {
            let raw_body = crate::infrastructure::http_transport::request_body_from_source(body);
            Ok(EncodedHttpBody {
                bytes: raw_body,
                content_encoding: None,
                sent_model,
                sent_service_tier,
                sent_speed,
                sent_service_tier_observed,
                thinking,
            })
        }
        Some(encoding) => {
            let compressed = match precompressed {
                Some(bytes) => bytes,
                None => compress_source_body(body, encoding)?,
            };
            let content_encoding = match encoding {
                BodyCompression::Zstd => Some("zstd"),
                BodyCompression::Gzip => Some("gzip"),
            };
            Ok(EncodedHttpBody {
                bytes: compressed.into(),
                content_encoding,
                sent_model,
                sent_service_tier,
                sent_speed,
                sent_service_tier_observed,
                thinking,
            })
        }
    }
}

/// Derive observed fingerprint platform directly from typed `PlatformKey` without WASM calls.
pub(crate) fn request_platform_snapshot(
    request: &CompletionRequest,
) -> crate::domain::request_fingerprint::FingerprintPlatformSnapshot {
    use crate::domain::request_fingerprint::FingerprintPlatformSnapshot;
    let Some(context) = request.request_fingerprint.as_ref() else {
        return Default::default();
    };
    let platform = context.platform.map(|key| {
        crate::domain::completion_pipeline::WorkerFingerprintPlatform::from_platform_key(key)
            .as_str()
            .to_string()
    });
    match request.channel_code().and_then(ChannelKind::parse) {
        Some(ChannelKind::Codex) => FingerprintPlatformSnapshot {
            http: platform.clone(),
            websocket: platform,
        },
        Some(ChannelKind::ClaudeOauth | ChannelKind::AntigravityOauth) => {
            FingerprintPlatformSnapshot {
                http: platform,
                websocket: None,
            }
        }
        _ => Default::default(),
    }
}

/// Filter upstream response headers for downstream forwarding via typed `aux.observe`.
pub(crate) fn configured_response_headers(
    request: &CompletionRequest,
    provider: ProviderId,
    channel: ChannelKind,
    headers: &HeaderMap,
) -> AttestedWorkerResult<BTreeMap<String, String>> {
    configured_wire_response_headers(
        request,
        provider,
        channel,
        noncredential_wire_headers(headers),
    )
}

/// Filter wire headers for configured response/continuation fields via typed `aux.observe`.
pub(crate) fn configured_wire_response_headers(
    request: &CompletionRequest,
    provider: ProviderId,
    channel: ChannelKind,
    headers: Vec<ContractWireHeader>,
) -> AttestedWorkerResult<BTreeMap<String, String>> {
    if headers.is_empty() {
        return Ok(BTreeMap::new());
    }
    let output = crate::infrastructure::compatibility::invoke_typed::<AuxObserve>(
        request,
        &ObserveOpInput::FilterResponseHeaders {
            provider,
            channel,
            headers,
        },
    )?;
    let ObserveOpOutput::FilteredResponseHeaders { headers } = output else {
        return Ok(BTreeMap::new());
    };
    let mut filtered = BTreeMap::new();
    for field in headers {
        if !fingerprint_bundle::headers::credential_header(&field.name) {
            filtered.insert(field.name, field.value);
        }
    }
    Ok(filtered)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn compile_configured_transport(
    bundle: &ActiveFingerprintBundle,
    provider: ProviderId,
    channel: ChannelKind,
    operation: AuxiliaryOperation,
    model: Option<&str>,
    platform: Option<PlatformKey>,
    surface: Option<ClientSurface>,
    configured: &ConfiguredTransport,
) -> AttestedWorkerResult<TransportFingerprint> {
    let identity = format!(
        "{}:{}:{}:{:?}:{}:{}:{}",
        bundle.payload_sha256,
        provider.as_str(),
        channel.as_str(),
        operation,
        model.unwrap_or("<endpoint>"),
        platform.map(PlatformKey::as_str).unwrap_or("shared"),
        surface.map(ClientSurface::as_str).unwrap_or("cli"),
    );
    compile_transport(identity, configured)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn compile_resolved_transport(
    bundle: &ActiveFingerprintBundle,
    provider: ProviderId,
    channel: ChannelKind,
    operation: AuxiliaryOperation,
    model: Option<&str>,
    platform: Option<PlatformKey>,
    surface: Option<ClientSurface>,
    resolved: &ResolvedEndpoint,
) -> AttestedWorkerResult<TransportFingerprint> {
    let Some(configured) = resolved.transport.as_ref() else {
        return Ok(TransportFingerprint::default());
    };
    compile_configured_transport(
        bundle, provider, channel, operation, model, platform, surface, configured,
    )
}

pub(crate) fn compile_transport_with_identity(
    identity: String,
    configured: &ConfiguredTransport,
) -> AttestedWorkerResult<TransportFingerprint> {
    compile_transport(identity, configured)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum TransportPrimitive {
    Client,
    RawHttp1,
    RawWebSocketHttp1,
}

impl TransportPrimitive {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "client" => Some(Self::Client),
            "raw-http1" => Some(Self::RawHttp1),
            "raw-websocket-http1" => Some(Self::RawWebSocketHttp1),
            _ => None,
        }
    }
}

fn compile_transport(
    identity: String,
    configured: &ConfiguredTransport,
) -> AttestedWorkerResult<TransportFingerprint> {
    // These are actual host executor choices returned by WASM, not private
    // configuration admission. Never silently choose another executor.
    let primitive = TransportPrimitive::parse(&configured.primitive)
        .ok_or_else(|| transport_value_error("primitive", &configured.primitive))?;
    let protocol = match configured.protocol.as_str() {
        "negotiated" => TransportProtocol::Negotiated,
        "http1" => TransportProtocol::Http1,
        "http2" => TransportProtocol::Http2,
        value => return Err(transport_value_error("protocol", value)),
    };
    let backend = match configured.tls.backend.as_str() {
        "ring" => TlsBackend::Ring,
        "aws-lc" => TlsBackend::AwsLc,
        "btls" => TlsBackend::Btls,
        value => return Err(transport_value_error("TLS backend", value)),
    };
    if (primitive == TransportPrimitive::RawHttp1 && configured.http1.is_none())
        || (primitive == TransportPrimitive::RawWebSocketHttp1
            && (configured.http1.is_none() || configured.websocket.is_none()))
        || (protocol == TransportProtocol::Http2 && configured.http2.is_none())
        || (backend == TlsBackend::Btls && configured.tls.btls.is_none())
    {
        return Err(transport_value_error("executor configuration", "missing"));
    }
    let btls = configured.tls.btls.as_ref().map(|value| BtlsFingerprint {
        ech_grease: value.ech_grease,
        application_settings_h2: value.application_settings_h2,
        brotli_certificate_compression: value.brotli_certificate_compression,
        minimum_version: value.minimum_version,
        maximum_version: value.maximum_version,
        ocsp_stapling: value.ocsp_stapling,
        signed_cert_timestamps: value.signed_cert_timestamps,
        grease_enabled: value.grease_enabled,
        permute_extensions: value.permute_extensions,
        preserve_tls13_cipher_list: value.preserve_tls13_cipher_list,
        send_renegotiation_scsv: value.send_renegotiation_scsv,
        tls13_ciphers_after_tls12: value.tls13_ciphers_after_tls12,
        send_sigalgs_cert: value.send_sigalgs_cert,
        omit_session_ticket: value.omit_session_ticket,
        omit_psk_key_exchange_modes: value.omit_psk_key_exchange_modes,
        curves: value.curves.clone(),
        signature_algorithms: value.signature_algorithms.clone(),
        cipher_list: value.cipher_list.clone(),
        extension_order: value.extension_order.clone(),
        key_shares: value.key_shares.clone(),
    });
    let http1 = configured
        .http1
        .as_ref()
        .map(|value| {
            Ok::<Http1Fingerprint, AttestedWorkerError>(Http1Fingerprint {
                header_order: value
                    .header_order
                    .iter()
                    .map(compile_wire_header)
                    .collect::<AttestedWorkerResult<Vec<_>>>()?,
            })
        })
        .transpose()?;
    let http2 = configured
        .http2
        .as_ref()
        .map(|value| {
            for pseudo in &value.pseudo_header_order {
                if !matches!(
                    pseudo.as_str(),
                    ":method" | ":scheme" | ":authority" | ":path" | ":protocol"
                ) {
                    return Err(transport_value_error("HTTP/2 pseudo-header", pseudo));
                }
            }
            Ok::<Http2Fingerprint, AttestedWorkerError>(Http2Fingerprint {
                adaptive_window: value.adaptive_window,
                initial_stream_window_size: value.initial_stream_window_size,
                initial_connection_window_size: value.initial_connection_window_size,
                max_frame_size: value.max_frame_size,
                max_header_list_size: value.max_header_list_size,
                pseudo_header_order: value.pseudo_header_order.clone(),
                header_order: value
                    .header_order
                    .iter()
                    .map(compile_wire_header)
                    .collect::<AttestedWorkerResult<Vec<_>>>()?,
            })
        })
        .transpose()?;
    let websocket = configured
        .websocket
        .as_ref()
        .map(|value| {
            validate_noncredential_header_name(
                "websocket mandatory host header",
                &value.mandatory_headers.host,
            )?;
            validate_noncredential_header_name(
                "websocket mandatory connection header",
                &value.mandatory_headers.connection,
            )?;
            validate_noncredential_header_name(
                "websocket mandatory upgrade header",
                &value.mandatory_headers.upgrade,
            )?;
            validate_noncredential_header_name(
                "websocket mandatory version header",
                &value.mandatory_headers.version,
            )?;
            validate_noncredential_header_name(
                "websocket mandatory key header",
                &value.mandatory_headers.key,
            )?;
            Ok::<WebSocketFingerprint, AttestedWorkerError>(WebSocketFingerprint {
                header_order: value
                    .header_order
                    .iter()
                    .map(compile_wire_header)
                    .collect::<AttestedWorkerResult<Vec<_>>>()?,
                mandatory_headers: WebSocketMandatoryHeaders {
                    host: value.mandatory_headers.host.clone(),
                    connection: value.mandatory_headers.connection.clone(),
                    upgrade: value.mandatory_headers.upgrade.clone(),
                    version: value.mandatory_headers.version.clone(),
                    key: value.mandatory_headers.key.clone(),
                },
            })
        })
        .transpose()?;
    Ok(TransportFingerprint {
        identity,
        protocol,
        tls: TlsFingerprint {
            backend,
            alpn: configured
                .tls
                .alpn
                .iter()
                .map(|value| value.as_bytes().to_vec())
                .collect(),
            btls,
        },
        http1,
        http2,
        websocket,
        pool: runtime_transport_pool(protocol, primitive)?,
    })
}

fn runtime_transport_pool(
    protocol: TransportProtocol,
    primitive: TransportPrimitive,
) -> AttestedWorkerResult<Option<TransportPoolFingerprint>> {
    let runtime = crate::domain::worker_runtime_policy::current()?;
    let policy = match (protocol, primitive) {
        (_, TransportPrimitive::RawHttp1) => &runtime.document.http_transport.raw_http1_pool,
        (_, TransportPrimitive::RawWebSocketHttp1) => {
            &runtime.document.http_transport.raw_websocket_http1_pool
        }
        (TransportProtocol::Http2, TransportPrimitive::Client) => {
            &runtime.document.http_transport.http2_client_pool
        }
        _ => return Ok(None),
    };
    Ok(Some(TransportPoolFingerprint {
        enabled: policy.enabled,
        idle_timeout_seconds: policy.idle_timeout_seconds,
        max_entries: policy.max_entries,
        max_idle_per_key: policy.max_idle_per_key,
    }))
}

fn is_valid_rfc9110_header_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

fn validate_rfc9110_header_name(kind: &str, name: &str) -> AttestedWorkerResult<()> {
    if !is_valid_rfc9110_header_name(name) {
        return Err(header_error(ErrorCause::message(format!(
            "invalid {kind} name"
        ))));
    }
    Ok(())
}

fn validate_noncredential_header_name(kind: &str, name: &str) -> AttestedWorkerResult<()> {
    validate_rfc9110_header_name(kind, name)?;
    if fingerprint_bundle::headers::credential_header(name) {
        return Err(header_error(ErrorCause::message(format!(
            "{kind} cannot target a credential Header"
        ))));
    }
    Ok(())
}

fn validate_header_value(kind: &str, value: &str) -> AttestedWorkerResult<()> {
    if value
        .bytes()
        .any(|b| matches!(b, b'\r' | b'\n' | b'\0') || (b < 0x20 && b != b'\t') || b == 0x7f)
    {
        return Err(header_error(ErrorCause::message(format!(
            "{kind} contains invalid control characters"
        ))));
    }
    Ok(())
}

fn compile_wire_header(configured: &WireHeaderOrderEntry) -> AttestedWorkerResult<WireHeader> {
    validate_rfc9110_header_name("wire header lookup", &configured.lookup)?;
    validate_rfc9110_header_name("wire header wire", &configured.wire)?;
    let source = match configured.source.as_str() {
        "request" => WireHeaderSource::Request,
        "host" => WireHeaderSource::Host,
        "keep-alive" => WireHeaderSource::KeepAlive,
        "content-length" => WireHeaderSource::ContentLength,
        value => return Err(transport_value_error("wire header source", value)),
    };
    if let Some(default_value) = configured.default_value.as_deref() {
        validate_header_value("wire header default value", default_value)?;
    }
    let lookup_is_cred = fingerprint_bundle::headers::credential_header(&configured.lookup);
    let wire_is_cred = fingerprint_bundle::headers::credential_header(&configured.wire);
    if lookup_is_cred || wire_is_cred {
        // Credential headers may appear in header_order solely as ordering placeholders for
        // host-bound runtime credentials; they must never carry module default values,
        // non-request sources, or cross-header renames.
        if source != WireHeaderSource::Request
            || configured.default_value.is_some()
            || !configured.lookup.eq_ignore_ascii_case(&configured.wire)
        {
            return Err(header_error(ErrorCause::message(
                "module wire header cannot supply or remap a credential Header",
            )));
        }
    }
    Ok(WireHeader {
        lookup: configured.lookup.clone(),
        wire: configured.wire.clone(),
        source,
        default_value: configured.default_value.clone(),
    })
}

fn transport_value_error(name: &str, value: &str) -> AttestedWorkerError {
    AttestedWorkerError::runtime_message(
        AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
        "compile fingerprint transport",
        format!("unsupported {name} {value}"),
    )
}

/// Pure-Rust semantic equality check over two JSON `SourceText` values for retry loop dedup.
pub(crate) fn source_text_json_eq(left: &SourceText, right: &SourceText) -> bool {
    if left.as_str() == right.as_str() {
        return true;
    }
    match (
        serde_json::from_str::<Value>(left.as_str()),
        serde_json::from_str::<Value>(right.as_str()),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}
