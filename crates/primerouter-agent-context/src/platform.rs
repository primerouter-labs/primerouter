use primerouter_compat_contract::agent::ClientOperatingSystem;
use std::collections::BTreeMap;

pub(crate) fn from_headers(headers: &BTreeMap<String, String>) -> ClientOperatingSystem {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("user-agent"))
        .map(|(_, value)| from_user_agent(value))
        .unwrap_or_default()
}

fn from_user_agent(value: &str) -> ClientOperatingSystem {
    let ua = value.to_ascii_lowercase();
    if ["android", "iphone", "ipad", "ipod", "cros", "windows phone"]
        .iter()
        .any(|marker| ua.contains(marker))
    {
        return ClientOperatingSystem::Unknown;
    }
    if ["windows", "win32", "win64"]
        .iter()
        .any(|marker| ua.contains(marker))
    {
        ClientOperatingSystem::Windows
    } else if ["macintosh", "mac os", "macos", "darwin"]
        .iter()
        .any(|marker| ua.contains(marker))
    {
        ClientOperatingSystem::Macos
    } else if ["linux", "ubuntu", "debian", "fedora"]
        .iter()
        .any(|marker| ua.contains(marker))
    {
        ClientOperatingSystem::Linux
    } else {
        ClientOperatingSystem::Unknown
    }
}
