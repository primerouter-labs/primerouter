mod delay;
mod managed;
mod probe;
mod source;
pub(crate) mod supervisor;

use crate::domain::mihomo::{
    Error, NodeDelayResult, NodeProbeResult, NodeProbeStatus, Proxy, Result, Snapshot,
};
use crate::ports::MihomoAccess;
use async_trait::async_trait;
use primerouter_partner_client::bootstrap::{DesktopProxyRuntime, PartnerProxyNodeConnectSample};
use primerouter_trust::PartnerProxyConfig;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone)]
pub(crate) struct LocalMihomo {
    sender: Sender<Message>,
    probes: Arc<tokio::sync::Semaphore>,
    probe_results: Arc<Mutex<BTreeMap<String, NodeProbeResult>>>,
    delay_results: Arc<Mutex<BTreeMap<String, NodeDelayResult>>>,
}

enum Message {
    Load(Option<String>, Sender<Result<Snapshot>>),
    Import(Vec<String>, Sender<Result<Vec<Proxy>>>),
    ProbePlan(String, Sender<Result<probe::ProbePlan>>),
    DelayPlan(String, Sender<Result<delay::DelayPlan>>),
    IsManaged(PartnerProxyConfig, Sender<Result<bool>>),
    ProxyProbePlan(PartnerProxyConfig, Sender<Result<Option<probe::ProbePlan>>>),
    Ensure(PartnerProxyConfig, Sender<Result<()>>),
    Reconcile(Vec<PartnerProxyConfig>, Sender<Result<()>>),
    Stop(Sender<Result<()>>),
}

impl LocalMihomo {
    pub fn new(root: PathBuf) -> Result<Self> {
        let (sender, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .name("partner-mihomo".into())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                let mut core = managed::Managed::new(root);
                loop {
                    let idle = core.as_ref().is_ok_and(managed::Managed::is_idle);
                    let timeout = if idle {
                        Duration::from_secs(30)
                    } else {
                        Duration::from_secs(1)
                    };
                    let message = match receiver.recv_timeout(timeout) {
                        Ok(message) => message,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if let Ok(core) = &mut core
                                && !core.is_idle()
                            {
                                runtime.block_on(core.tick());
                            }
                            continue;
                        }
                        Err(_) => break,
                    };
                    match message {
                        Message::Load(path, reply) => {
                            let result = match &mut core {
                                Ok(core) => runtime.block_on(core.load(path)),
                                Err(error) => Err(error.clone()),
                            };
                            let _ = reply.send(result);
                        }
                        Message::Import(ids, reply) => {
                            let result = match &mut core {
                                Ok(core) => runtime.block_on(core.import(ids)),
                                Err(error) => Err(error.clone()),
                            };
                            let _ = reply.send(result);
                        }
                        Message::ProbePlan(id, reply) => {
                            let result = match &mut core {
                                Ok(core) => core.probe_plan(&id),
                                Err(error) => Err(error.clone()),
                            };
                            let _ = reply.send(result);
                        }
                        Message::DelayPlan(id, reply) => {
                            let result = match &core {
                                Ok(core) => core.delay_plan(&id),
                                Err(error) => Err(error.clone()),
                            };
                            let _ = reply.send(result);
                        }
                        Message::ProxyProbePlan(proxy, reply) => {
                            let result = match &core {
                                Ok(core) => core
                                    .matching(&proxy)
                                    .and_then(|id| id.map(|id| core.probe_plan(&id)).transpose()),
                                Err(error) => Err(error.clone()),
                            };
                            let _ = reply.send(result);
                        }
                        Message::IsManaged(proxy, reply) => {
                            let result = match &core {
                                Ok(core) => core.matching(&proxy).map(|id| id.is_some()),
                                Err(error) => Err(error.clone()),
                            };
                            let _ = reply.send(result);
                        }
                        Message::Ensure(proxy, reply) => {
                            let result = match &mut core {
                                Ok(core) => runtime.block_on(core.ensure(&proxy)),
                                Err(error) => Err(error.clone()),
                            };
                            let _ = reply.send(result);
                        }
                        Message::Reconcile(proxies, reply) => {
                            let result = match &mut core {
                                Ok(core) => runtime.block_on(core.reconcile(proxies)),
                                Err(error) => Err(error.clone()),
                            };
                            let _ = reply.send(result);
                        }
                        Message::Stop(reply) => {
                            if let Ok(core) = &mut core {
                                core.stop();
                            }
                            let _ = reply.send(Ok(()));
                            break;
                        }
                    }
                }
            })
            .map_err(|error| {
                Error::new(crate::domain::mihomo::MihomoStatus::Io).with_source(error)
            })?;
        Ok(Self {
            sender,
            probes: Arc::new(tokio::sync::Semaphore::new(20)),
            probe_results: Arc::new(Mutex::new(BTreeMap::new())),
            delay_results: Arc::new(Mutex::new(BTreeMap::new())),
        })
    }
    fn call<T>(&self, message: impl FnOnce(Sender<Result<T>>) -> Message) -> Result<T> {
        let (sender, receiver) = mpsc::channel();
        self.sender.send(message(sender)).map_err(|error| {
            Error::new(crate::domain::mihomo::MihomoStatus::Unavailable).with_source(error)
        })?;
        receiver
            .recv_timeout(Duration::from_secs(30))
            .map_err(|error| {
                Error::new(crate::domain::mihomo::MihomoStatus::Unavailable).with_source(error)
            })?
    }
    pub fn shutdown(&self) {
        self.probes.close();
        let _ = self.call(Message::Stop);
    }
}

#[async_trait]
impl MihomoAccess for LocalMihomo {
    async fn load(&self, path: Option<&str>) -> Result<Snapshot> {
        let this = self.clone();
        let path = path.map(str::to_owned);
        let mut snapshot =
            tokio::task::spawn_blocking(move || this.call(|reply| Message::Load(path, reply)))
                .await
                .map_err(|error| {
                    Error::new(crate::domain::mihomo::MihomoStatus::Io).with_source(error)
                })??;
        let mut cache = self
            .probe_results
            .lock()
            .map_err(|_| Error::new(crate::domain::mihomo::MihomoStatus::Io))?;
        cache.retain(|id, result| {
            snapshot
                .nodes
                .iter()
                .any(|node| &node.id == id && node.probe_revision == result.revision)
        });
        snapshot.node_probes = cache.values().cloned().collect();
        let mut delays = self
            .delay_results
            .lock()
            .map_err(|_| Error::new(crate::domain::mihomo::MihomoStatus::Io))?;
        delays.retain(|id, result| {
            snapshot
                .nodes
                .iter()
                .any(|node| &node.id == id && node.probe_revision == result.revision)
        });
        snapshot.node_delays = delays.values().cloned().collect();
        Ok(snapshot)
    }
    async fn import(&self, nodes: &[String]) -> Result<Vec<Proxy>> {
        let this = self.clone();
        let nodes = nodes.to_vec();
        tokio::task::spawn_blocking(move || this.call(|reply| Message::Import(nodes, reply)))
            .await
            .map_err(|error| {
                Error::new(crate::domain::mihomo::MihomoStatus::Io).with_source(error)
            })?
    }
    async fn probe_node(&self, node_id: &str) -> Result<NodeProbeResult> {
        let _permit = self.probes.acquire().await.map_err(|error| {
            Error::new(crate::domain::mihomo::MihomoStatus::Unavailable).with_source(error)
        })?;
        let this = self.clone();
        let id = node_id.to_string();
        let plan =
            tokio::task::spawn_blocking(move || this.call(|reply| Message::ProbePlan(id, reply)))
                .await
                .map_err(|error| {
                    Error::new(crate::domain::mihomo::MihomoStatus::Io).with_source(error)
                })?;
        let result = match plan {
            Ok(plan) => Ok(probe::measure(plan).await),
            Err(_) => Ok(NodeProbeResult {
                node_id: node_id.into(),
                revision: None,
                status: NodeProbeStatus::Unavailable,
                elapsed_millis: None,
                connected_ip: None,
                checked_at_unix: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs(),
            }),
        }?;
        self.probe_results
            .lock()
            .map_err(|_| Error::new(crate::domain::mihomo::MihomoStatus::Io))?
            .insert(result.node_id.clone(), result.clone());
        Ok(result)
    }
    async fn probe_delay(&self, node_id: &str) -> Result<NodeDelayResult> {
        let _permit = self.probes.acquire().await.map_err(|error| {
            Error::new(crate::domain::mihomo::MihomoStatus::Unavailable).with_source(error)
        })?;
        let this = self.clone();
        let id = node_id.to_string();
        let plan =
            tokio::task::spawn_blocking(move || this.call(|reply| Message::DelayPlan(id, reply)))
                .await
                .map_err(|error| {
                    Error::new(crate::domain::mihomo::MihomoStatus::Io).with_source(error)
                })??;
        let result = delay::measure(&plan).await;
        let this = self.clone();
        let id = node_id.to_string();
        let current =
            tokio::task::spawn_blocking(move || this.call(|reply| Message::DelayPlan(id, reply)))
                .await
                .map_err(|error| {
                    Error::new(crate::domain::mihomo::MihomoStatus::Io).with_source(error)
                })??;
        if current.revision != plan.revision
            || current.controller != plan.controller
            || current.secret != plan.secret
        {
            return Err(Error::new(crate::domain::mihomo::MihomoStatus::Changed));
        }
        self.delay_results
            .lock()
            .map_err(|_| Error::new(crate::domain::mihomo::MihomoStatus::Io))?
            .insert(result.node_id.clone(), result.clone());
        Ok(result)
    }
}

impl DesktopProxyRuntime for LocalMihomo {
    fn cached_node_connect(
        &self,
        proxy: &PartnerProxyConfig,
    ) -> std::io::Result<Option<PartnerProxyNodeConnectSample>> {
        let Some(plan) = self
            .call(|reply| Message::ProxyProbePlan(proxy.clone(), reply))
            .map_err(std::io::Error::other)?
        else {
            return Ok(None);
        };
        let cache = self
            .probe_results
            .lock()
            .map_err(|_| std::io::Error::other("native probe cache unavailable"))?;
        let Some(result) = cache.get(&plan.node_id) else {
            return Ok(None);
        };
        if result.revision != plan.revision || !matches!(result.status, NodeProbeStatus::Success) {
            return Ok(None);
        }
        let (Some(revision), Some(elapsed)) = (&result.revision, result.elapsed_millis) else {
            return Ok(None);
        };
        if !elapsed.is_finite() || elapsed < 0.0 || result.checked_at_unix == 0 {
            return Ok(None);
        }
        Ok(Some(PartnerProxyNodeConnectSample {
            node_id: result.node_id.clone(),
            node_revision: revision.clone(),
            connect_millis: elapsed,
            measured_at_unix_millis: result.checked_at_unix.saturating_mul(1000),
        }))
    }
    fn is_managed(&self, proxy: &PartnerProxyConfig) -> std::io::Result<bool> {
        if !proxy
            .username
            .as_deref()
            .is_some_and(|name| name.starts_with(managed::PREFIX))
        {
            return Ok(false);
        }
        self.call(|reply| Message::IsManaged(proxy.clone(), reply))
            .map_err(std::io::Error::other)
    }
    fn ensure(&self, proxy: &PartnerProxyConfig) -> std::io::Result<()> {
        let mut current = Some(proxy);
        for _ in 0..8 {
            let Some(proxy) = current else {
                break;
            };
            if proxy
                .username
                .as_deref()
                .is_some_and(|name| name.starts_with(managed::PREFIX))
            {
                self.call(|reply| Message::Ensure(proxy.clone(), reply))
                    .map_err(std::io::Error::other)?;
            }
            current = proxy.fallback_proxy.as_deref();
        }
        Ok(())
    }
    fn reconcile(&self, proxies: &[PartnerProxyConfig]) -> std::io::Result<()> {
        self.call(|reply| Message::Reconcile(proxies.to_vec(), reply))
            .map_err(std::io::Error::other)
    }
}
