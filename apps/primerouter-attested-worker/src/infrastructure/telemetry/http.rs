//! Exporter-only transport: no proxy/redirect escape from a provisioned private endpoint.
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use std::{net::IpAddr, sync::Arc, time::Duration};
use telemetry_http_client as reqwest;

pub(super) fn private_only() -> bool {
    super::env_non_empty("PRIMEROUTER_TELEMETRY_PRIVATE_ONLY").as_deref() == Some("true")
}
fn private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            ip.is_private() || (ip.octets()[0] == 100 && (64..=127).contains(&ip.octets()[1]))
        }
        IpAddr::V6(ip) => (ip.segments()[0] & 0xfe00) == 0xfc00,
    }
}
pub(super) fn endpoint_allowed(endpoint: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(endpoint) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    host.parse::<IpAddr>()
        .map(|ip| !private_only() || private_ip(ip))
        .unwrap_or(true)
}
struct PrivateDns;
impl Resolve for PrivateDns {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let name = name.as_str().to_owned();
            let addresses = tokio::task::spawn_blocking(move || {
                use std::net::ToSocketAddrs;
                (name.as_str(), 0)
                    .to_socket_addrs()
                    .map(|v| v.collect::<Vec<_>>())
            })
            .await??;
            if addresses.is_empty() || addresses.iter().any(|v| !private_ip(v.ip())) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "private telemetry DNS required",
                )
                .into());
            }
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}
pub(super) fn client() -> Result<reqwest::blocking::Client, reqwest::Error> {
    let mut builder = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .connect_timeout(Duration::from_secs(3));
    if private_only() {
        builder = builder.dns_resolver(Arc::new(PrivateDns));
    }
    builder.build()
}

#[derive(Debug, Clone)]
pub(super) struct ExportClient {
    pub inner: reqwest::blocking::Client,
    pub health: Arc<super::health::Health>,
}
#[async_trait::async_trait]
impl opentelemetry_http::HttpClient for ExportClient {
    async fn send_bytes(
        &self,
        request: opentelemetry_http::Request<opentelemetry_http::Bytes>,
    ) -> Result<
        opentelemetry_http::Response<opentelemetry_http::Bytes>,
        opentelemetry_http::HttpError,
    > {
        let signal = if request.uri().path().ends_with("/logs") {
            1
        } else if request.uri().path().ends_with("/metrics") {
            2
        } else {
            0
        };
        let mut response = self.inner.execute(request.try_into()?)?;
        if matches!(response.status().as_u16(), 401 | 403) {
            self.health.failure(signal, 6);
        }
        let status = response.status();
        let headers = std::mem::take(response.headers_mut());
        let bytes = response.bytes()?;
        let mut output = opentelemetry_http::Response::builder()
            .status(status)
            .body(bytes.into())?;
        *output.headers_mut() = headers;
        Ok(output)
    }
}
