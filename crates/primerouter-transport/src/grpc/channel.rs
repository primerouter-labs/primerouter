//! Certificate-validated gRPC channels for Client-to-Relay connections.

use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::runtime::Runtime;
use tokio::sync::OnceCell;
use tonic::transport::{Channel, ClientTlsConfig, Endpoint};

const MAX_CHANNELS: usize = 16;
type ChannelSlot = (u64, Arc<OnceCell<Channel>>);
type Channels = Mutex<VecDeque<(String, ChannelSlot)>>;

pub struct TrackedChannel {
    pub channel: Channel,
    pub generation: u64,
}

struct ChannelConnectTask<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for ChannelConnectTask<T> {
    fn drop(&mut self) {
        // A timed-out caller must release an unfinished OnceCell initializer. The
        // already-established Channel owns its driver independently of this task.
        self.0.abort();
    }
}

fn channels() -> &'static Channels {
    static CHANNELS: OnceLock<Channels> = OnceLock::new();
    CHANNELS.get_or_init(Mutex::default)
}

/// Retire only the connection generation observed to be unresponsive. Other
/// concurrent recoveries cannot evict a replacement that has already connected.
pub fn retire_unresponsive(target: &str, generation: u64) {
    let mut channels = channels().lock().unwrap_or_else(|error| error.into_inner());
    channels.retain(|(key, slot)| key != target || slot.0 != generation);
}

#[derive(Debug)]
pub enum GrpcChannelError {
    Transport(tonic::transport::Error),
    Runtime(Arc<std::io::Error>),
    Task(tokio::task::JoinError),
}

impl fmt::Display for GrpcChannelError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(error) => error.fmt(formatter),
            Self::Runtime(error) => write!(formatter, "gRPC transport runtime: {error}"),
            Self::Task(error) => write!(formatter, "gRPC transport task: {error}"),
        }
    }
}

impl std::error::Error for GrpcChannelError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Transport(error) => Some(error),
            Self::Runtime(error) => Some(error.as_ref()),
            Self::Task(error) => Some(error),
        }
    }
}

pub fn transport_runtime() -> Result<&'static Runtime, GrpcChannelError> {
    static RUNTIME: OnceLock<Result<Runtime, Arc<std::io::Error>>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("relay-grpc-transport")
                .enable_all()
                .build()
                .map_err(Arc::new)
        })
        .as_ref()
        .map_err(|error| GrpcChannelError::Runtime(error.clone()))
}

fn channel_slot(target: String) -> ChannelSlot {
    static GENERATION: AtomicU64 = AtomicU64::new(1);
    let mut channels = channels().lock().unwrap_or_else(|error| error.into_inner());
    let slot = channels
        .iter()
        .position(|(key, _)| key == &target)
        .and_then(|position| channels.remove(position))
        .map(|(_, slot)| slot)
        .unwrap_or_else(|| {
            (
                GENERATION.fetch_add(1, Ordering::Relaxed),
                Arc::new(OnceCell::new()),
            )
        });
    channels.push_front((target, slot.clone()));
    channels.truncate(MAX_CHANNELS);
    slot
}

pub async fn connect(target: String) -> Result<Channel, GrpcChannelError> {
    connect_tracked(target).await.map(|tracked| tracked.channel)
}

/// Control calls have a separate transport from data RPCs. Retiring a pool slot
/// does not close channels still owned by active business streams.
pub async fn connect_control(target: String) -> Result<TrackedChannel, GrpcChannelError> {
    connect_scoped(target, "control").await
}

pub fn retire_control(target: &str, generation: u64) {
    retire_unresponsive(&format!("control\n{target}"), generation);
}

pub async fn connect_pipe(target: String) -> Result<TrackedChannel, GrpcChannelError> {
    connect_scoped(target, "pipe").await
}

pub fn retire_pipe(target: &str, generation: u64) {
    retire_unresponsive(&format!("pipe\n{target}"), generation);
}

pub async fn connect_tracked(target: String) -> Result<TrackedChannel, GrpcChannelError> {
    connect_scoped(target, "").await
}

async fn connect_scoped(target: String, scope: &str) -> Result<TrackedChannel, GrpcChannelError> {
    let mut endpoint =
        Endpoint::from_shared(target.clone()).map_err(GrpcChannelError::Transport)?;
    if endpoint.uri().scheme_str() == Some("https") {
        // Multiple TLS backends are compiled in; Tonic needs an explicit default.
        let _ = rustls::crypto::ring::default_provider().install_default();
        endpoint = endpoint
            .tls_config(ClientTlsConfig::new().with_webpki_roots())
            .map_err(GrpcChannelError::Transport)?;
    }
    let key = if scope.is_empty() {
        target
    } else {
        format!("{scope}\n{target}")
    };
    let slot = channel_slot(key);
    let generation = slot.0;
    // The channel driver must outlive any one request's Tokio runtime. Credentials and
    // encrypted sessions remain on individual RPCs, never on the pooled transport.
    let mut task = ChannelConnectTask(transport_runtime()?.spawn(async move {
        slot.1
            .get_or_try_init(|| {
                let mut connector =
                    hyper_util::client::legacy::connect::HttpConnector::new_with_resolver(
                        crate::dns::client_resolver().as_ref().clone(),
                    );
                connector.enforce_http(false);
                connector.set_nodelay(true);
                endpoint.connect_with_connector(connector)
            })
            .await
            .cloned()
            .map_err(GrpcChannelError::Transport)
    }));
    (&mut task.0)
        .await
        .map_err(GrpcChannelError::Task)?
        .map(|channel| TrackedChannel {
            channel,
            generation,
        })
}
