use crate::domain::account_deletion::{
    PartnerAccountDeletionCommand, PartnerAccountDeletionResult,
};
use crate::domain::error::PartnerClientResult;
use crate::domain::partner_context::PartnerClientContext;

pub(crate) trait PartnerAccountDeletionHandler: Send + Sync {
    fn delete_exact(
        &self,
        config: &PartnerClientContext,
        command: &PartnerAccountDeletionCommand,
    ) -> PartnerClientResult<PartnerAccountDeletionResult>;
}
