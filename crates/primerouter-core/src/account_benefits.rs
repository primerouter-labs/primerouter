use serde::{Deserialize, Serialize};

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
    pub outcome: String,
    pub benefits: Option<AccountBenefits>,
    pub quota_refreshed: bool,
    pub replayed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AccountResetLookup {
    pub result: Option<AccountResetResult>,
}
