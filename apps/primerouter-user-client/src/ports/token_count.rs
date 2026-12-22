use crate::domain::error::UserClientResult;
use crate::domain::token_count::TokenCountEstimate;

pub(crate) trait ClientTokenCounter: Send + Sync {
    fn estimate(
        &self,
        model: &str,
        body: &serde_json::Value,
    ) -> UserClientResult<TokenCountEstimate>;
}
