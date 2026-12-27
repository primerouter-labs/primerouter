use crate::domain::credential::ProvisionCredentialRequest;
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError};
use crate::domain::lifecycle::{attach_account_commands, merge_partner_llm_account_lifecycle};
use crate::domain::oauth_account::{
    CredentialImportRecovery, OAuthAccountView, StoredOAuthAccount,
};
use crate::domain::partner_context::PartnerClientContext;
use crate::domain::partner_llm_account::{
    LlmProviderChannelTreeResponse, PartnerLlmAccountBatchDeleteItem,
    PartnerLlmAccountBatchDeleteRequest, PartnerLlmAccountBatchItemResult,
    PartnerLlmAccountBatchProvisionRequest, PartnerLlmAccountBatchResult,
    PartnerLlmAccountBatchSelectionRequest, PartnerLlmAccountBatchTarget,
    PartnerLlmAccountBatchUpdateRequest, PartnerLlmAccountConfigurationUpdate,
    PartnerLlmAccountConnectionTestOptions, PartnerLlmAccountConnectionTestRequest,
    PartnerLlmAccountConnectionTestResult, PartnerLlmAccountLifecycleView,
    PartnerLlmAccountPrivateSpacesUpdate, PartnerLlmAccountSettingsUpdate,
    PartnerPrivateSpaceResponse,
};
use crate::domain::proxy::{
    PartnerProxyAccountView, PartnerProxyBatchImportItemResult, PartnerProxyBatchImportRequest,
    PartnerProxyBatchImportResult, PartnerProxyBatchImportStatus, PartnerProxyBatchProbeRequest,
    PartnerProxyBatchProbeResult, PartnerProxyBatchUpdateItemResult,
    PartnerProxyBatchUpdateRequest, PartnerProxyBatchUpdateResult, PartnerProxyDataFile,
    PartnerProxyDataItem, PartnerProxyImportResult, PartnerProxyListQuery, PartnerProxyPage,
    PartnerProxyProbeResult, PartnerProxyQualityReport, PartnerProxyUrlView, PartnerProxyView,
    SavePartnerProxyRequest, normalize_proxy,
};
use crate::ports::account::{
    AccountCommandCoordinator, Clock, LocalOAuthAccountRepositoryFactory, PartnerAccountRelay,
    PortResult,
};
use crate::ports::oauth::OAuthProvider;
use crate::ports::proxy::{DesktopProxyRuntime, LocalProxyRepository, PartnerProxyProber};
use primerouter_trust::PartnerProxyFallbackMode;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum DesktopProxyReconcileState {
    Active,
    Idle,
    Failed,
}

pub struct PartnerAccountUseCases {
    pub local_accounts: Arc<dyn LocalOAuthAccountRepositoryFactory + Send + Sync>,
    pub relay: Arc<dyn PartnerAccountRelay + Send + Sync>,
    pub coordinator: Arc<dyn AccountCommandCoordinator + Send + Sync>,
    pub clock: Arc<dyn Clock + Send + Sync>,
    pub proxies: Arc<dyn LocalProxyRepository + Send + Sync>,
    pub proxy_prober: Arc<dyn PartnerProxyProber + Send + Sync>,
    pub oauth: Arc<dyn OAuthProvider + Send + Sync>,
    pub desktop_proxies: Option<Arc<dyn DesktopProxyRuntime>>,
    pub desktop_proxy_wake: Option<Arc<tokio::sync::Notify>>,
}

impl PartnerAccountUseCases {
    pub fn export_accounts(
        &self,
        config: &PartnerClientContext,
        account_keys: Vec<String>,
    ) -> PortResult<crate::domain::oauth_account::AccountDataFile> {
        let moderation_allowed = self.relay.moderation_inventory_access(config)?;
        let selected: HashSet<_> = account_keys.into_iter().collect();
        let accounts = self.local_accounts.load(config)?.accounts()?;
        let accounts: Vec<_> = accounts
            .into_iter()
            .filter(|account| selected.contains(&account.account_key))
            .collect();
        if accounts.len() != selected.len() {
            return Err(request_error(
                PartnerClientApiStatus::LocalAccountNotFound,
                "selected local account was not found",
            ));
        }
        if !moderation_allowed
            && accounts
                .iter()
                .any(|account| account.account_purpose == primerouter_core::account::AccountPurpose::Moderation)
        {
            return Err(request_error(
                PartnerClientApiStatus::AccountPurposeForbidden,
                "this Partner API key cannot access moderation accounts",
            ));
        }
        let accounts = accounts
            .into_iter()
            .map(|account| {
                let mut credential = account.credential;
                credential.llm_provider_code = Some(account.llm_provider_code);
                credential.channel_code = account.channel_code;
                credential.moderation =
                    account.account_purpose == primerouter_core::account::AccountPurpose::Moderation;
                credential.access_token_expires_at_unix =
                    Some(account.access_token_expires_at_unix);
                // Device bindings and Relay registration state do not travel with credentials.
                credential.local_installation = None;
                credential.web_session_cookie = None;
                credential.refresh_owner = primerouter_trust::PartnerCredentialRefreshOwner::Worker;
                credential.egress_source =
                    Some(primerouter_trust::PartnerAccountEgressSource::PartnerClient);
                credential.channel_id = None;
                credential.replaces_account_key = None;
                credential.replaces_registration_id = None;
                credential.proxy = None;
                credential.access_token_expires_in_seconds = None;
                credential
            })
            .collect();
        Ok(crate::domain::oauth_account::AccountDataFile {
            format: "primerouter-accounts",
            version: 1,
            accounts,
        })
    }

    pub(crate) fn reconcile_desktop_proxies(&self) {
        let _ = self.reconcile_desktop_proxies_for_monitor();
        self.wake_desktop_proxy_monitor();
    }

    pub(crate) fn reconcile_desktop_proxies_for_monitor(&self) -> DesktopProxyReconcileState {
        let Some(runtime) = self.desktop_proxies.as_ref() else {
            return DesktopProxyReconcileState::Idle;
        };
        // Reconciliation cannot roll back durable bindings; the monitor retries failures.
        match self.proxies.bound_configs() {
            Ok(configs) => {
                let has_managed = has_managed_desktop_proxy(&configs);
                if runtime.reconcile(&configs).is_err() {
                    tracing::warn!("Desktop proxy reconciliation failed; periodic retry remains active");
                    DesktopProxyReconcileState::Failed
                } else if has_managed {
                    DesktopProxyReconcileState::Active
                } else {
                    DesktopProxyReconcileState::Idle
                }
            }
            Err(_) => {
                tracing::warn!("Desktop proxy reconciliation failed; periodic retry remains active");
                DesktopProxyReconcileState::Failed
            }
        }
    }

    fn wake_desktop_proxy_monitor(&self) {
        if let Some(wake) = self.desktop_proxy_wake.as_ref() {
            wake.notify_one();
        }
    }

    pub fn upload_available(&self, config: &PartnerClientContext) -> PortResult<bool> {
        self.relay.upload_available(config)
    }

    pub fn upload_workers(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<Vec<crate::domain::credential::UploadWorker>> {
        if !self.relay.can_provision_moderation(config)? {
            return Err(request_error(
                PartnerClientApiStatus::CustomWorkerUploadForbidden,
                "this Partner API key cannot select a custom upload Worker",
            ));
        }
        self.relay.upload_workers(config)
    }
    pub fn partner_proxies(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<Vec<PartnerProxyView>> {
        let mut proxies = self.proxies.list(&config.user_id)?;
        self.attach_node_connect_samples(config, &mut proxies);
        Ok(proxies)
    }

    pub fn partner_proxy_page(
        &self,
        config: &PartnerClientContext,
        query: PartnerProxyListQuery,
    ) -> PortResult<PartnerProxyPage> {
        let mut page = self
            .proxies
            .page(&config.user_id, query, self.clock.now_unix())?;
        self.attach_node_connect_samples(config, &mut page.items);
        Ok(page)
    }

    fn attach_node_connect_samples(
        &self,
        config: &PartnerClientContext,
        proxies: &mut [PartnerProxyView],
    ) {
        let Some(runtime) = &self.desktop_proxies else {
            return;
        };
        for proxy in proxies {
            if !proxy.enabled
                || !proxy
                    .username
                    .as_deref()
                    .is_some_and(|name| name.starts_with("primerouter-mihomo-"))
            {
                continue;
            }
            if let Ok(Some(configuration)) = self.proxies.config(&config.user_id, &proxy.proxy_id) {
                proxy.node_connect_sample =
                    runtime.cached_node_connect(&configuration).ok().flatten();
            }
        }
    }

    pub fn batch_import_partner_proxies(
        &self,
        config: &PartnerClientContext,
        request: PartnerProxyBatchImportRequest,
    ) -> PortResult<PartnerProxyBatchImportResult> {
        let mut existing = self.proxies.data_items(&config.user_id)?;
        let mut result = PartnerProxyBatchImportResult {
            added: 0,
            updated: 0,
            duplicate: 0,
            invalid: 0,
            failed: 0,
            items: Vec::new(),
        };
        for (index, raw_line) in request.lines.into_iter().enumerate() {
            let line_number = index + 1;
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let parsed = match parse_proxy_import_line(line) {
                Ok(parsed) => parsed,
                Err(reason) => {
                    result.invalid += 1;
                    result.items.push(PartnerProxyBatchImportItemResult {
                        line: line_number,
                        display: line.to_string(),
                        status: PartnerProxyBatchImportStatus::Invalid,
                        proxy_id: None,
                        error_code: Some(reason.error_code().to_string()),
                        biz_code: Some(reason.biz_code()),
                        http_code: Some(reason.http_code()),
                        reason: Some(reason.safe_message().to_string()),
                    });
                    continue;
                }
            };
            let exact = existing
                .iter()
                .find(|item| proxy_import_key(item) == proxy_request_key(&parsed));
            if let Some(item) = exact {
                result.duplicate += 1;
                result.items.push(PartnerProxyBatchImportItemResult {
                    line: line_number,
                    display: line.to_string(),
                    status: PartnerProxyBatchImportStatus::Duplicate,
                    proxy_id: Some(item.proxy_id.clone()),
                    error_code: None,
                    biz_code: None,
                    http_code: None,
                    reason: None,
                });
                continue;
            }
            let endpoint_index = existing
                .iter()
                .position(|item| proxy_endpoint_key(item) == request_endpoint_key(&parsed));
            let status = if endpoint_index.is_some() {
                PartnerProxyBatchImportStatus::Updated
            } else {
                PartnerProxyBatchImportStatus::Added
            };
            let mut save_request = parsed;
            if let Some(existing_index) = endpoint_index {
                save_request.proxy_id = Some(existing[existing_index].proxy_id.clone());
                save_request.display_name = existing[existing_index].display_name.clone();
            }
            let saved_password = save_request.password.clone();
            let clear_password = save_request.clear_password;
            match self.save_partner_proxy(config, save_request) {
                Ok(view) => {
                    match status {
                        PartnerProxyBatchImportStatus::Added => result.added += 1,
                        PartnerProxyBatchImportStatus::Updated => result.updated += 1,
                        _ => {}
                    }
                    let effective_password = if clear_password || view.username.is_none() {
                        None
                    } else if saved_password.is_some() {
                        saved_password
                    } else {
                        endpoint_index.and_then(|idx| existing[idx].password.clone())
                    };
                    let data_item = PartnerProxyDataItem {
                        proxy_id: view.proxy_id.clone(),
                        display_name: view.display_name.clone(),
                        protocol: view.protocol,
                        host: view.host.clone(),
                        port: view.port,
                        username: view.username.clone(),
                        password: effective_password,
                        enabled: view.enabled,
                        expires_at_unix: view.expires_at_unix,
                        expiry_warn_days: view.expiry_warn_days,
                        fallback_mode: view.fallback_mode,
                        fallback_proxy_id: view.fallback_proxy_id.clone(),
                    };
                    if let Some(existing_index) = endpoint_index {
                        existing[existing_index] = data_item;
                    } else {
                        existing.push(data_item);
                    }
                    result.items.push(PartnerProxyBatchImportItemResult {
                        line: line_number,
                        display: line.to_string(),
                        status,
                        proxy_id: Some(view.proxy_id),
                        error_code: None,
                        biz_code: None,
                        http_code: None,
                        reason: None,
                    });
                }
                Err(error) => {
                    result.failed += 1;
                    result.items.push(PartnerProxyBatchImportItemResult {
                        line: line_number,
                        display: line.to_string(),
                        status: PartnerProxyBatchImportStatus::Failed,
                        proxy_id: None,
                        error_code: Some(error.error_code().to_string()),
                        biz_code: Some(error.biz_code()),
                        http_code: Some(error.http_code()),
                        reason: Some(error.safe_message().to_string()),
                    });
                }
            }
        }
        Ok(result)
    }

    pub fn batch_update_partner_proxies(
        &self,
        config: &PartnerClientContext,
        request: PartnerProxyBatchUpdateRequest,
    ) -> PortResult<PartnerProxyBatchUpdateResult> {
        if request.proxy_ids.is_empty()
            || (request.enabled.is_none()
                && !request.set_expires_at
                && request.expiry_warn_days.is_none()
                && request.fallback_mode.is_none())
        {
            return Err(request_error(
                PartnerClientApiStatus::ProxyBulkUpdateSelectionRequired,
                "select proxies and at least one field to update",
            ));
        }
        if request.expiry_warn_days.is_some_and(|days| days > 365) {
            return Err(request_error(
                PartnerClientApiStatus::ProxyExpiryWarningInvalid,
                "proxy expiry warning must be between 0 and 365 days",
            ));
        }
        let all_views = self.proxies.list(&config.user_id)?;
        let views = all_views
            .iter()
            .map(|proxy| (proxy.proxy_id.as_str(), proxy))
            .collect::<HashMap<_, _>>();
        let data = self.proxies.data_items(&config.user_id)?;
        let data = data
            .into_iter()
            .map(|proxy| (proxy.proxy_id.clone(), proxy))
            .collect::<HashMap<_, _>>();
        let mut seen = HashSet::new();
        let mut result = PartnerProxyBatchUpdateResult {
            updated: 0,
            skipped: 0,
            items: Vec::new(),
        };
        for proxy_id in request
            .proxy_ids
            .iter()
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
        {
            if !seen.insert(proxy_id.to_string()) {
                continue;
            }
            let outcome = (|| -> PortResult<()> {
                let current = data.get(proxy_id).ok_or_else(|| {
                    request_error(PartnerClientApiStatus::ProxyNotFound, "proxy was not found")
                })?;
                let view = views.get(proxy_id).ok_or_else(|| {
                    request_error(PartnerClientApiStatus::ProxyNotFound, "proxy was not found")
                })?;
                if request.enabled == Some(false) && view.account_count > 0 {
                    return Err(request_error(
                        PartnerClientApiStatus::ProxyBoundAccountConflict,
                        "unbind all accounts before disabling this proxy",
                    ));
                }
                let fallback_mode = request.fallback_mode.unwrap_or(current.fallback_mode);
                let fallback_proxy_id = if request.fallback_mode.is_some() {
                    request.fallback_proxy_id.clone()
                } else {
                    current.fallback_proxy_id.clone()
                };
                if fallback_mode == PartnerProxyFallbackMode::Proxy
                    && fallback_proxy_id
                        .as_deref()
                        .is_none_or(|id| id.trim().is_empty())
                {
                    return Err(request_error(
                        PartnerClientApiStatus::ProxyFallbackRequired,
                        "fallback proxy is required",
                    ));
                }
                if fallback_proxy_id.as_deref() == Some(proxy_id) {
                    return Err(request_error(
                        PartnerClientApiStatus::ProxyFallbackSelfReference,
                        "fallback proxy cannot be itself",
                    ));
                }
                let expires_at_unix = if request.set_expires_at {
                    request.expires_at_unix
                } else {
                    current.expires_at_unix
                };
                if fallback_mode != PartnerProxyFallbackMode::None && expires_at_unix.is_none() {
                    return Err(request_error(
                        PartnerClientApiStatus::ProxyFallbackExpiryRequired,
                        "proxy expiry is required when a fallback is configured",
                    ));
                }
                if request.set_expires_at
                    || request.expiry_warn_days.is_some()
                    || request.fallback_mode.is_some()
                {
                    self.save_partner_proxy(
                        config,
                        SavePartnerProxyRequest {
                            proxy_id: Some(current.proxy_id.clone()),
                            display_name: current.display_name.clone(),
                            protocol: current.protocol,
                            host: current.host.clone(),
                            port: current.port,
                            username: current.username.clone(),
                            password: current.password.clone(),
                            clear_password: false,
                            expires_at_unix,
                            expiry_warn_days: request
                                .expiry_warn_days
                                .unwrap_or(current.expiry_warn_days),
                            fallback_mode,
                            fallback_proxy_id: (fallback_mode == PartnerProxyFallbackMode::Proxy)
                                .then_some(fallback_proxy_id)
                                .flatten(),
                        },
                    )?;
                }
                if let Some(enabled) = request.enabled {
                    self.set_partner_proxy_enabled(config, proxy_id, enabled)?;
                }
                Ok(())
            })();
            match outcome {
                Ok(()) => {
                    result.updated += 1;
                    result.items.push(PartnerProxyBatchUpdateItemResult {
                        proxy_id: proxy_id.to_string(),
                        success: true,
                        reason: None,
                    });
                }
                Err(error) => {
                    result.skipped += 1;
                    result.items.push(PartnerProxyBatchUpdateItemResult {
                        proxy_id: proxy_id.to_string(),
                        success: false,
                        reason: Some(error.to_string()),
                    });
                }
            }
        }
        Ok(result)
    }

    pub fn batch_probe_partner_proxies(
        &self,
        config: &PartnerClientContext,
        request: PartnerProxyBatchProbeRequest,
    ) -> PortResult<PartnerProxyBatchProbeResult> {
        let selected = request
            .proxy_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty())
            .collect::<HashSet<_>>();
        let proxies = self.proxies.list(&config.user_id)?;
        let mut candidates = Vec::new();
        for proxy in proxies {
            if !selected.is_empty() && !selected.contains(proxy.proxy_id.as_str()) {
                continue;
            }
            candidates.push(proxy.proxy_id);
        }
        let queue = std::sync::Mutex::new(candidates);
        let counters = std::sync::Mutex::new((0usize, 0usize));
        std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| {
                    loop {
                        let proxy_id = {
                            queue
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .pop()
                        };
                        let Some(proxy_id) = proxy_id else {
                            break;
                        };
                        let success = if request.quality {
                            self.check_partner_proxy_quality(config, &proxy_id)
                                .is_ok_and(|report| {
                                    report.status
                                        == crate::domain::proxy::PartnerProxyQualityStatus::Healthy
                                })
                        } else {
                            self.probe_partner_proxy(config, &proxy_id)
                                .is_ok_and(|result| result.success)
                        };
                        let mut counters = counters
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        if success {
                            counters.0 += 1;
                        } else {
                            counters.1 += 1;
                        }
                    }
                });
            }
        });
        let (succeeded, failed) = *counters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(PartnerProxyBatchProbeResult {
            checked: succeeded + failed,
            succeeded,
            failed,
        })
    }

    pub fn export_partner_proxies(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<PartnerProxyDataFile> {
        Ok(PartnerProxyDataFile {
            version: 1,
            exported_at_unix: self.clock.now_unix(),
            proxies: self.proxies.data_items(&config.user_id)?,
        })
    }

    pub fn import_partner_proxies(
        &self,
        config: &PartnerClientContext,
        data: PartnerProxyDataFile,
    ) -> PortResult<PartnerProxyImportResult> {
        if data.version != 1 {
            return Err(request_error(
                PartnerClientApiStatus::ProxyImportVersionUnsupported,
                "unsupported proxy data file version",
            ));
        }
        let existing = self.proxies.data_items(&config.user_id)?;
        let existing_ids = existing
            .iter()
            .map(|proxy| proxy.proxy_id.as_str())
            .collect::<HashSet<_>>();
        let existing_enabled = existing
            .iter()
            .map(|proxy| (proxy.proxy_id.as_str(), proxy.enabled))
            .collect::<HashMap<_, _>>();
        let imported_ids = data
            .proxies
            .iter()
            .map(|proxy| proxy.proxy_id.trim().to_string())
            .collect::<HashSet<_>>();
        if imported_ids.len() != data.proxies.len()
            || imported_ids.iter().any(|proxy_id| proxy_id.is_empty())
        {
            return Err(request_error(
                PartnerClientApiStatus::ProxyImportIdentityInvalid,
                "proxy data contains empty or duplicate IDs",
            ));
        }
        let imported_enabled = data
            .proxies
            .iter()
            .map(|proxy| (proxy.proxy_id.as_str(), proxy.enabled))
            .collect::<HashMap<_, _>>();
        for proxy in &data.proxies {
            if proxy.fallback_mode == PartnerProxyFallbackMode::Proxy {
                let fallback_proxy_id = proxy
                    .fallback_proxy_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| {
                        request_error(
                            PartnerClientApiStatus::ProxyFallbackRequired,
                            "fallback proxy is required",
                        )
                    })?;
                if !imported_ids.contains(fallback_proxy_id)
                    && !existing_ids.contains(fallback_proxy_id)
                {
                    return Err(request_error(
                        PartnerClientApiStatus::ProxyFallbackNotFound,
                        "proxy data references a fallback proxy that does not exist",
                    ));
                }
                let fallback_enabled = imported_enabled
                    .get(fallback_proxy_id)
                    .copied()
                    .or_else(|| existing_enabled.get(fallback_proxy_id).copied())
                    .unwrap_or(false);
                if !fallback_enabled {
                    return Err(request_error(
                        PartnerClientApiStatus::ProxyFallbackDisabled,
                        "fallback proxy must be enabled",
                    ));
                }
            }
        }

        let mut pending = data.proxies;
        let enabled_by_id = pending
            .iter()
            .map(|proxy| (proxy.proxy_id.clone(), proxy.enabled))
            .collect::<HashMap<_, _>>();
        let mut imported = 0;
        let mut updated = 0;
        let mut available_ids = existing_ids
            .iter()
            .map(|proxy_id| (*proxy_id).to_string())
            .collect::<HashSet<_>>();
        while !pending.is_empty() {
            let next = pending.iter().position(|proxy| {
                proxy.fallback_mode != PartnerProxyFallbackMode::Proxy
                    || proxy
                        .fallback_proxy_id
                        .as_deref()
                        .is_some_and(|fallback_id| available_ids.contains(fallback_id))
            });
            let Some(next) = next else {
                return Err(request_error(
                    PartnerClientApiStatus::ProxyFallbackCycle,
                    "proxy data contains a fallback cycle",
                ));
            };
            let proxy = pending.remove(next);
            let proxy_id = proxy.proxy_id.clone();
            let existed = existing_ids.contains(proxy_id.as_str());
            self.save_partner_proxy(config, proxy.save_request())?;
            available_ids.insert(proxy_id.clone());
            self.set_partner_proxy_enabled(
                config,
                &proxy_id,
                enabled_by_id.get(&proxy_id).copied().unwrap_or(true),
            )?;
            if existed {
                updated += 1;
            } else {
                imported += 1;
            }
        }
        Ok(PartnerProxyImportResult { imported, updated })
    }

    pub fn partner_proxy_urls(
        &self,
        config: &PartnerClientContext,
        proxy_id: &str,
    ) -> PortResult<PartnerProxyUrlView> {
        let proxy = self
            .proxies
            .data_items(&config.user_id)?
            .into_iter()
            .find(|proxy| proxy.proxy_id == proxy_id.trim())
            .ok_or_else(|| {
                request_error(PartnerClientApiStatus::ProxyNotFound, "proxy was not found")
            })?;
        let protocol = proxy.protocol.as_wire_name();
        let display_host = if proxy.host.contains(':') && !proxy.host.starts_with('[') {
            format!("[{}]", proxy.host)
        } else {
            proxy.host.clone()
        };
        let host_port = format!("{display_host}:{}", proxy.port);
        let mut canonical =
            url::Url::parse(&format!("{protocol}://{host_port}")).map_err(|_| {
                request_error(
                    PartnerClientApiStatus::ProxyUrlInvalid,
                    "proxy address is invalid",
                )
            })?;
        if let Some(username) = proxy.username.as_deref() {
            canonical.set_username(username).map_err(|_| {
                request_error(
                    PartnerClientApiStatus::ProxyUsernameInvalid,
                    "proxy username is invalid",
                )
            })?;
        }
        canonical
            .set_password(proxy.password.as_deref())
            .map_err(|_| {
                request_error(
                    PartnerClientApiStatus::ProxyPasswordInvalid,
                    "proxy password is invalid",
                )
            })?;
        let canonical = canonical.as_str().trim_end_matches('/').to_string();
        let host_port_auth = canonical
            .split_once("//")
            .map(|(_, value)| value.to_string())
            .unwrap_or_else(|| host_port.clone());
        Ok(PartnerProxyUrlView {
            canonical,
            host_port,
            host_port_auth,
        })
    }

    pub fn save_partner_proxy(
        &self,
        config: &PartnerClientContext,
        request: SavePartnerProxyRequest,
    ) -> PortResult<PartnerProxyView> {
        let mut proxy = normalize_proxy(request)?;
        let previous = self
            .proxies
            .data_items(&config.user_id)?
            .into_iter()
            .find(|item| item.proxy_id == proxy.config.proxy_id);
        let managed = |username: Option<&str>| {
            username.is_some_and(|name| name.starts_with("primerouter-mihomo-"))
        };
        if managed(proxy.config.username.as_deref())
            || previous
                .as_ref()
                .is_some_and(|item| managed(item.username.as_deref()))
        {
            if !proxy.clear_password && proxy.config.password.is_none() {
                proxy.config.password = previous.and_then(|item| item.password);
            }
            let verified = self
                .desktop_proxies
                .as_ref()
                .map(|runtime| runtime.is_managed(&proxy.config))
                .transpose()
                .map_err(|error| {
                    PartnerClientError::new(
                        PartnerClientApiStatus::ProxyAccountBindingFailed,
                        "desktop proxy ownership verification failed",
                    )
                    .with_source(error)
                })?
                .unwrap_or(false);
            if !verified {
                return Err(request_error(
                    PartnerClientApiStatus::ProxyAccountBindingFailed,
                    "managed proxy configuration does not match the native registry",
                ));
            }
        }
        let (view, affected_account_keys) = self.proxies.save(
            &config.user_id,
            proxy.config,
            proxy.expiry_warn_days,
            proxy.clear_password,
            self.clock.now_unix(),
        )?;
        for account_key in affected_account_keys {
            let store = self.local_accounts.load(config)?;
            let account = store.account(&account_key)?.ok_or_else(|| {
                request_error(
                    PartnerClientApiStatus::LocalAccountNotFound,
                    "bound account was not found",
                )
            })?;
            drop(store);
            if account.desired_intent == crate::domain::oauth_account::LocalAccountIntent::Active {
                self.coordinator.enqueue_provision(
                    config,
                    &account.account_key,
                    account.target_worker_name.as_deref(),
                    false,
                    false,
                    false,
                )?;
            }
        }
        self.wake_desktop_proxy_monitor();
        Ok(view)
    }

    pub fn delete_partner_proxy(
        &self,
        config: &PartnerClientContext,
        proxy_id: &str,
    ) -> PortResult<()> {
        if self
            .proxies
            .list(&config.user_id)?
            .into_iter()
            .any(|proxy| proxy.proxy_id == proxy_id.trim() && proxy.account_count > 0)
        {
            return Err(request_error(
                PartnerClientApiStatus::ProxyBoundAccountConflict,
                "proxy is still bound to one or more accounts",
            ));
        }
        if !self.proxies.delete(&config.user_id, proxy_id.trim())? {
            return Err(request_error(
                PartnerClientApiStatus::ProxyNotFound,
                "proxy was not found",
            ));
        }
        self.wake_desktop_proxy_monitor();
        Ok(())
    }

    pub fn set_partner_proxy_enabled(
        &self,
        config: &PartnerClientContext,
        proxy_id: &str,
        enabled: bool,
    ) -> PortResult<PartnerProxyView> {
        let proxy_id = proxy_id.trim();
        let current = self
            .proxies
            .list(&config.user_id)?
            .into_iter()
            .find(|proxy| proxy.proxy_id == proxy_id)
            .ok_or_else(|| {
                request_error(PartnerClientApiStatus::ProxyNotFound, "proxy was not found")
            })?;
        if !enabled && current.account_count > 0 {
            return Err(request_error(
                PartnerClientApiStatus::ProxyBoundAccountConflict,
                "unbind all accounts before disabling this proxy",
            ));
        }
        if !self
            .proxies
            .set_enabled(&config.user_id, proxy_id, enabled, self.clock.now_unix())?
        {
            return Err(request_error(
                PartnerClientApiStatus::ProxyNotFound,
                "proxy was not found",
            ));
        }
        self.wake_desktop_proxy_monitor();
        self.proxies
            .list(&config.user_id)?
            .into_iter()
            .find(|proxy| proxy.proxy_id == proxy_id)
            .ok_or_else(|| {
                request_error(PartnerClientApiStatus::ProxyNotFound, "proxy was not found")
            })
    }

    pub fn probe_partner_proxy(
        &self,
        config: &PartnerClientContext,
        proxy_id: &str,
    ) -> PortResult<PartnerProxyProbeResult> {
        let proxy_id = proxy_id.trim();
        let proxy = self
            .proxies
            .config(&config.user_id, proxy_id)?
            .ok_or_else(|| {
                request_error(PartnerClientApiStatus::ProxyNotFound, "proxy was not found")
            })?;
        let result = self.proxy_prober.probe(&proxy, self.clock.now_unix())?;
        self.proxies
            .save_probe_result(&config.user_id, proxy_id, &result)?;
        Ok(result)
    }

    pub fn partner_proxy_accounts(
        &self,
        config: &PartnerClientContext,
        proxy_id: &str,
    ) -> PortResult<Vec<PartnerProxyAccountView>> {
        let proxy_id = proxy_id.trim();
        if self.proxies.config(&config.user_id, proxy_id)?.is_none() {
            return Err(request_error(
                PartnerClientApiStatus::ProxyNotFound,
                "proxy was not found",
            ));
        }
        self.proxies.accounts(&config.user_id, proxy_id)
    }

    pub fn check_partner_proxy_quality(
        &self,
        config: &PartnerClientContext,
        proxy_id: &str,
    ) -> PortResult<PartnerProxyQualityReport> {
        let proxy_id = proxy_id.trim();
        let proxy = self
            .proxies
            .config(&config.user_id, proxy_id)?
            .ok_or_else(|| {
                request_error(PartnerClientApiStatus::ProxyNotFound, "proxy was not found")
            })?;
        let report = self
            .proxy_prober
            .check_quality(&proxy, self.clock.now_unix())?;
        self.proxies
            .save_quality_report(&config.user_id, proxy_id, &report)?;
        Ok(report)
    }

    pub fn configure_partner_account_egress(
        &self,
        config: &PartnerClientContext,
        account_key: &str,
        egress_source: primerouter_trust::PartnerAccountEgressSource,
        proxy_id: Option<&str>,
    ) -> PortResult<serde_json::Value> {
        self.configure_partner_account_egress_from_snapshot(
            config,
            account_key,
            egress_source,
            proxy_id,
            None,
        )
    }

    pub(crate) fn with_account_egress(
        &self,
        mut config: PartnerClientContext,
        source: primerouter_trust::PartnerAccountEgressSource,
        proxy_id: Option<&str>,
        replacement: Option<&str>,
    ) -> PortResult<PartnerClientContext> {
        if let Some(key) = replacement {
            let existing = self
                .local_accounts
                .load(&config)?
                .account(key)?
                .ok_or_else(|| {
                    request_error(
                        PartnerClientApiStatus::LocalAccountNotFound,
                        "replacement account was not found",
                    )
                })?;
            let current = existing.credential;
            let source = current.egress_source.ok_or_else(|| {
                request_error(
                    PartnerClientApiStatus::AccountEgressProxyRequired,
                    "missing account egress mode",
                )
            })?;
            config.account_egress = Some(self.resolve_account_egress(
                &config,
                source,
                current.proxy.as_ref().map(|p| p.proxy_id.as_str()),
                false,
            )?);
        } else {
            config.account_egress =
                Some(self.resolve_account_egress(&config, source, proxy_id, false)?);
        }
        Ok(config)
    }

    fn resolve_account_egress(
        &self,
        config: &PartnerClientContext,
        egress_source: primerouter_trust::PartnerAccountEgressSource,
        proxy_id: Option<&str>,
        keep_partner_binding: bool,
    ) -> PortResult<(
        primerouter_trust::PartnerAccountEgressSource,
        Option<primerouter_trust::PartnerProxyConfig>,
    )> {
        let proxy_id = proxy_id.map(str::trim).filter(|value| !value.is_empty());
        if matches!(
            egress_source,
            primerouter_trust::PartnerAccountEgressSource::Proxy
                | primerouter_trust::PartnerAccountEgressSource::PartnerProxy
        ) != proxy_id.is_some()
        {
            return Err(request_error(
                PartnerClientApiStatus::AccountEgressProxyRequired,
                "proxy and egress selection disagree",
            ));
        }
        let mut egress_source = egress_source;
        let proxy = if let Some(proxy_id) = proxy_id {
            let proxy = self
                .proxies
                .config(&config.user_id, proxy_id)?
                .ok_or_else(|| {
                    request_error(PartnerClientApiStatus::ProxyNotFound, "proxy was not found")
                })?;
            let managed = self
                .desktop_proxies
                .as_ref()
                .map(|runtime| runtime.is_managed(&proxy))
                .transpose()
                .map_err(|error| {
                    PartnerClientError::new(
                        PartnerClientApiStatus::ProxyAccountBindingFailed,
                        "desktop proxy ownership verification failed",
                    )
                    .with_source(error)
                })?
                .unwrap_or(false);
            egress_source = if managed
                || egress_source == primerouter_trust::PartnerAccountEgressSource::PartnerProxy
                || keep_partner_binding
            {
                primerouter_trust::PartnerAccountEgressSource::PartnerProxy
            } else {
                primerouter_trust::PartnerAccountEgressSource::Proxy
            };
            if let Some(runtime) = self.desktop_proxies.as_ref() {
                runtime.ensure(&proxy).map_err(|error| {
                    PartnerClientError::new(
                        PartnerClientApiStatus::ProxyAccountBindingFailed,
                        "desktop proxy activation failed",
                    )
                    .with_source(error)
                })?;
            }
            Some(proxy)
        } else {
            None
        };
        Ok((egress_source, proxy))
    }

    fn configure_partner_account_egress_from_snapshot(
        &self,
        config: &PartnerClientContext,
        account_key: &str,
        egress_source: primerouter_trust::PartnerAccountEgressSource,
        proxy_id: Option<&str>,
        remote_owner: Option<Option<&str>>,
    ) -> PortResult<serde_json::Value> {
        let proxy_id = proxy_id.map(str::trim).filter(|value| !value.is_empty());
        let account_key = account_key.trim();
        if account_key.is_empty() {
            return Err(request_error(
                PartnerClientApiStatus::LocalAccountKeyRequired,
                "account key is required",
            ));
        }
        let account = self
            .local_accounts
            .load(config)?
            .account(account_key)?
            .ok_or_else(|| {
                request_error(
                    PartnerClientApiStatus::LocalAccountNotFound,
                    "saved account was not found",
                )
            })?;
        if account.desired_intent
            == crate::domain::oauth_account::LocalAccountIntent::DeleteRequested
        {
            return Err(request_error(
                PartnerClientApiStatus::CredentialRegistrationDeleting,
                "egress configuration cannot change while the account is being deleted",
            ));
        }
        if account.credential.refresh_owner
            == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
        {
            let direct_fallback = if let Some(proxy_id) = proxy_id {
                self.proxies
                    .config(&config.user_id, proxy_id)?
                    .is_some_and(|proxy| !proxy.is_fail_closed())
            } else {
                false
            };
            if egress_source == primerouter_trust::PartnerAccountEgressSource::AttestedWorker
                || direct_fallback
            {
                return Err(request_error(
                    PartnerClientApiStatus::LocalLoginEgressForbidden,
                    "local login cannot use Worker egress or proxy direct fallback",
                ));
            }
        }
        if let Some(id) = account.credential_registration_id.as_deref()
            && match remote_owner {
                Some(owner) => owner
                    .is_some_and(|owner| !owner.eq_ignore_ascii_case(&config.client_instance_id)),
                None => self
                    .relay
                    .lifecycle_inventory(config)?
                    .accounts
                    .iter()
                    .any(|remote| {
                        remote.credential_registration_id == id
                            && !remote
                                .partner_instance_id
                                .eq_ignore_ascii_case(&config.client_instance_id)
                    }),
            }
        {
            return Err(request_error(
                PartnerClientApiStatus::CredentialOperationSuperseded,
                "egress configuration belongs to the client maintaining the credential",
            ));
        }
        let keep_partner_binding = account.credential.egress_source
            == Some(primerouter_trust::PartnerAccountEgressSource::PartnerProxy)
            && account
                .credential
                .proxy
                .as_ref()
                .is_some_and(|previous| Some(previous.proxy_id.as_str()) == proxy_id);
        let (egress_source, _) =
            self.resolve_account_egress(config, egress_source, proxy_id, keep_partner_binding)?;
        if account.credential.egress_source == Some(egress_source)
            && account
                .credential
                .proxy
                .as_ref()
                .map(|proxy| proxy.proxy_id.as_str())
                == proxy_id
        {
            self.reconcile_desktop_proxies();
            return Ok(serde_json::json!({ "unchanged": true }));
        }
        self.proxies.bind_account(
            &config.user_id,
            account_key,
            egress_source,
            proxy_id.map(str::trim).filter(|value| !value.is_empty()),
            self.clock.now_unix(),
        )?;
        self.reconcile_desktop_proxies();
        if account.desired_intent == crate::domain::oauth_account::LocalAccountIntent::Active {
            let command = self.coordinator.enqueue_provision(
                config,
                account_key,
                account.target_worker_name.as_deref(),
                false,
                false,
                false,
            )?;
            serde_json::to_value(command).map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::AccountCommandResponseSerializationFailed,
                    error.to_string(),
                )
                .with_source(error)
            })
        } else {
            Ok(serde_json::json!({ "intent": "localOnly" }))
        }
    }
    pub fn partner_llm_account_lifecycle(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<crate::domain::partner_llm_account::PartnerLlmAccountLifecycleSnapshot> {
        let scope = crate::application::events::account_projection_scope(config);
        let read = crate::application::events::InventoryProjectionRead::begin(&scope);
        let rows = self.load_partner_llm_account_lifecycle(config)?;
        let (projection_version, excluded_keys) = read.finish();
        Ok(
            crate::domain::partner_llm_account::PartnerLlmAccountLifecycleSnapshot {
                projection_version,
                excluded_keys,
                rows,
            },
        )
    }

    pub fn project_partner_llm_account_change(
        &self,
        config: &PartnerClientContext,
        change: crate::domain::partner_llm_account::PartnerAccountChange,
    ) -> PortResult<crate::domain::partner_llm_account::PartnerLlmAccountLifecycleUpdate> {
        let mut keys = Vec::new();
        if let Some(id) = &change.credential_registration_id {
            keys.push(format!("registration:{id}"));
        }
        if let Some(id) = &change.local_account_id {
            keys.push(format!("local:{id}"));
        }
        if let Some(key) = &change.account_key {
            keys.push(format!("account:{key}"));
        }
        let scope = crate::application::events::account_projection_scope(config);
        let read = crate::application::events::AccountProjectionRead::begin(&scope, keys);
        let local_before = self.local_accounts.load(config)?.changed_view(&change)?;
        let serial_key = change
            .credential_registration_id
            .as_deref()
            .or_else(|| {
                local_before
                    .as_ref()
                    .and_then(|local| local.credential_registration_id.as_deref())
            })
            .or(change.local_account_id.as_deref())
            .or(change.account_key.as_deref())
            .ok_or_else(|| {
                request_error(
                    PartnerClientApiStatus::CredentialRegistrationIdRequired,
                    "account change does not contain an identity",
                )
            })?;
        let serial = crate::application::events::account_projection_serial(&scope, serial_key);
        let _guard = serial
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let local_before = self.local_accounts.load(config)?.changed_view(&change)?;
        if let Some(local) = &local_before {
            read.include(vec![
                format!("local:{}", local.local_account_id),
                format!("account:{}", local.account_key),
            ]);
            if let Some(id) = &local.credential_registration_id {
                read.include(vec![format!("registration:{id}")]);
            }
        }
        let registration_id = change.credential_registration_id.clone().or_else(|| {
            local_before
                .as_ref()
                .and_then(|local| local.credential_registration_id.clone())
        });
        let mut local_account_id = local_before
            .as_ref()
            .map(|local| local.local_account_id.clone())
            .or(change.local_account_id.clone());
        let explicit_purpose = local_before
            .as_ref()
            .map(|local| local.account_purpose)
            .or(change.account_purpose);
        let purpose = explicit_purpose.unwrap_or(if config.org_id.is_some() {
            primerouter_core::account::AccountPurpose::Byok
        } else {
            primerouter_core::account::AccountPurpose::Standard
        });
        if purpose == primerouter_core::account::AccountPurpose::Moderation
            && !self.relay.moderation_inventory_access(config)?
        {
            return Err(request_error(
                PartnerClientApiStatus::AccountPurposeInvalid,
                "moderation inventory is not authorized for this Partner API key",
            ));
        }
        let mut deletion = None;
        let remote = {
            if let Some(id) = &registration_id {
                match self.relay.account_projection(config, id, purpose) {
                    Ok(remote) => Some(remote),
                    Err(error) if error.http_code() == 404 => {
                        let moderation_remote = if explicit_purpose.is_none()
                            && self
                                .relay
                                .moderation_inventory_access(config)
                                .unwrap_or(false)
                        {
                            match self.relay.account_projection(
                                config,
                                id,
                                primerouter_core::account::AccountPurpose::Moderation,
                            ) {
                                Ok(remote) => Some(remote),
                                Err(mod_error) if mod_error.http_code() == 404 => None,
                                Err(mod_error) => return Err(mod_error),
                            }
                        } else {
                            None
                        };
                        if let Some(remote) = moderation_remote {
                            Some(remote)
                        } else {
                            deletion = self
                                .relay
                                .deletion_facts(config, &[id.clone()])?
                                .into_iter()
                                .next();
                            if deletion.is_none() {
                                return Err(error);
                            }
                            None
                        }
                    }
                    Err(error) => return Err(error),
                }
            } else {
                None
            }
        };
        let registration_deleted = deletion.is_some();
        if let Some(fact) = deletion {
            self.local_accounts.apply_deletion_facts(config, &[fact])?;
        }
        let mut local = self.local_accounts.load(config)?.changed_view(
            &crate::domain::partner_llm_account::PartnerAccountChange {
                local_account_id: local_account_id.clone(),
                ..change
            },
        )?;
        // A late command/deletion for an old registration must not replace a
        // newer registration of the same local credential with a local-only row.
        if registration_id.is_some()
            && local
                .as_ref()
                .and_then(|local| local.credential_registration_id.as_ref())
                .is_some_and(|id| Some(id) != registration_id.as_ref())
        {
            local = None;
            local_account_id = None;
        }
        let mut rows = merge_partner_llm_account_lifecycle(
            &config.client_instance_id,
            self.clock.now_unix(),
            local.into_iter().collect(),
            remote.into_iter().collect(),
        )?;
        attach_account_commands(&mut rows, &self.coordinator.list_actionable(config)?);
        for row in &rows {
            let mut keys = vec![format!("row:{}", row.lifecycle_key)];
            if let Some(remote) = &row.remote {
                keys.push(format!(
                    "registration:{}",
                    remote.credential_registration_id
                ));
                keys.push(format!("account:{}", remote.partner_llm_account_key));
            }
            if let Some(local) = &row.local {
                keys.push(format!("local:{}", local.local_account_id));
                keys.push(format!("account:{}", local.account_key));
                if let Some(id) = &local.credential_registration_id {
                    keys.push(format!("registration:{id}"));
                }
            }
            read.include(keys);
        }
        Ok(
            crate::domain::partner_llm_account::PartnerLlmAccountLifecycleUpdate {
                projection_version: read.finish(),
                registration_deleted,
                credential_registration_id: registration_id,
                local_account_id,
                row: rows.into_iter().next(),
            },
        )
    }

    pub fn llm_provider_channel_tree(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<Vec<LlmProviderChannelTreeResponse>> {
        self.relay.list_llm_provider_channel_tree(config)
    }

    pub fn partner_private_spaces(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<Vec<PartnerPrivateSpaceResponse>> {
        self.relay.list_partner_private_spaces(config)
    }

    pub fn update_remote_partner_llm_account_routing(
        &self,
        config: &PartnerClientContext,
        update: PartnerLlmAccountConfigurationUpdate,
    ) -> PortResult<crate::domain::account_command::AccountCommandView> {
        if update.routing_enabled.is_none() && update.public_route_enabled.is_none() {
            return Err(request_error(
                PartnerClientApiStatus::AccountBatchUpdateFieldRequired,
                "select at least one account field to update",
            ));
        }
        let registration = update.credential_registration_id.trim();
        if registration.is_empty() {
            return Err(request_error(
                PartnerClientApiStatus::CredentialRegistrationIdRequired,
                "credential registration id is required",
            ));
        }
        self.coordinator.enqueue_routing_configuration(
            config,
            registration,
            update.routing_enabled,
            update.public_route_enabled,
        )
    }

    pub fn account_command(
        &self,
        config: &PartnerClientContext,
        command_id: &str,
    ) -> PortResult<crate::domain::account_command::AccountCommandView> {
        self.coordinator.account_command(config, command_id)
    }

    pub fn update_remote_partner_llm_account_settings(
        &self,
        config: &PartnerClientContext,
        mut settings: PartnerLlmAccountSettingsUpdate,
    ) -> PortResult<Vec<PartnerLlmAccountLifecycleView>> {
        normalize_account_settings(&mut settings)?;
        let lifecycle = self.load_partner_llm_account_lifecycle(config)?;
        let row = lifecycle_row_by_registration(&lifecycle, &settings.credential_registration_id)?;
        require_account_action(row, row.actions.edit, AccountAction::Edit)?;
        let mut deployment = None;
        if let Some(purpose) = settings.account_purpose {
            let mut store = self.local_accounts.load(config)?;
            let view = store.views()?.into_iter().find(|view| {
                view.credential_registration_id.as_deref()
                    == Some(&settings.credential_registration_id)
            });
            if let Some(view) = view {
                let account = store.account(&view.account_key)?.ok_or_else(|| {
                    request_error(
                        PartnerClientApiStatus::LocalAccountNotFound,
                        "local account was not found",
                    )
                })?;
                if account.account_purpose != purpose {
                    if !self.relay.can_provision_moderation(config)? {
                        return Err(request_error(
                            PartnerClientApiStatus::AccountPurposeForbidden,
                            "this Partner API key cannot change moderation account roles",
                        ));
                    }
                    let target_worker_name =
                        if purpose == primerouter_core::account::AccountPurpose::Moderation {
                            Some(self.require_available_upload_worker(
                                config,
                                settings.target_worker_name.as_deref(),
                            )?)
                        } else {
                            if settings.target_worker_name.is_some() {
                                return Err(request_error(
                                    PartnerClientApiStatus::StandardUploadTargetForbidden,
                                    "standard account upload cannot target a moderation Worker",
                                ));
                            }
                            None
                        };
                    let mut credential = account.credential.clone();
                    credential.moderation =
                        purpose == primerouter_core::account::AccountPurpose::Moderation;
                    let key = store.upsert_from_request(
                        &account.llm_provider_code,
                        credential,
                        target_worker_name.as_deref(),
                        CredentialImportRecovery::Preserve,
                        self.clock.now_unix(),
                    )?;
                    let updated = store.account(&key)?.ok_or_else(|| {
                        request_error(
                            PartnerClientApiStatus::LocalAccountNotFound,
                            "updated account was not found",
                        )
                    })?;
                    drop(store);
                    deployment = Some((updated.account_key, target_worker_name, true));
                    settings.routing_enabled = false;
                    settings.public_route_enabled = false;
                } else if purpose == primerouter_core::account::AccountPurpose::Moderation {
                    let target_worker_name = self.require_available_upload_worker(
                        config,
                        settings.target_worker_name.as_deref(),
                    )?;
                    if account.target_worker_name.as_deref() != Some(&target_worker_name) {
                        deployment =
                            Some((account.account_key.clone(), Some(target_worker_name), false));
                    }
                } else if settings.target_worker_name.is_some() {
                    return Err(request_error(
                        PartnerClientApiStatus::StandardUploadTargetForbidden,
                        "standard account upload cannot target a moderation Worker",
                    ));
                }
            } else {
                return Err(request_error(
                    PartnerClientApiStatus::LocalAccountNotFound,
                    "changing account role requires a local credential",
                ));
            }
        }
        if let Some((account_key, target_worker_name, purpose_transition)) = deployment {
            self.coordinator.enqueue_provision(
                config,
                &account_key,
                target_worker_name.as_deref(),
                purpose_transition,
                false,
                false,
            )?;
        }
        self.coordinator.enqueue_account_configuration(
            config,
            row.remote
                .as_ref()
                .expect("settings action requires a remote registration"),
            PartnerLlmAccountConfigurationUpdate {
                credential_registration_id: settings.credential_registration_id,
                account_purpose: settings.account_purpose,
                routing_enabled: Some(settings.routing_enabled),
                public_route_enabled: Some(settings.public_route_enabled),
                account_display_name: Some(settings.account_display_name),
                private_space_ids: None,
            },
        )?;
        self.load_partner_llm_account_lifecycle(config)
    }

    pub fn update_remote_partner_llm_account_private_spaces(
        &self,
        config: &PartnerClientContext,
        mut update: PartnerLlmAccountPrivateSpacesUpdate,
    ) -> PortResult<Vec<PartnerLlmAccountLifecycleView>> {
        normalize_private_space_update(&mut update)?;
        let lifecycle = self.load_partner_llm_account_lifecycle(config)?;
        let row = lifecycle_row_by_registration(&lifecycle, &update.credential_registration_id)?;
        require_account_action(
            row,
            row.actions.configure_private_spaces,
            AccountAction::ConfigurePrivateSpaces,
        )?;
        let remote = row
            .remote
            .as_ref()
            .expect("remote lifecycle row was matched");
        self.coordinator.enqueue_account_configuration(
            config,
            remote,
            PartnerLlmAccountConfigurationUpdate {
                account_purpose: Some(remote.account_purpose),
                credential_registration_id: update.credential_registration_id,
                routing_enabled: None,
                public_route_enabled: None,
                account_display_name: None,
                private_space_ids: Some(update.private_space_ids),
            },
        )?;
        self.load_partner_llm_account_lifecycle(config)
    }

    pub fn batch_update_partner_llm_accounts(
        &self,
        config: &PartnerClientContext,
        request: PartnerLlmAccountBatchUpdateRequest,
    ) -> PortResult<PartnerLlmAccountBatchResult> {
        let targets = normalized_batch_targets(request.items);
        if targets.is_empty() {
            return Err(request_error(
                PartnerClientApiStatus::AccountBatchSelectionRequired,
                "select at least one account for batch update",
            ));
        }
        if request.routing_enabled.is_none()
            && request.public_route_enabled.is_none()
            && !request.update_private_spaces
            && !request.update_egress
        {
            return Err(request_error(
                PartnerClientApiStatus::AccountBatchUpdateFieldRequired,
                "select at least one account field to update",
            ));
        }

        let mut private_space_ids = request.private_space_ids.clone();
        if request.update_private_spaces {
            let mut update = PartnerLlmAccountPrivateSpacesUpdate {
                credential_registration_id: "validation".to_string(),
                private_space_ids,
            };
            normalize_private_space_update(&mut update)?;
            private_space_ids = update.private_space_ids;
        }
        if request.update_egress
            && let Some(proxy_id) = request
                .proxy_id
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            && self.proxies.config(&config.user_id, proxy_id)?.is_none()
        {
            return Err(request_error(
                PartnerClientApiStatus::ProxyNotFound,
                "proxy was not found",
            ));
        }
        let rows = self
            .load_partner_llm_account_lifecycle(config)?
            .into_iter()
            .map(|row| (row.lifecycle_key.clone(), row))
            .collect::<HashMap<_, _>>();
        let changes_routing =
            request.routing_enabled.is_some() || request.public_route_enabled.is_some();
        let changes_remote = request.update_private_spaces || changes_routing;
        for target in &targets {
            let row = rows.get(&target.lifecycle_key).ok_or_else(|| {
                request_error(
                    PartnerClientApiStatus::LocalAccountNotFound,
                    "selected lifecycle record is no longer available",
                )
            })?;
            if request.update_egress {
                require_account_action(
                    row,
                    row.actions.configure_egress,
                    AccountAction::ConfigureProxy,
                )?;
                let account_key = target
                    .account_key
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| {
                        request_error(
                            PartnerClientApiStatus::LocalAccountNotFound,
                            "selected account has no local credential for proxy assignment",
                        )
                    })?;
                if row.local.as_ref().map(|local| local.account_key.as_str()) != Some(account_key) {
                    return Err(request_error(
                        PartnerClientApiStatus::LocalAccountNotFound,
                        "selected local account does not match its lifecycle record",
                    ));
                }
            }
            if changes_remote {
                let registration_id = target
                    .credential_registration_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| {
                        request_error(
                            PartnerClientApiStatus::CredentialRegistrationIdRequired,
                            "selected account has no Relay credential registration",
                        )
                    })?;
                let remote = row.remote.as_ref().ok_or_else(|| {
                    request_error(
                        PartnerClientApiStatus::LocalAccountNotFound,
                        "selected account is absent from the authoritative Relay inventory",
                    )
                })?;
                if remote.credential_registration_id != registration_id {
                    return Err(request_error(
                        PartnerClientApiStatus::LocalAccountNotFound,
                        "selected Relay account does not match its lifecycle record",
                    ));
                }
                if changes_routing {
                    require_account_action(
                        row,
                        row.actions.update_routing,
                        AccountAction::UpdateRouting,
                    )?;
                }
                if request.update_private_spaces {
                    require_account_action(
                        row,
                        row.actions.configure_private_spaces,
                        AccountAction::ConfigurePrivateSpaces,
                    )?;
                }
            }
        }
        let items = targets
            .into_iter()
            .map(|target| {
                let account_id = target.lifecycle_key.clone();
                let outcome = (|| -> PortResult<()> {
                    let row = rows
                        .get(&target.lifecycle_key)
                        .expect("batch target was prevalidated");
                    if changes_remote {
                        let remote = row.remote.as_ref().expect("remote target was prevalidated");
                        let update = PartnerLlmAccountConfigurationUpdate {
                            account_purpose: Some(remote.account_purpose),
                            credential_registration_id: remote.credential_registration_id.clone(),
                            routing_enabled: request.routing_enabled,
                            public_route_enabled: request.public_route_enabled,
                            account_display_name: None,
                            private_space_ids: request
                                .update_private_spaces
                                .then(|| private_space_ids.clone()),
                        };
                        self.coordinator
                            .enqueue_account_configuration(config, remote, update)?;
                    }
                    if request.update_egress {
                        self.configure_partner_account_egress_from_snapshot(
                            config,
                            target
                                .account_key
                                .as_deref()
                                .expect("proxy target was prevalidated"),
                            request.egress_source.ok_or_else(|| {
                                request_error(
                                    PartnerClientApiStatus::AccountEgressRequired,
                                    "account egress is required",
                                )
                            })?,
                            request.proxy_id.as_deref(),
                            Some(
                                row.remote
                                    .as_ref()
                                    .map(|remote| remote.partner_instance_id.as_str()),
                            ),
                        )?;
                    }
                    Ok(())
                })();
                account_batch_item(account_id, outcome)
            })
            .collect::<Vec<_>>();
        Ok(account_batch_result(items))
    }

    pub fn batch_recheck_partner_llm_accounts(
        &self,
        config: &PartnerClientContext,
        request: PartnerLlmAccountBatchSelectionRequest,
    ) -> PortResult<PartnerLlmAccountBatchResult> {
        let account_ids = normalized_batch_ids(request.credential_registration_ids);
        if account_ids.is_empty() {
            return Err(request_error(
                PartnerClientApiStatus::AccountBatchSelectionRequired,
                "select at least one account to recheck",
            ));
        }
        let rows = self
            .load_partner_llm_account_lifecycle(config)?
            .into_iter()
            .filter_map(|row| {
                let account_id = row
                    .remote
                    .as_ref()
                    .map(|remote| remote.credential_registration_id.clone())?;
                Some((account_id, row))
            })
            .collect::<HashMap<_, _>>();
        self.run_account_batch(account_ids, |account_id| {
            let row = rows.get(account_id).ok_or_else(|| {
                request_error(
                    PartnerClientApiStatus::RemoteAccountNotFound,
                    "Relay account was not found in the authoritative inventory",
                )
            })?;
            require_account_action(row, row.actions.recheck, AccountAction::Recheck)?;
            let purpose = row
                .remote
                .as_ref()
                .expect("remote lifecycle row was indexed")
                .account_purpose;
            self.relay
                .recheck_partner_llm_account(config, account_id, purpose, None)?;
            Ok(())
        })
    }

    pub fn batch_provision_partner_llm_accounts(
        &self,
        config: &PartnerClientContext,
        request: PartnerLlmAccountBatchProvisionRequest,
    ) -> PortResult<PartnerLlmAccountBatchResult> {
        let account_keys = normalized_batch_ids(request.account_keys);
        if account_keys.is_empty() {
            return Err(request_error(
                PartnerClientApiStatus::AccountBatchSelectionRequired,
                "select at least one local account to upload",
            ));
        }
        let store = self.local_accounts.load(config)?;
        let accounts = account_keys
            .iter()
            .map(|account_key| {
                store.account(account_key)?.ok_or_else(|| {
                    request_error(
                        PartnerClientApiStatus::LocalAccountNotFound,
                        "saved account was not found",
                    )
                })
            })
            .collect::<PortResult<Vec<_>>>()?;
        let has_moderation = accounts
            .iter()
            .any(|account| account.account_purpose == primerouter_core::account::AccountPurpose::Moderation);
        let has_standard = accounts
            .iter()
            .any(|account| account.account_purpose != primerouter_core::account::AccountPurpose::Moderation);
        if has_moderation && has_standard {
            return Err(request_error(
                PartnerClientApiStatus::AccountPurposeBatchMixed,
                "standard and moderation accounts cannot be uploaded in the same batch",
            ));
        }
        validate_upload_target(has_moderation, request.target_worker_name.as_deref())?;
        if has_moderation && !self.relay.can_provision_moderation(config)? {
            return Err(request_error(
                PartnerClientApiStatus::AccountPurposeForbidden,
                "this Partner API key cannot upload moderation accounts",
            ));
        }
        drop(store);
        let lifecycle = self.load_partner_llm_account_lifecycle(config)?;
        let target_worker_name =
            if has_moderation {
                Some(self.require_available_upload_worker(
                    config,
                    request.target_worker_name.as_deref(),
                )?)
            } else {
                None
            };
        let accounts = accounts
            .into_iter()
            .map(|account| (account.account_key.clone(), account))
            .collect::<HashMap<_, _>>();
        self.run_account_batch(account_keys, |account_key| {
            let account = &accounts[account_key];
            let row = lifecycle_row_by_account_key(&lifecycle, account_key)?;
            self.enqueue_account_upload(config, account, row, target_worker_name.as_deref())?;
            Ok(())
        })
    }

    pub fn batch_delete_partner_llm_accounts(
        &self,
        config: &PartnerClientContext,
        request: PartnerLlmAccountBatchDeleteRequest,
    ) -> PortResult<PartnerLlmAccountBatchResult> {
        if request.items.is_empty() {
            return Err(request_error(
                PartnerClientApiStatus::AccountBatchSelectionRequired,
                "select at least one account to delete",
            ));
        }
        let mut seen = HashSet::new();
        let items = request
            .items
            .into_iter()
            .filter(|item| {
                let key = item.lifecycle_key.trim().to_string();
                !key.is_empty() && seen.insert(key)
            })
            .collect::<Vec<_>>();
        let remote_inventory = if items.iter().any(|item| {
            item.account_key
                .as_deref()
                .is_none_or(|key| key.trim().is_empty())
                && item
                    .credential_registration_id
                    .as_deref()
                    .is_some_and(|id| !id.trim().is_empty())
        }) {
            self.relay.lifecycle_inventory(config)?.accounts
        } else {
            Vec::new()
        };
        self.run_account_batch_items(items, |item| {
            if let Some(account_key) = item
                .account_key
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                self.delete_partner_llm_account(config, account_key.to_string())?;
                return Ok(());
            }
            if let Some(registration_id) = item
                .credential_registration_id
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                if let Some(remote) = remote_inventory
                    .iter()
                    .find(|remote| remote.credential_registration_id == registration_id)
                {
                    let local_account = self
                        .local_accounts
                        .load(config)?
                        .accounts()?
                        .into_iter()
                        .find(|account| {
                            account.credential_registration_id.as_deref() == Some(registration_id)
                        });
                    self.coordinator.enqueue_delete(
                        config,
                        local_account.as_ref(),
                        registration_id,
                        remote.account_purpose,
                    )?;
                }
                return Ok(());
            }
            Err(request_error(
                PartnerClientApiStatus::CredentialRegistrationIdRequired,
                "selected account has neither a local key nor a remote registration id",
            ))
        })
    }

    fn run_account_batch<F>(
        &self,
        account_ids: Vec<String>,
        mut operation: F,
    ) -> PortResult<PartnerLlmAccountBatchResult>
    where
        F: FnMut(&str) -> PortResult<()>,
    {
        let items = account_ids
            .into_iter()
            .map(|account_id| (account_id.clone(), operation(&account_id)))
            .map(|(account_id, outcome)| account_batch_item(account_id, outcome))
            .collect::<Vec<_>>();
        Ok(account_batch_result(items))
    }

    fn run_account_batch_items<F>(
        &self,
        items: Vec<PartnerLlmAccountBatchDeleteItem>,
        mut operation: F,
    ) -> PortResult<PartnerLlmAccountBatchResult>
    where
        F: FnMut(&PartnerLlmAccountBatchDeleteItem) -> PortResult<()>,
    {
        let items = items
            .into_iter()
            .map(|item| {
                let account_id = item.lifecycle_key.clone();
                let outcome = operation(&item);
                account_batch_item(account_id, outcome)
            })
            .collect::<Vec<_>>();
        Ok(account_batch_result(items))
    }

    pub fn recheck_remote_partner_llm_account(
        &self,
        config: &PartnerClientContext,
        credential_registration_id: String,
        request_id: Option<String>,
    ) -> PortResult<Vec<PartnerLlmAccountLifecycleView>> {
        let credential_registration_id = credential_registration_id.trim();
        let lifecycle = self.load_partner_llm_account_lifecycle(config)?;
        let row = lifecycle_row_by_registration(&lifecycle, credential_registration_id)?;
        require_account_action(row, row.actions.recheck, AccountAction::Recheck)?;
        let account_purpose = row
            .remote
            .as_ref()
            .expect("remote lifecycle row was matched")
            .account_purpose;
        self.relay.recheck_partner_llm_account(
            config,
            credential_registration_id,
            account_purpose,
            request_id.as_deref(),
        )?;
        self.load_partner_llm_account_lifecycle(config)
    }

    pub fn refresh_remote_partner_llm_account_usage(
        &self,
        config: &PartnerClientContext,
        credential_registration_id: String,
    ) -> PortResult<Vec<PartnerLlmAccountLifecycleView>> {
        let credential_registration_id = credential_registration_id.trim();
        let lifecycle = self.load_partner_llm_account_lifecycle(config)?;
        let row = lifecycle_row_by_registration(&lifecycle, credential_registration_id)?;
        require_account_action(row, row.actions.refresh_usage, AccountAction::RefreshUsage)?;
        let account_purpose = row
            .remote
            .as_ref()
            .expect("remote lifecycle row was matched")
            .account_purpose;
        let refreshed = self.relay.refresh_partner_llm_account_usage(
            config,
            credential_registration_id,
            account_purpose,
        )?;
        let local_accounts = lifecycle
            .iter()
            .filter_map(|row| row.local.clone())
            .collect();
        let remote_accounts = lifecycle
            .into_iter()
            .filter_map(|row| row.remote)
            .map(|remote| {
                if remote.credential_registration_id == credential_registration_id {
                    refreshed.clone()
                } else {
                    remote
                }
            })
            .collect();
        let mut lifecycle = merge_partner_llm_account_lifecycle(
            &config.client_instance_id,
            self.clock.now_unix(),
            local_accounts,
            remote_accounts,
        )?;
        let operations = self.coordinator.list_actionable(config)?;
        attach_account_commands(&mut lifecycle, &operations);
        Ok(lifecycle)
    }

    pub fn account_reset_result(
        &self,
        config: &PartnerClientContext,
        account_id: String,
        operation_id: String,
    ) -> PortResult<primerouter_core::account_benefits::AccountResetLookup> {
        // The standard-account endpoint checks ownership and purpose in Relay.
        self.relay
            .account_reset_result(config, account_id.trim(), &operation_id)
    }

    pub fn credential_provision_evidence(
        &self,
        config: &PartnerClientContext,
        provision_id: String,
    ) -> PortResult<crate::domain::partner_llm_account::CredentialProvisionEvidence> {
        self.relay
            .credential_provision_evidence(config, &provision_id)
    }

    pub fn account_benefits(
        &self,
        config: &PartnerClientContext,
        account_id: String,
    ) -> PortResult<primerouter_core::account_benefits::AccountBenefits> {
        self.relay.account_benefits(config, account_id.trim())
    }

    pub fn reset_account_benefits(
        &self,
        config: &PartnerClientContext,
        account_id: String,
        operation_id: String,
    ) -> PortResult<primerouter_core::account_benefits::AccountResetResult> {
        self.relay
            .reset_account_benefits(config, account_id.trim(), &operation_id)
    }

    pub fn partner_llm_account_errors(
        &self,
        config: &PartnerClientContext,
        credential_registration_id: String,
        query: crate::domain::partner_llm_account::PartnerLlmAccountErrorEventQuery,
    ) -> PortResult<crate::domain::partner_llm_account::PartnerLlmAccountErrorEventPage> {
        let account_purpose =
            self.remote_account_purpose(config, credential_registration_id.trim())?;
        self.relay.list_partner_llm_account_errors(
            config,
            credential_registration_id.trim(),
            account_purpose,
            query,
        )
    }

    pub fn partner_llm_account_error_history(
        &self,
        config: &PartnerClientContext,
        query: crate::domain::partner_llm_account::PartnerLlmAccountErrorEventQuery,
    ) -> PortResult<crate::domain::partner_llm_account::PartnerLlmAccountErrorEventPage> {
        if let Some(account_id) = query.account_id.clone() {
            let account_purpose = self.remote_account_purpose(config, &account_id)?;
            return self.relay.list_partner_llm_account_errors(
                config,
                &account_id,
                account_purpose,
                query,
            );
        }
        self.relay
            .list_partner_llm_account_error_history(config, query)
    }

    pub fn partner_llm_account_connection_test_options(
        &self,
        config: &PartnerClientContext,
        credential_registration_id: String,
    ) -> PortResult<PartnerLlmAccountConnectionTestOptions> {
        let account_purpose =
            self.remote_account_purpose(config, credential_registration_id.trim())?;
        self.relay.partner_llm_account_connection_test_options(
            config,
            credential_registration_id.trim(),
            account_purpose,
        )
    }

    pub fn prepare_partner_llm_account_connection_test(
        &self,
        config: &PartnerClientContext,
        credential_registration_id: &str,
        mut request: PartnerLlmAccountConnectionTestRequest,
    ) -> PortResult<(
        primerouter_core::account::AccountPurpose,
        PartnerLlmAccountConnectionTestRequest,
    )> {
        request.model = request.model.trim().to_string();
        if request.model.is_empty() {
            return Err(request_error(
                PartnerClientApiStatus::AccountConnectionTestModelRequired,
                "account connection test model is required",
            ));
        }
        let credential_registration_id = credential_registration_id.trim();
        let lifecycle = self.load_partner_llm_account_lifecycle(config)?;
        let row = lifecycle_row_by_registration(&lifecycle, credential_registration_id)?;
        require_account_action(
            row,
            row.actions.test_connection,
            AccountAction::TestConnection,
        )?;
        let account_purpose = row
            .remote
            .as_ref()
            .expect("remote lifecycle row was matched")
            .account_purpose;
        Ok((account_purpose, request))
    }

    pub fn test_partner_llm_account_connection(
        &self,
        config: &PartnerClientContext,
        credential_registration_id: String,
        request: PartnerLlmAccountConnectionTestRequest,
    ) -> PortResult<PartnerLlmAccountConnectionTestResult> {
        let credential_registration_id = credential_registration_id.trim();
        let (account_purpose, request) = self.prepare_partner_llm_account_connection_test(
            config,
            credential_registration_id,
            request,
        )?;
        self.relay.test_partner_llm_account_connection(
            config,
            credential_registration_id,
            account_purpose,
            &request,
        )
    }

    pub fn save_partner_llm_account(
        &self,
        config: &PartnerClientContext,
        mut request: ProvisionCredentialRequest,
    ) -> PortResult<OAuthAccountView> {
        if let Some((source, proxy)) = &config.account_egress {
            request.egress_source = Some(*source);
            request.proxy = proxy.clone();
        }
        if request.egress_source.is_none() {
            return Err(request_error(
                PartnerClientApiStatus::AccountEgressRequired,
                "account egress mode is required",
            ));
        }
        if request.refresh_owner == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
            && (request.refresh_token.is_some()
                || request.id_token.is_some()
                || !matches!(
                    request
                        .auth_mode
                        .as_deref()
                        .and_then(primerouter_trust::PartnerCredentialAuthMode::from_wire_name),
                    Some(
                        primerouter_trust::PartnerCredentialAuthMode::Codex
                            | primerouter_trust::PartnerCredentialAuthMode::ClaudeOAuth
                            | primerouter_trust::PartnerCredentialAuthMode::AntigravityOAuth
                            | primerouter_trust::PartnerCredentialAuthMode::KiroCpaOAuth
                    )
                )
                || request
                    .access_token_expires_at_unix
                    .is_none_or(|expiry| expiry <= self.clock.now_unix()))
        {
            return Err(request_error(
                PartnerClientApiStatus::CredentialTokenMissing,
                "local login sync requires an unexpired OAuth access token without refresh or ID tokens",
            ));
        }
        if request.moderation && !self.relay.can_provision_moderation(config)? {
            return Err(request_error(
                PartnerClientApiStatus::AccountPurposeForbidden,
                "this Partner API key cannot create moderation accounts",
            ));
        }
        if request.access_token.trim().is_empty()
            && request
                .refresh_token
                .as_deref()
                .is_none_or(|value| value.trim().is_empty())
        {
            return Err(request_error(
                PartnerClientApiStatus::CredentialTokenMissing,
                "credential token must not be empty",
            ));
        }
        if request.refresh_owner == primerouter_trust::PartnerCredentialRefreshOwner::Worker {
            self.oauth
                .resolve_imported_oauth_credential(config, &mut request)?;
            if request.label.trim().is_empty()
                && let Some(fallback_label) = request
                    .email
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .or_else(|| {
                        request
                            .account_id
                            .as_deref()
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                    })
            {
                request.label = fallback_label.chars().take(128).collect();
            }
        }
        if request.access_token.trim().is_empty() {
            return Err(request_error(
                PartnerClientApiStatus::CredentialTokenMissing,
                "credential token must not be empty",
            ));
        }
        if request.label.trim().is_empty() {
            return Err(request_error(
                PartnerClientApiStatus::AccountDisplayNameRequired,
                "account display name is required",
            ));
        }
        let llm_provider_code = request_provider(&request)?;
        let mut store = self.local_accounts.load(config)?;
        let previous = store.views()?;
        let requested_channel_code =
            crate::domain::provisioning::channel_code_from_request(&request)?;
        let requested_channel_id = request
            .channel_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let matched_channel = self
            .relay
            .list_llm_provider_channel_tree(config)?
            .into_iter()
            .flat_map(|tree| tree.channels.into_iter())
            .find(|channel| {
                channel.llm_provider_code == llm_provider_code
                    && channel.channel_code == requested_channel_code
                    && requested_channel_id.is_none_or(|id| channel.channel_id == id)
            });
        let relay_domains = matched_channel
            .as_ref()
            .map(|channel| channel.allowed_upstream_domains.as_slice())
            .unwrap_or(&[]);
        let existing_persisted = crate::domain::credential_key::partner_llm_account_key(
            &llm_provider_code,
            &request,
        )
        .ok()
        .and_then(|key| {
            previous
                .iter()
                .find(|account| account.account_key == key)
                .map(|account| account.allowed_upstream_domains.clone())
        })
        .unwrap_or_default();
        let resolved_domains = crate::domain::allowed_domains::resolve_official_channel_domains(
            &llm_provider_code,
            relay_domains,
            &existing_persisted,
            &request.confirmed_allowed_upstream_domains,
            false,
        )?;
        request.allowed_upstream_domains = resolved_domains;
        request.allowed_upstream_domains_exact = false;
        let mut recovery = CredentialImportRecovery::Preserve;
        if let Some(registration_id) = request.replaces_registration_id.take() {
            let inventory = self.relay.lifecycle_inventory(config)?;
            let remote = inventory
                .accounts
                .iter()
                .find(|remote| remote.credential_registration_id == registration_id)
                .ok_or_else(|| {
                    request_error(
                        PartnerClientApiStatus::LocalAccountNotFound,
                        "replacement account not found",
                    )
                })?;
            let local = previous.iter().find(|local| {
                local.credential_registration_id.as_deref() == Some(registration_id.as_str())
            });
            let takeover = local.is_none()
                || !remote
                    .partner_instance_id
                    .eq_ignore_ascii_case(&config.client_instance_id)
                || remote.refresh_owner != request.refresh_owner;
            if takeover {
                let (identity, identity_type) =
                    crate::domain::credential_key::credential_identity(&request)?;
                if remote.llm_provider_code != llm_provider_code
                    || remote.partner_llm_account_key != identity
                    || remote.partner_llm_account_key_type != identity_type
                    || (remote.account_purpose
                        == primerouter_core::account::AccountPurpose::Moderation)
                        != request.moderation
                {
                    return Err(request_error(
                        PartnerClientApiStatus::CredentialTakeoverIdentityMismatch,
                        "takeover must reauthorize the same upstream account and purpose",
                    ));
                }
                request.replaces_account_key = local.map(|local| local.account_key.clone());
                request.initial_public_route_enabled = None;
                recovery = CredentialImportRecovery::TakeoverRemote {
                    credential_registration_id: registration_id,
                    current_runtime_config_revision: remote.runtime_config_revision,
                    current_token_revision: remote.token_revision,
                };
            } else {
                let (identity, identity_type) =
                    crate::domain::credential_key::credential_identity(&request)?;
                if remote.llm_provider_code == llm_provider_code
                    && remote.partner_llm_account_key == identity
                    && remote.partner_llm_account_key_type == identity_type
                    && (remote.account_purpose
                        == primerouter_core::account::AccountPurpose::Moderation)
                        == request.moderation
                {
                    recovery = CredentialImportRecovery::ReplaceRemoteCredential {
                        credential_registration_id: registration_id,
                        current_runtime_config_revision: remote.runtime_config_revision,
                        current_token_revision: remote.token_revision,
                    };
                } else if identity_type == primerouter_core::account::PartnerAccountKeyType::OAuthAccountId {
                    return Err(request_error(
                        PartnerClientApiStatus::CredentialTakeoverIdentityMismatch,
                        "credential replacement must authorize the same upstream account and purpose",
                    ));
                }
            }
        }
        let account_key = store.upsert_from_request(
            &llm_provider_code,
            request,
            None,
            recovery,
            self.clock.now_unix(),
        )?;
        let saved = store
            .views()?
            .into_iter()
            .find(|account| account.account_key == account_key)
            .ok_or_else(|| {
                request_error(
                    PartnerClientApiStatus::LocalAccountNotFound,
                    "saved account was not found",
                )
            })?;
        let previous = previous
            .into_iter()
            .find(|account| account.local_account_id == saved.local_account_id);
        let credential_revision_advanced = previous.as_ref().is_some_and(|account| {
            account.desired_intent == crate::domain::oauth_account::LocalAccountIntent::Active
                && (account.token_revision != saved.token_revision
                    || (saved.refresh_owner
                        == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
                        && account.runtime_config_revision_id != saved.runtime_config_revision_id))
        });
        let target_worker_name = saved.target_worker_name.clone();
        drop(store);
        if credential_revision_advanced {
            self.coordinator.enqueue_provision(
                config,
                &saved.account_key,
                target_worker_name.as_deref(),
                false,
                false,
                false,
            )?;
        }
        Ok(saved)
    }

    pub fn delete_partner_llm_account(
        &self,
        config: &PartnerClientContext,
        account_key: String,
    ) -> PortResult<Vec<OAuthAccountView>> {
        let account_key = account_key.trim().to_string();
        if account_key.is_empty() {
            return Err(request_error(
                PartnerClientApiStatus::LocalAccountKeyRequired,
                "saved account key is required",
            ));
        }
        let account = {
            let store = self.local_accounts.load(config)?;
            store.account(&account_key)?.ok_or_else(|| {
                request_error(
                    PartnerClientApiStatus::LocalAccountNotFound,
                    "saved account was not found",
                )
            })?
        };
        let credential_registration_id = account
            .credential_registration_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if let Some(credential_registration_id) = credential_registration_id {
            self.coordinator.enqueue_delete(
                config,
                Some(&account),
                &credential_registration_id,
                account.account_purpose,
            )?;
            return self.local_accounts.load(config)?.views();
        }
        let mut store = self.local_accounts.load(config)?;
        let deleted = store.delete_if_current(
            &account_key,
            account.credential_registration_id.as_deref(),
            &account.secret_fingerprint,
            account.runtime_config_revision,
        )?;
        if !deleted {
            return Err(request_error(
                PartnerClientApiStatus::CredentialOperationSuperseded,
                "local account changed before deletion could complete",
            ));
        }
        let views = store.views()?;
        drop(store);
        self.coordinator.supersede_deployments(
            config,
            Some(&account.local_account_id),
            None,
            true,
        )?;
        crate::application::events::publish_account_command_event(
            &config.user_id,
            crate::domain::partner_llm_account::PartnerAccountChange {
                account_purpose: Some(account.account_purpose),
                local_account_id: Some(account.local_account_id.clone()),
                account_key: Some(account.account_key.clone()),
                ..Default::default()
            },
        );
        self.reconcile_desktop_proxies();
        Ok(views)
    }

    pub fn unload_worker_credential(
        &self,
        config: &PartnerClientContext,
        registration_id: String,
    ) -> PortResult<()> {
        let registration_id = registration_id.trim();
        let lifecycle = self.load_partner_llm_account_lifecycle(config)?;
        let row = lifecycle
            .iter()
            .find(|row| {
                row.registration.credential_registration_id.as_deref() == Some(registration_id)
            })
            .ok_or_else(|| {
                request_error(
                    PartnerClientApiStatus::RemoteAccountNotFound,
                    "Relay account was not found",
                )
            })?;
        let local_account_id = row
            .local
            .as_ref()
            .map(|local| local.local_account_id.as_str());
        if row
            .remote
            .as_ref()
            .is_some_and(|remote| !remote.worker_deployment_enabled)
        {
            self.coordinator.supersede_deployments(
                config,
                local_account_id,
                Some(registration_id),
                false,
            )?;
            return Ok(());
        }
        require_account_action(row, row.actions.unload, AccountAction::Unload)?;
        self.relay
            .set_worker_deployment(config, registration_id, false)?;
        self.coordinator.supersede_deployments(
            config,
            local_account_id,
            Some(registration_id),
            false,
        )?;
        Ok(())
    }

    pub fn delete_remote_partner_llm_account(
        &self,
        config: &PartnerClientContext,
        credential_registration_id: String,
    ) -> PortResult<Vec<PartnerLlmAccountLifecycleView>> {
        let credential_registration_id = credential_registration_id.trim();
        if credential_registration_id.is_empty() {
            return Err(request_error(
                PartnerClientApiStatus::CredentialRegistrationIdRequired,
                "credential registration id is required",
            ));
        }
        let inventory = self.relay.lifecycle_inventory(config)?;
        let Some(remote) = inventory
            .accounts
            .into_iter()
            .find(|account| account.credential_registration_id == credential_registration_id)
        else {
            return self.load_partner_llm_account_lifecycle(config);
        };
        let local_account = self
            .local_accounts
            .load(config)?
            .accounts()?
            .into_iter()
            .find(|account| {
                account.credential_registration_id.as_deref() == Some(credential_registration_id)
            });
        self.coordinator.enqueue_delete(
            config,
            local_account.as_ref(),
            credential_registration_id,
            remote.account_purpose,
        )?;
        self.load_partner_llm_account_lifecycle(config)
    }

    pub fn refresh_partner_llm_account_token(
        &self,
        config: &PartnerClientContext,
        account_key: String,
    ) -> PortResult<crate::domain::partner_llm_account::PartnerTokenRefreshSubmission> {
        use crate::domain::partner_llm_account::{
            PartnerCredentialBindingStatus, PartnerLlmAccountWorkerRuntimeStatus,
            PartnerTokenRefreshSubmission,
        };
        let lifecycle = self.load_partner_llm_account_lifecycle(config)?;
        let row = lifecycle_row_by_account_key(&lifecycle, &account_key)?;
        require_account_action(row, row.actions.refresh_token, AccountAction::RefreshToken)?;
        let account = self
            .local_accounts
            .load(config)?
            .account(&account_key)?
            .ok_or_else(|| {
                request_error(
                    PartnerClientApiStatus::LocalAccountNotFound,
                    "saved account was not found",
                )
            })?;
        if let Some(remote) = row.remote.as_ref()
            && remote.binding_status == Some(PartnerCredentialBindingStatus::Loaded)
            && remote.worker_runtime_status == Some(PartnerLlmAccountWorkerRuntimeStatus::Online)
            && remote.worker_credential_status == crate::domain::partner_llm_account::PartnerLlmAccountWorkerCredentialStatus::Loaded
            && remote.token_revision == account.token_revision
            && remote.runtime_config_revision == account.runtime_config_revision
            && remote.runtime_config_revision_id == account.runtime_config_revision_id
        {
            self.relay.refresh_partner_llm_account_token(config, &remote.credential_registration_id, remote.account_purpose)?;
            return Ok(PartnerTokenRefreshSubmission {
                credential_registration_id: Some(remote.credential_registration_id.clone()), command: None,
            });
        }
        let command = self.coordinator.enqueue_provision(
            config,
            &account.account_key,
            account.target_worker_name.as_deref(),
            false,
            true,
            true,
        )?;
        Ok(PartnerTokenRefreshSubmission {
            credential_registration_id: account.credential_registration_id,
            command: Some(command),
        })
    }

    pub fn provision_saved_partner_llm_account(
        &self,
        config: &PartnerClientContext,
        account_key: String,
        target_worker_name: Option<String>,
    ) -> PortResult<serde_json::Value> {
        let account_key = account_key.trim().to_string();
        let store = self.local_accounts.load(config)?;
        let account = store.account(&account_key)?.ok_or_else(|| {
            request_error(
                PartnerClientApiStatus::LocalAccountNotFound,
                "saved account was not found",
            )
        })?;
        drop(store);
        let lifecycle = self.load_partner_llm_account_lifecycle(config)?;
        let row = lifecycle_row_by_account_key(&lifecycle, &account_key)?;
        let moderation_account =
            account.account_purpose == primerouter_core::account::AccountPurpose::Moderation;
        if moderation_account && !self.relay.can_provision_moderation(config)? {
            return Err(request_error(
                PartnerClientApiStatus::AccountPurposeForbidden,
                "this Partner API key cannot upload moderation accounts",
            ));
        }
        let target_worker_name = if moderation_account {
            Some(
                self.require_available_upload_worker(
                    config,
                    target_worker_name
                        .as_deref()
                        .or(account.target_worker_name.as_deref()),
                )?,
            )
        } else {
            validate_upload_target(false, target_worker_name.as_deref())?;
            None
        };
        self.enqueue_account_upload(config, &account, row, target_worker_name.as_deref())
    }

    fn enqueue_account_upload(
        &self,
        config: &PartnerClientContext,
        account: &StoredOAuthAccount,
        row: &PartnerLlmAccountLifecycleView,
        target_worker_name: Option<&str>,
    ) -> PortResult<serde_json::Value> {
        require_account_action(row, row.actions.upload, AccountAction::Upload)?;
        let purpose_transition = row.remote.as_ref().is_some_and(|remote| {
            account.credential_registration_id.as_deref()
                == Some(remote.credential_registration_id.as_str())
                && remote.account_purpose != account.account_purpose
        });
        account.ensure_credential_upload_allowed(self.clock.now_unix())?;
        if account.credential.refresh_owner
            == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
            && row
                .local
                .as_ref()
                .and_then(|local| local.local_login.as_ref())
                .is_none_or(|source| !source.enabled)
        {
            return Err(request_error(
                PartnerClientApiStatus::LocalLoginChanged,
                "Enable local login synchronization before uploading this account",
            ));
        }
        if let Some(remote) = row
            .remote
            .as_ref()
            .filter(|remote| !remote.worker_deployment_enabled)
        {
            self.relay
                .set_worker_deployment(config, &remote.credential_registration_id, true)?;
        }
        let operation = self.coordinator.enqueue_provision(
            config,
            &account.account_key,
            target_worker_name,
            purpose_transition,
            true,
            false,
        )?;
        serde_json::to_value(operation).map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::AccountCommandResponseSerializationFailed,
                error.to_string(),
            )
            .with_source(error)
        })
    }

    fn require_available_upload_worker(
        &self,
        config: &PartnerClientContext,
        target_worker_name: Option<&str>,
    ) -> PortResult<String> {
        let target_worker_name = target_worker_name
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                request_error(
                    PartnerClientApiStatus::ModerationUploadTargetRequired,
                    "choose a Worker for moderation account upload",
                )
            })?;
        self.relay
            .upload_workers(config)?
            .into_iter()
            .find(|worker| worker.worker_name == target_worker_name && worker.available)
            .map(|worker| worker.worker_name)
            .ok_or_else(|| {
                request_error(
                    PartnerClientApiStatus::UploadTargetInvalid,
                    "selected upload Worker is not available in the Relay inventory",
                )
            })
    }

    fn load_partner_llm_account_lifecycle(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<Vec<PartnerLlmAccountLifecycleView>> {
        let inventory = self.relay.lifecycle_inventory(config)?;
        let moderation_allowed = inventory.moderation_allowed;
        let local_accounts: Vec<_> = self
            .local_accounts
            .load(config)?
            .views()?
            .into_iter()
            .filter(|account| {
                moderation_allowed
                    || account.account_purpose
                        != primerouter_core::account::AccountPurpose::Moderation
            })
            .collect();
        let missing = crate::domain::lifecycle::missing_registration_ids(
            &local_accounts,
            &inventory.accounts,
        );
        let facts = self.relay.deletion_facts(config, &missing)?;
        self.local_accounts.apply_deletion_facts(config, &facts)?;
        let local_accounts = self
            .local_accounts
            .load(config)?
            .views()?
            .into_iter()
            .filter(|account| {
                moderation_allowed
                    || account.account_purpose
                        != primerouter_core::account::AccountPurpose::Moderation
            })
            .collect();
        let mut lifecycle = merge_partner_llm_account_lifecycle(
            &config.client_instance_id,
            self.clock.now_unix(),
            local_accounts,
            inventory.accounts,
        )?;
        let operations = self.coordinator.list_actionable(config)?;
        attach_account_commands(&mut lifecycle, &operations);
        Ok(lifecycle)
    }

    fn remote_account_purpose(
        &self,
        config: &PartnerClientContext,
        credential_registration_id: &str,
    ) -> PortResult<primerouter_core::account::AccountPurpose> {
        let registration_id = credential_registration_id.trim();
        if registration_id.is_empty() {
            return Err(request_error(
                PartnerClientApiStatus::CredentialRegistrationIdRequired,
                "credential registration id is required",
            ));
        }
        self.relay
            .lifecycle_inventory(config)?
            .accounts
            .into_iter()
            .find(|account| account.credential_registration_id == registration_id)
            .map(|account| account.account_purpose)
            .ok_or_else(|| {
                request_error(
                    PartnerClientApiStatus::RemoteAccountNotFound,
                    "Relay account was not found in the authoritative inventory",
                )
            })
    }
}

fn validate_upload_target(
    moderation_account: bool,
    target_worker_name: Option<&str>,
) -> PortResult<()> {
    if moderation_account && target_worker_name.is_none() {
        return Err(request_error(
            PartnerClientApiStatus::ModerationUploadTargetRequired,
            "choose a Worker for moderation account upload",
        ));
    }
    if !moderation_account && target_worker_name.is_some() {
        return Err(request_error(
            PartnerClientApiStatus::StandardUploadTargetForbidden,
            "standard account upload cannot target a moderation Worker",
        ));
    }
    Ok(())
}

fn normalize_account_settings(settings: &mut PartnerLlmAccountSettingsUpdate) -> PortResult<()> {
    if settings.account_purpose.is_some_and(|purpose| {
        !matches!(
            purpose,
            primerouter_core::account::AccountPurpose::Standard
                | primerouter_core::account::AccountPurpose::Moderation
        )
    }) {
        return Err(request_error(
            PartnerClientApiStatus::AccountPurposeInvalid,
            "invalid account role",
        ));
    }
    settings.credential_registration_id = settings.credential_registration_id.trim().to_string();
    settings.target_worker_name = settings
        .target_worker_name
        .take()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    if settings.credential_registration_id.is_empty() {
        return Err(request_error(
            PartnerClientApiStatus::CredentialRegistrationIdRequired,
            "credential registration id is required",
        ));
    }
    settings.account_display_name = require_account_display_name(&settings.account_display_name)?;
    Ok(())
}

#[derive(Clone, Copy)]
enum AccountAction {
    Upload,
    Unload,
    Edit,
    UpdateRouting,
    ConfigurePrivateSpaces,
    ConfigureProxy,
    Recheck,
    RefreshUsage,
    RefreshToken,
    TestConnection,
}

impl AccountAction {
    fn label(self) -> &'static str {
        match self {
            Self::Upload => "account upload",
            Self::Unload => "Worker credential unload",
            Self::Edit => "account settings update",
            Self::UpdateRouting => "routing update",
            Self::ConfigurePrivateSpaces => "private-space configuration",
            Self::ConfigureProxy => "proxy configuration",
            Self::Recheck => "account recheck",
            Self::RefreshUsage => "usage refresh",
            Self::RefreshToken => "token refresh and account recovery",
            Self::TestConnection => "connection test",
        }
    }

    fn standard_only(self) -> bool {
        matches!(
            self,
            Self::UpdateRouting | Self::ConfigurePrivateSpaces | Self::Recheck
        )
    }

    fn unavailable_status(self) -> PartnerClientApiStatus {
        match self {
            Self::Unload | Self::Edit | Self::UpdateRouting | Self::ConfigurePrivateSpaces => {
                PartnerClientApiStatus::AccountSettingsUnavailable
            }
            Self::ConfigureProxy => PartnerClientApiStatus::AccountProxyConfigurationUnavailable,
            Self::Recheck => PartnerClientApiStatus::AccountRecheckUnavailable,
            Self::RefreshUsage => PartnerClientApiStatus::AccountUsageRefreshUnavailable,
            Self::RefreshToken => PartnerClientApiStatus::AccountUploadUnavailable,
            Self::TestConnection => PartnerClientApiStatus::AccountConnectionTestUnavailable,
            Self::Upload => PartnerClientApiStatus::AccountUploadUnavailable,
        }
    }
}

fn lifecycle_row_by_registration<'a>(
    lifecycle: &'a [PartnerLlmAccountLifecycleView],
    credential_registration_id: &str,
) -> PortResult<&'a PartnerLlmAccountLifecycleView> {
    lifecycle
        .iter()
        .find(|row| {
            row.remote.as_ref().is_some_and(|remote| {
                remote.credential_registration_id == credential_registration_id
            })
        })
        .ok_or_else(|| {
            request_error(
                PartnerClientApiStatus::RemoteAccountNotFound,
                "Relay account was not found in the authoritative inventory",
            )
        })
}

fn lifecycle_row_by_account_key<'a>(
    lifecycle: &'a [PartnerLlmAccountLifecycleView],
    account_key: &str,
) -> PortResult<&'a PartnerLlmAccountLifecycleView> {
    lifecycle
        .iter()
        .find(|row| {
            row.local
                .as_ref()
                .is_some_and(|local| local.account_key == account_key)
        })
        .ok_or_else(|| {
            request_error(
                PartnerClientApiStatus::LocalAccountNotFound,
                "saved account is absent from the current lifecycle projection",
            )
        })
}

fn require_account_action(
    row: &PartnerLlmAccountLifecycleView,
    allowed: bool,
    action: AccountAction,
) -> PortResult<()> {
    if allowed {
        return Ok(());
    }
    if row.intent == crate::domain::partner_llm_account::LifecycleRowIntent::DeleteRequested
        || row.summary.phase == crate::domain::partner_llm_account::LifecycleSummaryPhase::Deleting
    {
        return Err(request_error(
            PartnerClientApiStatus::CredentialRegistrationDeleting,
            format!(
                "{} cannot run while the account is being deleted",
                action.label()
            ),
        ));
    }
    if action.standard_only()
        && row.remote.as_ref().is_some_and(|remote| {
            remote.account_purpose == primerouter_core::account::AccountPurpose::Moderation
        })
    {
        return Err(request_error(
            PartnerClientApiStatus::AccountPurposeInvalid,
            format!("moderation accounts do not support {}", action.label()),
        ));
    }
    Err(request_error(
        action.unavailable_status(),
        format!(
            "{} is unavailable for the current account lifecycle state",
            action.label()
        ),
    ))
}

fn normalize_private_space_update(
    update: &mut PartnerLlmAccountPrivateSpacesUpdate,
) -> PortResult<()> {
    update.credential_registration_id = update.credential_registration_id.trim().to_string();
    if update.credential_registration_id.is_empty() {
        return Err(request_error(
            PartnerClientApiStatus::CredentialRegistrationIdRequired,
            "credential registration id is required",
        ));
    }
    update.private_space_ids = update
        .private_space_ids
        .drain(..)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect();
    update.private_space_ids.sort();
    update.private_space_ids.dedup();
    Ok(())
}

fn require_account_display_name(value: &str) -> PortResult<String> {
    let value = value.trim();
    if value.is_empty() {
        return Err(request_error(
            PartnerClientApiStatus::AccountDisplayNameRequired,
            "account display name is required",
        ));
    }
    if value.chars().count() > 128 {
        return Err(request_error(
            PartnerClientApiStatus::AccountDisplayNameTooLong,
            "account display name must not exceed 128 characters",
        ));
    }
    Ok(value.to_string())
}

fn request_provider(request: &ProvisionCredentialRequest) -> PortResult<String> {
    request
        .llm_provider_code
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            request_error(
                PartnerClientApiStatus::LlmProviderCodeRequired,
                "LLM provider code is required",
            )
        })
}

fn normalized_batch_ids(values: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    values
        .into_iter()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty() && seen.insert(value.clone()))
        .collect()
}

fn normalized_batch_targets(
    values: Vec<PartnerLlmAccountBatchTarget>,
) -> Vec<PartnerLlmAccountBatchTarget> {
    let mut seen = HashSet::new();
    values
        .into_iter()
        .filter_map(|mut value| {
            value.lifecycle_key = value.lifecycle_key.trim().to_string();
            value.account_key = value
                .account_key
                .map(|item| item.trim().to_string())
                .filter(|item| !item.is_empty());
            value.credential_registration_id = value
                .credential_registration_id
                .map(|item| item.trim().to_string())
                .filter(|item| !item.is_empty());
            (!value.lifecycle_key.is_empty() && seen.insert(value.lifecycle_key.clone()))
                .then_some(value)
        })
        .collect()
}

fn account_batch_item(
    account_id: String,
    outcome: PortResult<()>,
) -> PartnerLlmAccountBatchItemResult {
    match outcome {
        Ok(()) => PartnerLlmAccountBatchItemResult {
            account_id,
            success: true,
            error_code: None,
            reason: None,
        },
        Err(error) => PartnerLlmAccountBatchItemResult {
            account_id,
            success: false,
            error_code: Some(error.error_code().to_string()),
            reason: Some(error.to_string()),
        },
    }
}

fn account_batch_result(
    items: Vec<PartnerLlmAccountBatchItemResult>,
) -> PartnerLlmAccountBatchResult {
    let succeeded = items.iter().filter(|item| item.success).count();
    PartnerLlmAccountBatchResult {
        total: items.len(),
        succeeded,
        failed: items.len().saturating_sub(succeeded),
        items,
    }
}

fn request_error(status: PartnerClientApiStatus, message: impl Into<String>) -> PartnerClientError {
    PartnerClientError::new(status, message.into())
}

fn parse_proxy_import_line(line: &str) -> Result<SavePartnerProxyRequest, PartnerClientError> {
    let has_scheme = line.contains("://");
    let normalized = if has_scheme {
        line.to_string()
    } else {
        format!("http://{line}")
    };
    let url = url::Url::parse(&normalized).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::ProxyImportUrlInvalid,
            format!("invalid proxy URL: {error}"),
        )
        .with_source(error)
    })?;
    let protocol = primerouter_trust::PartnerProxyProtocol::from_wire_name(url.scheme())
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::ProxyImportProtocolUnsupported,
                format!("unsupported proxy protocol {}", url.scheme()),
            )
        })?;
    let (host, display_host) = match url.host() {
        Some(url::Host::Domain(domain)) => {
            if domain.is_empty()
                || domain.chars().any(char::is_whitespace)
                || domain.starts_with('.')
                || domain.ends_with('.')
                || domain.contains("..")
            {
                return Err(PartnerClientError::new(
                    PartnerClientApiStatus::ProxyImportHostInvalid,
                    "proxy host is invalid",
                ));
            }
            (domain.to_string(), domain.to_string())
        }
        Some(url::Host::Ipv4(addr)) => {
            let text = addr.to_string();
            (text.clone(), text)
        }
        Some(url::Host::Ipv6(addr)) => {
            let text = addr.to_string();
            (text.clone(), format!("[{text}]"))
        }
        None => {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::ProxyImportHostMissing,
                "proxy host is required",
            ));
        }
    };
    let port = if has_scheme {
        url.port_or_known_default()
    } else {
        url.port()
    }
    .ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::ProxyImportPortMissing,
            "proxy port is required",
        )
    })?;
    let username = (!url.username().is_empty())
        .then(|| {
            percent_encoding::percent_decode_str(url.username())
                .decode_utf8()
                .map(|value| value.into_owned())
                .map_err(|error| {
                    PartnerClientError::new(
                        PartnerClientApiStatus::ProxyUsernameInvalid,
                        format!("proxy username is not valid UTF-8: {error}"),
                    )
                    .with_source(error)
                })
        })
        .transpose()?;
    let password = url
        .password()
        .map(|value| {
            percent_encoding::percent_decode_str(value)
                .decode_utf8()
                .map(|value| value.into_owned())
                .map_err(|error| {
                    PartnerClientError::new(
                        PartnerClientApiStatus::ProxyPasswordInvalid,
                        format!("proxy password is not valid UTF-8: {error}"),
                    )
                    .with_source(error)
                })
        })
        .transpose()?;
    let clear_password = password.is_none();
    let request = SavePartnerProxyRequest {
        proxy_id: None,
        display_name: format!("{display_host}:{port}"),
        protocol,
        host,
        port,
        username,
        password,
        clear_password,
        expires_at_unix: None,
        expiry_warn_days: 7,
        fallback_mode: PartnerProxyFallbackMode::None,
        fallback_proxy_id: None,
    };
    normalize_proxy(request.clone())?;
    Ok(request)
}

fn proxy_import_key(item: &PartnerProxyDataItem) -> String {
    format!(
        "{:?}|{}|{}|{}|{}",
        item.protocol,
        item.host.to_lowercase(),
        item.port,
        item.username.as_deref().unwrap_or(""),
        item.password.as_deref().unwrap_or("")
    )
}

fn proxy_request_key(item: &SavePartnerProxyRequest) -> String {
    format!(
        "{:?}|{}|{}|{}|{}",
        item.protocol,
        item.host.to_lowercase(),
        item.port,
        item.username.as_deref().unwrap_or(""),
        item.password.as_deref().unwrap_or("")
    )
}

fn proxy_endpoint_key(item: &PartnerProxyDataItem) -> String {
    format!(
        "{:?}|{}|{}",
        item.protocol,
        item.host.to_lowercase(),
        item.port
    )
}

fn request_endpoint_key(item: &SavePartnerProxyRequest) -> String {
    format!(
        "{:?}|{}|{}",
        item.protocol,
        item.host.to_lowercase(),
        item.port
    )
}

fn has_managed_desktop_proxy(configs: &[primerouter_trust::PartnerProxyConfig]) -> bool {
    configs.iter().any(|proxy| {
        let mut current = Some(proxy);
        for _ in 0..8 {
            let Some(proxy) = current else {
                break;
            };
            if proxy
                .username
                .as_deref()
                .is_some_and(|username| username.starts_with("primerouter-mihomo-"))
            {
                return true;
            }
            current = proxy.fallback_proxy.as_deref();
        }
        false
    })
}
