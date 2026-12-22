use crate::ports::public_protocol::{ClientPublicProtocolCache, ClientPublicProtocolSource};
use primerouter_public_api::{
    MAX_PUBLIC_CONTRACT_BYTES, PublicProtocolContract, baseline_public_contract,
    verify_public_protocol_release,
};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct Snapshot {
    revision: u64,
    contract: Arc<PublicProtocolContract>,
}

pub(crate) struct CachedPublicProtocol {
    relay: String,
    cache: Arc<dyn ClientPublicProtocolCache + Send + Sync>,
    active: RwLock<Snapshot>,
    refresh: Mutex<()>,
}

impl CachedPublicProtocol {
    pub(crate) fn new(
        relay: String,
        cache: Arc<dyn ClientPublicProtocolCache + Send + Sync>,
    ) -> Self {
        let value = Self {
            relay: relay.trim_end_matches('/').into(),
            cache,
            active: RwLock::new(Snapshot {
                revision: 0,
                contract: baseline_public_contract(),
            }),
            refresh: Mutex::new(()),
        };
        if let Ok(Some(envelope)) = value.cache.load_public_protocol(&value.relay)
            && let Ok((release, contract)) = verify_public_protocol_release(&envelope)
        {
            *value
                .active
                .write()
                .unwrap_or_else(|error| error.into_inner()) = Snapshot {
                revision: release.revision,
                contract,
            };
        }
        value
    }

    pub(crate) fn start_background(self: &Arc<Self>) -> std::io::Result<()> {
        let weak = Arc::downgrade(self);
        std::thread::Builder::new().name("public-protocol-refresh".into()).spawn(move || {
            let mut next = std::time::Instant::now();
            loop {
                let Some(value) = weak.upgrade() else { break };
                if std::time::Instant::now() >= next {
                    if let Err(error) = value.refresh() {
                        tracing::warn!(%error, "Public protocol refresh rejected; retaining previous contract");
                    }
                    next = std::time::Instant::now() + Duration::from_secs(300);
                }
                drop(value);
                std::thread::sleep(Duration::from_secs(1));
            }
        })?;
        Ok(())
    }

    fn refresh(&self) -> Result<(), String> {
        let Ok(_guard) = self.refresh.try_lock() else {
            return Ok(());
        };
        let active = self
            .active
            .read()
            .unwrap_or_else(|error| error.into_inner());
        let etag = if active.revision == 0 {
            String::new()
        } else {
            format!("\"{}-{}\"", active.revision, active.contract.hash())
        };
        drop(active);
        let Some(bytes) = primerouter_transport::http::relay_client::get_conditional_public_json(
            &format!("{}/client/public-protocol-schemas/active", self.relay),
            &etag,
            Some((MAX_PUBLIC_CONTRACT_BYTES * 2) as u64),
        )
        .map_err(|error| error.to_string())?
        else {
            return Ok(());
        };
        let text = String::from_utf8(bytes).map_err(|_| "invalid public contract encoding")?;
        let (release, contract) = verify_public_protocol_release(&text)?;
        let current = self
            .active
            .read()
            .unwrap_or_else(|error| error.into_inner());
        if release.revision == current.revision && contract.hash() == current.contract.hash() {
            return Ok(());
        }
        drop(current);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        self.cache
            .save_public_protocol(&self.relay, &text, now)
            .map_err(|_| "persist public protocol release")?;
        *self
            .active
            .write()
            .unwrap_or_else(|error| error.into_inner()) = Snapshot {
            revision: release.revision,
            contract,
        };
        Ok(())
    }
}

impl ClientPublicProtocolSource for CachedPublicProtocol {
    fn snapshot(&self) -> Arc<PublicProtocolContract> {
        self.active
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .contract
            .clone()
    }
}
