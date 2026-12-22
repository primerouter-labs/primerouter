//! Verified TLS over caller-owned streams with explicit additional trust anchors.
use super::{TransportFingerprint, config_with_roots};
use crate::error::{TransportError, TransportErrorCode, TransportResult};
use rustls::RootCertStore;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};

pub trait TlsIo: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> TlsIo for T {}

pub struct TlsConnection {
    pub stream: Box<dyn TlsIo>,
    pub alpn: Option<Vec<u8>>,
    pub protocol_version: String,
    pub cipher_suite: String,
}

/// Additional DER certificates augment normal server trust. Hostname, validity,
/// chain and handshake verification remain enabled for the selected backend.
pub async fn connect_tls_over_stream<S>(
    stream: S,
    host: &str,
    profile: &TransportFingerprint,
    timeout: Duration,
    additional_roots: &[Vec<u8>],
) -> TransportResult<TlsConnection>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    #[cfg(feature = "transport-fingerprint")]
    if profile.uses_btls() {
        let tls = crate::fingerprint::connect_btls_tls_with_roots(
            stream,
            host,
            profile,
            timeout,
            additional_roots,
        )
        .await?;
        return Ok(TlsConnection {
            alpn: tls.ssl().selected_alpn_protocol().map(<[u8]>::to_vec),
            protocol_version: tls.ssl().version_str().to_string(),
            cipher_suite: tls
                .ssl()
                .current_cipher()
                .map(|v| v.name().to_string())
                .unwrap_or_default(),
            stream: Box::new(tls),
        });
    }
    let client_config = if additional_roots.is_empty() {
        super::client_config_for_fingerprint(profile)
    } else {
        let mut roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        for der in additional_roots {
            roots
                .add(rustls_pki_types::CertificateDer::from(der.clone()))
                .map_err(|error| {
                    TransportError::with_source(
                        TransportErrorCode::TlsHandshakeFailed,
                        "invalid additional TLS trust root",
                        error,
                    )
                })?;
        }
        config_with_roots(profile, roots)
    };
    let server_name = rustls_pki_types::ServerName::try_from(host.to_owned()).map_err(|error| {
        TransportError::with_source(
            TransportErrorCode::TlsServerNameInvalid,
            "TLS server name is invalid",
            error,
        )
    })?;
    let tls = crate::http::async_client::timeout_future(
        timeout,
        TransportErrorCode::TlsHandshakeTimedOut,
        "TLS handshake timed out",
        tokio_rustls::TlsConnector::from(client_config).connect(server_name, stream),
    )
    .await?
    .map_err(|error| {
        TransportError::io(
            TransportErrorCode::TlsHandshakeFailed,
            "TLS handshake failed",
            error,
        )
    })?;
    let connection = tls.get_ref().1;
    Ok(TlsConnection {
        alpn: connection.alpn_protocol().map(<[u8]>::to_vec),
        protocol_version: format!("{:?}", connection.protocol_version()),
        cipher_suite: format!(
            "{:?}",
            connection.negotiated_cipher_suite().map(|v| v.suite())
        ),
        stream: Box::new(tls),
    })
}
