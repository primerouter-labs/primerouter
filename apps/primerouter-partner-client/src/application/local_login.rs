use crate::{
    application::account::PartnerAccountUseCases,
    domain::{
        error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult},
        local_login::{
            LocalLoginBinding, LocalLoginBindingStatus, LocalLoginProvider, LocalLoginReadError,
            LocalLoginReadMode, LocalLoginView, LocalLoginViewStatus,
        },
        oauth_account::CredentialImportRecovery,
        partner_context::PartnerClientContext,
        partner_llm_account::PartnerLlmAccountConfigurationUpdate,
    },
    ports::local_login::{
        LocalLoginReader, LocalLoginRepository, LocalLoginSyncWake, OfficialLocalLoginRenewal,
    },
};
use std::sync::{Arc, Mutex};
pub(crate) mod renewal;

pub struct LocalLoginUseCases {
    pub reader: Arc<dyn LocalLoginReader>,
    pub repository: Arc<dyn LocalLoginRepository>,
    pub accounts: Arc<PartnerAccountUseCases>,
    pub serial: Arc<Mutex<()>>,
    pub wake: Arc<dyn LocalLoginSyncWake>,
    pub renewer: Arc<dyn OfficialLocalLoginRenewal>,
    pub(crate) renewals: Mutex<renewal::RenewalRegistry>,
}

impl LocalLoginUseCases {
    pub fn discover(
        &self,
        context: &PartnerClientContext,
    ) -> PartnerClientResult<Vec<LocalLoginView>> {
        let bindings = self.repository.bindings(&context.user_id)?;
        let store = self.accounts.local_accounts.load(context)?;
        [
            LocalLoginProvider::Codex,
            LocalLoginProvider::Claude,
            LocalLoginProvider::ClaudeDesktop,
            LocalLoginProvider::Antigravity,
            LocalLoginProvider::Kiro,
        ]
        .into_iter()
        .map(|provider| {
            let mut binding = bindings.iter().find(|b| b.provider == provider).cloned();
            let account = match &binding {
                Some(existing) => store.account(&existing.account_key)?,
                None => None,
            };
            if binding.is_some() && account.is_none() {
                self.repository.delete(&context.user_id, provider)?;
                binding = None;
            }
            Ok(self.read_view(context, provider, binding, LocalLoginReadMode::Silent))
        })
        .collect()
    }

    pub fn inspect(
        &self,
        context: &PartnerClientContext,
        provider: LocalLoginProvider,
    ) -> PartnerClientResult<LocalLoginView> {
        let _guard = self
            .serial
            .lock()
            .map_err(|_| failure(PartnerClientApiStatus::LocalLoginReadFailed))?;
        let mut binding = self
            .repository
            .bindings(&context.user_id)?
            .into_iter()
            .find(|b| b.provider == provider);
        if let Some(existing) = &binding
            && self
                .accounts
                .local_accounts
                .load(context)?
                .account(&existing.account_key)?
                .is_none()
        {
            self.repository.delete(&context.user_id, provider)?;
            binding = None;
        }
        Ok(self.read_view(context, provider, binding, LocalLoginReadMode::Interactive))
    }

    fn read_view(
        &self,
        context: &PartnerClientContext,
        provider: LocalLoginProvider,
        binding: Option<LocalLoginBinding>,
        mode: LocalLoginReadMode,
    ) -> LocalLoginView {
        match self.reader.read(provider, mode) {
            Ok(snapshot) => {
                let renewal = self.renewal_view(
                    &context.user_id,
                    provider,
                    Some((snapshot.source_id.as_str(), snapshot.identity.as_str())),
                );
                let binding_matches = binding.as_ref().is_some_and(|binding| {
                    snapshot.matches_source(&binding.source_id)
                        && snapshot.identity == binding.identity
                });
                let email = snapshot.credential.email.or_else(|| {
                    if !binding_matches {
                        return None;
                    }
                    let binding = binding.as_ref()?;
                    binding.email.clone().or_else(|| {
                        self.accounts
                            .local_accounts
                            .load(context)
                            .ok()?
                            .account(&binding.account_key)
                            .ok()??
                            .credential
                            .email
                    })
                });
                LocalLoginView {
                    provider,
                    source_id: Some(snapshot.source_id),
                    identity: Some(snapshot.identity),
                    label: (!snapshot.credential.label.trim().is_empty())
                        .then_some(snapshot.credential.label),
                    email,
                    expires_at: snapshot.credential.access_token_expires_at_unix,
                    status: if snapshot
                        .credential
                        .access_token_expires_at_unix
                        .unwrap_or(0)
                        <= self.accounts.clock.now_unix()
                    {
                        LocalLoginViewStatus::Expired
                    } else {
                        LocalLoginViewStatus::Available
                    },
                    binding,
                    renewal,
                }
            }
            Err(error) => {
                let renewal = self.renewal_view(
                    &context.user_id,
                    provider,
                    binding
                        .as_ref()
                        .filter(|binding| binding.enabled)
                        .map(|binding| (binding.source_id.as_str(), binding.identity.as_str())),
                );
                let (status, identity) = match (provider, error) {
                    (LocalLoginProvider::Antigravity, LocalLoginReadError::Missing) => {
                        match self.reader.antigravity_login_record() {
                            Ok(Some(name)) => (LocalLoginViewStatus::LoginDetected, Some(name)),
                            Ok(None) => (LocalLoginViewStatus::from_read_error(error), None),
                            Err(error) => (LocalLoginViewStatus::from_read_error(error), None),
                        }
                    }
                    _ => (LocalLoginViewStatus::from_read_error(error), None),
                };
                LocalLoginView {
                    provider,
                    source_id: None,
                    identity,
                    label: None,
                    email: None,
                    expires_at: None,
                    status,
                    binding,
                    renewal,
                }
            }
        }
    }

    pub fn connect(
        &self,
        context: &PartnerClientContext,
        provider: LocalLoginProvider,
        source_id: String,
        identity: String,
        confirmed_allowed_upstream_domains: Vec<String>,
    ) -> PartnerClientResult<()> {
        let _guard = self
            .serial
            .lock()
            .map_err(|_| failure(PartnerClientApiStatus::LocalLoginReadFailed))?;
        // Inspection is the interactive step. Confirmation requires silent access
        // because the persisted binding will sync in the background.
        let mut snapshot = self
            .reader
            .read(provider, LocalLoginReadMode::Silent)
            .map_err(LocalLoginReadError::into_client_error)?;
        if !snapshot.matches_source(&source_id) || snapshot.identity != identity {
            return Err(failure(PartnerClientApiStatus::LocalLoginChanged));
        }
        if snapshot
            .credential
            .access_token_expires_at_unix
            .unwrap_or(0)
            <= self.accounts.clock.now_unix()
        {
            return Err(failure(PartnerClientApiStatus::LocalLoginExpired));
        }
        let key = crate::domain::credential_key::partner_llm_account_key(
            snapshot
                .credential
                .llm_provider_code
                .as_deref()
                .unwrap_or_default(),
            &snapshot.credential,
        )?;
        let mut config = context.clone();
        if let Some(account) = self.accounts.local_accounts.load(context)?.account(&key)? {
            config.account_egress = None;
            if account.credential.refresh_owner
                != primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
            {
                return Err(failure(PartnerClientApiStatus::LocalLoginAlreadyManaged));
            }
            let access = snapshot.credential.access_token;
            let expiry = snapshot.credential.access_token_expires_at_unix;
            let installation = snapshot.credential.local_installation;
            let cpa_provider = snapshot.credential.cpa_provider;
            let cpa_auth_json = snapshot.credential.cpa_auth_json;
            let web_session_cookie = snapshot.credential.web_session_cookie;
            let organization_id = snapshot.credential.organization_id;
            let organization_role = snapshot.credential.organization_role;
            snapshot.credential = account.credential;
            snapshot.credential.access_token = access;
            snapshot.credential.access_token_expires_at_unix = expiry;
            snapshot.credential.local_installation = installation;
            snapshot.credential.cpa_provider = cpa_provider;
            snapshot.credential.cpa_auth_json = cpa_auth_json;
            snapshot.credential.web_session_cookie = web_session_cookie;
            snapshot.credential.organization_id = organization_id;
            snapshot.credential.organization_role = organization_role;
        }
        if let Some((source, proxy)) = &config.account_egress
            && (*source == primerouter_trust::PartnerAccountEgressSource::AttestedWorker
                || proxy.as_ref().is_some_and(|p| !p.is_fail_closed()))
        {
            return Err(failure(PartnerClientApiStatus::LocalLoginEgressForbidden));
        }
        let mut pending_stops = Vec::new();
        let mut previous_email = None;
        let existing_bindings = self.repository.bindings(&context.user_id)?;
        for mut other in existing_bindings
            .iter()
            .filter(|b| b.provider != provider && b.enabled && b.account_key == key)
            .cloned()
        {
            other.enabled = false;
            other.upload_pending = false;
            other.status = LocalLoginBindingStatus::Paused;
            other.last_checked_at = self.accounts.clock.now_unix();
            self.repository.save(&context.user_id, &other)?;
        }
        if let Some(mut previous) = existing_bindings
            .into_iter()
            .find(|b| b.provider == provider)
        {
            if previous.account_key != key {
                self.pause_local(
                    context,
                    &mut previous,
                    LocalLoginBindingStatus::AccountChanged,
                )?;
                self.repository.save(&context.user_id, &previous)?;
            } else {
                previous_email = previous.email.clone();
            }
            pending_stops = previous.pending_stops;
        }
        let email = snapshot.credential.email.clone().or(previous_email);
        snapshot.credential.confirmed_allowed_upstream_domains = confirmed_allowed_upstream_domains;
        let saved = self
            .accounts
            .save_partner_llm_account(&config, snapshot.credential)?;
        let binding = LocalLoginBinding {
            provider,
            source_id: snapshot.source_id,
            identity,
            account_key: saved.account_key,
            enabled: true,
            status: LocalLoginBindingStatus::Pending,
            last_checked_at: self.accounts.clock.now_unix(),
            upload_pending: true,
            pending_stops,
            email,
        };
        self.repository.save(&context.user_id, &binding)?;
        crate::application::events::publish_account_command_event(
            &context.user_id,
            crate::domain::partner_llm_account::PartnerAccountChange {
                account_key: Some(binding.account_key.clone()),
                ..Default::default()
            },
        );
        self.wake.reconcile();
        Ok(())
    }

    pub fn disconnect(
        &self,
        context: &PartnerClientContext,
        provider: LocalLoginProvider,
    ) -> PartnerClientResult<()> {
        let _guard = self
            .serial
            .lock()
            .map_err(|_| failure(PartnerClientApiStatus::LocalLoginReadFailed))?;
        if let Some(mut binding) = self
            .repository
            .bindings(&context.user_id)?
            .into_iter()
            .find(|b| b.provider == provider)
        {
            self.pause_local(context, &mut binding, LocalLoginBindingStatus::Paused)?;
            self.repository.save(&context.user_id, &binding)?;
            crate::application::events::publish_account_command_event(
                &context.user_id,
                crate::domain::partner_llm_account::PartnerAccountChange {
                    account_key: Some(binding.account_key.clone()),
                    ..Default::default()
                },
            );
            self.wake.reconcile();
        }
        Ok(())
    }

    pub fn check_local(&self, context: &PartnerClientContext) -> PartnerClientResult<bool> {
        let _guard = self
            .serial
            .lock()
            .map_err(|_| failure(PartnerClientApiStatus::LocalLoginReadFailed))?;
        let mut needs_retry = false;
        for mut binding in self
            .repository
            .bindings(&context.user_id)?
            .into_iter()
            .filter(|b| b.enabled)
        {
            let previous = binding.clone();
            needs_retry |= self.inspect_local(context, &mut binding)?;
            self.repository.save(&context.user_id, &binding)?;
            if previous.status != binding.status
                || previous.enabled != binding.enabled
                || previous.upload_pending != binding.upload_pending
            {
                crate::application::events::publish_account_command_event(
                    &context.user_id,
                    crate::domain::partner_llm_account::PartnerAccountChange {
                        account_key: Some(binding.account_key.clone()),
                        ..Default::default()
                    },
                );
            }
        }
        self.wake.reconcile();
        Ok(needs_retry)
    }

    fn inspect_local(
        &self,
        context: &PartnerClientContext,
        binding: &mut LocalLoginBinding,
    ) -> PartnerClientResult<bool> {
        let previous_check = binding.last_checked_at;
        binding.last_checked_at = self.accounts.clock.now_unix();
        let store = self.accounts.local_accounts.load(context)?;
        let Some(current) = store.account(&binding.account_key)? else {
            binding.enabled = false;
            binding.status = LocalLoginBindingStatus::Paused;
            return Ok(false);
        };
        drop(store);
        if current.desired_intent == crate::domain::oauth_account::LocalAccountIntent::DeleteRequested
            || current.credential.refresh_owner
                != primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
        {
            binding.enabled = false;
            binding.status = LocalLoginBindingStatus::Paused;
            return Ok(false);
        }
        let snapshot = match self
            .reader
            .read(binding.provider, LocalLoginReadMode::Silent)
        {
            Ok(snapshot) => snapshot,
            Err(error) => {
                let status = LocalLoginBindingStatus::from_read_error(error);
                let permanent = matches!(
                    error,
                    LocalLoginReadError::NonOfficialProvider
                        | LocalLoginReadError::ApiKey
                        | LocalLoginReadError::Unsupported
                        | LocalLoginReadError::FingerprintUnavailable
                );
                let repeated = binding.status == status && binding.last_checked_at > previous_check;
                let temporary = matches!(
                    error,
                    LocalLoginReadError::Missing
                        | LocalLoginReadError::TokenMissing
                        | LocalLoginReadError::Invalid
                        | LocalLoginReadError::Unavailable
                        | LocalLoginReadError::AuthorizationRequired
                );
                if permanent || (repeated && !temporary) {
                    self.pause_local(context, binding, status)?;
                } else {
                    // Transiently missing or unreadable credentials (including during manual
                    // sign-out/sign-in) must keep sync consent enabled so renewal resumes.
                    binding.upload_pending = false;
                    if temporary {
                        binding.pending_stops.retain(|stop| {
                            stop.account_key != current.account_key
                                || Some(stop.credential_registration_id.as_str())
                                    != current.credential_registration_id.as_deref()
                                || stop.runtime_config_revision != current.runtime_config_revision
                                || stop.token_revision != current.token_revision
                        });
                    }
                    binding.status = status;
                }
                return Ok(!permanent
                    && !repeated
                    && binding.enabled
                    && !matches!(error, LocalLoginReadError::AuthorizationRequired));
            }
        };
        if !snapshot.matches_source(&binding.source_id) || snapshot.identity != binding.identity {
            self.pause_local(context, binding, LocalLoginBindingStatus::AccountChanged)?;
            return Ok(false);
        }
        binding.source_id = snapshot.source_id;
        if let Some(email) = snapshot
            .credential
            .email
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            binding.email = Some(email.to_string());
        }
        if snapshot
            .credential
            .access_token_expires_at_unix
            .unwrap_or(0)
            <= binding.last_checked_at
        {
            binding.upload_pending = false;
            binding.status = LocalLoginBindingStatus::Expired;
            return Ok(false);
        }
        if current.credential.access_token != snapshot.credential.access_token
            || current.credential.access_token_expires_at_unix
                != snapshot.credential.access_token_expires_at_unix
            || current.credential.local_installation != snapshot.credential.local_installation
            || current.credential.cpa_auth_json != snapshot.credential.cpa_auth_json
            || current.credential.web_session_cookie != snapshot.credential.web_session_cookie
            || current.credential.organization_id != snapshot.credential.organization_id
            || current.credential.organization_role != snapshot.credential.organization_role
        {
            let mut replacement = current.credential.clone();
            replacement.access_token = snapshot.credential.access_token;
            replacement.access_token_expires_at_unix =
                snapshot.credential.access_token_expires_at_unix;
            replacement.refresh_token = None;
            replacement.id_token = None;
            replacement.local_installation = snapshot.credential.local_installation;
            replacement.cpa_provider = snapshot.credential.cpa_provider;
            replacement.cpa_auth_json = snapshot.credential.cpa_auth_json;
            replacement.web_session_cookie = snapshot.credential.web_session_cookie;
            replacement.organization_id = snapshot.credential.organization_id;
            replacement.organization_role = snapshot.credential.organization_role;
            let mut store = self.accounts.local_accounts.load(context)?;
            store.upsert_from_request(
                &current.llm_provider_code,
                replacement,
                None,
                CredentialImportRecovery::Preserve,
                self.accounts.clock.now_unix(),
            )?;
            binding.upload_pending = true;
            binding.status = LocalLoginBindingStatus::Pending;
        } else if binding.status.is_transient_recovery_eligible() {
            binding.upload_pending = !current.deployment_accepted;
            binding.status = LocalLoginBindingStatus::Pending;
        }
        Ok(false)
    }

    fn pause_local(
        &self,
        _context: &PartnerClientContext,
        binding: &mut LocalLoginBinding,
        status: LocalLoginBindingStatus,
    ) -> PartnerClientResult<()> {
        binding.enabled = false;
        binding.upload_pending = false;
        binding.status = status;
        Ok(())
    }

    pub fn reconcile_remote(
        &self,
        context: &PartnerClientContext,
        observe_custody: bool,
    ) -> PartnerClientResult<()> {
        let candidates = self.repository.bindings(&context.user_id)?;
        let store = self.accounts.local_accounts.load(context)?;
        let mut needed = false;
        for binding in &candidates {
            needed |= !binding.pending_stops.is_empty()
                || binding.upload_pending
                || (binding.enabled
                    && (observe_custody
                        || (binding.status == LocalLoginBindingStatus::Pending
                            && store
                                .account(&binding.account_key)?
                                .is_some_and(|account| account.deployment_accepted))));
        }
        drop(store);
        if !needed {
            return Ok(());
        }
        // Network work never holds the local inspection lock.
        let inventory = self.accounts.relay.lifecycle_inventory(context)?;
        let actionable_commands = self
            .accounts
            .coordinator
            .list_actionable(context)
            .unwrap_or_default();
        for candidate in candidates {
            let (mut binding, current) = {
                let _guard = self
                    .serial
                    .lock()
                    .map_err(|_| failure(PartnerClientApiStatus::LocalLoginReadFailed))?;
                let Some(binding) = self
                    .repository
                    .bindings(&context.user_id)?
                    .into_iter()
                    .find(|binding| {
                        binding.provider == candidate.provider
                            && binding.source_id == candidate.source_id
                            && binding.identity == candidate.identity
                            && binding.account_key == candidate.account_key
                    })
                else {
                    continue;
                };
                let current = self
                    .accounts
                    .local_accounts
                    .load(context)?
                    .account(&binding.account_key)?;
                (binding, current)
            };
            for stop in binding.pending_stops.clone() {
                let remote = inventory.accounts.iter().find(|remote| {
                    remote.credential_registration_id == stop.credential_registration_id
                });
                let owned = remote.is_some_and(|remote| {
                    remote
                        .partner_instance_id
                        .eq_ignore_ascii_case(&context.client_instance_id)
                        && remote.refresh_owner
                            == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
                        && remote.runtime_config_revision <= stop.runtime_config_revision
                        && remote.token_revision <= stop.token_revision
                });
                if owned {
                    self.accounts.coordinator.enqueue_account_configuration(
                        context,
                        remote.expect("owned registration is present in the inventory"),
                        PartnerLlmAccountConfigurationUpdate {
                            credential_registration_id: stop.credential_registration_id.clone(),
                            account_purpose: None,
                            routing_enabled: Some(false),
                            public_route_enabled: None,
                            account_display_name: None,
                            private_space_ids: None,
                        },
                    )?;
                }
                let _guard = self
                    .serial
                    .lock()
                    .map_err(|_| failure(PartnerClientApiStatus::LocalLoginReadFailed))?;
                if let Some(mut latest) = self
                    .repository
                    .bindings(&context.user_id)?
                    .into_iter()
                    .find(|b| b.provider == binding.provider)
                {
                    latest.pending_stops.retain(|pending| pending != &stop);
                    self.repository.save(&context.user_id, &latest)?;
                    crate::application::events::publish_account_command_event(
                        &context.user_id,
                        crate::domain::partner_llm_account::PartnerAccountChange {
                            account_key: Some(latest.account_key.clone()),
                            ..Default::default()
                        },
                    );
                }
            }
            let Some(current) = current else {
                continue;
            };
            let remote = inventory.accounts.iter().find(|remote| {
                current.credential_registration_id.as_deref()
                    == Some(remote.credential_registration_id.as_str())
            });
            let remote_email = remote
                .and_then(|remote| remote.account_email.as_deref())
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned);
            let taken_over = remote.is_some_and(|remote| {
                !remote
                    .partner_instance_id
                    .eq_ignore_ascii_case(&context.client_instance_id)
                    || remote.refresh_owner
                        != primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
            });
            // Custody confirmation includes the exact configuration and Worker incarnation.
            // It confirms deployment, never upstream authorization of this token.
            let confirmed = remote.is_some_and(|remote| {
                remote.runtime_config_revision == current.runtime_config_revision
                    && remote.runtime_config_revision_id == current.runtime_config_revision_id
                    && remote.token_revision == current.token_revision
                    && current.active_binding_id.is_some()
                    && remote.active_binding_id == current.active_binding_id
                    && current.attested_worker_generation.is_some()
                    && remote.attested_worker_generation == current.attested_worker_generation
                    && remote.binding_status == Some(crate::domain::partner_llm_account::PartnerCredentialBindingStatus::Loaded)
            });
            let refresh_required = binding.enabled && !taken_over
                && current.account_purpose == primerouter_core::account::AccountPurpose::Standard
                && current.credential.refresh_owner == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
                && remote.is_some_and(|remote| remote.owner_user_id == context.user_id
                    && remote.runtime_config_revision == current.runtime_config_revision
                    && remote.runtime_config_revision_id == current.runtime_config_revision_id
                    && remote.token_revision == current.token_revision
                    && remote.status_snapshot.current_problems.iter().any(|problem| {
                        matches!(
                            problem.biz_code,
                            Some(crate::domain::error_codes::ATTESTED_WORKER_UPSTREAM_ACCESS_TOKEN_REFRESH_REQUIRED)
                                | Some(crate::domain::error_codes::ATTESTED_WORKER_CREDENTIAL_REFRESH_REQUIRED)
                        )
                    }));
            let active_provision = actionable_commands.iter().find(|command| {
                command.command_type == crate::domain::account_command::AccountCommandType::EnsureDeployed
                    && command.account_key.as_deref() == Some(binding.account_key.as_str())
                    && command.runtime_config_revision == Some(current.runtime_config_revision)
                    && command.runtime_config_revision_id.as_deref()
                        == Some(current.runtime_config_revision_id.as_str())
                    && command.token_revision == Some(current.token_revision)
            });
            let mut should_enqueue = binding.upload_pending;
            let retry_failed = binding.upload_pending;
            if !should_enqueue
                && binding.enabled
                && !taken_over
                && !confirmed
                && binding.status == LocalLoginBindingStatus::Pending
                && current.access_token_expires_at_unix > self.accounts.clock.now_unix()
            {
                match active_provision.map(|command| command.phase) {
                    Some(crate::domain::account_command::AccountCommandPhase::Terminal) => {
                        binding.status = LocalLoginBindingStatus::UploadFailed;
                    }
                    Some(_) => {}
                    None => {
                        // A superseded or dropped enqueue for this unconfirmed revision must re-enqueue.
                        should_enqueue = true;
                    }
                }
            }
            if binding.enabled
                && should_enqueue
                && !taken_over
                && !confirmed
                && matches!(
                    binding.status,
                    LocalLoginBindingStatus::Pending | LocalLoginBindingStatus::UploadFailed
                )
            {
                // The same lifecycle lock covers deletion's pause/detach transaction.
                // An old inventory observation cannot reactivate a paused or replaced account.
                let _guard = self
                    .serial
                    .lock()
                    .map_err(|_| failure(PartnerClientApiStatus::LocalLoginReadFailed))?;
                let enabled =
                    self.repository
                        .bindings(&context.user_id)?
                        .into_iter()
                        .any(|latest| {
                            latest.provider == binding.provider
                                && latest.account_key == binding.account_key
                                && latest.source_id == binding.source_id
                                && latest.identity == binding.identity
                                && latest.enabled
                                && (latest.upload_pending
                                    || latest.status == LocalLoginBindingStatus::Pending)
                        });
                let unchanged = self
                    .accounts
                    .local_accounts
                    .load(context)?
                    .account(&binding.account_key)?
                    .is_some_and(|latest| {
                        latest.local_account_id == current.local_account_id
                            && latest.runtime_config_revision_id
                                == current.runtime_config_revision_id
                            && latest.token_revision == current.token_revision
                            && latest.secret_fingerprint == current.secret_fingerprint
                            && latest.desired_intent
                                != crate::domain::oauth_account::LocalAccountIntent::DeleteRequested
                    });
                if !enabled || !unchanged {
                    continue;
                }
                // A Relay credential newer than our local copy is not an upload target.
                if remote.is_some_and(|remote| {
                    remote.token_revision > current.token_revision
                        || (remote.token_revision == current.token_revision
                            && (remote.runtime_config_revision > current.runtime_config_revision
                                || (remote.runtime_config_revision
                                    == current.runtime_config_revision
                                    && remote.runtime_config_revision_id
                                        != current.runtime_config_revision_id)))
                }) {
                    continue;
                }
                let result = self
                    .accounts
                    .coordinator
                    .enqueue_provision(
                        context,
                        &binding.account_key,
                        None,
                        false,
                        retry_failed,
                        false,
                    )
                    .map(|_| ());
                if let Err(error) = result {
                    if error.status() == PartnerClientApiStatus::LocalLoginExpired {
                        binding.upload_pending = false;
                        binding.status = LocalLoginBindingStatus::Expired;
                    } else {
                        binding.status = LocalLoginReadError::from_client_error(&error).map_or(
                            LocalLoginBindingStatus::UploadFailed,
                            LocalLoginBindingStatus::from_read_error,
                        );
                    }
                } else {
                    binding.upload_pending = false;
                }
            }
            let _guard = self
                .serial
                .lock()
                .map_err(|_| failure(PartnerClientApiStatus::LocalLoginReadFailed))?;
            if let Some(mut latest) = self
                .repository
                .bindings(&context.user_id)?
                .into_iter()
                .find(|b| {
                    b.provider == binding.provider
                        && b.account_key == binding.account_key
                        && b.source_id == binding.source_id
                        && b.identity == binding.identity
                })
                && latest.enabled
            {
                let previous_status = latest.status;
                let previous_enabled = latest.enabled;
                let previous_email = latest.email.clone();
                if let Some(email) = remote_email {
                    latest.email = Some(email);
                }
                let unchanged = self
                    .accounts
                    .local_accounts
                    .load(context)?
                    .account(&latest.account_key)?
                    .is_some_and(|account| {
                        account.secret_fingerprint == current.secret_fingerprint
                            && account.runtime_config_revision_id
                                == current.runtime_config_revision_id
                    });
                if taken_over {
                    latest.enabled = false;
                    latest.upload_pending = false;
                    latest.status = LocalLoginBindingStatus::TakenOver;
                } else if unchanged && latest.status.is_reconcilable() {
                    if current.access_token_expires_at_unix <= self.accounts.clock.now_unix() {
                        latest.upload_pending = false;
                        latest.status = LocalLoginBindingStatus::Expired;
                    } else {
                        latest.upload_pending = if confirmed {
                            false
                        } else {
                            binding.upload_pending
                        };
                        latest.status = if confirmed {
                            LocalLoginBindingStatus::Synced
                        } else {
                            binding.status
                        };
                    }
                }
                self.repository.save(&context.user_id, &latest)?;
                if previous_status != latest.status
                    || previous_enabled != latest.enabled
                    || previous_email != latest.email
                {
                    crate::application::events::publish_account_command_event(
                        &context.user_id,
                        crate::domain::partner_llm_account::PartnerAccountChange {
                            account_key: Some(latest.account_key.clone()),
                            ..Default::default()
                        },
                    );
                }
            }
            drop(_guard);
            if refresh_required
                && let Err(error) = self.recover_rejected_login(context, binding.provider, &current)
            {
                tracing::warn!(
                    provider = ?binding.provider,
                    %error,
                    "Local login rejected-token recovery failed"
                );
            }
        }
        Ok(())
    }
}

fn failure(status: PartnerClientApiStatus) -> PartnerClientError {
    PartnerClientError::new(status, "Local login sync operation could not be completed")
}
