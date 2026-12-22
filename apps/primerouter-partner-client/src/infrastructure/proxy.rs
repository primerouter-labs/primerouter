use primerouter_trust::{PartnerProxyConfig, PartnerProxyFallbackMode, PartnerProxyProtocol};
use sqlx::Row;
use std::collections::HashMap;
use std::io;

use crate::application::config::PartnerStorageDriver;
use crate::domain::proxy::{
    PartnerProxyAccountView, PartnerProxyDataItem, PartnerProxyListQuery, PartnerProxyListStatus,
    PartnerProxyPage, PartnerProxyProbeResult, PartnerProxyProbeStatus, PartnerProxyQualityItem,
    PartnerProxyQualityReport, PartnerProxyQualityStatus, PartnerProxySort, PartnerProxySortOrder,
    PartnerProxyView,
};
use crate::infrastructure::database::PartnerDatabase;

// Local-only changes remain first-registration intent until Relay assigns an ID.
const UPDATE_EGRESS_REVISION: &str = "UPDATE local_account_credential SET
    runtime_config_revision = CASE WHEN EXISTS (
        SELECT 1 FROM relay_credential_registration r
        WHERE r.user_id=local_account_credential.user_id AND r.local_account_id=local_account_credential.local_account_id
          AND r.credential_registration_id<>''
    ) THEN runtime_config_revision+1 ELSE 1 END,
    revision_action = CASE WHEN EXISTS (
        SELECT 1 FROM relay_credential_registration r
        WHERE r.user_id=local_account_credential.user_id AND r.local_account_id=local_account_credential.local_account_id
          AND r.credential_registration_id<>''
    ) THEN 'egress_change' ELSE 'register' END,
    runtime_config_revision_id=?, updated_at=? WHERE user_id=? AND local_account_id=?";

// A first OAuth import or BYOK provisioning can open a pipe before the account
// is committed. Its authorization only lives for the in-flight operation.
type Binding = (String, String, u64);

#[derive(Clone, Debug)]
pub(crate) struct BoundUpstreamAllowlist {
    pub(crate) domains: Vec<String>,
    pub(crate) exact_hosts: bool,
    pub(crate) allow_private_target: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct PendingEgressEntry {
    pub(crate) proxy: Option<PartnerProxyConfig>,
    pub(crate) allowed_upstream_domains: Vec<String>,
    pub(crate) allowed_upstream_domains_exact: bool,
}

#[derive(Clone, Default)]
pub(crate) struct PendingEgress(
    std::sync::Arc<std::sync::Mutex<HashMap<Binding, PendingEgressEntry>>>,
);

pub(crate) struct PendingBinding<'a>(&'a PendingEgress, Binding);

impl PendingEgress {
    pub(crate) fn bind(
        &self,
        user_id: &str,
        registration: &str,
        revision: u64,
        proxy: Option<&PartnerProxyConfig>,
        allowed_upstream_domains: Vec<String>,
        allowed_upstream_domains_exact: bool,
    ) -> PendingBinding<'_> {
        let key = (user_id.to_owned(), registration.to_owned(), revision);
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(
                key.clone(),
                PendingEgressEntry {
                    proxy: proxy.cloned(),
                    allowed_upstream_domains,
                    allowed_upstream_domains_exact,
                },
            );
        PendingBinding(self, key)
    }
}

impl Drop for PendingBinding<'_> {
    fn drop(&mut self) {
        self.0
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&self.1);
    }
}

impl PartnerDatabase {
    pub(crate) fn bound_partner_proxy_configs(&self) -> io::Result<Vec<PartnerProxyConfig>> {
        self.bound_partner_proxy_configs_scoped(None)
    }

    pub(crate) fn bound_partner_proxy_configs_for_binding(
        &self,
        user_id: &str,
        credential_registration_id: &str,
        runtime_config_revision: u64,
    ) -> io::Result<Vec<PartnerProxyConfig>> {
        if user_id.trim().is_empty()
            || credential_registration_id.trim().is_empty()
            || runtime_config_revision == 0
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "proxy pipe binding fence is incomplete",
            ));
        }
        let key = (
            user_id.to_owned(),
            credential_registration_id.to_owned(),
            runtime_config_revision,
        );
        if let Some(entry) = self
            .pending_egress
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&key)
        {
            return Ok(entry.proxy.clone().into_iter().collect());
        }
        self.bound_partner_proxy_configs_scoped(Some(ProxyPipeBindingFence {
            user_id: user_id.to_string(),
            credential_registration_id: credential_registration_id.to_string(),
            runtime_config_revision: i64::try_from(runtime_config_revision).map_err(db_error)?,
        }))
    }

    pub(crate) fn bound_allowed_upstream_domains_for_binding(
        &self,
        user_id: &str,
        credential_registration_id: &str,
        runtime_config_revision: u64,
    ) -> io::Result<Option<BoundUpstreamAllowlist>> {
        if user_id.trim().is_empty()
            || credential_registration_id.trim().is_empty()
            || runtime_config_revision == 0
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "upstream pipe binding fence is incomplete",
            ));
        }
        let key = (
            user_id.to_owned(),
            credential_registration_id.to_owned(),
            runtime_config_revision,
        );
        if let Some(entry) = self
            .pending_egress
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&key)
        {
            return Ok(Some(BoundUpstreamAllowlist {
                domains: entry.allowed_upstream_domains.clone(),
                exact_hosts: entry.allowed_upstream_domains_exact,
                allow_private_target: entry.allowed_upstream_domains_exact,
            }));
        }
        let database = self.clone();
        let user_id = user_id.to_string();
        let registration_id = credential_registration_id.to_string();
        let revision = i64::try_from(runtime_config_revision).map_err(db_error)?;
        self.execute_blocking(async move {
            let account_row = sqlx::query(
                "SELECT a.llm_provider_code,
                        CAST(a.allowed_upstream_domains_json AS CHAR) AS allowed_upstream_domains_json,
                        COALESCE(a.allowed_upstream_domains_exact, 0) AS allowed_upstream_domains_exact
                 FROM local_account a
                 JOIN local_account_credential c
                   ON c.user_id = a.user_id AND c.local_account_id = a.local_account_id
                 JOIN relay_credential_registration rr
                   ON rr.user_id = a.user_id AND rr.local_account_id = a.local_account_id
                 WHERE a.user_id = ?
                   AND a.desired_intent = 'ACTIVE'
                   AND rr.credential_registration_id = ?
                   AND c.runtime_config_revision = ?
                 LIMIT 1",
            )
            .bind(&user_id)
            .bind(&registration_id)
            .bind(revision)
            .fetch_optional(database.pool())
            .await
            .map_err(db_error)?;
            if let Some(row) = account_row {
                let provider_code: String = row.try_get("llm_provider_code").map_err(db_error)?;
                let raw_json = optional_text_named(
                    &row,
                    "allowed_upstream_domains_json",
                    database.driver(),
                )?;
                let exact = row
                    .try_get::<i64, _>("allowed_upstream_domains_exact")
                    .map_err(db_error)?
                    != 0;
                let mut domains =
                    crate::domain::allowed_domains::parse_stored_domains_json(raw_json.as_deref());
                if domains.is_empty() && !exact {
                    domains = crate::domain::allowed_domains::preset_domains_for_provider(
                        &provider_code,
                    )
                    .iter()
                    .map(|value| (*value).to_string())
                    .collect();
                }
                return Ok(Some(BoundUpstreamAllowlist {
                    domains,
                    exact_hosts: exact,
                    allow_private_target: false,
                }));
            }
            let byok_row = sqlx::query(
                "SELECT CAST(k.allowed_upstream_domains_json AS CHAR) AS allowed_upstream_domains_json,
                        k.custom_channel_id
                 FROM local_byok_account k
                 WHERE k.user_id = ?
                   AND k.credential_registration_id = ?
                   AND k.runtime_config_revision = ?
                 LIMIT 1",
            )
            .bind(&user_id)
            .bind(&registration_id)
            .bind(revision)
            .fetch_optional(database.pool())
            .await
            .map_err(db_error)?;
            if let Some(row) = byok_row {
                let raw_json = optional_text_named(
                    &row,
                    "allowed_upstream_domains_json",
                    database.driver(),
                )?;
                let custom_channel_id =
                    optional_text_named(&row, "custom_channel_id", database.driver())?;
                let domains =
                    crate::domain::allowed_domains::parse_stored_domains_json(raw_json.as_deref());
                return Ok(Some(BoundUpstreamAllowlist {
                    domains,
                    exact_hosts: true,
                    allow_private_target: custom_channel_id
                        .as_deref()
                        .is_some_and(|value| !value.trim().is_empty()),
                }));
            }
            Ok(None)
        })
    }

    fn bound_partner_proxy_configs_scoped(
        &self,
        fence: Option<ProxyPipeBindingFence>,
    ) -> io::Result<Vec<PartnerProxyConfig>> {
        let database = self.clone();
        self.execute_blocking(async move {
            let user_id = fence.as_ref().map(|value| value.user_id.as_str());
            let registration_id = fence.as_ref().map(|value| value.credential_registration_id.as_str());
            let revision = fence.as_ref().map(|value| value.runtime_config_revision);
            // Include unbound fallback definitions, keeping tenant identities separate.
            let partner_proxy_binding = match database.driver() {
                PartnerStorageDriver::Sqlite => "json_extract(c.credential_json, '$.egress_source') = 'PARTNER_PROXY'",
                PartnerStorageDriver::Mysql => "JSON_UNQUOTE(JSON_EXTRACT(c.credential_json, '$.egress_source')) = 'PARTNER_PROXY'",
            };
            let query = format!(
                "SELECT DISTINCT p.user_id, p.proxy_id, p.display_name, p.protocol,
                        p.host, p.port, p.username, CAST(p.password AS CHAR) AS password,
                        p.expires_at, p.fallback_mode, p.fallback_proxy_id,
                        CASE WHEN (? IS NULL AND (b.proxy_id IS NOT NULL OR k.proxy_id IS NOT NULL))
                             OR (a.desired_intent = 'ACTIVE' AND {partner_proxy_binding}
                                AND rr.credential_registration_id = ? AND c.runtime_config_revision = ?)
                             OR (k.credential_registration_id = ? AND k.runtime_config_revision = ?)
                             THEN p.proxy_id ELSE '' END AS bound_proxy_id
                 FROM partner_proxy p
                 JOIN partner_proxy_runtime r ON r.user_id = p.user_id AND r.proxy_id = p.proxy_id
                 LEFT JOIN local_account_proxy_binding b ON b.user_id = p.user_id AND b.proxy_id = p.proxy_id
                 LEFT JOIN local_byok_account k ON k.user_id = p.user_id AND k.proxy_id = p.proxy_id
                     AND k.egress_source = 'PARTNER_PROXY'
                 LEFT JOIN local_account a ON a.user_id = b.user_id AND a.local_account_id = b.local_account_id
                 LEFT JOIN local_account_credential c ON c.user_id = a.user_id AND c.local_account_id = a.local_account_id
                 LEFT JOIN relay_credential_registration rr ON rr.user_id = a.user_id AND rr.local_account_id = a.local_account_id
                 WHERE r.enabled = 1 AND (? IS NULL OR p.user_id = ?)"
            );
            let rows = sqlx::query(&query)
            .bind(user_id)
            .bind(registration_id)
            .bind(revision)
            .bind(registration_id)
            .bind(revision)
            .bind(user_id)
            .bind(user_id)
            .fetch_all(database.pool())
            .await
            .map_err(db_error)?;
            let mut users = HashMap::<String, HashMap<String, StoredProxyConfig>>::new();
            let mut bound = Vec::new();
            for row in rows {
                let user_id: String = row.try_get("user_id").map_err(db_error)?;
                let proxy_id: String = row.try_get("proxy_id").map_err(db_error)?;
                let bound_proxy_id: String = row.try_get("bound_proxy_id").map_err(db_error)?;
                if !bound_proxy_id.is_empty() {
                    bound.push((user_id.clone(), proxy_id.clone()));
                }
                users
                    .entry(user_id)
                    .or_default()
                    .insert(proxy_id, stored_proxy_config_from_row(&row, database.driver())?);
            }
            bound.sort();
            bound
                .into_iter()
                .map(|(user_id, proxy_id)| {
                    build_proxy_config(&proxy_id, &users[&user_id], &mut Vec::new())?
                        .ok_or_else(|| io::Error::other("bound proxy configuration is missing"))
                })
                .collect()
        })
    }

    pub(crate) fn partner_proxy_data_items(
        &self,
        user_id: &str,
    ) -> io::Result<Vec<PartnerProxyDataItem>> {
        let database = self.clone();
        let user_id = user_id.to_string();
        self.execute_blocking(async move {
            let rows = sqlx::query(
                "SELECT p.proxy_id, p.display_name, p.protocol, p.host, p.port, p.username,
                        CAST(p.password AS CHAR) AS password, COALESCE(r.enabled, 1) AS enabled,
                        p.expires_at, p.expiry_warn_days, p.fallback_mode, p.fallback_proxy_id
                 FROM partner_proxy p
                 LEFT JOIN partner_proxy_runtime r ON r.user_id = p.user_id AND r.proxy_id = p.proxy_id
                 WHERE p.user_id = ?
                 ORDER BY p.created_at, p.proxy_id",
            )
            .bind(user_id)
            .fetch_all(database.pool())
            .await
            .map_err(db_error)?;
            rows.into_iter()
                .map(|row| {
                    Ok(PartnerProxyDataItem {
                        proxy_id: row.try_get("proxy_id").map_err(db_error)?,
                        display_name: row.try_get("display_name").map_err(db_error)?,
                        protocol: parse_protocol(
                            row.try_get::<String, _>("protocol").map_err(db_error)?.as_str(),
                        )?,
                        host: row.try_get("host").map_err(db_error)?,
                        port: u16::try_from(row.try_get::<i64, _>("port").map_err(db_error)?)
                            .map_err(db_error)?,
                        username: row.try_get("username").map_err(db_error)?,
                        password: optional_text_named(&row, "password", database.driver())?,
                        enabled: row.try_get::<i64, _>("enabled").map_err(db_error)? != 0,
                        expires_at_unix: optional_u64(&row, "expires_at")?,
                        expiry_warn_days: u16::try_from(row.try_get::<i64, _>("expiry_warn_days").map_err(db_error)?).map_err(db_error)?,
                        fallback_mode: parse_fallback_mode(
                            row.try_get::<String, _>("fallback_mode")
                                .map_err(db_error)?
                                .as_str(),
                        )?,
                        fallback_proxy_id: row.try_get("fallback_proxy_id").map_err(db_error)?,
                    })
                })
                .collect()
        })
    }

    pub(crate) fn list_partner_proxies(&self, user_id: &str) -> io::Result<Vec<PartnerProxyView>> {
        let database = self.clone();
        let user_id = user_id.to_string();
        self.execute_blocking(async move {
            let rows = sqlx::query(
                "SELECT p.proxy_id, p.display_name, p.protocol, p.host, p.port, p.username,
                        CASE WHEN p.password IS NULL OR p.password = '' THEN 0 ELSE 1 END AS password_configured,
                        COUNT(b.local_account_id) + (SELECT COUNT(*) FROM local_byok_account k
                            WHERE k.user_id = p.user_id AND k.proxy_id = p.proxy_id) AS account_count,
                        COALESCE(r.enabled, 1) AS enabled,
                        COALESCE(r.probe_status, 'UNTESTED') AS probe_status,
                        r.observed_exit_ip, r.country, r.country_code, r.region, r.city,
                        r.latency_ms, r.last_probe_message, r.last_probed_at,
                        p.expires_at, p.expiry_warn_days, p.fallback_mode, p.fallback_proxy_id,
                        fp.display_name AS fallback_proxy_name,
                        r.quality_status, r.quality_summary, r.quality_items_json,
                        r.quality_checked_at,
                        p.created_at, p.updated_at
                 FROM partner_proxy p
                 LEFT JOIN local_account_proxy_binding b ON b.user_id = p.user_id AND b.proxy_id = p.proxy_id
                 LEFT JOIN partner_proxy_runtime r ON r.user_id = p.user_id AND r.proxy_id = p.proxy_id
                 LEFT JOIN partner_proxy fp ON fp.user_id = p.user_id AND fp.proxy_id = p.fallback_proxy_id
                 WHERE p.user_id = ?
                 GROUP BY p.user_id, p.proxy_id, p.display_name, p.protocol, p.host, p.port, p.username, p.password,
                          r.enabled, r.probe_status, r.observed_exit_ip, r.country, r.country_code,
                          r.region, r.city, r.latency_ms, r.last_probe_message, r.last_probed_at,
                          p.expires_at, p.expiry_warn_days, p.fallback_mode, p.fallback_proxy_id, fp.display_name,
                          r.quality_status, r.quality_summary, r.quality_items_json,
                          r.quality_checked_at,
                          p.created_at, p.updated_at
                 ORDER BY p.display_name, p.proxy_id",
            ).bind(user_id).fetch_all(database.pool()).await.map_err(db_error)?;
            rows.into_iter().map(|row| Ok(PartnerProxyView {
                proxy_id: row.try_get("proxy_id").map_err(db_error)?,
                display_name: row.try_get("display_name").map_err(db_error)?,
                protocol: parse_protocol(row.try_get::<String, _>("protocol").map_err(db_error)?.as_str())?,
                host: row.try_get("host").map_err(db_error)?,
                port: u16::try_from(row.try_get::<i64, _>("port").map_err(db_error)?).map_err(db_error)?,
                username: row.try_get("username").map_err(db_error)?,
                password_configured: row.try_get::<i64, _>("password_configured").map_err(db_error)? != 0,
                account_count: u64::try_from(row.try_get::<i64, _>("account_count").map_err(db_error)?).map_err(db_error)?,
                enabled: row.try_get::<i64, _>("enabled").map_err(db_error)? != 0,
                probe_status: parse_probe_status(row.try_get::<String, _>("probe_status").map_err(db_error)?.as_str())?,
                observed_exit_ip: row.try_get("observed_exit_ip").map_err(db_error)?,
                country: row.try_get("country").map_err(db_error)?,
                country_code: row.try_get("country_code").map_err(db_error)?,
                region: row.try_get("region").map_err(db_error)?,
                city: row.try_get("city").map_err(db_error)?,
                latency_ms: optional_u64(&row, "latency_ms")?,
                node_connect_sample: None,
                last_probe_message: row.try_get("last_probe_message").map_err(db_error)?,
                last_probed_at_unix: optional_u64(&row, "last_probed_at")?,
                expires_at_unix: optional_u64(&row, "expires_at")?,
                expiry_warn_days: u16::try_from(row.try_get::<i64, _>("expiry_warn_days").map_err(db_error)?).map_err(db_error)?,
                fallback_mode: parse_fallback_mode(row.try_get::<String, _>("fallback_mode").map_err(db_error)?.as_str())?,
                fallback_proxy_id: row.try_get("fallback_proxy_id").map_err(db_error)?,
                fallback_proxy_name: row.try_get("fallback_proxy_name").map_err(db_error)?,
                quality_status: row.try_get::<Option<String>, _>("quality_status").map_err(db_error)?.map(|value| parse_quality_status(&value)).transpose()?,
                quality_summary: row.try_get("quality_summary").map_err(db_error)?,
                quality_checked_at_unix: optional_u64(&row, "quality_checked_at")?,
                quality_items: parse_quality_items(row.try_get("quality_items_json").map_err(db_error)?)?,
                created_at_unix: u64::try_from(row.try_get::<i64, _>("created_at").map_err(db_error)?).map_err(db_error)?,
                updated_at_unix: u64::try_from(row.try_get::<i64, _>("updated_at").map_err(db_error)?).map_err(db_error)?,
            })).collect()
        })
    }

    pub(crate) fn page_partner_proxies(
        &self,
        user_id: &str,
        query: PartnerProxyListQuery,
        now: u64,
    ) -> io::Result<PartnerProxyPage> {
        let database = self.clone();
        let user_id = user_id.to_string();
        let query = query.normalize();
        self.execute_blocking(async move {
            let protocol = query.protocol.map(protocol_name).map(str::to_string);
            let status = query.status.map(|value| match value {
                PartnerProxyListStatus::Active => "ACTIVE",
                PartnerProxyListStatus::Inactive => "INACTIVE",
                PartnerProxyListStatus::Expired => "EXPIRED",
            }).map(str::to_string);
            let search = query.search.as_ref().map(|value| format!("%{}%", value.to_lowercase()));
            let where_sql = "p.user_id = ?
                AND (? IS NULL OR p.protocol = ?)
                AND (? IS NULL OR LOWER(p.display_name) LIKE ? OR LOWER(p.host) LIKE ?
                     OR LOWER(COALESCE(r.observed_exit_ip, '')) LIKE ?
                     OR LOWER(COALESCE(r.country, '')) LIKE ? OR LOWER(COALESCE(r.region, '')) LIKE ?)
                AND (? IS NULL
                     OR (? = 'ACTIVE' AND COALESCE(r.enabled, 1) = 1 AND (p.expires_at IS NULL OR p.expires_at > ?))
                     OR (? = 'INACTIVE' AND COALESCE(r.enabled, 1) = 0)
                     OR (? = 'EXPIRED' AND p.expires_at IS NOT NULL AND p.expires_at <= ?))";
            let count_sql = format!(
                "SELECT COUNT(*) FROM partner_proxy p
                 LEFT JOIN partner_proxy_runtime r ON r.user_id = p.user_id AND r.proxy_id = p.proxy_id
                 WHERE {where_sql}"
            );
            let total: i64 = sqlx::query_scalar(&count_sql)
                .bind(&user_id)
                .bind(protocol.as_deref()).bind(protocol.as_deref())
                .bind(search.as_deref()).bind(search.as_deref()).bind(search.as_deref())
                .bind(search.as_deref()).bind(search.as_deref()).bind(search.as_deref())
                .bind(status.as_deref()).bind(status.as_deref()).bind(now as i64)
                .bind(status.as_deref()).bind(status.as_deref()).bind(now as i64)
                .fetch_one(database.pool()).await.map_err(db_error)?;

            let order_sql = match (query.sort_by, query.sort_order) {
                (PartnerProxySort::Name, PartnerProxySortOrder::Asc) => "p.display_name ASC, p.proxy_id ASC",
                (PartnerProxySort::Name, PartnerProxySortOrder::Desc) => "p.display_name DESC, p.proxy_id DESC",
                (PartnerProxySort::Latency, PartnerProxySortOrder::Asc) => "CASE WHEN r.latency_ms IS NULL THEN 1 ELSE 0 END, r.latency_ms ASC, p.display_name ASC",
                (PartnerProxySort::Latency, PartnerProxySortOrder::Desc) => "CASE WHEN r.latency_ms IS NULL THEN 1 ELSE 0 END, r.latency_ms DESC, p.display_name ASC",
                (PartnerProxySort::Created, PartnerProxySortOrder::Asc) => "p.created_at ASC, p.proxy_id ASC",
                (PartnerProxySort::Created, PartnerProxySortOrder::Desc) => "p.created_at DESC, p.proxy_id DESC",
                (PartnerProxySort::Expires, PartnerProxySortOrder::Asc) => "CASE WHEN p.expires_at IS NULL THEN 1 ELSE 0 END, p.expires_at ASC, p.display_name ASC",
                (PartnerProxySort::Expires, PartnerProxySortOrder::Desc) => "CASE WHEN p.expires_at IS NULL THEN 1 ELSE 0 END, p.expires_at DESC, p.display_name ASC",
            };
            let select_sql = format!(
                "SELECT p.proxy_id, p.display_name, p.protocol, p.host, p.port, p.username,
                        CASE WHEN p.password IS NULL OR p.password = '' THEN 0 ELSE 1 END AS password_configured,
                        (SELECT COUNT(*) FROM local_account_proxy_binding b WHERE b.user_id = p.user_id AND b.proxy_id = p.proxy_id)
                        + (SELECT COUNT(*) FROM local_byok_account k WHERE k.user_id = p.user_id AND k.proxy_id = p.proxy_id) AS account_count,
                        COALESCE(r.enabled, 1) AS enabled, COALESCE(r.probe_status, 'UNTESTED') AS probe_status,
                        r.observed_exit_ip, r.country, r.country_code, r.region, r.city,
                        r.latency_ms, r.last_probe_message, r.last_probed_at,
                        p.expires_at, p.expiry_warn_days, p.fallback_mode, p.fallback_proxy_id,
                        fp.display_name AS fallback_proxy_name, r.quality_status, r.quality_summary,
                        r.quality_items_json, r.quality_checked_at, p.created_at, p.updated_at
                 FROM partner_proxy p
                 LEFT JOIN partner_proxy_runtime r ON r.user_id = p.user_id AND r.proxy_id = p.proxy_id
                 LEFT JOIN partner_proxy fp ON fp.user_id = p.user_id AND fp.proxy_id = p.fallback_proxy_id
                 WHERE {where_sql} ORDER BY {order_sql} LIMIT ? OFFSET ?"
            );
            let offset = u64::from(query.page.saturating_sub(1)) * u64::from(query.page_size);
            let rows = sqlx::query(&select_sql)
                .bind(&user_id)
                .bind(protocol.as_deref()).bind(protocol.as_deref())
                .bind(search.as_deref()).bind(search.as_deref()).bind(search.as_deref())
                .bind(search.as_deref()).bind(search.as_deref()).bind(search.as_deref())
                .bind(status.as_deref()).bind(status.as_deref()).bind(now as i64)
                .bind(status.as_deref()).bind(status.as_deref()).bind(now as i64)
                .bind(i64::from(query.page_size)).bind(i64::try_from(offset).map_err(db_error)?)
                .fetch_all(database.pool()).await.map_err(db_error)?;
            let items = rows.into_iter().map(partner_proxy_view_from_row).collect::<io::Result<Vec<_>>>()?;
            let total = u64::try_from(total).map_err(db_error)?;
            let pages_u64 = total.div_ceil(u64::from(query.page_size));
            Ok(PartnerProxyPage {
                items,
                total,
                page: query.page,
                page_size: query.page_size,
                pages: u32::try_from(pages_u64).unwrap_or(u32::MAX),
            })
        })
    }

    pub(crate) fn save_partner_proxy(
        &self,
        user_id: &str,
        mut proxy: PartnerProxyConfig,
        expiry_warn_days: u16,
        clear_password: bool,
        now: u64,
    ) -> io::Result<(PartnerProxyView, Vec<String>)> {
        let database = self.clone();
        let user_id = user_id.to_string();
        let query_user_id = user_id.clone();
        let proxy_id = proxy.proxy_id.clone();
        let affected_account_keys = self.execute_blocking(async move {
            let mut tx = database.begin_write().await?;
            let fallback_proxy_id = proxy
                .fallback_proxy
                .as_deref()
                .map(|fallback| fallback.proxy_id.clone());
            if proxy.fallback_mode == PartnerProxyFallbackMode::Proxy {
                let fallback_proxy_id = fallback_proxy_id.as_deref().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "fallback proxy is required")
                })?;
                validate_fallback_chain(
                    &mut tx,
                    &query_user_id,
                    &proxy.proxy_id,
                    fallback_proxy_id,
                )
                .await?;
            }
            let existing_password = if clear_password || proxy.username.is_none() {
                None
            } else {
                let row = sqlx::query(
                    "SELECT CAST(password AS CHAR) AS password FROM partner_proxy WHERE user_id = ? AND proxy_id = ?",
                )
                .bind(&query_user_id)
                .bind(&proxy.proxy_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?;
                row.map(|row| optional_text_named(&row, "password", database.driver()))
                    .transpose()?
                    .flatten()
            };
            let password = if clear_password || proxy.username.is_none() {
                None
            } else {
                proxy.password.take().or(existing_password)
            };
            let query = match database.driver() {
                PartnerStorageDriver::Sqlite => "INSERT INTO partner_proxy(user_id, proxy_id, display_name, protocol, host, port, username, password, expires_at, expiry_warn_days, fallback_mode, fallback_proxy_id, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT(user_id, proxy_id) DO UPDATE SET display_name=excluded.display_name, protocol=excluded.protocol, host=excluded.host, port=excluded.port, username=excluded.username, password=excluded.password, expires_at=excluded.expires_at, expiry_warn_days=excluded.expiry_warn_days, fallback_mode=excluded.fallback_mode, fallback_proxy_id=excluded.fallback_proxy_id, updated_at=excluded.updated_at",
                PartnerStorageDriver::Mysql => "INSERT INTO partner_proxy(user_id, proxy_id, display_name, protocol, host, port, username, password, expires_at, expiry_warn_days, fallback_mode, fallback_proxy_id, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) ON DUPLICATE KEY UPDATE display_name=VALUES(display_name), protocol=VALUES(protocol), host=VALUES(host), port=VALUES(port), username=VALUES(username), password=VALUES(password), expires_at=VALUES(expires_at), expiry_warn_days=VALUES(expiry_warn_days), fallback_mode=VALUES(fallback_mode), fallback_proxy_id=VALUES(fallback_proxy_id), updated_at=VALUES(updated_at)",
            };
            sqlx::query(query).bind(&query_user_id).bind(&proxy.proxy_id).bind(&proxy.display_name).bind(protocol_name(proxy.protocol)).bind(&proxy.host).bind(i64::from(proxy.port)).bind(&proxy.username).bind(password).bind(proxy.expires_at_unix.map(|value| value as i64)).bind(i64::from(expiry_warn_days)).bind(fallback_mode_name(proxy.fallback_mode)).bind(fallback_proxy_id).bind(now as i64).bind(now as i64).execute(&mut *tx).await.map_err(db_error)?;
            let runtime_query = match database.driver() {
                PartnerStorageDriver::Sqlite => "INSERT INTO partner_proxy_runtime(user_id, proxy_id, enabled, probe_status, updated_at) VALUES (?, ?, 1, 'UNTESTED', ?) ON CONFLICT(user_id, proxy_id) DO UPDATE SET probe_status='UNTESTED', observed_exit_ip=NULL, country=NULL, country_code=NULL, region=NULL, city=NULL, latency_ms=NULL, last_probe_message=NULL, last_probed_at=NULL, updated_at=excluded.updated_at",
                PartnerStorageDriver::Mysql => "INSERT INTO partner_proxy_runtime(user_id, proxy_id, enabled, probe_status, updated_at) VALUES (?, ?, 1, 'UNTESTED', ?) ON DUPLICATE KEY UPDATE probe_status='UNTESTED', observed_exit_ip=NULL, country=NULL, country_code=NULL, region=NULL, city=NULL, latency_ms=NULL, last_probe_message=NULL, last_probed_at=NULL, updated_at=VALUES(updated_at)",
            };
            sqlx::query(runtime_query).bind(&query_user_id).bind(&proxy.proxy_id).bind(now as i64).execute(&mut *tx).await.map_err(db_error)?;

            let bound_accounts = sqlx::query(
                "SELECT a.local_account_id, a.account_key, a.desired_intent
                 FROM local_account_proxy_binding b
                 JOIN local_account a ON a.user_id = b.user_id AND a.local_account_id = b.local_account_id
                 WHERE b.user_id = ? AND a.desired_intent <> 'DELETE_REQUESTED'
                   AND (b.proxy_id = ? OR b.proxy_id IN (
                     WITH RECURSIVE dependent(proxy_id) AS (
                       SELECT proxy_id FROM partner_proxy WHERE user_id = ? AND fallback_proxy_id = ?
                       UNION
                       SELECT p.proxy_id FROM partner_proxy p JOIN dependent d ON p.fallback_proxy_id = d.proxy_id WHERE p.user_id = ?
                     ) SELECT proxy_id FROM dependent
                   ))",
            )
            .bind(&query_user_id)
            .bind(&proxy.proxy_id)
            .bind(&query_user_id)
            .bind(&proxy.proxy_id)
            .bind(&query_user_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_error)?;
            let mut account_keys = Vec::with_capacity(bound_accounts.len());
            for row in bound_accounts {
                let local_account_id: String = row.try_get("local_account_id").map_err(db_error)?;
                let account_key: String = row.try_get("account_key").map_err(db_error)?;
                let desired_intent: String = row.try_get("desired_intent").map_err(db_error)?;
                if desired_intent == "ACTIVE" {
                    account_keys.push(account_key);
                }
                sqlx::query(UPDATE_EGRESS_REVISION)
                    .bind(uuid::Uuid::now_v7().to_string()).bind(now as i64).bind(&query_user_id).bind(&local_account_id).execute(&mut *tx).await.map_err(db_error)?;
            }
            tx.commit().await.map_err(db_error)?;
            Ok(account_keys)
        })?;
        let view = self
            .list_partner_proxies(&user_id)?
            .into_iter()
            .find(|item| item.proxy_id == proxy_id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "saved proxy was not found"))?;
        Ok((view, affected_account_keys))
    }

    pub(crate) fn partner_proxy_config(
        &self,
        user_id: &str,
        proxy_id: &str,
    ) -> io::Result<Option<PartnerProxyConfig>> {
        let database = self.clone();
        let user_id = user_id.to_string();
        let proxy_id = proxy_id.to_string();
        self.execute_blocking(async move {
            let rows = sqlx::query(
                "SELECT p.proxy_id, p.display_name, p.protocol, p.host, p.port, p.username,
                        CAST(p.password AS CHAR) AS password, p.expires_at,
                        p.fallback_mode, p.fallback_proxy_id
                 FROM partner_proxy p
                 JOIN partner_proxy_runtime r ON r.user_id = p.user_id AND r.proxy_id = p.proxy_id
                 WHERE p.user_id = ? AND r.enabled = 1",
            )
            .bind(user_id)
            .fetch_all(database.pool())
            .await
            .map_err(db_error)?;
            let configs = rows
                .into_iter()
                .map(|row| {
                    let proxy_id: String = row.try_get("proxy_id").map_err(db_error)?;
                    Ok((proxy_id, stored_proxy_config_from_row(&row, database.driver())?))
                })
                .collect::<io::Result<HashMap<_, _>>>()?;
            build_proxy_config(&proxy_id, &configs, &mut Vec::new())
        })
    }

    pub(crate) fn set_partner_proxy_enabled(
        &self,
        user_id: &str,
        proxy_id: &str,
        enabled: bool,
        now: u64,
    ) -> io::Result<bool> {
        let database = self.clone();
        let user_id = user_id.to_string();
        let proxy_id = proxy_id.to_string();
        self.execute_blocking(async move {
            if !enabled {
                let reference_count: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM partner_proxy WHERE user_id = ? AND fallback_proxy_id = ?",
                )
                .bind(&user_id)
                .bind(&proxy_id)
                .fetch_one(database.pool())
                .await
                .map_err(db_error)?;
                if reference_count > 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "proxy is configured as a backup for another proxy",
                    ));
                }
            }
            let query = match database.driver() {
                PartnerStorageDriver::Sqlite => "INSERT INTO partner_proxy_runtime(user_id, proxy_id, enabled, probe_status, updated_at) SELECT user_id, proxy_id, ?, 'UNTESTED', ? FROM partner_proxy WHERE user_id = ? AND proxy_id = ? ON CONFLICT(user_id, proxy_id) DO UPDATE SET enabled=excluded.enabled, updated_at=excluded.updated_at",
                PartnerStorageDriver::Mysql => "INSERT INTO partner_proxy_runtime(user_id, proxy_id, enabled, probe_status, updated_at) SELECT user_id, proxy_id, ?, 'UNTESTED', ? FROM partner_proxy WHERE user_id = ? AND proxy_id = ? ON DUPLICATE KEY UPDATE enabled=VALUES(enabled), updated_at=VALUES(updated_at)",
            };
            let result = sqlx::query(query)
                .bind(if enabled { 1_i64 } else { 0_i64 })
                .bind(now as i64)
                .bind(user_id)
                .bind(proxy_id)
                .execute(database.pool())
                .await
                .map_err(db_error)?;
            Ok(result.rows_affected() > 0)
        })
    }

    pub(crate) fn save_partner_proxy_probe_result(
        &self,
        user_id: &str,
        proxy_id: &str,
        result: &PartnerProxyProbeResult,
    ) -> io::Result<()> {
        let database = self.clone();
        let user_id = user_id.to_string();
        let proxy_id = proxy_id.to_string();
        let result = result.clone();
        self.execute_blocking(async move {
            let updated = sqlx::query(
                "UPDATE partner_proxy_runtime
                 SET probe_status = ?, observed_exit_ip = ?, country = ?, country_code = ?,
                     region = ?, city = ?, latency_ms = ?, last_probe_message = ?,
                     last_probed_at = ?, updated_at = ?
                 WHERE user_id = ? AND proxy_id = ?",
            )
            .bind(if result.success { "SUCCESS" } else { "FAILED" })
            .bind(result.observed_exit_ip)
            .bind(result.country)
            .bind(result.country_code)
            .bind(result.region)
            .bind(result.city)
            .bind(result.latency_ms.map(|value| value as i64))
            .bind(result.message)
            .bind(result.probed_at_unix as i64)
            .bind(result.probed_at_unix as i64)
            .bind(user_id)
            .bind(proxy_id)
            .execute(database.pool())
            .await
            .map_err(db_error)?;
            if updated.rows_affected() != 1 {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "proxy was not found",
                ));
            }
            Ok(())
        })
    }

    pub(crate) fn save_partner_proxy_quality_report(
        &self,
        user_id: &str,
        proxy_id: &str,
        report: &PartnerProxyQualityReport,
    ) -> io::Result<()> {
        let database = self.clone();
        let user_id = user_id.to_string();
        let proxy_id = proxy_id.to_string();
        let status = quality_status_name(report.status);
        let summary = report.summary.clone();
        let items = serde_json::to_string(&report.items).map_err(db_error)?;
        let checked_at = report.checked_at_unix;
        self.execute_blocking(async move {
            let result = sqlx::query(
                "UPDATE partner_proxy_runtime SET quality_status = ?, quality_summary = ?,
                 quality_items_json = ?, quality_checked_at = ?, updated_at = ?
                 WHERE user_id = ? AND proxy_id = ?",
            )
            .bind(status)
            .bind(summary)
            .bind(items)
            .bind(checked_at as i64)
            .bind(checked_at as i64)
            .bind(user_id)
            .bind(proxy_id)
            .execute(database.pool())
            .await
            .map_err(db_error)?;
            if result.rows_affected() != 1 {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "proxy was not found",
                ));
            }
            Ok(())
        })
    }

    pub(crate) fn partner_proxy_accounts(
        &self,
        user_id: &str,
        proxy_id: &str,
    ) -> io::Result<Vec<PartnerProxyAccountView>> {
        let database = self.clone();
        let user_id = user_id.to_string();
        let proxy_id = proxy_id.to_string();
        self.execute_blocking(async move {
            let rows = sqlx::query(
                "SELECT a.account_key, a.display_name, a.email, a.llm_provider_code, a.channel_code
                 FROM local_account_proxy_binding b
                 JOIN local_account a ON a.user_id = b.user_id AND a.local_account_id = b.local_account_id
                 WHERE b.user_id = ? AND b.proxy_id = ?
                 UNION ALL
                 SELECT k.credential_registration_id, k.account_display_name, NULL, k.llm_provider_code, k.channel_code
                 FROM local_byok_account k
                 WHERE k.user_id = ? AND k.proxy_id = ? AND k.credential_registration_id IS NOT NULL
                 ORDER BY display_name, account_key",
            )
            .bind(&user_id)
            .bind(&proxy_id)
            .bind(&user_id)
            .bind(&proxy_id)
            .fetch_all(database.pool())
            .await
            .map_err(db_error)?;
            rows.into_iter().map(|row| Ok(PartnerProxyAccountView {
                account_key: row.try_get("account_key").map_err(db_error)?,
                display_name: row.try_get("display_name").map_err(db_error)?,
                email: row.try_get("email").map_err(db_error)?,
                llm_provider_code: row.try_get("llm_provider_code").map_err(db_error)?,
                channel_code: row.try_get("channel_code").map_err(db_error)?,
            })).collect()
        })
    }

    pub(crate) fn delete_partner_proxy(&self, user_id: &str, proxy_id: &str) -> io::Result<bool> {
        let database = self.clone();
        let user_id = user_id.to_string();
        let proxy_id = proxy_id.to_string();
        self.execute_blocking(async move {
            let reference_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM partner_proxy WHERE user_id = ? AND fallback_proxy_id = ?",
            )
            .bind(&user_id)
            .bind(&proxy_id)
            .fetch_one(database.pool())
            .await
            .map_err(db_error)?;
            if reference_count > 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "proxy is configured as a backup for another proxy",
                ));
            }
            let result =
                sqlx::query("DELETE FROM partner_proxy WHERE user_id = ? AND proxy_id = ?")
                    .bind(user_id)
                    .bind(proxy_id)
                    .execute(database.pool())
                    .await
                    .map_err(db_error)?;
            Ok(result.rows_affected() == 1)
        })
    }

    pub(crate) fn configure_account_egress(
        &self,
        user_id: &str,
        account_key: &str,
        egress_source: primerouter_trust::PartnerAccountEgressSource,
        proxy_id: Option<&str>,
        now: u64,
    ) -> io::Result<()> {
        let database = self.clone();
        let user_id = user_id.to_string();
        let account_key = account_key.to_string();
        let proxy_id = proxy_id.map(str::to_string);
        self.execute_blocking(async move {
            let local_account_id: String = sqlx::query_scalar("SELECT local_account_id FROM local_account WHERE user_id = ? AND account_key = ? AND desired_intent <> 'DELETE_REQUESTED'")
                .bind(&user_id).bind(&account_key).fetch_optional(database.pool()).await.map_err(db_error)?
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "local account was not found"))?;
            if let Some(proxy_id) = proxy_id.as_ref() {
                let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM partner_proxy p JOIN partner_proxy_runtime r ON r.user_id = p.user_id AND r.proxy_id = p.proxy_id WHERE p.user_id = ? AND p.proxy_id = ? AND r.enabled = 1 AND (p.expires_at IS NULL OR p.expires_at > ?)")
                    .bind(&user_id).bind(proxy_id).bind(now as i64).fetch_optional(database.pool()).await.map_err(db_error)?;
                if exists.is_none() { return Err(io::Error::new(io::ErrorKind::NotFound, "enabled proxy was not found")); }
            }
            let mut tx = database.begin_write().await?;
            let select = match database.driver() {
                crate::application::config::PartnerStorageDriver::Sqlite => "SELECT c.credential_json, COALESCE(b.proxy_id,'') AS proxy_id FROM local_account_credential c LEFT JOIN local_account_proxy_binding b ON b.user_id=c.user_id AND b.local_account_id=c.local_account_id WHERE c.user_id=? AND c.local_account_id=?",
                crate::application::config::PartnerStorageDriver::Mysql => "SELECT CAST(c.credential_json AS CHAR) AS credential_json, COALESCE(b.proxy_id,'') AS proxy_id FROM local_account_credential c LEFT JOIN local_account_proxy_binding b ON b.user_id=c.user_id AND b.local_account_id=c.local_account_id WHERE c.user_id=? AND c.local_account_id=? FOR UPDATE",
            };
            let current = sqlx::query(select).bind(&user_id).bind(&local_account_id)
                .fetch_one(&mut *tx).await.map_err(db_error)?;
            let payload: serde_json::Value = match database.driver() {
                PartnerStorageDriver::Sqlite => serde_json::from_str(&current.try_get::<String, _>("credential_json").map_err(db_error)?),
                PartnerStorageDriver::Mysql => serde_json::from_slice(&current.try_get::<Vec<u8>, _>("credential_json").map_err(db_error)?),
            }.map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            let current_proxy: String = current.try_get("proxy_id").map_err(db_error)?;
            if payload["egress_source"].as_str() == Some(egress_source.wire_value())
                && current_proxy == proxy_id.as_deref().unwrap_or_default()
            {
                return tx.commit().await.map_err(db_error);
            }
            sqlx::query("DELETE FROM local_account_proxy_binding WHERE user_id = ? AND local_account_id = ?")
                .bind(&user_id).bind(&local_account_id).execute(&mut *tx).await.map_err(db_error)?;
            if let Some(proxy_id) = proxy_id {
                sqlx::query("INSERT INTO local_account_proxy_binding(user_id, local_account_id, proxy_id, created_at, updated_at) VALUES (?, ?, ?, ?, ?)")
                    .bind(&user_id).bind(&local_account_id).bind(proxy_id).bind(now as i64).bind(now as i64).execute(&mut *tx).await.map_err(db_error)?;
            }
            let update = match database.driver() {
                crate::application::config::PartnerStorageDriver::Sqlite => "UPDATE local_account_credential SET credential_json=json_set(credential_json,'$.egress_source',?) WHERE user_id=? AND local_account_id=?",
                crate::application::config::PartnerStorageDriver::Mysql => "UPDATE local_account_credential SET credential_json=JSON_SET(credential_json,'$.egress_source',?) WHERE user_id=? AND local_account_id=?",
            };
            sqlx::query(update).bind(egress_source.wire_value())
                .bind(&user_id).bind(&local_account_id).execute(&mut *tx).await.map_err(db_error)?;
            sqlx::query(UPDATE_EGRESS_REVISION)
                .bind(uuid::Uuid::now_v7().to_string()).bind(now as i64).bind(&user_id).bind(&local_account_id).execute(&mut *tx).await.map_err(db_error)?;
            tx.commit().await.map_err(db_error)
        })
    }
}

struct ProxyPipeBindingFence {
    user_id: String,
    credential_registration_id: String,
    runtime_config_revision: i64,
}

struct StoredProxyConfig {
    display_name: String,
    protocol: PartnerProxyProtocol,
    host: String,
    port: u16,
    username: Option<String>,
    password: Option<String>,
    expires_at_unix: Option<u64>,
    fallback_mode: PartnerProxyFallbackMode,
    fallback_proxy_id: Option<String>,
}

fn stored_proxy_config_from_row(
    row: &sqlx::any::AnyRow,
    driver: PartnerStorageDriver,
) -> io::Result<StoredProxyConfig> {
    Ok(StoredProxyConfig {
        display_name: row.try_get("display_name").map_err(db_error)?,
        protocol: parse_protocol(
            row.try_get::<String, _>("protocol")
                .map_err(db_error)?
                .as_str(),
        )?,
        host: row.try_get("host").map_err(db_error)?,
        port: u16::try_from(row.try_get::<i64, _>("port").map_err(db_error)?).map_err(db_error)?,
        username: row.try_get("username").map_err(db_error)?,
        password: optional_text_named(row, "password", driver)?,
        expires_at_unix: optional_u64(row, "expires_at")?,
        fallback_mode: parse_fallback_mode(
            row.try_get::<String, _>("fallback_mode")
                .map_err(db_error)?
                .as_str(),
        )?,
        fallback_proxy_id: row.try_get("fallback_proxy_id").map_err(db_error)?,
    })
}

fn build_proxy_config(
    proxy_id: &str,
    configs: &HashMap<String, StoredProxyConfig>,
    chain: &mut Vec<String>,
) -> io::Result<Option<PartnerProxyConfig>> {
    let Some(config) = configs.get(proxy_id) else {
        return Ok(None);
    };
    if chain.iter().any(|value| value == proxy_id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "proxy fallback chain contains a cycle",
        ));
    }
    chain.push(proxy_id.to_string());
    let fallback_proxy = match config.fallback_mode {
        PartnerProxyFallbackMode::Proxy => {
            let fallback_id = config.fallback_proxy_id.as_deref().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "fallback proxy is missing")
            })?;
            Some(Box::new(
                build_proxy_config(fallback_id, configs, chain)?.ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "fallback proxy is unavailable")
                })?,
            ))
        }
        PartnerProxyFallbackMode::None | PartnerProxyFallbackMode::Direct => None,
    };
    chain.pop();
    Ok(Some(PartnerProxyConfig {
        proxy_id: proxy_id.to_string(),
        display_name: config.display_name.clone(),
        protocol: config.protocol,
        host: config.host.clone(),
        port: config.port,
        username: config.username.clone(),
        password: config.password.clone(),
        expires_at_unix: config.expires_at_unix,
        fallback_mode: config.fallback_mode,
        fallback_proxy,
    }))
}

async fn validate_fallback_chain(
    transaction: &mut sqlx::Transaction<'_, sqlx::Any>,
    user_id: &str,
    primary_proxy_id: &str,
    fallback_proxy_id: &str,
) -> io::Result<()> {
    let rows = sqlx::query(
        "WITH RECURSIVE chain(proxy_id, fallback_proxy_id) AS (
           SELECT p.proxy_id, p.fallback_proxy_id FROM partner_proxy p
           JOIN partner_proxy_runtime r ON r.user_id = p.user_id AND r.proxy_id = p.proxy_id
           WHERE p.user_id = ? AND p.proxy_id = ? AND r.enabled = 1
           UNION
           SELECT p.proxy_id, p.fallback_proxy_id FROM partner_proxy p
           JOIN chain ON p.proxy_id = chain.fallback_proxy_id
           WHERE p.user_id = ?
         ) SELECT proxy_id, fallback_proxy_id FROM chain",
    )
    .bind(user_id)
    .bind(fallback_proxy_id)
    .bind(user_id)
    .fetch_all(&mut **transaction)
    .await
    .map_err(db_error)?;
    if rows.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "enabled fallback proxy was not found",
        ));
    }
    for row in &rows {
        let proxy_id: String = row.try_get("proxy_id").map_err(db_error)?;
        let next_id: Option<String> = row.try_get("fallback_proxy_id").map_err(db_error)?;
        if proxy_id == primary_proxy_id || next_id.as_deref() == Some(primary_proxy_id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "proxy fallback would create a cycle",
            ));
        }
    }
    Ok(())
}

fn protocol_name(value: PartnerProxyProtocol) -> &'static str {
    match value {
        PartnerProxyProtocol::Http => "HTTP",
        PartnerProxyProtocol::Https => "HTTPS",
        PartnerProxyProtocol::Socks5 => "SOCKS5",
        PartnerProxyProtocol::Socks5h => "SOCKS5H",
    }
}
fn fallback_mode_name(value: PartnerProxyFallbackMode) -> &'static str {
    match value {
        PartnerProxyFallbackMode::None => "NONE",
        PartnerProxyFallbackMode::Direct => "DIRECT",
        PartnerProxyFallbackMode::Proxy => "PROXY",
    }
}
fn parse_fallback_mode(value: &str) -> io::Result<PartnerProxyFallbackMode> {
    match value {
        "NONE" => Ok(PartnerProxyFallbackMode::None),
        "DIRECT" => Ok(PartnerProxyFallbackMode::Direct),
        "PROXY" => Ok(PartnerProxyFallbackMode::Proxy),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported proxy fallback mode",
        )),
    }
}
fn quality_status_name(value: PartnerProxyQualityStatus) -> &'static str {
    match value {
        PartnerProxyQualityStatus::Healthy => "HEALTHY",
        PartnerProxyQualityStatus::Warning => "WARNING",
        PartnerProxyQualityStatus::Failed => "FAILED",
        PartnerProxyQualityStatus::Challenge => "CHALLENGE",
    }
}
fn parse_quality_status(value: &str) -> io::Result<PartnerProxyQualityStatus> {
    match value {
        "HEALTHY" => Ok(PartnerProxyQualityStatus::Healthy),
        "WARNING" => Ok(PartnerProxyQualityStatus::Warning),
        "FAILED" => Ok(PartnerProxyQualityStatus::Failed),
        "CHALLENGE" => Ok(PartnerProxyQualityStatus::Challenge),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported proxy quality status",
        )),
    }
}
fn parse_protocol(value: &str) -> io::Result<PartnerProxyProtocol> {
    match value {
        "HTTP" => Ok(PartnerProxyProtocol::Http),
        "HTTPS" => Ok(PartnerProxyProtocol::Https),
        "SOCKS5" => Ok(PartnerProxyProtocol::Socks5),
        "SOCKS5H" => Ok(PartnerProxyProtocol::Socks5h),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported proxy protocol",
        )),
    }
}
fn parse_probe_status(value: &str) -> io::Result<PartnerProxyProbeStatus> {
    match value {
        "UNTESTED" => Ok(PartnerProxyProbeStatus::Untested),
        "SUCCESS" => Ok(PartnerProxyProbeStatus::Success),
        "FAILED" => Ok(PartnerProxyProbeStatus::Failed),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported proxy probe status",
        )),
    }
}
fn partner_proxy_view_from_row(row: sqlx::any::AnyRow) -> io::Result<PartnerProxyView> {
    Ok(PartnerProxyView {
        proxy_id: row.try_get("proxy_id").map_err(db_error)?,
        display_name: row.try_get("display_name").map_err(db_error)?,
        protocol: parse_protocol(
            row.try_get::<String, _>("protocol")
                .map_err(db_error)?
                .as_str(),
        )?,
        host: row.try_get("host").map_err(db_error)?,
        port: u16::try_from(row.try_get::<i64, _>("port").map_err(db_error)?).map_err(db_error)?,
        username: row.try_get("username").map_err(db_error)?,
        password_configured: row
            .try_get::<i64, _>("password_configured")
            .map_err(db_error)?
            != 0,
        account_count: u64::try_from(row.try_get::<i64, _>("account_count").map_err(db_error)?)
            .map_err(db_error)?,
        enabled: row.try_get::<i64, _>("enabled").map_err(db_error)? != 0,
        probe_status: parse_probe_status(
            row.try_get::<String, _>("probe_status")
                .map_err(db_error)?
                .as_str(),
        )?,
        observed_exit_ip: row.try_get("observed_exit_ip").map_err(db_error)?,
        country: row.try_get("country").map_err(db_error)?,
        country_code: row.try_get("country_code").map_err(db_error)?,
        region: row.try_get("region").map_err(db_error)?,
        city: row.try_get("city").map_err(db_error)?,
        latency_ms: optional_u64(&row, "latency_ms")?,
        node_connect_sample: None,
        last_probe_message: row.try_get("last_probe_message").map_err(db_error)?,
        last_probed_at_unix: optional_u64(&row, "last_probed_at")?,
        expires_at_unix: optional_u64(&row, "expires_at")?,
        expiry_warn_days: u16::try_from(
            row.try_get::<i64, _>("expiry_warn_days")
                .map_err(db_error)?,
        )
        .map_err(db_error)?,
        fallback_mode: parse_fallback_mode(
            row.try_get::<String, _>("fallback_mode")
                .map_err(db_error)?
                .as_str(),
        )?,
        fallback_proxy_id: row.try_get("fallback_proxy_id").map_err(db_error)?,
        fallback_proxy_name: row.try_get("fallback_proxy_name").map_err(db_error)?,
        quality_status: row
            .try_get::<Option<String>, _>("quality_status")
            .map_err(db_error)?
            .map(|value| parse_quality_status(&value))
            .transpose()?,
        quality_summary: row.try_get("quality_summary").map_err(db_error)?,
        quality_checked_at_unix: optional_u64(&row, "quality_checked_at")?,
        quality_items: parse_quality_items(row.try_get("quality_items_json").map_err(db_error)?)?,
        created_at_unix: u64::try_from(row.try_get::<i64, _>("created_at").map_err(db_error)?)
            .map_err(db_error)?,
        updated_at_unix: u64::try_from(row.try_get::<i64, _>("updated_at").map_err(db_error)?)
            .map_err(db_error)?,
    })
}
fn optional_u64(row: &sqlx::any::AnyRow, name: &str) -> io::Result<Option<u64>> {
    row.try_get::<Option<i64>, _>(name)
        .map_err(db_error)?
        .map(u64::try_from)
        .transpose()
        .map_err(db_error)
}

fn optional_text_named(
    row: &sqlx::any::AnyRow,
    name: &str,
    driver: PartnerStorageDriver,
) -> io::Result<Option<String>> {
    match driver {
        PartnerStorageDriver::Sqlite => row.try_get(name).map_err(db_error),
        PartnerStorageDriver::Mysql => row
            .try_get::<Option<Vec<u8>>, _>(name)
            .map_err(db_error)?
            .map(|bytes| {
                String::from_utf8(bytes)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
            })
            .transpose(),
    }
}

fn parse_quality_items(value: Option<String>) -> io::Result<Vec<PartnerProxyQualityItem>> {
    let items = value
        .map(|value| serde_json::from_str::<Vec<PartnerProxyQualityItem>>(&value).map_err(db_error))
        .transpose()?
        .unwrap_or_default();
    Ok(items)
}

fn db_error(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::other(error)
}
