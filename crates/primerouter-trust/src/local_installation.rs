use serde::{Deserialize, Serialize};

use crate::PartnerCredentialAuthMode;

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalInstallationFingerprint {
    pub source_id: String,
    pub installation_id: String,
    /// Client surface (`"cli"` or `"desktop"`). Older stored local snapshots
    /// without this field deserialize cleanly and refresh on next account sync.
    #[serde(default)]
    pub client_surface: String,
    pub username: String,
    pub platform: String,
    pub architecture: String,
    pub os_name: String,
    pub os_version: String,
    pub kernel_version: String,
    /// Effective configuration root read by the owning official installation.
    /// Older stored snapshots acquire this fact through normal account sync.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration_directory: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_edition: Option<String>,
}

impl LocalInstallationFingerprint {
    pub fn valid_for(&self, auth_mode: PartnerCredentialAuthMode) -> bool {
        let text = |v: &str, max: usize| {
            !v.is_empty() && v.len() <= max && !v.chars().any(char::is_control)
        };
        self.source_id.len() == 64
            && self
                .source_id
                .bytes()
                .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase())
            && matches!(self.client_surface.as_str(), "cli" | "desktop")
            && text(&self.username, 128)
            && !self.username.contains(['/', '\\', '<', '>'])
            && matches!(
                (self.platform.as_str(), self.architecture.as_str()),
                ("macos", "arm64") | ("macos", "x64") | ("windows", "x64")
            )
            && text(&self.os_name, 64)
            && text(&self.os_version, 64)
            && text(&self.kernel_version, 64)
            && self
                .os_edition
                .as_deref()
                .is_none_or(|edition| text(edition, 128))
            && (self.platform != "windows"
                || auth_mode != PartnerCredentialAuthMode::ClaudeOAuth
                || self
                    .os_edition
                    .as_deref()
                    .is_some_and(|edition| text(edition, 128)))
            && match auth_mode {
                PartnerCredentialAuthMode::Codex => {
                    uuid::Uuid::parse_str(&self.installation_id).is_ok()
                        && match self.client_surface.as_str() {
                            "cli" => matches!(
                                (self.platform.as_str(), self.architecture.as_str()),
                                ("macos", "arm64") | ("macos", "x64") | ("windows", "x64")
                            ),
                            "desktop" => matches!(
                                (self.platform.as_str(), self.architecture.as_str()),
                                ("macos", "x64") | ("windows", "x64")
                            ),
                            _ => false,
                        }
                }
                PartnerCredentialAuthMode::ClaudeOAuth => {
                    matches!(
                        (self.platform.as_str(), self.architecture.as_str()),
                        ("macos", "arm64") | ("windows", "x64")
                    ) && self.installation_id.len() == 64
                        && self
                            .installation_id
                            .bytes()
                            .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase())
                }
                PartnerCredentialAuthMode::AntigravityOAuth => {
                    self.client_surface == "desktop"
                        && matches!(
                            (self.platform.as_str(), self.architecture.as_str()),
                            ("macos", "arm64") | ("windows", "x64")
                        )
                        && (self
                            .installation_id
                            .strip_prefix('u')
                            .is_some_and(|hex| {
                                hex.len() == 16
                                    && hex
                                        .bytes()
                                        .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase())
                            })
                            || uuid::Uuid::parse_str(&self.installation_id).is_ok()
                            || (self.installation_id.len() == 64
                                && self
                                    .installation_id
                                    .bytes()
                                    .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase())))
                }
                _ => false,
            }
    }
}
