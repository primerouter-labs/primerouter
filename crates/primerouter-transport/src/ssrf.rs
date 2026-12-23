//! Connect-time SSRF guard and insecure-HTTP policy enforcement for custom upstream endpoints.

use crate::error::{TransportError, TransportErrorCode, TransportResult};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;

/// Policy controlling custom-endpoint scheme validation and public-IP SSRF enforcement.
#[derive(Debug, Clone, Copy, Default, Eq, PartialEq)]
pub struct CustomEndpointPolicy {
    pub custom_endpoint: bool,
    pub allow_insecure_http: bool,
}

/// Validate the URL scheme against the insecure-HTTP policy.
///
/// Only `https`/`wss` are allowed unless `allow_insecure_http` is explicitly enabled,
/// in which case `http`/`ws` are also permitted. Any other scheme is rejected.
pub fn validate_scheme(url: &reqwest::Url, allow_insecure_http: bool) -> TransportResult<()> {
    match url.scheme() {
        "https" | "wss" => Ok(()),
        "http" | "ws" if allow_insecure_http => Ok(()),
        "http" | "ws" => Err(TransportError::new(
            TransportErrorCode::UpstreamInsecureHttpForbidden,
            format!(
                "insecure scheme '{}' is forbidden unless allowInsecureHttp is enabled",
                url.scheme()
            ),
        )),
        other => Err(TransportError::new(
            TransportErrorCode::HttpsSchemeRequired,
            format!("unsupported upstream URL scheme '{other}'"),
        )),
    }
}

/// Returns `true` if `ip` belongs to a non-public, internal, reserved, metadata, or loopback range.
pub fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_ipv4(v4),
        IpAddr::V6(v6) => is_blocked_ipv6(v6),
    }
}

/// Returns `true` if `ip` is in RFC 2544 (`198.18.0.0/15`), commonly assigned as a virtual
/// Fake-IP address by local TUN proxies (Clash / Mihomo / Surge / Sing-box) on client machines.
pub fn is_tun_fake_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            a == 198 && (18..=19).contains(&b)
        }
        IpAddr::V6(v6) => v6.to_ipv4_mapped().is_some_and(|v4| {
            let [a, b, _, _] = v4.octets();
            a == 198 && (18..=19).contains(&b)
        }),
    }
}

/// Client-side DNS resolution check: blocks loopback, private LAN, link-local/metadata, CGNAT,
/// and reserved ranges while permitting RFC 2544 TUN Fake-IP (`198.18.0.0/15`) returned by
/// local TUN proxies for allowlisted domain names.
pub fn is_blocked_client_resolved_ip(ip: IpAddr) -> bool {
    is_blocked_ip(ip) && !is_tun_fake_ip(ip)
}

fn is_blocked_ipv4(ip: Ipv4Addr) -> bool {
    if ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
    {
        return true;
    }
    let [a, b, c, _] = ip.octets();
    // 0.0.0.0/8 ("this network")
    if a == 0 {
        return true;
    }
    // 100.64.0.0/10 (RFC 6598 CGNAT / NetBird / Tailscale)
    if a == 100 && (64..=127).contains(&b) {
        return true;
    }
    // 192.0.0.0/24 (IETF protocol assignments)
    if a == 192 && b == 0 && c == 0 {
        return true;
    }
    // 198.18.0.0/15 (benchmarking)
    if a == 198 && (18..=19).contains(&b) {
        return true;
    }
    // 240.0.0.0/4 (reserved for future use, includes broadcast 255.255.255.255)
    if a >= 240 {
        return true;
    }
    false
}

fn is_blocked_ipv6(ip: Ipv6Addr) -> bool {
    // Unwrap IPv4-mapped IPv6 addresses (::ffff:0:0/96) and enforce full IPv4 rules.
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_blocked_ipv4(v4);
    }
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return true;
    }
    let segments = ip.segments();
    // fc00::/7 (Unique Local Addresses)
    if (segments[0] & 0xfe00) == 0xfc00 {
        return true;
    }
    // fe80::/10 (Link-Local)
    if (segments[0] & 0xffc0) == 0xfe80 {
        return true;
    }
    // fec0::/10 (Deprecated Site-Local)
    if (segments[0] & 0xffc0) == 0xfec0 {
        return true;
    }
    // 2001:db8::/32 (Documentation)
    if segments[0] == 0x2001 && segments[1] == 0x0db8 {
        return true;
    }
    // 100::/64 (Discard-Only)
    if segments[0] == 0x0100 && segments[1] == 0 && segments[2] == 0 && segments[3] == 0 {
        return true;
    }
    // 64:ff9b::/96 (Well-known NAT64 prefix — unwrap embedded IPv4)
    if segments[0] == 0x0064
        && segments[1] == 0xff9b
        && segments[2] == 0
        && segments[3] == 0
        && segments[4] == 0
        && segments[5] == 0
    {
        let v4 = Ipv4Addr::new(
            (segments[6] >> 8) as u8,
            (segments[6] & 0xff) as u8,
            (segments[7] >> 8) as u8,
            (segments[7] & 0xff) as u8,
        );
        return is_blocked_ipv4(v4);
    }
    // 64:ff9b:1::/48 (Local-Use NAT64)
    if segments[0] == 0x0064 && segments[1] == 0xff9b && segments[2] == 0x0001 {
        return true;
    }
    // ::/96 (Unspecified, loopback, and deprecated IPv4-compatible IPv6)
    if segments[..6] == [0; 6] {
        return true;
    }
    false
}

/// Resolve the upstream URL host via `tokio::net::lookup_host`, validate every resolved IP against
/// SSRF restrictions, and return pinned `SocketAddr`s so the dialer connects directly to the
/// validated IP without performing a second DNS lookup (defeating DNS rebinding).
pub async fn resolve_and_validate_public_addrs(
    url: &reqwest::Url,
    allow_insecure_http: bool,
) -> TransportResult<Vec<SocketAddr>> {
    validate_scheme(url, allow_insecure_http)?;
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err(TransportError::new(
            TransportErrorCode::HttpsUrlHostMissing,
            "upstream URL must not contain credentials or fragment",
        ));
    }
    let raw_host = url.host_str().ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::HttpsUrlHostMissing,
            "upstream URL is missing host",
        )
    })?;
    let host = raw_host.trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() {
        return Err(TransportError::new(
            TransportErrorCode::HttpsUrlHostMissing,
            "upstream URL host is empty",
        ));
    }
    let port = url.port_or_known_default().ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::TcpTargetPortMissing,
            "upstream URL is missing port",
        )
    })?;

    resolve_and_validate_public_host_port(host, port).await
}

/// Resolve a raw `(host, port)` target via `tokio::net::lookup_host`, validate every resolved IP
/// against SSRF restrictions, and return pinned `SocketAddr`s so callers connect directly to
/// validated IPs without performing a second DNS lookup (defeating DNS rebinding).
pub async fn resolve_and_validate_public_host_port(
    raw_host: &str,
    port: u16,
) -> TransportResult<Vec<SocketAddr>> {
    resolve_and_validate_host_port(raw_host, port, is_blocked_ip).await
}

/// Client-side equivalent of `resolve_and_validate_public_host_port`.
///
/// Raw IP literals still enforce full `is_blocked_ip`, while DNS-resolved hostnames permit
/// RFC 2544 TUN Fake-IP (`198.18.0.0/15`) returned by local TUN proxies on client machines.
pub async fn resolve_and_validate_client_host_port(
    raw_host: &str,
    port: u16,
) -> TransportResult<Vec<SocketAddr>> {
    resolve_and_validate_host_port(raw_host, port, is_blocked_client_resolved_ip).await
}

async fn resolve_and_validate_host_port(
    raw_host: &str,
    port: u16,
    is_blocked_resolved: fn(IpAddr) -> bool,
) -> TransportResult<Vec<SocketAddr>> {
    let host = raw_host.trim().trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() {
        return Err(TransportError::new(
            TransportErrorCode::HttpsUrlHostMissing,
            "upstream host is empty",
        ));
    }
    if port == 0 {
        return Err(TransportError::new(
            TransportErrorCode::TcpTargetPortMissing,
            "upstream port is missing",
        ));
    }

    if let Ok(ip) = host.parse::<IpAddr>() {
        if is_blocked_ip(ip) {
            return Err(TransportError::new(
                TransportErrorCode::UpstreamSsrfAddressBlocked,
                format!("upstream address '{ip}' is blocked by SSRF policy"),
            ));
        }
        return Ok(vec![SocketAddr::new(ip, port)]);
    }

    let resolved: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|error| {
            TransportError::io(
                TransportErrorCode::TcpConnectFailed,
                format!("resolve upstream host {host}:{port}"),
                error,
            )
        })?
        .collect();
    if resolved.is_empty() {
        return Err(TransportError::new(
            TransportErrorCode::TcpConnectFailed,
            format!("upstream host {host}:{port} resolved to no addresses"),
        ));
    }
    for addr in &resolved {
        if is_blocked_resolved(addr.ip()) {
            return Err(TransportError::new(
                TransportErrorCode::UpstreamSsrfAddressBlocked,
                format!(
                    "upstream host '{host}' resolved to blocked address '{}'",
                    addr.ip()
                ),
            ));
        }
    }
    Ok(resolved)
}

/// Dial TCP directly to pre-validated `SocketAddr`s with a timeout, preventing DNS rebinding.
pub async fn connect_validated_tcp(
    addrs: &[SocketAddr],
    timeout: Duration,
) -> TransportResult<TcpStream> {
    if addrs.is_empty() {
        return Err(TransportError::new(
            TransportErrorCode::TcpConnectFailed,
            "no validated upstream addresses available to connect",
        ));
    }
    let mut stream = tokio::time::timeout(timeout, TcpStream::connect(addrs))
        .await
        .map_err(|error| {
            TransportError::with_source(
                TransportErrorCode::TcpConnectTimedOut,
                format!("connect validated TCP target within {timeout:?}"),
                error,
            )
        })?
        .map_err(|error| {
            TransportError::io(
                TransportErrorCode::TcpConnectFailed,
                "connect validated TCP target",
                error,
            )
        })?;
    stream.flush().await.map_err(|error| {
        TransportError::io(
            TransportErrorCode::TcpInitialFlushFailed,
            "flush validated TCP target",
            error,
        )
    })?;
    Ok(stream)
}

/// Reject HTTP 3xx redirect responses when redirect following is blocked by SSRF policy.
pub fn check_redirect_blocked(status: u16) -> TransportResult<()> {
    if (300..400).contains(&status) {
        return Err(TransportError::new(
            TransportErrorCode::UpstreamRedirectBlocked,
            format!("upstream redirect response HTTP {status} is blocked by SSRF policy"),
        ));
    }
    Ok(())
}
