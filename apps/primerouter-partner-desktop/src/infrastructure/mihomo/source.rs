mod profile;

use crate::domain::mihomo::{Error, Node, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

pub(super) struct Source {
    pub path: PathBuf,
    pub document: Value,
    pub nodes: BTreeMap<String, Node>,
    pub node_definitions: BTreeMap<String, Value>,
    pub provider_files: BTreeMap<String, Vec<u8>>,
    pub controller: Option<url::Url>,
    pub secret: String,
    pub version: String,
}

impl Source {
    pub async fn read(path: &Path, client: &reqwest::Client) -> Result<Self> {
        let path = path.canonicalize().map_err(|error| {
            Error::new(crate::domain::mihomo::MihomoStatus::Unavailable).with_source(error)
        })?;
        let document = read_yaml(&path)?;
        let mut nodes = BTreeMap::new();
        let mut node_definitions = BTreeMap::new();
        for value in document["proxies"].as_array().into_iter().flatten() {
            add_node(&mut nodes, &mut node_definitions, &path, None, value);
        }
        let mut provider_files = BTreeMap::new();
        if let Some(providers) = document["proxy-providers"].as_object() {
            for (provider, definition) in providers {
                let payload = if definition["type"] == "inline" {
                    definition["payload"].clone()
                } else if let Some(file) = definition["path"].as_str() {
                    let file = path.parent().unwrap_or(Path::new(".")).join(file);
                    match read_yaml(&file) {
                        Ok(value) => {
                            provider_files.insert(
                                provider.clone(),
                                serde_yaml::to_string(&value)
                                    .map_err(|error| {
                                        Error::new(
                                            crate::domain::mihomo::MihomoStatus::InvalidConfig,
                                        )
                                        .with_source(error)
                                    })?
                                    .into_bytes(),
                            );
                            value["proxies"].clone()
                        }
                        Err(_) => Value::Null,
                    }
                } else {
                    Value::Null
                };
                for value in payload.as_array().into_iter().flatten() {
                    add_node(
                        &mut nodes,
                        &mut node_definitions,
                        &path,
                        Some(provider),
                        value,
                    );
                }
            }
        }
        let controller = controller(&document);
        let secret = document["secret"].as_str().unwrap_or_default().to_string();
        let mut version = String::new();
        if let Some(controller) = controller.as_ref() {
            if let Ok(value) = get(client, controller, &secret, "/version").await {
                version = value["version"].as_str().unwrap_or_default().into();
            }
            if document["proxy-providers"]
                .as_object()
                .is_some_and(|providers| !providers.is_empty())
                && let Ok(value) = get(client, controller, &secret, "/providers/proxies").await
            {
                for (provider, value) in value["providers"].as_object().into_iter().flatten() {
                    if document["proxy-providers"].get(provider).is_none() {
                        continue;
                    }
                    nodes.retain(|_, node| node.provider.as_deref() != Some(provider.as_str()));
                    for value in value["proxies"].as_array().into_iter().flatten() {
                        add_node(
                            &mut nodes,
                            &mut node_definitions,
                            &path,
                            Some(provider),
                            value,
                        );
                    }
                }
            }
        }
        profile::apply_names(&path, &document, &node_definitions, &mut nodes);
        Ok(Self {
            path,
            document,
            nodes,
            node_definitions,
            provider_files,
            controller,
            secret,
            version,
        })
    }
}

pub(super) async fn get(
    client: &reqwest::Client,
    base: &url::Url,
    secret: &str,
    path: &str,
) -> Result<Value> {
    client
        .get(base.join(path).map_err(|error| {
            Error::new(crate::domain::mihomo::MihomoStatus::Controller).with_source(error)
        })?)
        .bearer_auth(secret)
        .send()
        .await
        .map_err(|error| {
            Error::new(crate::domain::mihomo::MihomoStatus::Controller).with_source(error)
        })?
        .error_for_status()
        .map_err(|error| {
            Error::new(crate::domain::mihomo::MihomoStatus::Controller).with_source(error)
        })?
        .json()
        .await
        .map_err(|error| {
            Error::new(crate::domain::mihomo::MihomoStatus::Controller).with_source(error)
        })
}

pub(super) fn read_yaml(path: &Path) -> Result<Value> {
    if fs::metadata(path)
        .map_err(|error| Error::new(crate::domain::mihomo::MihomoStatus::Io).with_source(error))?
        .len()
        > 16 * 1024 * 1024
    {
        return Err(Error::new(
            crate::domain::mihomo::MihomoStatus::InvalidConfig,
        ));
    }
    let mut value: serde_yaml::Value =
        serde_yaml::from_slice(&fs::read(path).map_err(|error| {
            Error::new(crate::domain::mihomo::MihomoStatus::Io).with_source(error)
        })?)
        .map_err(|error| {
            Error::new(crate::domain::mihomo::MihomoStatus::InvalidConfig).with_source(error)
        })?;
    value.apply_merge().map_err(|error| {
        Error::new(crate::domain::mihomo::MihomoStatus::InvalidConfig).with_source(error)
    })?;
    let value = serde_json::to_value(value).map_err(|error| {
        Error::new(crate::domain::mihomo::MihomoStatus::InvalidConfig).with_source(error)
    })?;
    if !matches!(value, Value::Object(_)) {
        return Err(Error::new(
            crate::domain::mihomo::MihomoStatus::InvalidConfig,
        ));
    }
    Ok(value)
}

fn add_node(
    nodes: &mut BTreeMap<String, Node>,
    definitions: &mut BTreeMap<String, Value>,
    source: &Path,
    provider: Option<&String>,
    value: &Value,
) {
    let Some(name) = value["name"].as_str() else {
        return;
    };
    let Some(kind) = value["type"].as_str() else {
        return;
    };
    if name.starts_with("primerouter-")
        || value.get("all").is_some()
        || matches!(
            kind.to_ascii_lowercase().as_str(),
            "direct" | "reject" | "rejectdrop" | "pass" | "passrule" | "compatible" | "dns"
        )
        || provider.is_some() && name.contains('`')
    {
        return;
    }
    let id = hash(
        &serde_json::to_vec(&(source.to_string_lossy(), provider, name))
            .expect("strings serialize"),
    );
    if value.get("server").is_some() && value.get("port").is_some() {
        definitions.insert(id.clone(), value.clone());
    } else if definitions.get(&id).is_some_and(|raw| {
        !raw["type"]
            .as_str()
            .is_some_and(|raw| raw.eq_ignore_ascii_case(kind))
    }) {
        definitions.remove(&id);
    }
    let probe_revision = definitions.get(&id).map(|value| {
        hash(
            &serde_json::to_vec(&(value, &source, &provider))
                .expect("node configuration serializes"),
        )
    });
    let server_address = definitions.get(&id).and_then(server_address);
    nodes.insert(
        id.clone(),
        Node {
            id,
            name: name.into(),
            kind: kind.into(),
            provider: provider.cloned(),
            source_name: None,
            server_address,
            probe_revision,
        },
    );
}

fn server_address(definition: &Value) -> Option<String> {
    let server = definition["server"].as_str()?;
    let port = definition["port"]
        .as_u64()
        .or_else(|| definition["port"].as_str()?.parse().ok())
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port > 0)?;
    let host = server
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(server);
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Some(std::net::SocketAddr::new(ip, port).to_string());
    }
    // Only project a host and port, never a URL containing credentials or a path.
    if host.is_empty()
        || host
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "@:/\\?#%[]".contains(c))
        || url::Host::parse(host).is_err()
    {
        return None;
    }
    Some(format!("{host}:{port}"))
}

pub(super) fn controller(document: &Value) -> Option<url::Url> {
    let raw = document["external-controller"].as_str()?;
    let raw = if raw.starts_with(':') {
        format!("127.0.0.1{raw}")
    } else {
        raw.to_string()
    };
    let mut url = url::Url::parse(&format!("http://{raw}/")).ok()?;
    let host = url
        .host_str()?
        .trim_start_matches('[')
        .trim_end_matches(']');
    match host {
        "localhost" | "0.0.0.0" => {
            url.set_host(Some("127.0.0.1")).ok()?;
        }
        "::" => {
            url.set_host(Some("[::1]")).ok()?;
        }
        host if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback()) => {}
        _ => return None,
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    Some(url)
}

pub(super) fn discover() -> Option<PathBuf> {
    let home =
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)?;
    let mut candidates = vec![
        home.join(".config/mihomo/config.yaml"),
        home.join(".config/clash/config.yaml"),
    ];
    #[cfg(target_os="macos")]
    candidates.insert(0, home.join("Library/Application Support/io.github.clash-verge-rev.clash-verge-rev/clash-verge.yaml"));
    #[cfg(target_os = "linux")]
    candidates.insert(
        0,
        home.join(".local/share/io.github.clash-verge-rev.clash-verge-rev/clash-verge.yaml"),
    );
    #[cfg(target_os = "windows")]
    if let Some(root) = std::env::var_os("APPDATA") {
        candidates.insert(
            0,
            PathBuf::from(root).join("io.github.clash-verge-rev.clash-verge-rev/clash-verge.yaml"),
        );
    }
    candidates.into_iter().find(|path| path.is_file())
}

pub(super) fn kernel() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    #[cfg(target_os = "macos")]
    candidates.push(PathBuf::from(
        "/Applications/Clash Verge.app/Contents/MacOS/verge-mihomo",
    ));
    #[cfg(target_os = "windows")]
    for root in [
        std::env::var_os("LOCALAPPDATA"),
        std::env::var_os("ProgramFiles"),
    ]
    .into_iter()
    .flatten()
    {
        for path in [
            "Clash Verge/verge-mihomo.exe",
            "Clash Verge/resources/verge-mihomo.exe",
            "Programs/Clash Verge/verge-mihomo.exe",
        ] {
            candidates.push(PathBuf::from(&root).join(path));
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for path in std::env::split_paths(&paths) {
            for name in if cfg!(windows) {
                ["mihomo.exe", "verge-mihomo.exe"]
            } else {
                ["mihomo", "verge-mihomo"]
            } {
                candidates.push(path.join(name));
            }
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

pub(super) fn network_defaults() -> Option<Value> {
    discover().and_then(|path| read_yaml(&path).ok())
}

pub(super) fn default_interface() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("/sbin/route")
            .args(["-n", "get", "default"])
            .output()
            .ok()?;
        String::from_utf8(output.stdout)
            .ok()?
            .lines()
            .find_map(|line| {
                line.trim()
                    .strip_prefix("interface:")
                    .map(|name| name.trim().to_string())
            })
    }
    #[cfg(target_os = "linux")]
    {
        let output = std::process::Command::new("ip")
            .args(["-j", "route", "show", "default"])
            .output()
            .ok()?;
        let routes: Value = serde_json::from_slice(&output.stdout).ok()?;
        routes
            .as_array()?
            .iter()
            .filter_map(|route| route["dev"].as_str())
            .find(|name| !name.starts_with("tun") && !name.starts_with("utun"))
            .map(str::to_string)
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let output=std::process::Command::new("powershell.exe").args(["-NoProfile","-NonInteractive","-Command","Get-NetRoute -DestinationPrefix '0.0.0.0/0' | Sort-Object RouteMetric | Select-Object -First 1 -ExpandProperty InterfaceAlias"]).creation_flags(0x08000000).output().ok()?;
        let name = String::from_utf8(output.stdout).ok()?.trim().to_string();
        if name.is_empty() { None } else { Some(name) }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

pub(super) fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub(super) fn random() -> String {
    rand::random::<[u8; 32]>()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
