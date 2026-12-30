use super::source::{self, Source};
use crate::domain::mihomo::{Entry, Error, Proxy, Registration, Result, Snapshot};
use primerouter_error_contract::ErrorContract;
use primerouter_operations::{OperationHistory, Outcome};
use primerouter_trust::PartnerProxyConfig;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub(super) const PREFIX: &str = "primerouter-mihomo-";
const MIHOMO_OPERATION: &str = "MIHOMO";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MihomoOperationPhase {
    Engine,
    Scan,
    Load,
    Import,
    Ensure,
    Reconcile,
    Persist,
}

impl MihomoOperationPhase {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Engine => "ENGINE",
            Self::Scan => "SCAN",
            Self::Load => "LOAD",
            Self::Import => "IMPORT",
            Self::Ensure => "ENSURE",
            Self::Reconcile => "RECONCILE",
            Self::Persist => "PERSIST",
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    source: Option<PathBuf>,
    entries: BTreeMap<String, Registration>,
    #[serde(default)]
    operation_history: OperationHistory,
}

pub(super) struct Managed {
    root: PathBuf,
    saved: Saved,
    writable: bool,
    source: Option<Source>,
    client: reqwest::Client,
    active: BTreeSet<String>,
    warming: BTreeMap<String, Instant>,
    child: Option<Child>,
    endpoint: url::Url,
    secret: String,
    loaded_hash: String,
    last_scan: Instant,
    error: Option<Error>,
    last_reconcile_error: Option<i32>,
}

impl Managed {
    pub fn delay_plan(&self, node_id: &str) -> Result<super::delay::DelayPlan> {
        let source = self
            .source
            .as_ref()
            .ok_or(Error::new(crate::domain::mihomo::MihomoStatus::Unavailable))?;
        let node = source
            .nodes
            .get(node_id)
            .ok_or(Error::new(crate::domain::mihomo::MihomoStatus::Changed))?;
        // An arbitrary selected YAML must not measure a same-named node in another live configuration.
        let live_source = source::discover().and_then(|path| path.canonicalize().ok());
        let controller = if live_source.as_ref() == Some(&source.path) {
            source.controller.clone()
        } else {
            None
        };
        Ok(super::delay::DelayPlan {
            node_id: node_id.into(),
            revision: node.probe_revision.clone(),
            controller,
            secret: source.secret.clone(),
            node_name: node.name.clone(),
            provider: node.provider.clone(),
        })
    }

    pub fn probe_plan(&self, node_id: &str) -> Result<super::probe::ProbePlan> {
        let source = self
            .source
            .as_ref()
            .ok_or(Error::new(crate::domain::mihomo::MihomoStatus::Unavailable))?;
        let node = source
            .nodes
            .get(node_id)
            .ok_or(Error::new(crate::domain::mihomo::MihomoStatus::Changed))?;
        let definition = source.node_definitions.get(node_id).cloned();
        let defaults = source::network_defaults();
        let interface = definition
            .as_ref()
            .and_then(|value| value["interface-name"].as_str())
            .or_else(|| source.document["interface-name"].as_str())
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .or_else(source::default_interface);
        let mut resolvers = Vec::new();
        if let Some(controller) = &source.controller {
            resolvers.push((controller.clone(), source.secret.clone()));
        }
        if self.child.is_some() {
            resolvers.push((self.endpoint.clone(), self.secret.clone()));
        }
        if let Some(config) = defaults.as_ref()
            && let Some(controller) = source::controller(config)
            && !resolvers.iter().any(|(base, _)| base == &controller)
        {
            resolvers.push((
                controller,
                config["secret"].as_str().unwrap_or_default().to_string(),
            ));
        }
        Ok(super::probe::ProbePlan {
            node_id: node_id.into(),
            revision: node.probe_revision.clone(),
            definition,
            interface,
            ipv6: source.document["ipv6"]
                .as_bool()
                .or_else(|| {
                    defaults
                        .as_ref()
                        .and_then(|config| config["ipv6"].as_bool())
                })
                .unwrap_or(true),
            resolvers,
            fake_ranges: [Some(&source.document), defaults.as_ref()]
                .into_iter()
                .flatten()
                .flat_map(|config| {
                    ["fake-ip-range", "fake-ip-range6"]
                        .into_iter()
                        .filter_map(|key| config["dns"][key].as_str())
                })
                .filter_map(|range| range.parse().ok())
                .collect(),
        })
    }

    pub fn new(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(&root).map_err(|error| {
            Error::new(crate::domain::mihomo::MihomoStatus::Io).with_source(error)
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).map_err(|error| {
                Error::new(crate::domain::mihomo::MihomoStatus::Io).with_source(error)
            })?;
        }
        let (saved, writable, load_failure) = match fs::read(root.join("nodes.json")) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(saved) => (saved, true, None),
                Err(error) => (
                    Saved::default(),
                    false,
                    Some(
                        Error::new(crate::domain::mihomo::MihomoStatus::InvalidConfig)
                            .with_source(error),
                    ),
                ),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                (Saved::default(), true, None)
            }
            Err(error) => (
                Saved::default(),
                false,
                Some(
                    Error::new(crate::domain::mihomo::MihomoStatus::InvalidConfig)
                        .with_source(error),
                ),
            ),
        };
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .map_err(|error| {
                Error::new(crate::domain::mihomo::MihomoStatus::Port).with_source(error)
            })?
            .local_addr()
            .map_err(|error| {
                Error::new(crate::domain::mihomo::MihomoStatus::Port).with_source(error)
            })?
            .port();
        Ok(Self {
            root,
            saved,
            writable,
            source: None,
            client: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(2))
                .build()
                .map_err(|error| {
                    Error::new(crate::domain::mihomo::MihomoStatus::Controller).with_source(error)
                })?,
            active: BTreeSet::new(),
            warming: BTreeMap::new(),
            child: None,
            endpoint: url::Url::parse(&format!("http://127.0.0.1:{port}/")).map_err(|error| {
                Error::new(crate::domain::mihomo::MihomoStatus::Controller).with_source(error)
            })?,
            secret: source::random(),
            loaded_hash: String::new(),
            last_scan: Instant::now() - Duration::from_secs(10),
            error: load_failure,
            last_reconcile_error: None,
        })
    }

    pub fn is_idle(&self) -> bool {
        self.active.is_empty() && self.warming.is_empty() && self.child.is_none()
    }

    pub async fn tick(&mut self) -> bool {
        let mut changed = false;
        if !self.is_idle()
            && (self.source.is_none() || self.last_scan.elapsed() >= Duration::from_secs(5))
        {
            changed |= self.scan().await;
        }
        let warming_before = self.warming.len();
        self.warming.retain(|_, until| *until > Instant::now());
        if self.warming.len() != warming_before {
            changed = true;
        }
        match self.update_engine().await {
            Ok(engine_changed) => changed |= engine_changed,
            Err(error) => {
                let was_running = self.child.is_some();
                self.stop();
                let error_changed = self.error.as_ref().map(|e| e.identity().biz_code())
                    != Some(error.identity().biz_code());
                if was_running || error_changed {
                    self.record_outcome(MihomoOperationPhase::Engine, Some(error));
                } else {
                    self.error = Some(error);
                }
                changed = true;
            }
        }
        changed
    }

    async fn scan(&mut self) -> bool {
        self.last_scan = Instant::now();
        let selected = self.saved.source.clone().or_else(source::discover);
        let result = match selected {
            Some(path) => Source::read(&path, &self.client).await,
            None => Err(Error::new(crate::domain::mihomo::MihomoStatus::Unavailable)),
        };
        match result {
            Ok(source) => {
                let mut persistence_failure = None;
                let source_path_changed = self.saved.source.as_ref() != Some(&source.path);
                if source_path_changed {
                    self.saved.source = Some(source.path.clone());
                    if let Err(error) = self.persist() {
                        persistence_failure = Some(error);
                    }
                }
                let had_failure = self.error.is_some()
                    || self
                        .saved
                        .operation_history
                        .current_failure_attempt_id
                        .is_some();
                let nodes_changed = self.source.as_ref().is_none_or(|previous| {
                    previous.path != source.path
                        || previous.nodes.len() != source.nodes.len()
                        || previous.nodes.iter().any(|(id, node)| {
                            source.nodes.get(id).is_none_or(|next| {
                                next.name != node.name
                                    || next.provider != node.provider
                                    || next.probe_revision != node.probe_revision
                            })
                        })
                        || previous.provider_files != source.provider_files
                });
                self.source = Some(source);
                let persisted_change =
                    source_path_changed || had_failure || persistence_failure.is_some();
                if self.writable && persisted_change {
                    self.record_outcome(MihomoOperationPhase::Scan, persistence_failure);
                } else {
                    self.error = persistence_failure;
                }
                persisted_change || nodes_changed
            }
            Err(error) => {
                let had_source = self.source.take().is_some();
                let error_changed = self.error.as_ref().map(|e| e.identity().biz_code())
                    != Some(error.identity().biz_code());
                if had_source || error_changed {
                    self.record_outcome(MihomoOperationPhase::Scan, Some(error));
                    true
                } else {
                    self.error = Some(error);
                    false
                }
            }
        }
    }

    pub async fn load(&mut self, path: Option<String>) -> Result<Snapshot> {
        let result = self.load_impl(path).await;
        self.record_outcome(
            MihomoOperationPhase::Load,
            result.as_ref().err().cloned().or(self.error.clone()),
        );
        result.map(|mut snapshot| {
            snapshot.operation_history = self.saved.operation_history.clone();
            snapshot
        })
    }

    async fn load_impl(&mut self, path: Option<String>) -> Result<Snapshot> {
        if let Some(path) = path.filter(|path| !path.is_empty()) {
            let source = Source::read(Path::new(&path), &self.client).await?;
            self.saved.source = Some(source.path.clone());
            self.persist()?;
            self.source = Some(source);
            self.last_scan = Instant::now();
        } else if self.source.is_none() || self.last_scan.elapsed() >= Duration::from_secs(5) {
            self.scan().await;
        }
        self.tick().await;
        let source = self.source.as_ref();
        let mut nodes: Vec<_> = source
            .map(|s| s.nodes.values().cloned().collect())
            .unwrap_or_default();
        nodes.sort_by(|a, b| (&a.provider, &a.name).cmp(&(&b.provider, &b.name)));
        let entries = self
            .saved
            .entries
            .values()
            .map(|entry| Entry {
                node_id: entry.node_id.clone(),
                node_name: entry
                    .proxy()
                    .display_name
                    .trim_start_matches("Clash · ")
                    .into(),
                username: entry.username.clone(),
                port: entry.port,
                active: self.child.is_some() && self.loaded_ids().contains(&entry.node_id),
                available: source.is_some_and(|s| s.nodes.contains_key(&entry.node_id)),
            })
            .collect();
        Ok(Snapshot {
            config_path: self
                .saved
                .source
                .as_ref()
                .map(|p| p.to_string_lossy().into())
                .unwrap_or_default(),
            controller_url: source
                .and_then(|s| s.controller.as_ref())
                .map(ToString::to_string)
                .unwrap_or_default(),
            secret_configured: source.is_some_and(|s| !s.secret.is_empty()),
            version: source.map(|s| s.version.clone()).unwrap_or_default(),
            nodes,
            entries,
            engine_running: self.child.is_some(),
            operation_history: self.saved.operation_history.clone(),
            node_probes: Vec::new(),
            node_delays: Vec::new(),
        })
    }

    pub async fn import(&mut self, ids: Vec<String>) -> Result<Vec<Proxy>> {
        let result = self.import_impl(ids).await;
        self.record_outcome(MihomoOperationPhase::Import, result.as_ref().err().cloned());
        result
    }

    async fn import_impl(&mut self, ids: Vec<String>) -> Result<Vec<Proxy>> {
        self.scan().await;
        let source = self
            .source
            .as_ref()
            .ok_or(Error::new(crate::domain::mihomo::MihomoStatus::Unavailable))?;
        let mut result = Vec::new();
        let mut additions = Vec::new();
        let mut reservations = Vec::new();
        for id in ids.into_iter().collect::<BTreeSet<_>>() {
            let node = source
                .nodes
                .get(&id)
                .ok_or(Error::new(crate::domain::mihomo::MihomoStatus::Changed))?;
            if let Some(entry) = self.saved.entries.get(&id) {
                result.push(entry.proxy());
                continue;
            }
            let reservation = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|error| {
                Error::new(crate::domain::mihomo::MihomoStatus::Port).with_source(error)
            })?;
            let entry = Registration {
                node_id: id,
                node_name: node.name.clone(),
                source: source.path.to_string_lossy().into(),
                provider: node.provider.clone(),
                port: reservation
                    .local_addr()
                    .map_err(|error| {
                        Error::new(crate::domain::mihomo::MihomoStatus::Port).with_source(error)
                    })?
                    .port(),
                username: format!("{PREFIX}{}", source::random()),
                password: source::random(),
            };
            reservations.push(reservation);
            result.push(entry.proxy());
            additions.push(entry);
        }
        let previous = self.saved.entries.clone();
        for entry in additions {
            self.saved.entries.insert(entry.node_id.clone(), entry);
        }
        if let Err(error) = self.persist() {
            self.saved.entries = previous;
            return Err(error);
        }
        Ok(result)
    }

    pub async fn ensure(&mut self, proxy: &PartnerProxyConfig) -> Result<()> {
        let result = self.ensure_impl(proxy).await;
        self.record_outcome(MihomoOperationPhase::Ensure, result.as_ref().err().cloned());
        result
    }

    async fn ensure_impl(&mut self, proxy: &PartnerProxyConfig) -> Result<()> {
        let Some(id) = self.matching(proxy)? else {
            return Ok(());
        };
        self.scan().await;
        if !self
            .source
            .as_ref()
            .is_some_and(|s| s.nodes.contains_key(&id))
        {
            return Err(Error::new(crate::domain::mihomo::MihomoStatus::Unavailable));
        }
        self.warming
            .insert(id.clone(), Instant::now() + Duration::from_secs(15));
        if let Err(error) = self.update_engine().await {
            self.warming.remove(&id);
            self.stop();
            self.record_outcome(MihomoOperationPhase::Engine, Some(error.clone()));
            return Err(error);
        }
        Ok(())
    }

    pub async fn reconcile(&mut self, proxies: Vec<PartnerProxyConfig>) -> Result<()> {
        let result = self.reconcile_impl(proxies).await;
        match &result {
            Ok(changed) => {
                let recovered = self.last_reconcile_error.take().is_some();
                if *changed || recovered {
                    self.record_outcome(MihomoOperationPhase::Reconcile, None);
                }
            }
            Err(error) => {
                let code = error.identity().biz_code();
                let error_changed = self.last_reconcile_error != Some(code)
                    || self.saved.operation_history.current_failure_attempt_id.is_none();
                self.last_reconcile_error = Some(code);
                if error_changed {
                    self.record_outcome(MihomoOperationPhase::Reconcile, Some(error.clone()));
                } else {
                    self.error = Some(error.clone());
                }
            }
        }
        result.map(|_| ())
    }

    async fn reconcile_impl(&mut self, proxies: Vec<PartnerProxyConfig>) -> Result<bool> {
        let mut active = BTreeSet::new();
        let mut invalid = false;
        for proxy in &proxies {
            let mut current = Some(proxy);
            for _ in 0..8 {
                let Some(proxy) = current else {
                    break;
                };
                match self.matching(proxy) {
                    Ok(Some(id)) => {
                        active.insert(id);
                    }
                    Ok(None) => {}
                    Err(_) => invalid = true,
                }
                current = proxy.fallback_proxy.as_deref();
            }
        }
        let active_changed = self.active != active;
        let warming_before = self.warming.len();
        self.warming.retain(|id, _| !active.contains(id));
        let warming_changed = self.warming.len() != warming_before;
        self.active = active;
        let tick_changed = self.tick().await;
        if invalid {
            return Err(Error::new(crate::domain::mihomo::MihomoStatus::Changed));
        }
        if !self.active.is_empty()
            && let Some(error) = self.error.clone()
        {
            return Err(error);
        }
        Ok(active_changed || warming_changed || tick_changed)
    }

    pub(super) fn matching(&self, proxy: &PartnerProxyConfig) -> Result<Option<String>> {
        if !proxy
            .username
            .as_deref()
            .is_some_and(|u| u.starts_with(PREFIX))
        {
            return Ok(None);
        }
        let entry = self
            .saved
            .entries
            .values()
            .find(|entry| Some(entry.username.as_str()) == proxy.username.as_deref())
            .ok_or(Error::new(crate::domain::mihomo::MihomoStatus::Unavailable))?;
        if proxy.host != "127.0.0.1"
            || proxy.port != entry.port
            || proxy.password.as_deref() != Some(entry.password.as_str())
            || proxy.protocol != primerouter_trust::PartnerProxyProtocol::Socks5h
            || proxy.fallback_mode != primerouter_trust::PartnerProxyFallbackMode::None
        {
            return Err(Error::new(crate::domain::mihomo::MihomoStatus::Changed));
        }
        Ok(Some(entry.node_id.clone()))
    }

    fn loaded_ids(&self) -> BTreeSet<String> {
        self.active
            .iter()
            .chain(self.warming.keys())
            .filter(|id| {
                self.source
                    .as_ref()
                    .is_some_and(|s| s.nodes.contains_key(*id))
            })
            .cloned()
            .collect()
    }

    async fn update_engine(&mut self) -> Result<bool> {
        let ids = self.loaded_ids();
        if ids.is_empty() {
            let was_running = self.child.is_some() || !self.loaded_hash.is_empty();
            self.stop();
            let cleared_failure = self.source.is_some()
                && self.writable
                && (self.error.is_some()
                    || self
                        .saved
                        .operation_history
                        .current_failure_attempt_id
                        .is_some());
            if self.source.is_some() && self.writable {
                self.error = None;
                self.saved.operation_history.current_failure_attempt_id = None;
            }
            return Ok(was_running || cleared_failure);
        }
        let source = self
            .source
            .as_ref()
            .ok_or(Error::new(crate::domain::mihomo::MihomoStatus::Unavailable))?;
        let mut document = json!({"mode":"rule","log-level":"warning","allow-lan":false,"bind-address":"127.0.0.1",
            "external-controller":self.endpoint.authority(),"secret":self.secret,"profile":{"store-selected":false},
            "tun":{"enable":false},"rules":["MATCH,REJECT"],"listeners":[]});
        for key in [
            "proxies",
            "proxy-groups",
            "proxy-providers",
            "hosts",
            "tls",
            "global-client-fingerprint",
            "interface-name",
            "tcp-concurrent",
            "ipv6",
        ] {
            if let Some(value) = source.document.get(key) {
                document[key] = value.clone();
            }
        }
        let network_defaults = source::network_defaults();
        if document["interface-name"]
            .as_str()
            .is_none_or(str::is_empty)
            && let Some(interface) = source::default_interface()
        {
            document["interface-name"] = json!(interface);
        }
        if let Some(dns) = source
            .document
            .get("dns")
            .filter(|dns| dns.is_object())
            .or_else(|| {
                network_defaults
                    .as_ref()
                    .and_then(|config| config.get("dns"))
            })
        {
            let mut dns = dns.clone();
            dns["listen"] = json!("");
            dns["enhanced-mode"] = json!("redir-host");
            dns["respect-rules"] = json!(false);
            if dns["nameserver"]
                .as_array()
                .is_some_and(|servers| !servers.is_empty())
            {
                dns["enable"] = json!(true);
            }
            if let Some(map) = dns.as_object_mut() {
                map.remove("nameserver-policy");
            }
            document["dns"] = dns;
        }
        if let Some(providers) = document["proxy-providers"].as_object_mut() {
            for (name, provider) in providers {
                if provider["type"] == "inline" {
                    continue;
                }
                let cache = self
                    .root
                    .join(format!("provider-{}.yaml", source::hash(name.as_bytes())));
                if let Some(bytes) = source.provider_files.get(name) {
                    write_if_changed(&cache, bytes)?;
                }
                provider["path"] = json!(cache.to_string_lossy());
            }
        }
        let mut entries = Vec::new();
        for id in &ids {
            let entry = self
                .saved
                .entries
                .get(id)
                .ok_or(Error::new(crate::domain::mihomo::MihomoStatus::Changed))?;
            let target = if let Some(provider) = &entry.provider {
                if document.get("proxy-groups").is_none() {
                    document["proxy-groups"] = json!([]);
                }
                document["proxy-groups"].as_array_mut().ok_or(Error::new(crate::domain::mihomo::MihomoStatus::InvalidConfig))?.push(json!({"name":entry.username,"type":"select","use":[provider],
                    "filter":format!("\\A{}\\z",regex::escape(&entry.node_name)),"empty-fallback":"REJECT",
                    "exclude-type":"Direct|Reject|RejectDrop|Pass|PassRule|Compatible|Dns","hidden":true}));
                entry.username.clone()
            } else {
                entry.node_name.clone()
            };
            document["listeners"].as_array_mut().ok_or(Error::new(crate::domain::mihomo::MihomoStatus::InvalidConfig))?.push(json!({"name":entry.username,"type":"socks","listen":"127.0.0.1","port":entry.port,"proxy":target,
                "udp":false,"users":[{"username":entry.username,"password":entry.password}]}));
            entries.push(entry.clone());
        }
        let bytes = serde_yaml::to_string(&document)
            .map_err(|error| {
                Error::new(crate::domain::mihomo::MihomoStatus::InvalidConfig).with_source(error)
            })?
            .into_bytes();
        let mut digest = bytes.clone();
        for data in source.provider_files.values() {
            digest.extend_from_slice(data);
        }
        let hash = source::hash(&digest);
        if let Some(child) = self.child.as_mut()
            && child
                .try_wait()
                .map_err(|error| {
                    Error::new(crate::domain::mihomo::MihomoStatus::Io).with_source(error)
                })?
                .is_some()
        {
            self.child = None;
            self.loaded_hash.clear();
        }
        if self.child.is_some() && self.loaded_hash == hash {
            return Ok(false);
        }
        write_if_changed(&self.root.join("config.yaml"), &bytes)?;
        if self.child.is_none() {
            let binary =
                source::kernel().ok_or(Error::new(crate::domain::mihomo::MihomoStatus::Kernel))?;
            let log = private_file(&self.root.join("engine.log"), false)?;
            let mut command = Command::new(std::env::current_exe().map_err(|error| {
                Error::new(crate::domain::mihomo::MihomoStatus::Kernel).with_source(error)
            })?);
            command
                .arg(super::supervisor::ARGUMENT)
                .arg(binary)
                .arg(&self.root)
                .stdin(Stdio::piped())
                .stdout(Stdio::from(log.try_clone().map_err(|error| {
                    Error::new(crate::domain::mihomo::MihomoStatus::Io).with_source(error)
                })?))
                .stderr(Stdio::from(log));
            for (name, _) in std::env::vars_os() {
                let upper = name.to_string_lossy().to_ascii_uppercase();
                if upper.starts_with("CLASH_")
                    || upper.starts_with("MIHOMO_")
                    || matches!(
                        upper.as_str(),
                        "HTTP_PROXY"
                            | "HTTPS_PROXY"
                            | "ALL_PROXY"
                            | "NO_PROXY"
                            | "SKIP_SAFE_PATH_CHECK"
                    )
                {
                    command.env_remove(name);
                }
            }
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                command.creation_flags(0x08000000);
            }
            self.child = Some(command.spawn().map_err(|error| {
                Error::new(crate::domain::mihomo::MihomoStatus::Kernel).with_source(error)
            })?);
            let mut ready = false;
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if self
                    .child
                    .as_mut()
                    .ok_or(Error::new(crate::domain::mihomo::MihomoStatus::Kernel))?
                    .try_wait()
                    .map_err(|error| {
                        Error::new(crate::domain::mihomo::MihomoStatus::Io).with_source(error)
                    })?
                    .is_some()
                {
                    return Err(Error::new(crate::domain::mihomo::MihomoStatus::Kernel));
                }
                if source::get(&self.client, &self.endpoint, &self.secret, "/version")
                    .await
                    .is_ok()
                {
                    ready = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            if !ready {
                return Err(Error::new(crate::domain::mihomo::MihomoStatus::Controller));
            }
        } else {
            self.client
                .put(
                    self.endpoint
                        .join("/configs?force=true")
                        .map_err(|error| Error::new(crate::domain::mihomo::MihomoStatus::Controller).with_source(error))?,
                )
                .bearer_auth(&self.secret)
                .json(
                    &json!({"payload":String::from_utf8(bytes).map_err(|error| Error::new(crate::domain::mihomo::MihomoStatus::InvalidConfig).with_source(error))?}),
                )
                .send()
                .await
                .map_err(|error| Error::new(crate::domain::mihomo::MihomoStatus::Reload).with_source(error))?
                .error_for_status()
                .map_err(|error| Error::new(crate::domain::mihomo::MihomoStatus::Reload).with_source(error))?;
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if self.verify_ready(&entries).await.is_ok() {
                break;
            }
            if Instant::now() >= deadline {
                return Err(Error::new(
                    crate::domain::mihomo::MihomoStatus::Verification,
                ));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        self.loaded_hash = hash;
        self.error = None;
        self.saved.operation_history.current_failure_attempt_id = None;
        Ok(true)
    }

    async fn verify_ready(&self, entries: &[Registration]) -> Result<()> {
        let proxies = source::get(&self.client, &self.endpoint, &self.secret, "/proxies").await?;
        for entry in entries {
            if entry.provider.is_some() {
                let group = &proxies["proxies"][&entry.username];
                if group["all"] != json!([entry.node_name]) || group["emptyFallback"] != "REJECT" {
                    return Err(Error::new(
                        crate::domain::mihomo::MihomoStatus::Verification,
                    ));
                }
            } else if proxies["proxies"].get(&entry.node_name).is_none() {
                return Err(Error::new(
                    crate::domain::mihomo::MihomoStatus::Verification,
                ));
            }
            verify(entry).await?;
        }
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            drop(child.stdin.take());
            let _ = child.wait();
        }
        self.loaded_hash.clear();
    }
    fn record_outcome(&mut self, phase: MihomoOperationPhase, error: Option<Error>) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let operation_id = uuid::Uuid::now_v7().to_string();
        let id = self.saved.operation_history.begin(
            &operation_id,
            MIHOMO_OPERATION,
            phase.as_str(),
            now,
        );
        self.saved.operation_history.finish(
            &id,
            if error.is_some() {
                Outcome::Failed
            } else {
                Outcome::Succeeded
            },
            error.as_ref().map(ErrorContract::failure_record),
            now,
        );
        self.error = error;
        if let Err(error) = self.persist() {
            let id = self.saved.operation_history.begin(
                &operation_id,
                MIHOMO_OPERATION,
                MihomoOperationPhase::Persist.as_str(),
                now,
            );
            self.saved.operation_history.finish(
                &id,
                Outcome::Failed,
                Some(error.failure_record()),
                now,
            );
            self.error = Some(error.clone());
            tracing::warn!(%error, "PrimeRouter could not persist local proxy operation metadata");
        }
    }

    fn persist(&self) -> Result<()> {
        if !self.writable {
            return Err(Error::new(
                crate::domain::mihomo::MihomoStatus::InvalidConfig,
            ));
        }
        write_if_changed(
            &self.root.join("nodes.json"),
            &serde_json::to_vec_pretty(&self.saved).map_err(|error| {
                Error::new(crate::domain::mihomo::MihomoStatus::Io).with_source(error)
            })?,
        )
    }
}

impl Drop for Managed {
    fn drop(&mut self) {
        self.stop();
    }
}

fn private_file(path: &Path, truncate: bool) -> Result<fs::File> {
    let mut options = OpenOptions::new();
    options
        .create(true)
        .write(true)
        .truncate(truncate)
        .append(!truncate);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path)
        .map_err(|error| Error::new(crate::domain::mihomo::MihomoStatus::Io).with_source(error))
}

fn write_if_changed(path: &Path, bytes: &[u8]) -> Result<()> {
    if fs::read(path).ok().as_deref() == Some(bytes) {
        return Ok(());
    }
    let temp = path.with_extension(format!("{}.tmp", source::random()));
    let result = (|| -> Result<()> {
        let mut file = private_file(&temp, true)?;
        file.write_all(bytes)
            .and_then(|_| file.sync_all())
            .map_err(|error| {
                Error::new(crate::domain::mihomo::MihomoStatus::Io).with_source(error)
            })?;
        drop(file);
        fs::rename(&temp, path).map_err(|error| {
            Error::new(crate::domain::mihomo::MihomoStatus::Io).with_source(error)
        })
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

async fn verify(entry: &Registration) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(3), async {
        if !authenticate(entry, &entry.password).await?
            || authenticate(entry, &source::random()).await?
        {
            return Err(std::io::Error::other("authentication mismatch"));
        }
        let mut stream = TcpStream::connect(("127.0.0.1", entry.port)).await?;
        stream.write_all(&[5, 1, 0]).await?;
        let mut reply = [0; 2];
        stream.read_exact(&mut reply).await?;
        if reply == [5, 0] {
            return Err(std::io::Error::other("unauthenticated listener"));
        }
        Ok::<_, std::io::Error>(())
    })
    .await
    .map_err(|error| {
        Error::new(crate::domain::mihomo::MihomoStatus::Verification).with_source(error)
    })?
    .map_err(|error| {
        Error::new(crate::domain::mihomo::MihomoStatus::Verification).with_source(error)
    })
}
async fn authenticate(entry: &Registration, password: &str) -> std::io::Result<bool> {
    let mut stream = TcpStream::connect(("127.0.0.1", entry.port)).await?;
    stream.write_all(&[5, 1, 2]).await?;
    let mut reply = [0; 2];
    stream.read_exact(&mut reply).await?;
    if reply != [5, 2] {
        return Ok(false);
    }
    let mut message = vec![1, entry.username.len() as u8];
    message.extend_from_slice(entry.username.as_bytes());
    message.push(password.len() as u8);
    message.extend_from_slice(password.as_bytes());
    stream.write_all(&message).await?;
    stream.read_exact(&mut reply).await?;
    Ok(reply == [1, 0])
}
