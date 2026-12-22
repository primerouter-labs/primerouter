use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngCore;
use sha2::{Digest, Sha256};

use crate::application::config::PartnerRuntimeConfig;
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::partner_context::PartnerClientContext;
use crate::domain::partner_user::{
    PartnerUserCapabilitiesView, PartnerUserContext, PartnerUserSessionView, PartnerWebSession,
};
use crate::domain::upstream_agent::is_terminal_partner_auth_error;
use crate::ports::web_session::{
    PartnerAuthenticationGateway, PartnerRuntimeLifecycle, PartnerWebSessionRepository,
};

const SESSION_TOUCH_INTERVAL_SECONDS: u64 = 60;

pub struct CreatedPartnerSession {
    pub view: PartnerUserSessionView,
    pub raw_token: String,
}

pub struct PartnerWebSessionUseCases {
    runtime_config: Arc<PartnerRuntimeConfig>,
    repository: Arc<dyn PartnerWebSessionRepository>,
    authentication: Arc<dyn PartnerAuthenticationGateway>,
    runtime_lifecycle: Arc<dyn PartnerRuntimeLifecycle>,
}

impl PartnerWebSessionUseCases {
    pub fn new(
        runtime_config: Arc<PartnerRuntimeConfig>,
        repository: Arc<dyn PartnerWebSessionRepository>,
        authentication: Arc<dyn PartnerAuthenticationGateway>,
        runtime_lifecycle: Arc<dyn PartnerRuntimeLifecycle>,
    ) -> Self {
        Self {
            runtime_config,
            repository,
            authentication,
            runtime_lifecycle,
        }
    }

    pub(crate) fn instance_access(
        &self,
        context: &PartnerClientContext,
    ) -> tokio::sync::watch::Receiver<crate::domain::upstream_agent::PartnerInstanceAccess> {
        self.runtime_lifecycle.instance_access(context)
    }

    pub(crate) fn recheck_instance_access(&self, context: &PartnerClientContext) {
        self.runtime_lifecycle.recheck_instance_access(context);
    }

    pub async fn resolve(
        &self,
        token_hash: &str,
        now: u64,
    ) -> PartnerClientResult<PartnerClientContext> {
        let session = self
            .repository
            .user_for_session(token_hash)
            .await?
            .ok_or_else(|| {
                PartnerClientError::new(
                    PartnerClientApiStatus::PartnerWebSessionExpired,
                    "Partner Client login session is invalid",
                )
            })?;
        if now.saturating_sub(session.last_seen_at) >= SESSION_TOUCH_INTERVAL_SECONDS {
            self.repository.touch_session(token_hash, now).await?;
        }
        Ok(self.runtime_config.for_user(&session.user.context))
    }

    pub async fn login(
        &self,
        partner_api_key: String,
        now: u64,
    ) -> PartnerClientResult<CreatedPartnerSession> {
        let partner_api_key = partner_api_key.trim().to_string();
        if partner_api_key.is_empty() {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::PartnerApiKeyMissing,
                "Partner API key is required",
            ));
        }
        let bootstrap_user = PartnerUserContext {
            user_id: String::new(),
            username: None,
            org_id: None,
            org_slug: None,
            org_name: None,
            partner_api_key: partner_api_key.clone(),
        };
        let bootstrap_context = self.runtime_config.for_user(&bootstrap_user);
        let authenticated = self.authentication.authenticate(&bootstrap_context).await?;
        let org_id = authenticated
            .org_id
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let org_slug = authenticated
            .org_slug
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let org_name = authenticated
            .org_name
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        // Organization keys belong to the organization, even when Relay also
        // reports the creator's platform user ID. Keep their local credentials
        // and sessions separate from that user's personal Partner identity.
        let user_id = match org_id.as_deref() {
            Some(id) => format!("org:{id}"),
            None => authenticated.user_id.trim().to_string(),
        };
        if user_id.is_empty() {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::RelayAuthenticatedUserIdMissing,
                "Relay returned an empty authenticated user identity",
            ));
        }
        let user = PartnerUserContext {
            user_id: user_id.clone(),
            username: authenticated
                .username
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .or_else(|| org_name.clone()),
            org_id: org_id.clone(),
            org_slug: org_slug.clone(),
            org_name: org_name.clone(),
            partner_api_key,
        };
        let user_context = self.runtime_config.for_user(&user);
        let capabilities = self.capabilities(&user_context).await?;
        let is_org_partner_key = user_context.is_org_partner_key();
        self.repository
            .upsert_user(&user, &sha256_hex(&user.partner_api_key), now)
            .await?;
        let raw_token = new_session_token();
        self.repository
            .insert_session(&PartnerWebSession {
                session_token_hash: sha256_hex(&raw_token),
                user_id: user_id.clone(),
                created_at: now,
                last_seen_at: now,
            })
            .await?;
        self.runtime_lifecycle.start(user_context);
        Ok(CreatedPartnerSession {
            view: PartnerUserSessionView {
                valid: true,
                user_id,
                username: user.username,
                org_id,
                org_slug,
                org_name,
                is_org_partner_key,
                capabilities,
            },
            raw_token,
        })
    }

    pub async fn bootstrap_org_partner_key(
        &self,
        org_partner_key: String,
        now: u64,
    ) -> PartnerClientResult<PartnerClientContext> {
        let org_partner_key = org_partner_key.trim().to_string();
        if org_partner_key.is_empty() {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::PartnerApiKeyMissing,
                "Organization Partner API key is required",
            ));
        }
        let bootstrap_user = PartnerUserContext {
            user_id: String::new(),
            username: None,
            org_id: None,
            org_slug: None,
            org_name: None,
            partner_api_key: org_partner_key.clone(),
        };
        let bootstrap_context = self.runtime_config.for_user(&bootstrap_user);
        let authenticated = self.authentication.authenticate(&bootstrap_context).await?;
        let org_id = authenticated
            .org_id
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let org_slug = authenticated
            .org_slug
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let org_name = authenticated
            .org_name
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        // Organization keys belong to the organization, even when Relay also
        // reports the creator's platform user ID. Keep their local credentials
        // and sessions separate from that user's personal Partner identity.
        let user_id = match org_id.as_deref() {
            Some(id) => format!("org:{id}"),
            None => authenticated.user_id.trim().to_string(),
        };
        if user_id.is_empty() {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::RelayAuthenticatedUserIdMissing,
                "Relay returned an empty authenticated organization identity",
            ));
        }
        let user = PartnerUserContext {
            user_id,
            username: authenticated
                .username
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .or_else(|| org_name.clone()),
            org_id,
            org_slug,
            org_name,
            partner_api_key: org_partner_key,
        };
        self.repository
            .upsert_user(&user, &sha256_hex(&user.partner_api_key), now)
            .await?;
        let context = self.runtime_config.for_user(&user);
        self.runtime_lifecycle.start(context.clone());
        Ok(context)
    }

    pub async fn current(
        &self,
        context: &PartnerClientContext,
    ) -> PartnerClientResult<PartnerUserSessionView> {
        let authenticated = self.authentication.authenticate(context).await?;
        let org_id = authenticated
            .org_id
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .or_else(|| context.org_id.clone());
        let org_slug = authenticated
            .org_slug
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .or_else(|| context.org_slug.clone());
        let org_name = authenticated
            .org_name
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .or_else(|| context.org_name.clone());
        let username = authenticated
            .username
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .or_else(|| context.username.clone())
            .or_else(|| org_name.clone());
        Ok(PartnerUserSessionView {
            valid: true,
            user_id: context.user_id.clone(),
            username,
            org_id: org_id.clone(),
            org_slug,
            org_name,
            is_org_partner_key: org_id.is_some() || context.is_org_partner_key(),
            capabilities: self.capabilities(context).await?,
        })
    }

    pub async fn logout(&self, raw_token: Option<&str>) -> PartnerClientResult<()> {
        if let Some(raw_token) = raw_token {
            self.repository
                .delete_session(&sha256_hex(raw_token))
                .await?;
        }
        Ok(())
    }

    pub async fn clear_device_data(
        &self,
        context: PartnerClientContext,
    ) -> PartnerClientResult<()> {
        self.runtime_lifecycle.stop(&context.user_id).await;
        if let Err(error) = self.repository.clear_user_data(&context.user_id).await {
            self.runtime_lifecycle.start(context);
            return Err(error);
        }
        self.runtime_lifecycle.clear_caches(&context);
        Ok(())
    }

    async fn capabilities(
        &self,
        context: &PartnerClientContext,
    ) -> PartnerClientResult<PartnerUserCapabilitiesView> {
        if context.is_org_partner_key() {
            return Ok(PartnerUserCapabilitiesView {
                available: true,
                moderation_account_provisioning: false,
            });
        }
        match self
            .authentication
            .moderation_account_provisioning(context)
            .await
        {
            Ok(moderation_account_provisioning) => Ok(PartnerUserCapabilitiesView {
                available: true,
                moderation_account_provisioning,
            }),
            Err(error) if is_terminal_partner_auth_error(&error) => Err(error),
            Err(_) => Ok(PartnerUserCapabilitiesView {
                available: false,
                moderation_account_provisioning: false,
            }),
        }
    }
}

fn new_session_token() -> String {
    let mut bytes = [0_u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn sha256_hex(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
