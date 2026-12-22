pub fn production_bind_addr(
    loopback_addr: &'static str,
    container_addr: &'static str,
) -> &'static str {
    if primerouter_update::DistributionKind::from_build_stamp()
        == primerouter_update::DistributionKind::DockerCompose
    {
        // The official Compose manifest publishes this container port on host loopback only.
        container_addr
    } else {
        loopback_addr
    }
}

pub(super) fn env_optional(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}
