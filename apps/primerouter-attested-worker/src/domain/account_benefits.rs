use primerouter_core::account_benefits::AccountBenefits;

/// Public benefit observation returned by the request-bound compatibility module.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BenefitQuery {
    pub(crate) benefits: AccountBenefits,
    pub(crate) credit_id: Option<String>,
}
