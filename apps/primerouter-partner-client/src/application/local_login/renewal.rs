use super::LocalLoginUseCases;
use crate::domain::{
    error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult},
    local_login::{
        LocalLoginProvider, LocalLoginReadMode, LocalLoginRenewalStatus, LocalLoginRenewalTarget,
        LocalLoginRenewalView,
    },
};
use std::collections::HashMap;

const RENEWAL_WINDOW_SECONDS: u64 = 300;

#[derive(Default)]
pub(crate) struct RenewalRegistry {
    entries: HashMap<(String, LocalLoginProvider), RenewalEntry>,
}

struct RenewalEntry {
    source_id: String,
    identity: String,
    expiry: u64,
    access_token: String,
    rejected: bool,
    running: bool,
    view: LocalLoginRenewalView,
}

struct RunningGuard<'a> {
    renewals: &'a std::sync::Mutex<RenewalRegistry>,
    key: (String, LocalLoginProvider),
    armed: bool,
}

impl Drop for RunningGuard<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let mut registry = self
            .renewals
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = registry.entries.get_mut(&self.key) {
            entry.running = false;
        }
    }
}

impl LocalLoginUseCases {
    pub(crate) fn renewal_view(
        &self,
        user_id: &str,
        provider: LocalLoginProvider,
        target: Option<(&str, &str)>,
    ) -> LocalLoginRenewalView {
        let Some((source_id, identity)) = target else {
            return LocalLoginRenewalView::default();
        };
        let registry = self
            .renewals
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        registry
            .entries
            .iter()
            .find(|((owner, entry_provider), _)| owner == user_id && *entry_provider == provider)
            .map(|(_, entry)| entry)
            .filter(|entry| entry.source_id == source_id && entry.identity == identity)
            .map(|entry| entry.view.clone())
            .unwrap_or_default()
    }

    pub fn renew_expiring(
        &self,
        context: &crate::domain::partner_context::PartnerClientContext,
    ) -> PartnerClientResult<()> {
        for binding in self
            .repository
            .bindings(&context.user_id)?
            .into_iter()
            .filter(|binding| binding.enabled && binding.provider.supports_cli_renewal())
        {
            let account = self
                .accounts
                .local_accounts
                .load(context)?
                .account(&binding.account_key)?;
            let Some(account) = account else { continue };
            if account.account_purpose != primerouter_core::account::AccountPurpose::Standard
                || account.credential.refresh_owner
                    != primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
                || account.desired_intent
                    == crate::domain::oauth_account::LocalAccountIntent::DeleteRequested
                || account
                    .credential
                    .access_token_expires_at_unix
                    .is_none_or(|expiry| {
                        expiry
                            > self
                                .accounts
                                .clock
                                .now_unix()
                                .saturating_add(RENEWAL_WINDOW_SECONDS)
                    })
            {
                continue;
            }
            if let Err(error) = self.renew_login(context, binding.provider, false) {
                tracing::warn!(
                    provider = binding.provider.key(),
                    error_code = error.error_code(),
                    biz_code = error.biz_code(),
                    diagnostic = %error,
                    "Automatic official local login renewal did not complete"
                );
            }
        }
        Ok(())
    }

    pub fn renew_login(
        &self,
        context: &crate::domain::partner_context::PartnerClientContext,
        provider: LocalLoginProvider,
        manual: bool,
    ) -> PartnerClientResult<LocalLoginRenewalView> {
        self.renew_login_for_token(context, provider, manual, None)
    }

    pub(crate) fn recover_rejected_login(
        &self,
        context: &crate::domain::partner_context::PartnerClientContext,
        provider: LocalLoginProvider,
        rejected: &crate::domain::oauth_account::StoredOAuthAccount,
    ) -> PartnerClientResult<()> {
        // Adopt an already-rotated official credential before starting the CLI.
        self.check_local(context)?;
        if !provider.supports_cli_renewal() {
            return Ok(());
        }
        let Some(current) = self
            .accounts
            .local_accounts
            .load(context)?
            .account(&rejected.account_key)?
        else {
            return Ok(());
        };
        if current.credential_registration_id != rejected.credential_registration_id
            || current.runtime_config_revision_id != rejected.runtime_config_revision_id
            || current.token_revision != rejected.token_revision
            || current.secret_fingerprint != rejected.secret_fingerprint
            || current.desired_intent
                == crate::domain::oauth_account::LocalAccountIntent::DeleteRequested
        {
            return Ok(());
        }
        self.renew_login_for_token(
            context,
            provider,
            false,
            Some(&rejected.credential.access_token),
        )
        .map(|_| ())
    }

    fn renew_login_for_token(
        &self,
        context: &crate::domain::partner_context::PartnerClientContext,
        provider: LocalLoginProvider,
        manual: bool,
        rejected_token: Option<&str>,
    ) -> PartnerClientResult<LocalLoginRenewalView> {
        if !provider.supports_cli_renewal() {
            return Err(error(PartnerClientApiStatus::LocalLoginCliUnavailable));
        }
        let (target, renewal_account_key, has_enabled_binding) = {
            let _guard = self
                .serial
                .lock()
                .map_err(|_| error(PartnerClientApiStatus::LocalLoginReadFailed))?;
            let existing_binding = self
                .repository
                .bindings(&context.user_id)?
                .into_iter()
                .find(|binding| binding.provider == provider);
            let enabled_binding = existing_binding
                .as_ref()
                .filter(|binding| binding.enabled)
                .cloned();
            if let Some(binding) = enabled_binding {
                let account = self
                    .accounts
                    .local_accounts
                    .load(context)?
                    .account(&binding.account_key)?
                    .ok_or_else(|| error(PartnerClientApiStatus::LocalLoginRenewalInactive))?;
                if account.account_purpose != primerouter_core::account::AccountPurpose::Standard {
                    return Err(error(PartnerClientApiStatus::LocalLoginPurposeUnsupported));
                }
                let snapshot = self
                    .reader
                    .read(
                        provider,
                        if manual {
                            LocalLoginReadMode::Interactive
                        } else {
                            LocalLoginReadMode::Silent
                        },
                    )
                    .map_err(|error| error.into_client_error())?;
                if !snapshot.matches_source(&binding.source_id)
                    || snapshot.identity != binding.identity
                {
                    return Err(error(PartnerClientApiStatus::LocalLoginChanged));
                }
                if rejected_token.is_some_and(|token| token != snapshot.credential.access_token) {
                    return Err(error(PartnerClientApiStatus::LocalLoginRenewalUnchanged));
                }
                (
                    LocalLoginRenewalTarget {
                        provider,
                        source_id: snapshot.source_id,
                        identity: snapshot.identity,
                        expires_at: snapshot
                            .credential
                            .access_token_expires_at_unix
                            .ok_or_else(|| error(PartnerClientApiStatus::LocalLoginInvalid))?,
                        access_token: snapshot.credential.access_token,
                        rejected: rejected_token.is_some(),
                    },
                    Some(binding.account_key),
                    true,
                )
            } else if manual {
                let snapshot = self
                    .reader
                    .read(provider, LocalLoginReadMode::Interactive)
                    .map_err(|error| error.into_client_error())?;
                let matched_account_key = if let Some(binding) = existing_binding.filter(|b| {
                    snapshot.matches_source(&b.source_id) && snapshot.identity == b.identity
                }) {
                    if let Some(account) = self
                        .accounts
                        .local_accounts
                        .load(context)?
                        .account(&binding.account_key)?
                        && account.account_purpose
                            != primerouter_core::account::AccountPurpose::Standard
                    {
                        return Err(error(PartnerClientApiStatus::LocalLoginPurposeUnsupported));
                    }
                    Some(binding.account_key)
                } else {
                    None
                };
                (
                    LocalLoginRenewalTarget {
                        provider,
                        source_id: snapshot.source_id,
                        identity: snapshot.identity,
                        expires_at: snapshot
                            .credential
                            .access_token_expires_at_unix
                            .ok_or_else(|| error(PartnerClientApiStatus::LocalLoginInvalid))?,
                        access_token: snapshot.credential.access_token,
                        rejected: false,
                    },
                    matched_account_key,
                    false,
                )
            } else {
                return Err(error(PartnerClientApiStatus::LocalLoginRenewalInactive));
            }
        };
        let now = self.accounts.clock.now_unix();
        let entry_key = (context.user_id.clone(), provider);
        {
            let mut registry = self
                .renewals
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let entry = registry
                .entries
                .entry(entry_key.clone())
                .or_insert_with(|| RenewalEntry {
                    source_id: target.source_id.clone(),
                    identity: target.identity.clone(),
                    expiry: target.expires_at,
                    access_token: target.access_token.clone(),
                    rejected: target.rejected,
                    running: false,
                    view: LocalLoginRenewalView::default(),
                });
            if entry.running {
                return Ok(entry.view.clone());
            }
            if entry.source_id != target.source_id
                || entry.identity != target.identity
                || entry.expiry != target.expires_at
                || entry.access_token != target.access_token
            {
                entry.source_id = target.source_id.clone();
                entry.identity = target.identity.clone();
                entry.expiry = target.expires_at;
                entry.access_token = target.access_token.clone();
                entry.rejected = target.rejected;
                entry.view = LocalLoginRenewalView::default();
            } else if target.rejected && !entry.rejected {
                entry.rejected = true;
                entry.view.next_attempt_at = None;
            }
            if !manual && entry.view.next_attempt_at.is_some_and(|at| at > now) {
                return Ok(entry.view.clone());
            }
            entry.running = true;
            entry.view = LocalLoginRenewalView {
                status: LocalLoginRenewalStatus::Running,
                attempted_at: Some(now),
                next_attempt_at: None,
                error_biz_code: None,
            };
        }
        let mut running_guard = RunningGuard {
            renewals: &self.renewals,
            key: entry_key.clone(),
            armed: true,
        };
        if let Some(account_key) = renewal_account_key.as_ref() {
            crate::application::events::publish_account_command_event(
                &context.user_id,
                crate::domain::partner_llm_account::PartnerAccountChange {
                    account_key: Some(account_key.clone()),
                    ..Default::default()
                },
            );
        }
        let result = match self.renewer.renew(&target) {
            Ok(()) => self.check_local(context).map(|_| ()),
            Err(error) => {
                // Reconcile local expiry/status immediately without masking the renewal error.
                let _ = self.check_local(context);
                Err(error)
            }
        };
        // Reconcile through the existing source/account checks, including disconnects during renewal.
        let finished = self.accounts.clock.now_unix();
        let mut registry = self
            .renewals
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = registry
            .entries
            .get_mut(&entry_key)
            .ok_or_else(|| error(PartnerClientApiStatus::LocalLoginReadFailed))?;
        entry.running = false;
        running_guard.armed = false;
        let unchanged = result.as_ref().err().is_some_and(|error| {
            error.status() == PartnerClientApiStatus::LocalLoginRenewalUnchanged
        });
        let retry_delay = if target.expires_at > finished {
            target.expires_at.saturating_sub(finished).clamp(60, 300)
        } else {
            300
        };
        entry.view = LocalLoginRenewalView {
            status: if result.is_ok() {
                LocalLoginRenewalStatus::Renewed
            } else if unchanged {
                LocalLoginRenewalStatus::Waiting
            } else {
                LocalLoginRenewalStatus::Failed
            },
            attempted_at: Some(now),
            next_attempt_at: (has_enabled_binding && result.is_err())
                .then(|| finished.saturating_add(retry_delay)),
            error_biz_code: result.as_ref().err().map(|error| error.biz_code()),
        };
        let view = entry.view.clone();
        drop(registry);
        if let Some(account_key) = renewal_account_key.as_ref() {
            crate::application::events::publish_account_command_event(
                &context.user_id,
                crate::domain::partner_llm_account::PartnerAccountChange {
                    account_key: Some(account_key.clone()),
                    ..Default::default()
                },
            );
        }
        result.map(|_| view)
    }
}

fn error(status: PartnerClientApiStatus) -> PartnerClientError {
    PartnerClientError::new(status, "Official CLI local login renewal failed")
}
