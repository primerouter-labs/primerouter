use primerouter_transport::tcp::{
    bind_tokio_tcp_listener_with_fallback, connect_addr_for_bound_addr,
};
use std::net::SocketAddr;

const FALLBACK_PORT_COUNT: usize = 5;

pub async fn bind_partner_web_listener(
    bind_addr: SocketAddr,
) -> std::io::Result<(tokio::net::TcpListener, SocketAddr)> {
    let bound =
        bind_tokio_tcp_listener_with_fallback(bind_addr, FALLBACK_PORT_COUNT, "partner web")
            .await?;
    if bound.fallback_used {
        tracing::info!(
            requested_port = bound.requested_addr.port(),
            bound_port = bound.bound_addr.port(),
            "PrimeRouter partner web port is unavailable; using fallback port"
        );
    }
    Ok((bound.listener, bound.bound_addr))
}

pub fn browser_url_for_addr(addr: SocketAddr) -> String {
    format!("http://{}", connect_addr_for_bound_addr(addr))
}
