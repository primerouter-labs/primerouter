use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use openssl::rand::rand_bytes;
use sha2::{Digest, Sha256};

use crate::domain::client_config::{ClientRuntimeConfig, ClientServiceConfig, api_key_preview};
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::user::{
    ClientStoredUserView, ClientUser, ClientUserSessionView, ClientWebSession,
};
use crate::ports::user_session::{ClientAuthenticationGateway, ClientUserRepository};

pub(crate) struct CreatedClientSession {
    pub(crate) view: ClientUserSessionView,
    pub(crate) raw_token: String,
}

pub(crate) struct ResolvedGatewayTenant {
    pub(crate) config: ClientServiceConfig,
    pub(crate) local_key_id: Option<String>,
    pub(crate) local_key_label: Option<String>,
}

pub(crate) struct ClientUserSessionService<'a> {
    pub(crate) policy_relay: &'a dyn crate::ports::dashboard::ClientPolicyRelay,
    pub(crate) codex_catalog: &'a dyn crate::ports::model_catalog::CodexModelConfigurationSource,
    pub(crate) runtime: &'a ClientRuntimeConfig,
    pub(crate) repository: &'a dyn ClientUserRepository,
    pub(crate) authentication: &'a dyn ClientAuthenticationGateway,
}

impl ClientUserSessionService<'_> {
    pub(crate) fn login(
        &self,
        client_api_key: &str,
        now: u64,
    ) -> UserClientResult<CreatedClientSession> {
        let client_api_key = client_api_key.trim();
        if client_api_key.is_empty() {
            return Err(UserClientError::new(
                UserClientApiStatus::ClientApiKeyMissing,
                "User API key is required",
            ));
        }
        let authenticated = self
            .authentication
            .authenticate(self.runtime, client_api_key)?;
        let user_id = authenticated.user_id.trim();
        let api_key_id = authenticated.api_key_id.trim();
        if !authenticated.valid || user_id.is_empty() || !is_safe_path_segment(api_key_id) {
            return Err(UserClientError::new(
                UserClientApiStatus::RelayAuthenticatedUserIdMissing,
                "Relay returned no authenticated User Client identity",
            ));
        }
        let mut user = ClientUser {
            user_id: user_id.to_string(),
            api_key_id: api_key_id.to_string(),
            username: authenticated.username.and_then(non_empty),
            api_key_name: authenticated.api_key_name.and_then(non_empty),
            client_api_key: client_api_key.to_string(),
            speed_modes: Default::default(),
        };
        self.repository
            .upsert_user(&user, &sha256_hex(client_api_key), now)?;
        user.speed_modes = self
            .repository
            .user_by_id(&user.user_id, &user.api_key_id)?
            .ok_or_else(|| {
                UserClientError::new(
                    UserClientApiStatus::StoredUserNotFound,
                    "Platform key not found after login",
                )
            })?
            .speed_modes;
        self.runtime
            .set_speed_modes(&user.user_id, &user.api_key_id, user.speed_modes.clone());
        let user_config = self.runtime.for_user(&user);
        let (policy, codex_sync) = std::thread::scope(|scope| {
            let codex_handle = scope.spawn(|| self.codex_catalog.ensure_cached());
            let policy = self.policy_relay.refresh_policy(&user_config);
            let codex_sync = codex_handle
                .join()
                .unwrap_or_else(|_| Err("Codex catalog prewarm thread panicked".into()));
            (policy, codex_sync)
        });
        if let Err(error) = codex_sync {
            tracing::warn!(
                %error,
                "Codex catalog prewarm during login failed; background sync will retry"
            );
        }
        if let Some(error) = policy.platform_key_rejection {
            return Err(error);
        }
        let raw_token = new_session_token()?;
        self.repository.insert_session(&ClientWebSession {
            session_token_hash: sha256_hex(&raw_token),
            user_id: user.user_id.clone(),
            api_key_id: user.api_key_id.clone(),
            created_at: now,
            last_seen_at: now,
        })?;
        Ok(CreatedClientSession {
            view: session_view(&user),
            raw_token,
        })
    }

    pub(crate) fn resolve_session(
        &self,
        raw_token: &str,
        now: u64,
    ) -> UserClientResult<ClientServiceConfig> {
        let token_hash = sha256_hex(raw_token.trim());
        let user = self
            .repository
            .user_for_session(&token_hash)?
            .ok_or_else(|| {
                UserClientError::new(
                    UserClientApiStatus::WebSessionExpired,
                    "User Client login session is invalid",
                )
            })?;
        let config = self.runtime.for_user(&user);
        if let Some(error) = self
            .policy_relay
            .policy_sync_status(&config)
            .platform_key_rejection
        {
            return Err(error);
        }
        if !self.repository.touch_session(&token_hash, now)? {
            return Err(UserClientError::new(
                UserClientApiStatus::WebSessionExpired,
                "User Client login session was removed while being accessed",
            ));
        }
        Ok(config)
    }

    pub(crate) fn refresh_session_profile(
        &self,
        config: ClientServiceConfig,
        now: u64,
    ) -> ClientServiceConfig {
        if config.api_key_name.is_some() {
            return config;
        }
        let Ok(authenticated) = self
            .authentication
            .authenticate(self.runtime, &config.client_api_key)
        else {
            return config;
        };
        let authenticated_api_key_id = authenticated.api_key_id.trim();
        if !authenticated.valid
            || authenticated.user_id.trim() != config.user_id
            || !is_safe_path_segment(authenticated_api_key_id)
            || authenticated_api_key_id != config.api_key_id
        {
            return config;
        }
        let user = ClientUser {
            user_id: config.user_id.clone(),
            api_key_id: config.api_key_id.clone(),
            username: authenticated.username.and_then(non_empty),
            api_key_name: authenticated.api_key_name.and_then(non_empty),
            client_api_key: config.client_api_key.clone(),
            speed_modes: config.speed_modes(),
        };
        if self
            .repository
            .upsert_user(&user, &sha256_hex(&user.client_api_key), now)
            .is_err()
        {
            return config;
        }
        self.runtime.for_user(&user)
    }

    pub(crate) fn logout(&self, raw_token: Option<&str>) -> UserClientResult<()> {
        if let Some(raw_token) = raw_token.map(str::trim).filter(|value| !value.is_empty()) {
            self.repository.delete_session(&sha256_hex(raw_token))?;
        }
        Ok(())
    }

    pub(crate) fn history_keys(&self, user_id: &str) -> UserClientResult<Vec<String>> {
        Ok(self
            .repository
            .stored_users()?
            .into_iter()
            .filter(|user| user.user_id == user_id)
            .map(|user| user.api_key_id)
            .collect())
    }

    pub(crate) fn clear_device_data(&self, user_id: &str) -> UserClientResult<()> {
        if self.repository.clear_user_data(user_id.trim())? {
            return Ok(());
        }
        Err(UserClientError::new(
            UserClientApiStatus::StoredUserNotFound,
            "The User Client account was already removed from this device",
        ))
    }

    pub(crate) fn agent_gateway_credential(
        &self,
        config: &ClientServiceConfig,
    ) -> UserClientResult<String> {
        let generated = format!("sk-local-{}", new_session_token()?);
        self.repository
            .gateway_credential(&config.user_id, &config.api_key_id, &generated)
    }

    pub(crate) fn set_speed_modes(
        &self,
        config: &ClientServiceConfig,
        modes: crate::domain::user::ModelSpeedModes,
    ) -> UserClientResult<()> {
        use primerouter_core::protocol::ServiceTier;
        let openai_valid = modes.openai.as_deref().is_none_or(|raw| {
            matches!(
                ServiceTier::parse(raw),
                Some(tier @ (ServiceTier::Standard | ServiceTier::Fast | ServiceTier::Ultrafast))
                    if raw == tier.as_str()
            )
        });
        let anthropic_valid = modes.anthropic.as_deref().is_none_or(|raw| {
            matches!(
                ServiceTier::parse(raw),
                Some(tier @ (ServiceTier::Standard | ServiceTier::Fast)) if raw == tier.as_str()
            )
        });
        if !openai_valid || !anthropic_valid {
            return Err(UserClientError::new(
                UserClientApiStatus::CompletionRouteHintInvalid,
                "Unsupported speed mode for this model author",
            ));
        }
        self.repository
            .set_speed_modes(&config.user_id, &config.api_key_id, &modes)?;
        self.runtime
            .set_speed_modes(&config.user_id, &config.api_key_id, modes);
        Ok(())
    }

    pub(crate) fn diagnostic_context(
        &self,
        request_key: &str,
    ) -> UserClientResult<Option<ResolvedGatewayTenant>> {
        Ok(self
            .repository
            .resolve_credential(request_key)?
            .map(|credential| ResolvedGatewayTenant {
                config: self.runtime.for_user(&credential),
                local_key_id: None,
                local_key_label: None,
            }))
    }

    pub(crate) fn resolve_gateway(
        &self,
        request_key: &str,
        requested_provider: Option<&str>,
        requested_model: Option<&str>,
        requested_effort: Option<&str>,
        title_fallback_operation: Option<crate::domain::provider_api::InboundOperation>,
    ) -> UserClientResult<ResolvedGatewayTenant> {
        let request_key = request_key.trim();
        if request_key.is_empty() {
            return Err(UserClientError::new(
                UserClientApiStatus::ClientApiKeyMissing,
                "A platform or local API key is required",
            ));
        }
        let (credential, org_gateway_mode, org_gateway_fallbacks) =
            match self.repository.resolve_credential(request_key)? {
                Some(credential) => (credential, false, std::collections::BTreeMap::new()),
                None if self.runtime.org_gateway.is_some() => {
                    let resolved = crate::infrastructure::org_gateway::resolve_employee_key(
                    self.runtime,
                    request_key,
                )?
                .ok_or_else(|| {
                    UserClientError::new(
                        UserClientApiStatus::LocalKeyNotFound,
                        "The supplied employee API key is not valid for this organization gateway",
                    )
                })?;
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs();
                    self.repository.ensure_org_gateway_user(
                        &resolved.user.user_id,
                        resolved.user.username.as_deref(),
                        now,
                    )?;
                    (resolved.user, true, resolved.model_fallbacks)
                }
                None => {
                    return Err(UserClientError::new(
                        UserClientApiStatus::LocalKeyNotFound,
                        "The supplied platform or local API key is not registered",
                    ));
                }
            };
        let mut config = self.runtime.for_user(&credential);
        config.org_gateway_mode = org_gateway_mode;
        if org_gateway_mode {
            config.org_id = self
                .runtime
                .org_gateway
                .as_ref()
                .map(|gateway| gateway.org_id.clone());
        }
        let mut catalog = self.policy_relay.current_catalog(&config)?;
        let mut coverage = self.policy_relay.current_private_space_coverage(&config)?;
        let model_providers = crate::domain::client_policy::catalog_model_providers(
            &catalog,
            &coverage,
            requested_provider,
        );
        let effort_variant_groups = crate::domain::client_policy::catalog_effort_variant_groups(
            &catalog,
            &coverage,
            requested_provider,
        );
        let needs_refresh = requested_model.is_some_and(|model| {
            if model_providers.is_empty() {
                return true;
            }
            if model_providers.contains_key(model) {
                return false;
            }
            let Some(group) = effort_variant_groups.get(model) else {
                return true;
            };
            match requested_effort
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                Some(effort) => !group.variants.contains_key(&effort.to_ascii_lowercase()),
                None => group.default_model.is_none(),
            }
        });
        if needs_refresh {
            let status = self.policy_relay.refresh_policy(&config);
            if let Some(error) = status.platform_key_rejection {
                self.evict_org_gateway_key(&config);
                return Err(error);
            }
            catalog = self.policy_relay.current_catalog(&config)?;
            coverage = self.policy_relay.current_private_space_coverage(&config)?;
        }
        configure_catalog_models(
            &mut config,
            &catalog,
            &coverage,
            requested_provider,
            requested_model,
            requested_effort,
            title_fallback_operation,
        )?;
        for (source_model, targets) in org_gateway_fallbacks {
            config
                .model_fallbacks
                .entry(source_model)
                .or_insert(targets);
        }
        Ok(ResolvedGatewayTenant {
            config,
            local_key_id: None,
            local_key_label: None,
        })
    }

    pub(crate) fn evict_org_gateway_key(&self, config: &ClientServiceConfig) {
        if config.org_gateway_mode
            && let Some(org_gateway) = self.runtime.org_gateway.as_ref()
        {
            crate::infrastructure::org_gateway::evict_employee_key(
                &config.relay_service_url,
                &org_gateway.org_id,
                &config.client_api_key,
            );
        }
    }

    pub(crate) fn refresh_gateway_model_providers(
        &self,
        config: &mut ClientServiceConfig,
        requested_model: &str,
        requested_effort: Option<&str>,
    ) -> UserClientResult<()> {
        let already_known = config.model_providers.contains_key(requested_model)
            || (config.effort_variant_groups.contains_key(requested_model)
                && config
                    .resolve_effort_variant_model(requested_model, requested_effort)
                    .is_ok());
        if already_known {
            return Ok(());
        }
        let status = self.policy_relay.refresh_policy(config);
        if let Some(error) = status.platform_key_rejection {
            return Err(error);
        }
        let catalog = self.policy_relay.current_catalog(config)?;
        let coverage = self.policy_relay.current_private_space_coverage(config)?;
        let requested_provider = (config.provider_pinned && !config.provider.is_empty())
            .then_some(config.provider.as_str());
        config.model_providers = crate::domain::client_policy::catalog_model_providers(
            &catalog,
            &coverage,
            requested_provider,
        );
        config.effort_variant_groups = crate::domain::client_policy::catalog_effort_variant_groups(
            &catalog,
            &coverage,
            requested_provider,
        );
        config.allowed_text_models = crate::domain::client_policy::catalog_allowed_text_models(
            &catalog,
            &coverage,
            requested_provider,
        );
        config.model_reasoning_capabilities =
            crate::domain::client_policy::catalog_model_reasoning_capabilities(
                &catalog,
                &coverage,
                requested_provider,
            );
        config.model_authors = catalog.model_authors.clone();
        config.model_fallbacks = catalog.model_fallbacks.clone();
        config.managed_by_org = catalog.managed_by_org;
        config.org_id = catalog
            .enterprise_summary()
            .and_then(|summary| summary.org_id)
            .or_else(|| catalog.org_id.clone())
            .or_else(|| config.org_id.clone());
        config.byok_models = crate::domain::client_policy::catalog_byok_models(&catalog);
        config.allowed_domains = crate::domain::client_policy::catalog_allowed_domains(
            &catalog,
            &coverage,
            requested_provider,
        );
        Ok(())
    }

    fn keys(&self, token: &str, desktop: bool) -> UserClientResult<Vec<ClientUser>> {
        if desktop {
            self.repository.stored_users()
        } else {
            self.repository.browser_keys(&sha256_hex(token))
        }
    }

    pub(crate) fn stored_users(&self, token: &str, desktop: bool) -> UserClientResult<Vec<ClientStoredUserView>> {
        Ok(self.keys(token, desktop)?
            .into_iter()
            .map(|user| ClientStoredUserView {
                scope: self
                    .policy_relay
                    .cached_account_scope(&self.runtime.for_user(&user)),
                user_id: user.user_id,
                api_key_id: user.api_key_id,
                username: user.username,
                api_key_name: user.api_key_name,
                api_key_preview: api_key_preview(&user.client_api_key)
                    .unwrap_or_else(|| "[configured]".to_string()),
            })
            .collect())
    }

    pub(crate) fn switch_user(
        &self,
        token: &str,
        desktop: bool,
        user_id: &str,
        api_key_id: &str,
        now: u64,
    ) -> UserClientResult<CreatedClientSession> {
        let api_key_id = api_key_id.trim();
        if !is_safe_path_segment(api_key_id) {
            return Err(UserClientError::new(
                UserClientApiStatus::StoredUserNotFound,
                "Key is not saved for this session",
            ));
        }
        let user = self.keys(token, desktop)?.into_iter()
            .find(|user| user.user_id == user_id && user.api_key_id == api_key_id)
            .ok_or_else(|| UserClientError::new(
                UserClientApiStatus::StoredUserNotFound,
                "Key is not saved for this session",
            ))?;
        let authenticated = self
            .authentication
            .authenticate(self.runtime, &user.client_api_key)?;
        let authenticated_api_key_id = authenticated.api_key_id.trim();
        if !authenticated.valid
            || authenticated.user_id.trim() != user.user_id
            || !is_safe_path_segment(authenticated_api_key_id)
            || authenticated_api_key_id != user.api_key_id
        {
            return Err(UserClientError::new(
                UserClientApiStatus::StoredUserNotFound,
                "Stored platform Key identity no longer matches Relay",
            ));
        }
        let user_config = self.runtime.for_user(&user);
        let (policy, codex_sync) = std::thread::scope(|scope| {
            let codex_handle = scope.spawn(|| self.codex_catalog.ensure_cached());
            let policy = self.policy_relay.refresh_policy(&user_config);
            let codex_sync = codex_handle
                .join()
                .unwrap_or_else(|_| Err("Codex catalog prewarm thread panicked".into()));
            (policy, codex_sync)
        });
        if let Err(error) = codex_sync {
            tracing::warn!(
                %error,
                "Codex catalog prewarm during login failed; background sync will retry"
            );
        }
        if let Some(error) = policy.platform_key_rejection {
            return Err(error);
        }
        let raw_token = new_session_token()?;
        self.repository.insert_session(&ClientWebSession {
            session_token_hash: sha256_hex(&raw_token),
            user_id: user.user_id.clone(),
            api_key_id: user.api_key_id.clone(),
            created_at: now,
            last_seen_at: now,
        })?;
        Ok(CreatedClientSession {
            view: session_view(&user),
            raw_token,
        })
    }
}

pub(crate) fn is_safe_path_segment(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

pub(crate) fn session_view_from_config(config: &ClientServiceConfig) -> ClientUserSessionView {
    ClientUserSessionView {
        valid: true,
        user_id: config.user_id.clone(),
        api_key_id: config.api_key_id.clone(),
        username: config.username.clone(),
        api_key_name: config.api_key_name.clone(),
        api_key_preview: api_key_preview(&config.client_api_key)
            .unwrap_or_else(|| "[configured]".to_string()),
    }
}

pub(crate) fn sha256_hex(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

pub(crate) fn new_session_token() -> UserClientResult<String> {
    let mut bytes = [0_u8; 32];
    rand_bytes(&mut bytes).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::WebSessionTokenGenerationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn session_view(user: &ClientUser) -> ClientUserSessionView {
    ClientUserSessionView {
        valid: true,
        user_id: user.user_id.clone(),
        api_key_id: user.api_key_id.clone(),
        username: user.username.clone(),
        api_key_name: user.api_key_name.clone(),
        api_key_preview: api_key_preview(&user.client_api_key)
            .unwrap_or_else(|| "[configured]".to_string()),
    }
}

fn non_empty(value: String) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn configure_catalog_models(
    config: &mut ClientServiceConfig,
    catalog: &crate::domain::client_policy::ClientApiKeyAccessibleCatalog,
    coverage: &crate::domain::client_policy::ClientApiKeyPrivateSpaceCoverage,
    requested_provider: Option<&str>,
    requested_model: Option<&str>,
    requested_effort: Option<&str>,
    title_fallback_operation: Option<crate::domain::provider_api::InboundOperation>,
) -> UserClientResult<()> {
    config.model_providers = crate::domain::client_policy::catalog_model_providers(
        catalog,
        coverage,
        requested_provider,
    );
    config.effort_variant_groups = crate::domain::client_policy::catalog_effort_variant_groups(
        catalog,
        coverage,
        requested_provider,
    );
    config.allowed_text_models = crate::domain::client_policy::catalog_allowed_text_models(
        catalog,
        coverage,
        requested_provider,
    );
    config.model_reasoning_capabilities =
        crate::domain::client_policy::catalog_model_reasoning_capabilities(
            catalog,
            coverage,
            requested_provider,
        );
    config.model_authors = catalog.model_authors.clone();
    config.model_fallbacks = catalog.model_fallbacks.clone();
    config.managed_by_org = catalog.managed_by_org;
    config.org_id = catalog
        .enterprise_summary()
        .and_then(|summary| summary.org_id)
        .or_else(|| catalog.org_id.clone())
        .or_else(|| config.org_id.clone());
    config.byok_models = crate::domain::client_policy::catalog_byok_models(catalog);
    config.allowed_domains = crate::domain::client_policy::catalog_allowed_domains(
        catalog,
        coverage,
        requested_provider,
    );
    if let Some(provider) = requested_provider
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        config.provider = provider.to_ascii_lowercase();
        config.provider_pinned = true;
    } else {
        config.provider.clear();
        config.provider_pinned = false;
    }
    if let Some(model) = requested_model {
        if config.model_providers.is_empty() {
            return Err(UserClientError::new(
                UserClientApiStatus::LocalKeyPolicyScopeMissing,
                "No channels are configured for this API key",
            ));
        }
        let lookup_model = if config.catalog_contains_model_or_variant(model) {
            config
                .resolve_effort_variant_model(model, requested_effort)
                .unwrap_or_else(|_| model.to_string())
        } else if let Some(operation) = title_fallback_operation
            && let Some(fallback) = config.resolve_title_fallback(Some(operation))
        {
            fallback.model
        } else {
            return Err(UserClientError::new(
                UserClientApiStatus::LocalKeyRequestScopeDenied,
                "The requested model is not in this API key's selected provider catalog",
            ));
        };
        let providers = config.providers_for_model_or_variant(&lookup_model);
        if !config.provider_pinned && providers.len() == 1 {
            config.provider = providers.first().expect("single catalog provider").clone();
        }
    }
    Ok(())
}
