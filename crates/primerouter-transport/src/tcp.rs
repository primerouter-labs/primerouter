//! TCP listener/address helpers.

use std::net::{SocketAddr, SocketAddrV4};

#[derive(Debug)]
pub struct BoundTcpListener<L> {
    pub listener: L,
    pub requested_addr: SocketAddr,
    pub bound_addr: SocketAddr,
    pub fallback_used: bool,
}

pub fn fallback_bind_candidates(bind_addr: SocketAddr, fallback_count: usize) -> Vec<SocketAddr> {
    let base_port = bind_addr.port();
    if base_port == 0 {
        return vec![bind_addr];
    }

    let mut ports = Vec::with_capacity(fallback_count + 1);
    ports.push(base_port);

    let mut next_port = base_port;
    while ports.len() < fallback_count + 1 {
        if let Some(port) = next_port.checked_add(1) {
            ports.push(port);
            next_port = port;
        } else {
            break;
        }
    }

    let mut previous_port = base_port.saturating_sub(1);
    while ports.len() < fallback_count + 1 {
        if previous_port == 0 {
            break;
        }
        ports.push(previous_port);
        previous_port = previous_port.saturating_sub(1);
    }

    // A whole nearby range can be reserved. Keep the OS-selected port local.
    if fallback_count > 0 && bind_addr.ip().is_loopback() {
        ports.push(0);
    }

    ports
        .into_iter()
        .map(|port| SocketAddr::new(bind_addr.ip(), port))
        .collect()
}

pub fn connect_addr_for_bound_addr(addr: SocketAddr) -> String {
    if addr.ip().is_unspecified() {
        SocketAddr::V4(SocketAddrV4::new(
            std::net::Ipv4Addr::LOCALHOST,
            addr.port(),
        ))
        .to_string()
    } else {
        addr.to_string()
    }
}

pub fn bind_std_tcp_listener_with_fallback(
    bind_addr: SocketAddr,
    fallback_count: usize,
    context: &str,
) -> std::io::Result<BoundTcpListener<std::net::TcpListener>> {
    let candidates = fallback_bind_candidates(bind_addr, fallback_count);
    let mut bind_errors = Vec::new();
    let mut last_error_kind = std::io::ErrorKind::AddrInUse;

    for candidate in candidates {
        match std::net::TcpListener::bind(candidate) {
            Ok(listener) => {
                let bound_addr = listener.local_addr()?;
                return Ok(BoundTcpListener {
                    listener,
                    requested_addr: bind_addr,
                    bound_addr,
                    fallback_used: candidate != bind_addr,
                });
            }
            Err(error) if port_is_unavailable(&error) => {
                last_error_kind = error.kind();
                bind_errors.push(format!("{candidate}: {error}"));
            }
            Err(error) => return Err(error),
        }
    }

    Err(bind_unavailable_error(
        context,
        bind_addr,
        last_error_kind,
        bind_errors,
    ))
}

pub async fn bind_tokio_tcp_listener_with_fallback(
    bind_addr: SocketAddr,
    fallback_count: usize,
    context: &str,
) -> std::io::Result<BoundTcpListener<tokio::net::TcpListener>> {
    let candidates = fallback_bind_candidates(bind_addr, fallback_count);
    let mut bind_errors = Vec::new();
    let mut last_error_kind = std::io::ErrorKind::AddrInUse;

    for candidate in candidates {
        match tokio::net::TcpListener::bind(candidate).await {
            Ok(listener) => {
                let bound_addr = listener.local_addr()?;
                return Ok(BoundTcpListener {
                    listener,
                    requested_addr: bind_addr,
                    bound_addr,
                    fallback_used: candidate != bind_addr,
                });
            }
            Err(error) if port_is_unavailable(&error) => {
                last_error_kind = error.kind();
                bind_errors.push(format!("{candidate}: {error}"));
            }
            Err(error) => return Err(error),
        }
    }

    Err(bind_unavailable_error(
        context,
        bind_addr,
        last_error_kind,
        bind_errors,
    ))
}

fn port_is_unavailable(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::AddrInUse
        || (cfg!(windows) && error.raw_os_error() == Some(10013))
}

fn bind_unavailable_error(
    context: &str,
    bind_addr: SocketAddr,
    kind: std::io::ErrorKind,
    bind_errors: Vec<String>,
) -> std::io::Error {
    std::io::Error::new(
        kind,
        format!(
            "{context} could not bind {bind_addr} or any fallback address: {}",
            bind_errors.join("; ")
        ),
    )
}
