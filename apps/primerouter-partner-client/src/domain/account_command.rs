use primerouter_core::account::AccountPurpose;
use primerouter_operations::OperationHistory;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum PartnerOperationKind {
    AccountCommand,
    AccountDeletion,
}

impl PartnerOperationKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::AccountCommand => "ACCOUNT_COMMAND",
            Self::AccountDeletion => "ACCOUNT_DELETION",
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum PartnerOperationPhase {
    Execute,
    Reject,
}

impl PartnerOperationPhase {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Execute => "EXECUTE",
            Self::Reject => "REJECT",
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum ProvisioningPhase {
    Dispatch,
    ValidateLocal,
    PrepareRegistration,
    E2eeSession,
    SealCredential,
    ForwardAndVerify,
    CommitLocalAcceptance,
}

impl ProvisioningPhase {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Dispatch => "DISPATCH",
            Self::ValidateLocal => "VALIDATE_LOCAL",
            Self::PrepareRegistration => "PREPARE_REGISTRATION",
            Self::E2eeSession => "E2EE_SESSION",
            Self::SealCredential => "SEAL_CREDENTIAL",
            Self::ForwardAndVerify => "FORWARD_AND_VERIFY",
            Self::CommitLocalAcceptance => "COMMIT_LOCAL_ACCEPTANCE",
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AccountCommandType {
    EnsureDeployed,
    DeleteAccount,
    SyncConfiguration,
    TeeRollout,
}

impl AccountCommandType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EnsureDeployed => "ENSURE_DEPLOYED",
            Self::DeleteAccount => "DELETE_ACCOUNT",
            Self::SyncConfiguration => "SYNC_CONFIGURATION",
            Self::TeeRollout => "TEE_ROLLOUT",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "ENSURE_DEPLOYED" => Some(Self::EnsureDeployed),
            "DELETE_ACCOUNT" => Some(Self::DeleteAccount),
            "SYNC_CONFIGURATION" => Some(Self::SyncConfiguration),
            "TEE_ROLLOUT" => Some(Self::TeeRollout),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccountCommandPhase {
    Queued,
    Running,
    Waiting,
    Succeeded,
    Superseded,
    Cancelled,
    Terminal,
}

impl AccountCommandPhase {
    pub(crate) fn database_value(self) -> &'static str {
        match self {
            Self::Queued => "QUEUED",
            Self::Running => "RUNNING",
            Self::Waiting => "WAITING",
            Self::Succeeded => "SUCCEEDED",
            Self::Superseded => "SUPERSEDED",
            Self::Cancelled => "CANCELLED",
            Self::Terminal => "TERMINAL",
        }
    }

    pub(crate) fn from_database(value: &str) -> Option<Self> {
        match value {
            "QUEUED" => Some(Self::Queued),
            "RUNNING" => Some(Self::Running),
            "WAITING" => Some(Self::Waiting),
            "SUCCEEDED" => Some(Self::Succeeded),
            "SUPERSEDED" => Some(Self::Superseded),
            "CANCELLED" => Some(Self::Cancelled),
            "TERMINAL" => Some(Self::Terminal),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccountRecovery {
    None,
    Timer,
    WorkerOnline,
    RuntimeSession,
    RelayReconciliation,
    PolicyChange,
    PartnerAuthentication,
    Reauthorize,
    ReplaceCredential,
    ClientUpdate,
    OperatorIntervention,
}

impl AccountRecovery {
    pub(crate) fn database_value(self) -> &'static str {
        match self {
            Self::None => "NONE",
            Self::Timer => "TIMER",
            Self::WorkerOnline => "WORKER_ONLINE",
            Self::RuntimeSession => "RUNTIME_SESSION",
            Self::RelayReconciliation => "RELAY_RECONCILIATION",
            Self::PolicyChange => "POLICY_CHANGE",
            Self::PartnerAuthentication => "PARTNER_AUTHENTICATION",
            Self::Reauthorize => "REAUTHORIZE",
            Self::ReplaceCredential => "REPLACE_CREDENTIAL",
            Self::ClientUpdate => "CLIENT_UPDATE",
            Self::OperatorIntervention => "OPERATOR_INTERVENTION",
        }
    }

    pub(crate) fn from_database(value: &str) -> Option<Self> {
        match value {
            "NONE" => Some(Self::None),
            "TIMER" => Some(Self::Timer),
            "WORKER_ONLINE" => Some(Self::WorkerOnline),
            "RUNTIME_SESSION" => Some(Self::RuntimeSession),
            "RELAY_RECONCILIATION" => Some(Self::RelayReconciliation),
            "POLICY_CHANGE" => Some(Self::PolicyChange),
            "PARTNER_AUTHENTICATION" => Some(Self::PartnerAuthentication),
            "REAUTHORIZE" => Some(Self::Reauthorize),
            "REPLACE_CREDENTIAL" => Some(Self::ReplaceCredential),
            "CLIENT_UPDATE" => Some(Self::ClientUpdate),
            "OPERATOR_INTERVENTION" => Some(Self::OperatorIntervention),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum AccountCommandAttemptOutcome {
    Running,
    Succeeded,
    LeaseExpired,
    Waiting,
    Terminal,
    Superseded,
    Cancelled,
}

impl AccountCommandAttemptOutcome {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "RUNNING" => Some(Self::Running),
            "SUCCEEDED" => Some(Self::Succeeded),
            "LEASE_EXPIRED" => Some(Self::LeaseExpired),
            "WAITING" => Some(Self::Waiting),
            "TERMINAL" => Some(Self::Terminal),
            "SUPERSEDED" => Some(Self::Superseded),
            "CANCELLED" => Some(Self::Cancelled),
            _ => None,
        }
    }

    pub(crate) const fn is_failure(self) -> bool {
        matches!(self, Self::Waiting | Self::Terminal | Self::LeaseExpired)
    }

    pub(crate) const fn into_operation_outcome(self) -> primerouter_operations::Outcome {
        match self {
            Self::Running => primerouter_operations::Outcome::Running,
            Self::Succeeded => primerouter_operations::Outcome::Succeeded,
            Self::LeaseExpired => primerouter_operations::Outcome::Interrupted,
            Self::Waiting | Self::Terminal => primerouter_operations::Outcome::Failed,
            Self::Superseded | Self::Cancelled => primerouter_operations::Outcome::Superseded,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub(crate) struct AccountConfigurationFields {
    pub routing: bool,
    pub public_route: bool,
    pub profile: bool,
    pub private_spaces: bool,
}

impl AccountConfigurationFields {
    // Persisted commands without a field selection represent the complete configuration.
    pub(crate) fn all() -> Self {
        Self {
            routing: true,
            public_route: true,
            profile: true,
            private_spaces: true,
        }
    }

    pub(crate) fn include(&mut self, other: Self) {
        self.routing |= other.routing;
        self.public_route |= other.public_route;
        self.profile |= other.profile;
        self.private_spaces |= other.private_spaces;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountRoutingResult {
    pub routing_policy_enabled: bool,
    pub public_route_enabled: bool,
    pub routing_minimum_online_seconds: u64,
    pub routing_disable_allowed_at: Option<String>,
    pub routing_effective: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum AccountCommandPayload {
    EnsureDeployed {
        #[serde(default)]
        refresh_token: bool,
        local_account_id: String,
        purpose_transition: bool,
        expected_runtime_config_revision_id: String,
        expected_runtime_config_revision: u64,
        expected_token_revision: u64,
        expected_secret_fingerprint: String,
        expected_auth_mode: String,
        #[serde(default)]
        target_worker_name: Option<String>,
    },
    DeleteAccount {
        local_account_id: Option<String>,
        credential_registration_id: String,
        account_purpose: AccountPurpose,
        expected_runtime_config_revision_id: Option<String>,
        expected_runtime_config_revision: Option<u64>,
        expected_token_revision: Option<u64>,
        expected_secret_fingerprint: Option<String>,
    },
    SyncConfiguration {
        credential_registration_id: String,
        account_purpose: AccountPurpose,
        desired_revision: u64,
        #[serde(default = "AccountConfigurationFields::all")]
        fields: AccountConfigurationFields,
        #[serde(default)]
        routing_result: Option<AccountRoutingResult>,
    },
    TeeRollout {
        local_account_id: String,
        rollout_id: String,
        placement_id: String,
        credential_registration_id: String,
        expected_runtime_config_revision_id: String,
        expected_runtime_config_revision: u64,
        expected_token_revision: u64,
        expected_secret_fingerprint: String,
        expected_auth_mode: String,
        #[serde(default)]
        target_attested_worker_id: Option<String>,
        #[serde(default)]
        target_worker_generation: Option<u64>,
    },
}

impl AccountCommandPayload {
    pub(crate) fn command_type(&self) -> AccountCommandType {
        match self {
            Self::EnsureDeployed { .. } => AccountCommandType::EnsureDeployed,
            Self::DeleteAccount { .. } => AccountCommandType::DeleteAccount,
            Self::SyncConfiguration { .. } => AccountCommandType::SyncConfiguration,
            Self::TeeRollout { .. } => AccountCommandType::TeeRollout,
        }
    }

    pub(crate) fn priority(&self) -> u32 {
        match self {
            Self::DeleteAccount { .. } => 0,
            Self::EnsureDeployed { .. } => 30,
            Self::TeeRollout { .. } => 35,
            Self::SyncConfiguration { .. } => 10,
        }
    }

    pub(crate) fn account_purpose(&self) -> Option<AccountPurpose> {
        match self {
            Self::DeleteAccount {
                account_purpose, ..
            }
            | Self::SyncConfiguration {
                account_purpose, ..
            } => Some(*account_purpose),
            _ => None,
        }
    }

    pub(crate) fn local_account_id(&self) -> Option<&str> {
        match self {
            Self::EnsureDeployed {
                local_account_id, ..
            }
            | Self::TeeRollout {
                local_account_id, ..
            } => Some(local_account_id),
            Self::DeleteAccount {
                local_account_id, ..
            } => local_account_id.as_deref(),
            Self::SyncConfiguration { .. } => None,
        }
    }

    pub(crate) fn credential_registration_id(&self) -> Option<&str> {
        match self {
            Self::DeleteAccount {
                credential_registration_id,
                ..
            }
            | Self::SyncConfiguration {
                credential_registration_id,
                ..
            }
            | Self::TeeRollout {
                credential_registration_id,
                ..
            } => Some(credential_registration_id),
            Self::EnsureDeployed { .. } => None,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct AccountCommand {
    pub command_id: String,
    pub command_type: AccountCommandType,
    pub aggregate_key: String,
    pub account_key: Option<String>,
    pub credential_registration_id: Option<String>,
    pub runtime_config_revision: Option<u64>,
    pub runtime_config_revision_id: Option<String>,
    pub token_revision: Option<u64>,
    pub target_worker_name: Option<String>,
    pub payload: AccountCommandPayload,
    pub phase: AccountCommandPhase,
    pub recovery: AccountRecovery,
    pub attempt_count: u32,
    pub next_attempt_at: Option<u64>,
    pub claim_id: Option<String>,
    pub operation_history: OperationHistory,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountCommandView {
    pub command_id: String,
    pub command_type: AccountCommandType,
    pub target_worker_name: Option<String>,
    pub account_key: Option<String>,
    pub credential_registration_id: Option<String>,
    pub runtime_config_revision: Option<u64>,
    pub runtime_config_revision_id: Option<String>,
    pub token_revision: Option<u64>,
    pub phase: AccountCommandPhase,
    pub recovery: AccountRecovery,
    pub attempt_count: u32,
    pub next_attempt_at: Option<u64>,
    pub operation_history: OperationHistory,
    pub routing_result: Option<AccountRoutingResult>,
    pub created_at: u64,
    pub updated_at: u64,
}

impl From<&AccountCommand> for AccountCommandView {
    fn from(command: &AccountCommand) -> Self {
        Self {
            command_id: command.command_id.clone(),
            command_type: command.command_type,
            target_worker_name: command.target_worker_name.clone(),
            account_key: command.account_key.clone(),
            credential_registration_id: command.credential_registration_id.clone(),
            runtime_config_revision: command.runtime_config_revision,
            runtime_config_revision_id: command.runtime_config_revision_id.clone(),
            token_revision: command.token_revision,
            phase: command.phase,
            recovery: command.recovery,
            attempt_count: command.attempt_count,
            next_attempt_at: command.next_attempt_at,
            operation_history: command.operation_history.clone(),
            routing_result: match &command.payload {
                AccountCommandPayload::SyncConfiguration { routing_result, .. } => {
                    routing_result.clone()
                }
                _ => None,
            },
            created_at: command.created_at,
            updated_at: command.updated_at,
        }
    }
}
