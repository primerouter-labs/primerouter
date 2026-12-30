use serde::{Deserialize, Serialize};

use crate::PartnerCredentialAuthMode;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum LocalInstallationClientSurface {
    Cli,
    Desktop,
}

impl LocalInstallationClientSurface {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Desktop => "desktop",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "cli" => Some(Self::Cli),
            "desktop" => Some(Self::Desktop),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum LocalInstallationPlatform {
    Macos,
    Windows,
}

impl LocalInstallationPlatform {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Macos => "macos",
            Self::Windows => "windows",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "macos" => Some(Self::Macos),
            "windows" => Some(Self::Windows),
            _ => None,
        }
    }

    pub fn from_rust_os(os: &str) -> Option<Self> {
        Self::parse(os)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum LocalInstallationArchitecture {
    Arm64,
    X64,
}

impl LocalInstallationArchitecture {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Arm64 => "arm64",
            Self::X64 => "x64",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "arm64" => Some(Self::Arm64),
            "x64" => Some(Self::X64),
            _ => None,
        }
    }

    pub fn from_rust_arch(arch: &str) -> Option<Self> {
        match arch.trim() {
            "aarch64" => Some(Self::Arm64),
            "x86_64" => Some(Self::X64),
            _ => None,
        }
    }
}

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
    pub fn parsed_client_surface(&self) -> Option<LocalInstallationClientSurface> {
        LocalInstallationClientSurface::parse(&self.client_surface)
    }

    pub fn parsed_platform(&self) -> Option<LocalInstallationPlatform> {
        LocalInstallationPlatform::parse(&self.platform)
    }

    pub fn parsed_architecture(&self) -> Option<LocalInstallationArchitecture> {
        LocalInstallationArchitecture::parse(&self.architecture)
    }

    pub fn valid_for(&self, auth_mode: PartnerCredentialAuthMode) -> bool {
        let text = |v: &str, max: usize| {
            !v.is_empty() && v.len() <= max && !v.chars().any(char::is_control)
        };
        let Some(surface) = self.parsed_client_surface() else {
            return false;
        };
        let Some(platform) = self.parsed_platform() else {
            return false;
        };
        let Some(architecture) = self.parsed_architecture() else {
            return false;
        };
        self.source_id.len() == 64
            && self
                .source_id
                .bytes()
                .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase())
            && text(&self.username, 128)
            && !self.username.contains(['/', '\\', '<', '>'])
            && matches!(
                (platform, architecture),
                (
                    LocalInstallationPlatform::Macos,
                    LocalInstallationArchitecture::Arm64 | LocalInstallationArchitecture::X64
                ) | (
                    LocalInstallationPlatform::Windows,
                    LocalInstallationArchitecture::X64
                )
            )
            && text(&self.os_name, 64)
            && text(&self.os_version, 64)
            && text(&self.kernel_version, 64)
            && self
                .os_edition
                .as_deref()
                .is_none_or(|edition| text(edition, 128))
            && (platform != LocalInstallationPlatform::Windows
                || auth_mode != PartnerCredentialAuthMode::ClaudeOAuth
                || self
                    .os_edition
                    .as_deref()
                    .is_some_and(|edition| text(edition, 128)))
            && match auth_mode {
                PartnerCredentialAuthMode::Codex => {
                    uuid::Uuid::parse_str(&self.installation_id).is_ok()
                        && match surface {
                            LocalInstallationClientSurface::Cli => matches!(
                                (platform, architecture),
                                (
                                    LocalInstallationPlatform::Macos,
                                    LocalInstallationArchitecture::Arm64
                                        | LocalInstallationArchitecture::X64
                                ) | (
                                    LocalInstallationPlatform::Windows,
                                    LocalInstallationArchitecture::X64
                                )
                            ),
                            LocalInstallationClientSurface::Desktop => matches!(
                                (platform, architecture),
                                (
                                    LocalInstallationPlatform::Macos
                                        | LocalInstallationPlatform::Windows,
                                    LocalInstallationArchitecture::X64
                                )
                            ),
                        }
                }
                PartnerCredentialAuthMode::ClaudeOAuth => {
                    matches!(
                        (platform, architecture),
                        (
                            LocalInstallationPlatform::Macos,
                            LocalInstallationArchitecture::Arm64
                        ) | (
                            LocalInstallationPlatform::Windows,
                            LocalInstallationArchitecture::X64
                        )
                    ) && self.installation_id.len() == 64
                        && self
                            .installation_id
                            .bytes()
                            .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase())
                }
                PartnerCredentialAuthMode::AntigravityOAuth => {
                    surface == LocalInstallationClientSurface::Desktop
                        && matches!(
                            (platform, architecture),
                            (
                                LocalInstallationPlatform::Macos,
                                LocalInstallationArchitecture::Arm64
                            ) | (
                                LocalInstallationPlatform::Windows,
                                LocalInstallationArchitecture::X64
                            )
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
