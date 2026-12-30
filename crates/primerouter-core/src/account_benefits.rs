use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AccountResetOutcome {
    Reset,
    AlreadyUsed,
    NotAvailable,
    Unconfirmed,
    Ineligible,
    NotLimited,
    Cooldown,
}

impl AccountResetOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reset => "RESET",
            Self::AlreadyUsed => "ALREADY_USED",
            Self::NotAvailable => "NOT_AVAILABLE",
            Self::Unconfirmed => "UNCONFIRMED",
            Self::Ineligible => "INELIGIBLE",
            Self::NotLimited => "NOT_LIMITED",
            Self::Cooldown => "COOLDOWN",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "RESET" => Some(Self::Reset),
            "ALREADY_USED" => Some(Self::AlreadyUsed),
            "NOT_AVAILABLE" => Some(Self::NotAvailable),
            "UNCONFIRMED" => Some(Self::Unconfirmed),
            "INELIGIBLE" => Some(Self::Ineligible),
            "NOT_LIMITED" => Some(Self::NotLimited),
            "COOLDOWN" => Some(Self::Cooldown),
            _ => None,
        }
    }

    pub const fn should_refresh_quota(self) -> bool {
        matches!(self, Self::Reset | Self::AlreadyUsed)
    }
}

impl fmt::Display for AccountResetOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AccountBenefits {
    pub provider: String,
    pub fetched_at_unix: u64,
    pub remaining_resets: Option<u32>,
    pub available_resets: Option<u32>,
    pub can_reset: bool,
    pub reset_cards: Vec<ResetCard>,
    pub cooldown_until: Option<String>,
    pub credits: Option<AccountCredits>,
    pub query_incomplete: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResetCard {
    pub label: String,
    pub remaining: u32,
    pub expires_at: Option<String>,
    pub available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AccountCredits {
    pub has_credits: bool,
    pub unlimited: bool,
    pub balance: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AccountResetResult {
    pub operation_id: String,
    pub outcome: AccountResetOutcome,
    pub benefits: Option<AccountBenefits>,
    pub quota_refreshed: bool,
    pub replayed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AccountResetLookup {
    pub result: Option<AccountResetResult>,
}
