//! System-first DNS for Client connections to PrimeRouter public services.

use futures_util::future::BoxFuture;
use hyper_util::client::legacy::connect::dns::Name;
use reqwest::dns::{Addrs, Resolve, Resolving};
use serde::Deserialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex as AsyncMutex, OnceCell};

const SYSTEM_TIMEOUT: Duration = Duration::from_secs(2);
const DOH_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_RESPONSE_BYTES: usize = 64 * 1024;
const MAX_CACHED_HOSTS: usize = 128;

#[derive(Clone)]
pub struct DohEndpoint {
    pub url: String,
    pub bootstrap_addrs: Vec<SocketAddr>,
}

#[derive(Clone)]
pub struct ClientDnsResolver(Arc<ResolverState>);

struct ResolverState {
    endpoints: Vec<DohEndpoint>,
    additional_roots: Vec<reqwest::Certificate>,
    client: OnceCell<reqwest::Client>,
    cache: Mutex<VecDeque<CachedAnswer>>,
    pending: Mutex<HashMap<String, Weak<PendingLookup>>>,
}

type LookupOutcome = Result<Vec<SocketAddr>, (io::ErrorKind, String)>;
type PendingLookup = AsyncMutex<Option<LookupOutcome>>;

struct CachedAnswer {
    host: String,
    addresses: Vec<SocketAddr>,
    expires: Instant,
}

#[derive(Deserialize)]
struct DnsReply {
    #[serde(rename = "Status")]
    status: u32,
    #[serde(rename = "TC", default)]
    truncated: bool,
    #[serde(rename = "Question")]
    question: Vec<DnsQuestion>,
    #[serde(rename = "Answer", default)]
    answers: Vec<DnsRecord>,
}

#[derive(Deserialize)]
struct DnsQuestion {
    name: String,
    #[serde(rename = "type")]
    kind: u16,
}

#[derive(Deserialize)]
struct DnsRecord {
    name: String,
    #[serde(rename = "type")]
    kind: u16,
    #[serde(rename = "TTL")]
    ttl: u32,
    data: String,
}

static CLIENT_RESOLVER: OnceLock<Arc<ClientDnsResolver>> = OnceLock::new();

/// Configure transport once, before opening any Client HTTP or gRPC connection.
pub fn configure_client_resolver(resolver: ClientDnsResolver) -> io::Result<()> {
    CLIENT_RESOLVER.set(Arc::new(resolver)).map_err(|_| {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Client DNS resolver is already initialized",
        )
    })
}

pub fn client_resolver() -> Arc<ClientDnsResolver> {
    CLIENT_RESOLVER
        .get_or_init(|| Arc::new(ClientDnsResolver::default()))
        .clone()
}

impl Default for ClientDnsResolver {
    fn default() -> Self {
        Self::with_doh_endpoints(
            vec![
                DohEndpoint {
                    url: "https://doh.pub/dns-query".into(),
                    bootstrap_addrs: vec![
                        SocketAddr::from(([1, 12, 12, 12], 443)),
                        SocketAddr::from(([120, 53, 53, 53], 443)),
                    ],
                },
                DohEndpoint {
                    url: "https://dns.google/resolve".into(),
                    bootstrap_addrs: vec![
                        SocketAddr::from(([8, 8, 8, 8], 443)),
                        SocketAddr::from(([8, 8, 4, 4], 443)),
                    ],
                },
            ],
            Vec::new(),
        )
    }
}

impl ClientDnsResolver {
    /// Endpoint overrides and additional trust roots are explicit transport configuration.
    pub fn with_doh_endpoints(
        endpoints: Vec<DohEndpoint>,
        additional_roots: Vec<reqwest::Certificate>,
    ) -> Self {
        Self(Arc::new(ResolverState {
            endpoints,
            additional_roots,
            client: OnceCell::new(),
            cache: Mutex::new(VecDeque::new()),
            pending: Mutex::new(HashMap::new()),
        }))
    }

    pub async fn lookup(&self, host: &str) -> io::Result<Vec<SocketAddr>> {
        let resolver = self.clone();
        let host = host.to_string();
        // HTTP's blocking runtime and gRPC's runtime share the same long-lived DNS driver.
        crate::grpc::channel::transport_runtime()
            .map_err(io::Error::other)?
            .spawn(async move { resolver.lookup_inner(&host).await })
            .await
            .map_err(io::Error::other)?
    }

    async fn lookup_inner(&self, host: &str) -> io::Result<Vec<SocketAddr>> {
        let primary =
            match tokio::time::timeout(SYSTEM_TIMEOUT, tokio::net::lookup_host((host, 0))).await {
                Ok(Ok(addresses)) => {
                    let addresses: Vec<_> = addresses.collect();
                    if !addresses.is_empty() {
                        return Ok(addresses);
                    }
                    io::Error::new(io::ErrorKind::NotFound, "system DNS returned no addresses")
                }
                Ok(Err(error)) => error,
                Err(_) => io::Error::new(io::ErrorKind::TimedOut, "system DNS lookup timed out"),
            };
        let host = normalize(host);
        if !managed_public_host(&host) {
            return Err(primary);
        }
        if let Some(addresses) = self.cached(&host) {
            return Ok(addresses);
        }

        let gate = {
            let mut pending = self
                .0
                .pending
                .lock()
                .map_err(|_| io::Error::other("DNS lookup state unavailable"))?;
            pending.retain(|_, gate| gate.strong_count() > 0);
            if let Some(gate) = pending.get(&host).and_then(Weak::upgrade) {
                gate
            } else {
                if pending.len() >= MAX_CACHED_HOSTS {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "too many pending DNS fallback lookups",
                    ));
                }
                let gate = Arc::new(AsyncMutex::new(None));
                pending.insert(host.clone(), Arc::downgrade(&gate));
                gate
            }
        };
        let mut outcome = gate.lock().await;
        if let Some(result) = outcome.as_ref() {
            return result
                .clone()
                .map_err(|(kind, message)| io::Error::new(kind, message));
        }
        if let Some(addresses) = self.cached(&host) {
            return Ok(addresses);
        }

        for endpoint in &self.0.endpoints {
            let (ipv4, ipv6) = tokio::join!(
                self.query(endpoint, &host, 1),
                self.query(endpoint, &host, 28),
            );
            let mut addresses = Vec::new();
            let mut ttl = u32::MAX;
            for (ips, answer_ttl) in [ipv4, ipv6].into_iter().flatten() {
                if ips.is_empty() {
                    continue;
                }
                ttl = ttl.min(answer_ttl);
                addresses.extend(ips.into_iter().map(|ip| SocketAddr::new(ip, 0)));
            }
            addresses.sort_unstable();
            addresses.dedup();
            if addresses.is_empty() {
                continue;
            }
            if ttl > 0 {
                let mut cache = self
                    .0
                    .cache
                    .lock()
                    .map_err(|_| io::Error::other("DNS cache unavailable"))?;
                cache.retain(|entry| entry.expires > Instant::now() && entry.host != host);
                while cache.len() >= MAX_CACHED_HOSTS {
                    cache.pop_front();
                }
                cache.push_back(CachedAnswer {
                    host: host.clone(),
                    addresses: addresses.clone(),
                    expires: Instant::now() + Duration::from_secs(u64::from(ttl.min(300))),
                });
            }
            tracing::info!(host = %host, endpoint = %endpoint.url, "DNS fallback resolved host");
            *outcome = Some(Ok(addresses.clone()));
            return Ok(addresses);
        }
        let error = io::Error::new(
            primary.kind(),
            format!(
                "system DNS failed for {host}; Tencent/Google DoH returned no usable address: {primary}"
            ),
        );
        *outcome = Some(Err((error.kind(), error.to_string())));
        Err(error)
    }

    fn cached(&self, host: &str) -> Option<Vec<SocketAddr>> {
        self.0
            .cache
            .lock()
            .ok()?
            .iter()
            .find(|entry| entry.host == host && entry.expires > Instant::now())
            .map(|entry| entry.addresses.clone())
    }

    async fn query(
        &self,
        endpoint: &DohEndpoint,
        host: &str,
        kind: u16,
    ) -> io::Result<(Vec<IpAddr>, u32)> {
        tokio::time::timeout(DOH_TIMEOUT, async {
            let client = self
                .0
                .client
                .get_or_try_init(|| async {
                    let mut builder = reqwest::Client::builder()
                        .redirect(reqwest::redirect::Policy::none())
                        .retry(reqwest::retry::never())
                        .timeout(DOH_TIMEOUT);
                    for endpoint in &self.0.endpoints {
                        let url = reqwest::Url::parse(&endpoint.url).map_err(io::Error::other)?;
                        if url.scheme() != "https"
                            || !url.username().is_empty()
                            || url.password().is_some()
                        {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidInput,
                                "DoH endpoint requires HTTPS without credentials",
                            ));
                        }
                        let name = url
                            .host_str()
                            .ok_or_else(|| io::Error::other("DoH endpoint has no host"))?;
                        if endpoint.bootstrap_addrs.is_empty() {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidInput,
                                "DoH endpoint requires bootstrap addresses",
                            ));
                        }
                        builder = builder.resolve_to_addrs(name, &endpoint.bootstrap_addrs);
                    }
                    for certificate in &self.0.additional_roots {
                        builder = builder.add_root_certificate(certificate.clone());
                    }
                    builder.build().map_err(io::Error::other)
                })
                .await?;
            // This client has no fallback resolver, no business headers and no redirects.
            // Configured environment proxies and TUN routing remain in effect.
            let mut response = client
                .get(&endpoint.url)
                .query(&[("name", host), ("type", &kind.to_string())])
                .header(reqwest::header::ACCEPT, "application/dns-json")
                .send()
                .await
                .map_err(io::Error::other)?
                .error_for_status()
                .map_err(io::Error::other)?;
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(io::Error::other)? {
                if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "DoH response exceeds limit",
                    ));
                }
                bytes.extend_from_slice(&chunk);
            }
            let reply: DnsReply = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
            reply.addresses(host, kind)
        })
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "DoH lookup timed out"))?
    }
}

impl DnsReply {
    fn addresses(self, host: &str, kind: u16) -> io::Result<(Vec<IpAddr>, u32)> {
        if self.status != 0
            || self.truncated
            || !self
                .question
                .iter()
                .any(|question| normalize(&question.name) == host && question.kind == kind)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "DoH reply does not answer the requested name and type",
            ));
        }
        let mut names = HashSet::from([host.to_string()]);
        let mut ttl = u32::MAX;
        for _ in 0..16 {
            let mut changed = false;
            for record in &self.answers {
                if record.kind == 5 && names.contains(&normalize(&record.name)) {
                    ttl = ttl.min(record.ttl);
                    changed |= names.insert(normalize(&record.data));
                }
            }
            if !changed {
                break;
            }
        }
        let mut addresses = Vec::new();
        for record in self.answers {
            if record.kind != kind || !names.contains(&normalize(&record.name)) {
                continue;
            }
            let Ok(ip) = record.data.parse::<IpAddr>() else {
                continue;
            };
            if (kind == 1 && ip.is_ipv4()) || (kind == 28 && ip.is_ipv6()) {
                addresses.push(ip);
                ttl = ttl.min(record.ttl);
            }
        }
        Ok((addresses, ttl))
    }
}

fn normalize(host: &str) -> String {
    host.trim_end_matches('.').to_ascii_lowercase()
}

fn managed_public_host(host: &str) -> bool {
    ["primerouter.com", "verarouter.com"].iter().any(|root| {
        host == *root
            || host
                .strip_suffix(root)
                .is_some_and(|prefix| prefix.ends_with('.'))
    })
}

impl Resolve for ClientDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> Resolving {
        let resolver = self.clone();
        Box::pin(async move {
            let addresses = resolver.lookup(name.as_str()).await?;
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

impl tower_service::Service<Name> for ClientDnsResolver {
    type Response = std::vec::IntoIter<SocketAddr>;
    type Error = io::Error;
    type Future = BoxFuture<'static, io::Result<Self::Response>>;
    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn call(&mut self, name: Name) -> Self::Future {
        let resolver = self.clone();
        Box::pin(async move { resolver.lookup(name.as_str()).await.map(Vec::into_iter) })
    }
}
