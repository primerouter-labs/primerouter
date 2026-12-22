pub(crate) use primerouter_transport::proxy::ProxyStream;
use primerouter_transport::proxy::{self, ProxyEndpoint, ProxyProtocol};
use primerouter_trust::{PartnerProxyConfig, PartnerProxyProtocol};
use std::io;
use std::time::Duration;

pub(crate) async fn connect_proxy_endpoint(
    proxy: &PartnerProxyConfig,
    timeout: Duration,
    allow_private_proxy: bool,
) -> io::Result<(ProxyStream, u64)> {
    proxy::connect_proxy_endpoint_with_policy(
        &transport_endpoint(proxy)?,
        timeout,
        allow_private_proxy,
    )
    .await
}

pub(crate) async fn connect_proxy_over_stream(
    proxy: &PartnerProxyConfig,
    target_host: &str,
    target_port: u16,
    stream: ProxyStream,
    timeout: Duration,
) -> io::Result<ProxyStream> {
    proxy::connect_proxy_over_stream(
        &transport_endpoint(proxy)?,
        target_host,
        target_port,
        stream,
        timeout,
    )
    .await
}

fn transport_endpoint(proxy: &PartnerProxyConfig) -> io::Result<ProxyEndpoint> {
    if proxy.proxy_id.trim().is_empty()
        || proxy.display_name.trim().is_empty()
        || proxy.host.trim().is_empty()
        || proxy.port == 0
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "proxy id, display name, host, and port are required",
        ));
    }
    Ok(ProxyEndpoint {
        protocol: match proxy.protocol {
            PartnerProxyProtocol::Http => ProxyProtocol::Http,
            PartnerProxyProtocol::Https => ProxyProtocol::Https,
            PartnerProxyProtocol::Socks5 => ProxyProtocol::Socks5,
            PartnerProxyProtocol::Socks5h => ProxyProtocol::Socks5h,
        },
        host: proxy.host.clone(),
        port: proxy.port,
        username: proxy.username.clone(),
        password: proxy.password.clone(),
    })
}
