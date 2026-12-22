use crate::domain::mihomo::{NodeProbeResult, NodeProbeStatus};
use serde_json::Value;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::{TcpSocket, lookup_host};

#[derive(Clone)]
pub(super) struct ProbePlan {
    pub node_id: String,
    pub revision: Option<String>,
    pub definition: Option<Value>,
    pub interface: Option<String>,
    pub ipv6: bool,
    pub resolvers: Vec<(url::Url, String)>,
    pub fake_ranges: Vec<ipnet::IpNet>,
}

pub(super) async fn measure(plan: ProbePlan) -> NodeProbeResult {
    let (status, elapsed, connected_ip) = match run(&plan).await {
        Ok((elapsed, connected_ip)) => (NodeProbeStatus::Success, Some(elapsed), connected_ip),
        Err(status) => (status, None, None),
    };
    NodeProbeResult {
        node_id: plan.node_id,
        status,
        elapsed_millis: elapsed,
        connected_ip,
        checked_at_unix: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        revision: plan.revision,
    }
}

async fn run(plan: &ProbePlan) -> Result<(f64, Option<IpAddr>), NodeProbeStatus> {
    let definition = plan
        .definition
        .as_ref()
        .ok_or(NodeProbeStatus::Unsupported)?;
    let kind = definition["type"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(
        kind.as_str(),
        "hysteria" | "hysteria2" | "tuic" | "wireguard" | "masque"
    ) || definition["network"] == "udp"
        || definition["dialer-proxy"]
            .as_str()
            .is_some_and(|name| !name.is_empty())
    {
        return Err(NodeProbeStatus::Unsupported);
    }
    let host = definition["server"]
        .as_str()
        .ok_or(NodeProbeStatus::Unsupported)?;
    let port = definition["port"]
        .as_u64()
        .or_else(|| {
            definition["port"]
                .as_str()
                .and_then(|port| port.parse().ok())
        })
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port > 0)
        .ok_or(NodeProbeStatus::Unsupported)?;
    let interface = plan
        .interface
        .as_deref()
        .ok_or(NodeProbeStatus::Unsupported)?;
    let interface = interface.to_string();
    let index = tokio::task::spawn_blocking(move || interface_index(&interface))
        .await
        .map_err(|_| NodeProbeStatus::Unsupported)?
        .map_err(|_| NodeProbeStatus::Unsupported)?;
    let ips = tokio::time::timeout(Duration::from_secs(5), resolve(plan, host))
        .await
        .map_err(|_| NodeProbeStatus::DnsFailed)??;
    if ips.is_empty() {
        return Err(NodeProbeStatus::DnsFailed);
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut failure = NodeProbeStatus::Failed;
    for ip in ips {
        let socket = if ip.is_ipv4() {
            TcpSocket::new_v4()
        } else {
            TcpSocket::new_v6()
        }
        .map_err(|_| NodeProbeStatus::Failed)?;
        bind_interface(&socket, index, ip.is_ipv6()).map_err(|_| NodeProbeStatus::Unsupported)?;
        // DNS, local queueing and previous address attempts are not TCP handshake time.
        let started = Instant::now();
        let Some(remaining) = deadline.checked_duration_since(started) else {
            return Err(NodeProbeStatus::Timeout);
        };
        match tokio::time::timeout(remaining, socket.connect(SocketAddr::new(ip, port))).await {
            Ok(Ok(stream)) => {
                let elapsed = started.elapsed().as_secs_f64() * 1000.0;
                let connected_ip = stream.peer_addr().ok().map(|address| address.ip());
                drop(stream);
                return Ok((elapsed, connected_ip));
            }
            Ok(Err(error)) if error.kind() == io::ErrorKind::TimedOut => {
                failure = NodeProbeStatus::Timeout
            }
            Ok(Err(_)) => {}
            Err(_) => return Err(NodeProbeStatus::Timeout),
        }
    }
    Err(failure)
}

async fn resolve(plan: &ProbePlan, host: &str) -> Result<Vec<IpAddr>, NodeProbeStatus> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(if usable(ip, plan) {
            vec![ip]
        } else {
            Vec::new()
        });
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build()
        .map_err(|_| NodeProbeStatus::DnsFailed)?;
    for (base, secret) in &plan.resolvers {
        let mut ips = Vec::new();
        for record_type in if plan.ipv6 {
            &["A", "AAAA"][..]
        } else {
            &["A"][..]
        } {
            let mut url = base
                .join("/dns/query")
                .map_err(|_| NodeProbeStatus::DnsFailed)?;
            url.query_pairs_mut()
                .append_pair("name", host)
                .append_pair("type", record_type);
            let response = client.get(url).bearer_auth(secret).send().await;
            if let Ok(response) = response
                && response.status().is_success()
                && let Ok(response) = response.json::<Value>().await
            {
                for answer in response["Answer"].as_array().into_iter().flatten() {
                    if let Some(ip) = answer["data"]
                        .as_str()
                        .and_then(|ip| ip.parse::<IpAddr>().ok())
                        .filter(|ip| usable(*ip, plan))
                    {
                        ips.push(ip);
                    }
                }
            }
        }
        if !ips.is_empty() {
            ips.sort();
            ips.dedup();
            return Ok(ips);
        }
    }
    // Never accept the synthetic Fake-IP returned by a system resolver under TUN.
    let ips = lookup_host((host, 0))
        .await
        .map_err(|_| NodeProbeStatus::DnsFailed)?;
    let mut ips: Vec<_> = ips
        .map(|address| address.ip())
        .filter(|ip| usable(*ip, plan))
        .collect();
    ips.sort();
    ips.dedup();
    Ok(ips)
}

fn usable(ip: IpAddr, plan: &ProbePlan) -> bool {
    if plan.fake_ranges.iter().any(|range| range.contains(&ip)) {
        return false;
    }
    match ip {
        IpAddr::V4(ip) => {
            let octets = ip.octets();
            !(octets[0] == 198 && (octets[1] == 18 || octets[1] == 19))
        }
        IpAddr::V6(ip) => plan.ipv6 && ip.segments()[..4] != [0xfdfe, 0xdcba, 0x9876, 0],
    }
}

#[cfg(unix)]
fn interface_index(interface: &str) -> io::Result<u32> {
    let name = std::ffi::CString::new(interface).map_err(io::Error::other)?;
    // CString owns a NUL-terminated name for the duration of this OS lookup.
    let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
    if index == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(index)
}

#[cfg(windows)]
fn interface_index(interface: &str) -> io::Result<u32> {
    use std::os::windows::process::CommandExt;
    let output=std::process::Command::new("powershell.exe").args(["-NoProfile","-NonInteractive","-Command",
        "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new(); Get-NetIPInterface | Select-Object InterfaceAlias,InterfaceIndex | ConvertTo-Json -Compress"])
        .creation_flags(0x08000000).output()?;
    let interfaces: Value = serde_json::from_slice(&output.stdout).map_err(io::Error::other)?;
    let list = match &interfaces {
        Value::Array(values) => values.as_slice(),
        value => std::slice::from_ref(value),
    };
    list.iter()
        .find(|item| item["InterfaceAlias"] == interface)
        .and_then(|item| item["InterfaceIndex"].as_u64())
        .and_then(|index| u32::try_from(index).ok())
        .filter(|index| *index > 0)
        .ok_or_else(|| io::Error::other("interface unavailable"))
}

#[cfg(unix)]
fn bind_interface(socket: &TcpSocket, index: u32, ipv6: bool) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    #[cfg(target_os = "macos")]
    let (level, option) = if ipv6 {
        (libc::IPPROTO_IPV6, libc::IPV6_BOUND_IF)
    } else {
        (libc::IPPROTO_IP, libc::IP_BOUND_IF)
    };
    #[cfg(target_os = "linux")]
    let (level, option) = {
        let _ = ipv6;
        (libc::SOL_SOCKET, libc::SO_BINDTOIFINDEX)
    };
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (socket, index, ipv6);
        return Err(io::Error::other("interface binding unsupported"));
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        // setsockopt copies the fixed-width index before returning.
        let result = unsafe {
            libc::setsockopt(
                socket.as_raw_fd(),
                level,
                option,
                (&index as *const u32).cast(),
                std::mem::size_of_val(&index) as libc::socklen_t,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

#[cfg(windows)]
fn bind_interface(socket: &TcpSocket, index: u32, ipv6: bool) -> io::Result<()> {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{
        IP_UNICAST_IF, IPPROTO_IP, IPPROTO_IPV6, IPV6_UNICAST_IF, WSAGetLastError, setsockopt,
    };
    let (level, option, index) = if ipv6 {
        (IPPROTO_IPV6, IPV6_UNICAST_IF, index)
    } else {
        (IPPROTO_IP, IP_UNICAST_IF, index.to_be())
    };
    let result = unsafe {
        setsockopt(
            socket.as_raw_socket() as _,
            level,
            option,
            (&index as *const u32).cast(),
            std::mem::size_of_val(&index) as i32,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }))
    }
}
