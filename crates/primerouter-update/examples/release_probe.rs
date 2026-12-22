use primerouter_update::{BuildInfo, DistributionKind, Product, UpdateConfig, UpdateManager};
use std::path::PathBuf;
use std::time::Duration;

fn main() {
    if let Err(error) = run() {
        eprintln!("PrimeRouter release probe failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().nth(1).as_deref() == Some("--internal-update") {
        let product = parse_product(
            &std::env::var("PRIMEROUTER_PROBE_PRODUCT")
                .unwrap_or_else(|_| "USER_CLIENT".to_string()),
        )?;
        primerouter_update::run_internal_update_mode(product);
        return Ok(());
    }
    let mut args = std::env::args().skip(1);
    let relay_base_url = required(&mut args, "Relay base URL")?;
    let product = parse_product(&required(&mut args, "product")?)?;
    let distribution_kind = match required(&mut args, "distribution")?.as_str() {
        "STANDALONE" => DistributionKind::Standalone,
        "DESKTOP" => DistributionKind::Desktop,
        "DOCKER_COMPOSE" => DistributionKind::DockerCompose,
        "SOURCE_BUILD" => DistributionKind::SourceBuild,
        value => return Err(format!("unsupported distribution: {value}").into()),
    };
    let version = required(&mut args, "current version")?;
    let state_dir = PathBuf::from(required(&mut args, "state directory")?);
    let install_root = PathBuf::from(required(&mut args, "install root")?);
    let installer_executable = PathBuf::from(required(&mut args, "Client executable")?);
    let install = args.next().as_deref() == Some("--install");
    let instance_id = primerouter_update::load_or_create_instance_id(&state_dir)?;
    let probe_target_os =
        std::env::var("PRIMEROUTER_PROBE_TARGET_OS").unwrap_or_else(|_| target_os().to_string());
    let probe_target_arch = std::env::var("PRIMEROUTER_PROBE_TARGET_ARCH")
        .unwrap_or_else(|_| target_arch().to_string());
    let manager = UpdateManager::new(UpdateConfig {
        relay_base_url,
        build: BuildInfo {
            product,
            distribution_kind,
            version,
            target_os: probe_target_os,
            target_arch: probe_target_arch,
            instance_id,
            install_supported: install && distribution_kind.installable(),
        },
        state_dir,
        install_root,
        installer_executable,
        request_timeout: Duration::from_secs(30),
        download_idle_timeout: Duration::from_secs(30),
    })?;
    let snapshot = manager.check()?;
    println!("{}", serde_json::to_string_pretty(&snapshot)?);
    if install {
        let snapshot = manager.install()?;
        println!("{}", serde_json::to_string_pretty(&snapshot)?);
    }
    Ok(())
}

fn parse_product(value: &str) -> Result<Product, String> {
    match value {
        "USER_CLIENT" => Ok(Product::UserClient),
        "PARTNER_CLIENT" => Ok(Product::PartnerClient),
        _ => Err(format!("unsupported product: {value}")),
    }
}

fn required(args: &mut impl Iterator<Item = String>, name: &str) -> Result<String, String> {
    args.next().ok_or_else(|| format!("{name} is required"))
}

fn target_os() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        _ => "linux",
    }
}

fn target_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        value => value,
    }
}
