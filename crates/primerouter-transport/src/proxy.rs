//! Generic HTTP CONNECT and SOCKS5 byte tunnels. Target TLS remains caller-owned.

use base64::Engine as _;
use rustls::ClientConfig;
use rustls_pki_types::ServerName;
use std::fmt;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpStream, lookup_host};
use tokio_rustls::TlsConnector;

const MAX_HTTP_CONNECT_RESPONSE_BYTES: usize = 16 * 1024;
const HTTP_CONNECT_READ_CHUNK_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProxyProtocol {
    Http,
    Https,
    Socks5,
    Socks5h,
}

#[derive(Clone)]
pub struct ProxyEndpoint {
    pub protocol: ProxyProtocol,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
}

impl fmt::Debug for ProxyEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProxyEndpoint")
            .field("protocol", &self.protocol)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username.as_ref().map(|_| "[REDACTED]"))
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

impl Drop for ProxyEndpoint {
    fn drop(&mut self) {
        if let Some(username) = &mut self.username {
            zeroize_string(username);
        }
        if let Some(password) = &mut self.password {
            zeroize_string(password);
        }
    }
}

fn zeroize_string(value: &mut String) {
    // SAFETY: Overwriting UTF-8 bytes with 0x00 preserves valid UTF-8 until `clear()` sets len=0.
    let bytes = unsafe { value.as_bytes_mut() };
    for byte in bytes.iter_mut() {
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    value.clear();
}

pub trait ProxyIo: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T> ProxyIo for T where T: AsyncRead + AsyncWrite + Send + Unpin {}
pub type ProxyStream = Box<dyn ProxyIo>;

/// Open a proxy tunnel and return the successful TCP connect time in milliseconds.
/// This timing excludes DNS, failed address attempts, proxy TLS and negotiation.
///
/// Intended for local client runtimes (such as Partner Client connecting to a local
/// loopback proxy); callers that require public-IP SSRF enforcement on the proxy
/// endpoint should call [`connect_proxy_endpoint`] or [`connect_proxy_endpoint_with_policy`].
pub async fn connect_proxy_target(
    endpoint: &ProxyEndpoint,
    target_host: &str,
    target_port: u16,
    timeout: Duration,
) -> io::Result<(ProxyStream, u64)> {
    let (stream, tcp_millis) = connect_proxy_endpoint_with_policy(endpoint, timeout, true).await?;
    let stream =
        connect_proxy_over_stream(endpoint, target_host, target_port, stream, timeout).await?;
    Ok((stream, tcp_millis))
}

/// Connect only the proxy TCP endpoint, enforcing public-IP SSRF validation by default.
pub async fn connect_proxy_endpoint(
    proxy: &ProxyEndpoint,
    timeout: Duration,
) -> io::Result<(ProxyStream, u64)> {
    connect_proxy_endpoint_with_policy(proxy, timeout, false).await
}

/// Connect only the proxy TCP endpoint, optionally allowing private/loopback proxy addresses.
pub async fn connect_proxy_endpoint_with_policy(
    proxy: &ProxyEndpoint,
    timeout: Duration,
    allow_private_proxy: bool,
) -> io::Result<(ProxyStream, u64)> {
    validate_proxy(proxy)?;
    let host = unbracket_host(&proxy.host);
    if !allow_private_proxy {
        let deadline = tokio::time::Instant::now() + timeout;
        let validated_addrs = tokio::time::timeout_at(
            deadline,
            crate::ssrf::resolve_and_validate_public_host_port(host, proxy.port),
        )
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "proxy DNS resolution timed out"))?
        .map_err(|error| {
            let kind = if error.code()
                == crate::error::TransportErrorCode::UpstreamSsrfAddressBlocked
            {
                io::ErrorKind::PermissionDenied
            } else {
                io::ErrorKind::Other
            };
            io::Error::new(kind, error.to_string())
        })?;
        let mut last_error = io::Error::new(
            io::ErrorKind::NotFound,
            "proxy DNS returned no validated public address",
        );
        for address in validated_addrs {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "proxy operation timed out",
                ));
            }
            let started = Instant::now();
            match crate::ssrf::connect_validated_tcp(std::slice::from_ref(&address), remaining)
                .await
            {
                Ok(stream) => {
                    return Ok((
                        Box::new(stream) as ProxyStream,
                        started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                    ));
                }
                Err(error) => {
                    last_error = if error.code()
                        == crate::error::TransportErrorCode::TcpConnectTimedOut
                    {
                        io::Error::new(io::ErrorKind::TimedOut, error.to_string())
                    } else {
                        io::Error::other(error.to_string())
                    };
                }
            }
        }
        return Err(last_error);
    }
    timeout_io(timeout, async {
        let addresses = lookup_host((host, proxy.port)).await?;
        let mut last_error =
            io::Error::new(io::ErrorKind::NotFound, "proxy DNS returned no address");
        for address in addresses {
            let started = Instant::now();
            match TcpStream::connect(address).await {
                Ok(stream) => {
                    return Ok((
                        Box::new(stream) as ProxyStream,
                        started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                    ));
                }
                Err(error) => last_error = error,
            }
        }
        Err(last_error)
    })
    .await
}

/// Negotiate a proxy tunnel over an existing connection to the proxy endpoint.
pub async fn connect_proxy_over_stream(
    proxy: &ProxyEndpoint,
    target_host: &str,
    target_port: u16,
    stream: ProxyStream,
    timeout: Duration,
) -> io::Result<ProxyStream> {
    validate_proxy(proxy)?;
    let target_host = unbracket_host(target_host);
    match proxy.protocol {
        ProxyProtocol::Http => {
            connect_http_tunnel(stream, proxy, target_host, target_port, timeout).await
        }
        ProxyProtocol::Https => {
            let server_name = ServerName::try_from(unbracket_host(&proxy.host).to_owned())
                .map_err(|error| invalid(format!("invalid HTTPS proxy host: {error}")))?;
            let tls = timeout_io(
                timeout,
                TlsConnector::from(https_proxy_client_config()?).connect(server_name, stream),
            )
            .await?;
            connect_http_tunnel(Box::new(tls), proxy, target_host, target_port, timeout).await
        }
        ProxyProtocol::Socks5 | ProxyProtocol::Socks5h => {
            connect_socks5_tunnel(stream, proxy, target_host, target_port, timeout).await
        }
    }
}

fn https_proxy_client_config() -> io::Result<Arc<ClientConfig>> {
    static CONFIG: OnceLock<Result<Arc<ClientConfig>, String>> = OnceLock::new();
    match CONFIG.get_or_init(|| {
        let roots = crate::tls::shared_root_cert_store();
        ClientConfig::builder_with_provider(rustls::crypto::ring::default_provider().into())
            .with_safe_default_protocol_versions()
            .map_err(|error| format!("configure HTTPS proxy TLS versions: {error}"))
            .map(|builder| Arc::new(builder.with_root_certificates(roots).with_no_client_auth()))
    }) {
        Ok(config) => Ok(Arc::clone(config)),
        Err(message) => Err(invalid(message.clone())),
    }
}

struct PrefixedProxyStream {
    prefix: Vec<u8>,
    offset: usize,
    inner: ProxyStream,
}

impl AsyncRead for PrefixedProxyStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.offset < self.prefix.len() {
            let remaining = &self.prefix[self.offset..];
            let take = remaining.len().min(buf.remaining());
            buf.put_slice(&remaining[..take]);
            self.offset += take;
            if self.offset == self.prefix.len() {
                self.prefix = Vec::new();
                self.offset = 0;
            }
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for PrefixedProxyStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

async fn connect_http_tunnel(
    mut stream: ProxyStream,
    proxy: &ProxyEndpoint,
    target_host: &str,
    target_port: u16,
    timeout: Duration,
) -> io::Result<ProxyStream> {
    if target_host.is_empty()
        || target_host
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return Err(invalid("HTTP proxy target host contains invalid characters"));
    }
    let authority = if target_host.contains(':') {
        format!("[{target_host}]:{target_port}")
    } else {
        format!("{target_host}:{target_port}")
    };
    let mut request = format!(
        "CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\nProxy-Connection: Keep-Alive\r\n"
    );
    if let Some(username) = non_empty(proxy.username.as_deref()) {
        let password = proxy.password.as_deref().unwrap_or_default();
        let encoded =
            base64::engine::general_purpose::STANDARD.encode(format!("{username}:{password}"));
        request.push_str(&format!("Proxy-Authorization: Basic {encoded}\r\n"));
    }
    request.push_str("\r\n");
    let deadline = tokio::time::Instant::now() + timeout;
    timeout_at_io(deadline, async {
        stream.write_all(request.as_bytes()).await?;
        stream.flush().await
    })
    .await?;
    let mut response = Vec::with_capacity(512);
    let mut chunk = [0_u8; HTTP_CONNECT_READ_CHUNK_BYTES];
    let header_end = loop {
        if let Some(pos) = response.windows(4).position(|window| window == b"\r\n\r\n") {
            break pos + 4;
        }
        if response.len() >= MAX_HTTP_CONNECT_RESPONSE_BYTES {
            return Err(invalid("HTTP proxy response headers exceed 16 KiB"));
        }
        let max_read = (MAX_HTTP_CONNECT_RESPONSE_BYTES - response.len()).min(chunk.len());
        let read = timeout_at_io(deadline, stream.read(&mut chunk[..max_read])).await?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "HTTP proxy closed connection before CONNECT response headers completed",
            ));
        }
        response.extend_from_slice(&chunk[..read]);
    };
    let status_line = String::from_utf8_lossy(&response[..header_end - 4])
        .lines()
        .next()
        .unwrap_or_default()
        .to_string();
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse::<u16>().ok())
        .ok_or_else(|| invalid("HTTP proxy returned an invalid CONNECT response"))?;
    if status != 200 {
        return Err(io::Error::new(
            io::ErrorKind::ConnectionRefused,
            format!("HTTP proxy CONNECT failed with status {status}"),
        ));
    }
    if header_end < response.len() {
        return Ok(Box::new(PrefixedProxyStream {
            prefix: response[header_end..].to_vec(),
            offset: 0,
            inner: stream,
        }));
    }
    Ok(stream)
}

async fn connect_socks5_tunnel(
    mut stream: ProxyStream,
    proxy: &ProxyEndpoint,
    target_host: &str,
    target_port: u16,
    timeout: Duration,
) -> io::Result<ProxyStream> {
    let authenticated = non_empty(proxy.username.as_deref()).is_some();
    let greeting: &[u8] = if authenticated {
        &[5, 1, 2]
    } else {
        &[5, 1, 0]
    };
    timeout_io(timeout, stream.write_all(greeting)).await?;
    let mut method = [0_u8; 2];
    timeout_io(timeout, stream.read_exact(&mut method)).await?;
    if method[0] != 5 || method[1] == 0xff {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "SOCKS5 proxy rejected authentication methods",
        ));
    }
    let expected_method = if authenticated { 2 } else { 0 };
    if method[1] != expected_method {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "SOCKS5 proxy selected an authentication method that was not offered",
        ));
    }
    if authenticated {
        let username = non_empty(proxy.username.as_deref())
            .unwrap_or_default()
            .as_bytes();
        let password = proxy.password.as_deref().unwrap_or_default().as_bytes();
        if username.len() > 255 || password.len() > 255 {
            return Err(invalid(
                "SOCKS5 username and password must not exceed 255 bytes",
            ));
        }
        let mut auth = Vec::with_capacity(username.len() + password.len() + 3);
        auth.extend_from_slice(&[1, username.len() as u8]);
        auth.extend_from_slice(username);
        auth.push(password.len() as u8);
        auth.extend_from_slice(password);
        timeout_io(timeout, stream.write_all(&auth)).await?;
        let mut reply = [0_u8; 2];
        timeout_io(timeout, stream.read_exact(&mut reply)).await?;
        if reply != [1, 0] {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "SOCKS5 proxy authentication failed",
            ));
        }
    }

    let mut connect = vec![5, 1, 0];
    if proxy.protocol == ProxyProtocol::Socks5h {
        let host = target_host.as_bytes();
        if host.len() > 255 {
            return Err(invalid("SOCKS5 target host exceeds 255 bytes"));
        }
        connect.extend_from_slice(&[3, host.len() as u8]);
        connect.extend_from_slice(host);
    } else {
        let address = timeout_io(timeout, lookup_host((target_host, target_port)))
            .await?
            .next()
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "SOCKS5 target DNS returned no address",
                )
            })?
            .ip();
        match address {
            std::net::IpAddr::V4(value) => {
                connect.push(1);
                connect.extend_from_slice(&value.octets());
            }
            std::net::IpAddr::V6(value) => {
                connect.push(4);
                connect.extend_from_slice(&value.octets());
            }
        }
    }
    connect.extend_from_slice(&target_port.to_be_bytes());
    timeout_io(timeout, stream.write_all(&connect)).await?;
    let mut head = [0_u8; 4];
    timeout_io(timeout, stream.read_exact(&mut head)).await?;
    if head[0] != 5 || head[1] != 0 {
        return Err(io::Error::new(
            io::ErrorKind::ConnectionRefused,
            format!("SOCKS5 proxy CONNECT failed with reply {}", head[1]),
        ));
    }
    let address_len = match head[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut length = [0_u8; 1];
            timeout_io(timeout, stream.read_exact(&mut length)).await?;
            length[0] as usize
        }
        _ => return Err(invalid("SOCKS5 proxy returned an invalid address type")),
    };
    let mut ignored = vec![0_u8; address_len + 2];
    timeout_io(timeout, stream.read_exact(&mut ignored)).await?;
    Ok(stream)
}

fn validate_proxy(proxy: &ProxyEndpoint) -> io::Result<()> {
    if proxy.host.trim().is_empty()
        || proxy
            .host
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
        || proxy.port == 0
    {
        return Err(invalid("proxy host and port are required"));
    }
    if proxy
        .password
        .as_deref()
        .is_some_and(|value| !value.is_empty())
        && non_empty(proxy.username.as_deref()).is_none()
    {
        return Err(invalid(
            "proxy username is required when a password is configured",
        ));
    }
    Ok(())
}

async fn timeout_at_io<T, E>(
    deadline: tokio::time::Instant,
    future: impl Future<Output = Result<T, E>>,
) -> io::Result<T>
where
    E: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    tokio::time::timeout_at(deadline, future)
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "proxy operation timed out"))?
        .map_err(|error| io::Error::other(error))
}

async fn timeout_io<T, E>(
    timeout: Duration,
    future: impl Future<Output = Result<T, E>>,
) -> io::Result<T>
where
    E: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    tokio::time::timeout(timeout, future)
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "proxy operation timed out"))?
        .map_err(|error| io::Error::other(error))
}

fn unbracket_host(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host)
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}
