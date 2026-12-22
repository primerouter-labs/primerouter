use primerouter_trust::PartnerProxyConfig;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadWorker {
    pub worker_name: String,
    pub available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProvisionCredentialRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_installation: Option<primerouter_trust::LocalInstallationFingerprint>,
    #[serde(default = "default_account_egress_source")]
    pub egress_source: Option<primerouter_trust::PartnerAccountEgressSource>,
    #[serde(default)]
    pub refresh_owner: primerouter_trust::PartnerCredentialRefreshOwner,
    #[serde(default)]
    pub moderation: bool,
    #[serde(default)]
    pub llm_provider_code: Option<String>,
    #[serde(default)]
    pub channel_id: Option<String>,
    #[serde(default)]
    pub channel_code: Option<String>,
    #[serde(default)]
    pub upstream_account_id: Option<String>,
    pub label: String,
    #[serde(default)]
    pub email: Option<String>,
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub id_token: Option<String>,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub auth_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpa_provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpa_auth_json: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_session_cookie: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_role: Option<String>,
    #[serde(default)]
    pub access_token_expires_at_unix: Option<u64>,
    #[serde(default)]
    pub access_token_expires_in_seconds: Option<u64>,
    #[serde(default)]
    pub replaces_account_key: Option<String>,
    pub replaces_registration_id: Option<String>,
    #[serde(default)]
    pub initial_public_route_enabled: Option<bool>,
    #[serde(default)]
    pub proxy: Option<PartnerProxyConfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub confirmed_allowed_upstream_domains: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_upstream_domains: Vec<String>,
    #[serde(default)]
    pub allowed_upstream_domains_exact: bool,
}

impl ProvisionCredentialRequest {
    pub fn normalize_secret_text(&mut self) {
        self.access_token = self.access_token.trim().to_string();
        normalize_optional_secret(&mut self.refresh_token);
        normalize_optional_secret(&mut self.id_token);
        normalize_optional_secret(&mut self.cpa_auth_json);
        normalize_optional_secret(&mut self.web_session_cookie);
        normalize_optional_secret(&mut self.organization_id);
        normalize_optional_secret(&mut self.organization_role);
    }

    pub fn account_display_name(&self) -> Option<String> {
        let value = self
            .label
            .trim()
            .chars()
            .take(128)
            .collect::<String>()
            .trim()
            .to_string();
        if value.is_empty() { None } else { Some(value) }
    }

    pub fn has_refresh_token(&self) -> bool {
        self.refresh_token
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .is_some()
    }

    pub fn clear_access_token_for_refresh(&mut self) {
        self.access_token.clear();
        let Some(raw) = self.cpa_auth_json.as_deref() else {
            return;
        };
        let Ok(mut value) = serde_json::from_str::<serde_json::Value>(raw) else {
            return;
        };
        let Some(object) = value.as_object_mut() else {
            return;
        };
        object.remove("accessToken");
        object.remove("access_token");
        if let Some(refresh_token) = self
            .refresh_token
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            object.remove("refresh_token");
            object.insert(
                "refreshToken".to_string(),
                serde_json::Value::String(refresh_token.to_string()),
            );
        }
        if let Ok(serialized) = serde_json::to_string(&value) {
            self.cpa_auth_json = Some(serialized);
        }
    }

    pub fn sync_cpa_auth_json_tokens(&mut self, expires_at_unix: u64) {
        let Some(raw) = self.cpa_auth_json.as_deref() else {
            return;
        };
        let Ok(mut value) = serde_json::from_str::<serde_json::Value>(raw) else {
            return;
        };
        let Some(object) = value.as_object_mut() else {
            return;
        };
        if !self.access_token.trim().is_empty() {
            object.remove("access_token");
            object.insert(
                "accessToken".to_string(),
                serde_json::Value::String(self.access_token.clone()),
            );
        }
        if let Some(refresh_token) = self
            .refresh_token
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            object.remove("refresh_token");
            object.insert(
                "refreshToken".to_string(),
                serde_json::Value::String(refresh_token.to_string()),
            );
        }
        if expires_at_unix > 0
            && let Some(rfc3339) =
                chrono::DateTime::<chrono::Utc>::from_timestamp(expires_at_unix as i64, 0)
                    .map(|dt| dt.to_rfc3339())
        {
            object.remove("expires_at");
            object.insert("expiresAt".to_string(), serde_json::Value::String(rfc3339));
        }
        if let Ok(serialized) = serde_json::to_string(&value) {
            self.cpa_auth_json = Some(serialized);
        }
    }
}

fn default_account_egress_source() -> Option<primerouter_trust::PartnerAccountEgressSource> {
    Some(primerouter_trust::PartnerAccountEgressSource::PartnerClient)
}

fn normalize_optional_secret(value: &mut Option<String>) {
    *value = value
        .take()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
}
