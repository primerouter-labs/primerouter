use primerouter_core::account::ClientProduct;
use primerouter_core::client_content::{
    ClientContentDocument, ClientContentEnvelope, ClientNotice, ClientNoticeContentFormat, Locale,
};
use sha2::{Digest, Sha256};
use std::{
    io,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub trait ClientContentCache: Send + Sync {
    fn read_content(&self, key: &str, owner: Option<&str>) -> io::Result<Option<String>>;
    fn write_content(&self, key: &str, owner: Option<&str>, value: &str) -> io::Result<()>;
}
pub struct ClientContentRuntime {
    relay: String,
    product: ClientProduct,
    cache: Arc<dyn ClientContentCache>,
    active: RwLock<(u64, String, ClientContentDocument)>,
    refresh: Mutex<()>,
    notices_refresh: Mutex<()>,
}
#[derive(serde::Serialize, serde::Deserialize)]
struct NoticeCache {
    fetched_at: u64,
    items: Vec<ClientNotice>,
}

impl ClientContentRuntime {
    pub fn new(relay: &str, product: ClientProduct, cache: Arc<dyn ClientContentCache>) -> Arc<Self> {
        let runtime = Arc::new(Self {
            relay: relay.trim_end_matches('/').into(),
            product,
            cache,
            active: RwLock::new((0, String::new(), ClientContentDocument::default())),
            refresh: Mutex::new(()),
            notices_refresh: Mutex::new(()),
        });
        if let Ok(Some(value)) = runtime.cache.read_content(&runtime.public_key(), None) {
            if let Ok((envelope, doc)) = Self::decode(&value) {
                *runtime.active.write().unwrap_or_else(|e| e.into_inner()) =
                    (envelope.revision, envelope.payload_sha256, doc);
            }
        }
        runtime
    }
    fn public_key(&self) -> String {
        format!("content:{}", self.relay)
    }
    fn decode(value: &str) -> io::Result<(ClientContentEnvelope, ClientContentDocument)> {
        if value.len() > 131072 {
            return Err(io::Error::other("content release too large"));
        }
        let envelope: ClientContentEnvelope =
            serde_json::from_str(value).map_err(io::Error::other)?;
        if envelope.payload_json.len() > 65536
            || format!("{:x}", Sha256::digest(&envelope.payload_json)) != envelope.payload_sha256
        {
            return Err(io::Error::other("invalid content digest"));
        }
        let doc: ClientContentDocument =
            serde_json::from_str(&envelope.payload_json).map_err(io::Error::other)?;
        doc.validate().map_err(io::Error::other)?;
        for link in &doc.links {
            let url = url::Url::parse(&link.url).map_err(io::Error::other)?;
            if url.scheme() != "https"
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
            {
                return Err(io::Error::other("invalid content link URL"));
            }
        }
        Ok((envelope, doc))
    }
    pub fn snapshot(&self) -> ClientContentDocument {
        self.active
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .2
            .for_product(self.product)
    }
    pub fn refresh(&self) -> io::Result<()> {
        let Ok(_guard) = self.refresh.try_lock() else {
            return Ok(());
        };
        let active = self.active.read().unwrap_or_else(|e| e.into_inner());
        let etag = format!("\"{}-{}\"", active.0, active.1);
        drop(active);
        let Some(body) = super::relay_client::get_conditional_public_json(
            &format!("{}/client/content/active", self.relay),
            &etag,
            Some(131072),
        )
        .map_err(io::Error::other)?
        else {
            return Ok(());
        };
        let text = String::from_utf8(body).map_err(io::Error::other)?;
        let (envelope, doc) = Self::decode(&text)?;
        let current = self.active.read().unwrap_or_else(|e| e.into_inner());
        if envelope.revision == current.0 && envelope.payload_sha256 == current.1 {
            return Ok(());
        }
        drop(current);
        self.cache.write_content(&self.public_key(), None, &text)?;
        *self.active.write().unwrap_or_else(|e| e.into_inner()) =
            (envelope.revision, envelope.payload_sha256, doc);
        Ok(())
    }
    pub fn start(self: &Arc<Self>) -> io::Result<()> {
        let weak = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("client-content-sync".into())
            .spawn(move || {
                let mut next = std::time::Instant::now();
                loop {
                    let Some(runtime) = weak.upgrade() else { break };
                    if std::time::Instant::now() >= next {
                        if runtime.refresh().is_err() {
                            tracing::warn!("Client content refresh failed; retaining validated cache");
                        }
                        next = std::time::Instant::now() + Duration::from_secs(300);
                    }
                    drop(runtime);
                    std::thread::sleep(Duration::from_secs(1));
                }
            })?;
        Ok(())
    }
    pub fn notices(
        &self,
        owner: &str,
        api_key: &str,
        locale: &str,
        partner: bool,
    ) -> Vec<ClientNotice> {
        if self.snapshot().announcements.is_empty() {
            return vec![];
        }
        let locale = Locale::parse(locale).unwrap_or(Locale::En).as_str();
        let key = serde_json::to_string(&(
            "notices",
            &self.relay,
            self.product.wire_name(),
            owner,
            locale,
        ))
        .unwrap_or_default();
        let cached = self
            .cache
            .read_content(&key, Some(owner))
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<NoticeCache>(&s).ok());
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let mut items = cached.as_ref().map(|c| c.items.clone()).unwrap_or_default();
        if cached
            .as_ref()
            .is_none_or(|c| now.saturating_sub(c.fetched_at) > 300000)
        {
            if let Ok(_guard) = self.notices_refresh.try_lock() {
                let url = format!(
                    "{}/client/content/announcements?product={}&locale={}",
                    self.relay,
                    self.product.wire_name(),
                    locale
                );
                let response = if partner {
                    super::relay_client::get_json_with_key_header(
                        reqwest::header::HeaderName::from_static("partner-api-key"),
                        api_key,
                        &url,
                    )
                } else {
                    super::relay_client::get_json_with_user_api_key(api_key, &url)
                };
                if let Ok(bytes) = response {
                    if bytes.len() <= 262144 {
                        if let Ok(next) = super::relay_client::decode_api_response::<
                            Vec<ClientNotice>,
                        >(&bytes, "client announcements")
                        {
                            if next.len() <= 12
                                && next.iter().all(|n| {
                                    n.parsed_content_format()
                                        == Some(ClientNoticeContentFormat::PlainText)
                                        && n.content.len() <= 32768
                                })
                            {
                                let cache = NoticeCache {
                                    fetched_at: now,
                                    items: next.clone(),
                                };
                                if let Ok(value) = serde_json::to_string(&cache) {
                                    if self.cache.write_content(&key, Some(owner), &value).is_ok() {
                                        items = next;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let references = self.snapshot().announcements;
        let parse = |value: &str| {
            chrono::DateTime::parse_from_rfc3339(value)
                .ok()
                .map(|d| d.timestamp_millis())
        };
        items.retain(|n| {
            references.iter().any(|r| r.id == n.id)
                && n.starts_at
                    .as_deref()
                    .is_none_or(|s| parse(s).is_some_and(|t| t <= now as i64))
                && n.ends_at
                    .as_deref()
                    .is_none_or(|s| parse(s).is_some_and(|t| t > now as i64))
        });
        items
    }
}
