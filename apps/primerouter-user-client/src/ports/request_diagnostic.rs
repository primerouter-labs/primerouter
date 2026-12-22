use crate::domain::error::UserClientResult;
use crate::domain::request_diagnostic::{
    ClientDiagnosticOptions, ClientDiagnosticPage, ClientDiagnosticQuery, ClientRequestRecord,
};
use crate::domain::usage::UsageScope;

pub(crate) trait ClientRequestRecordRepository {
    fn replace(&self, scope: &UsageScope, record: &ClientRequestRecord) -> UserClientResult<bool>;

    fn query(
        &self,
        scope: &UsageScope,
        query: &ClientDiagnosticQuery,
    ) -> UserClientResult<ClientDiagnosticPage>;

    fn get(
        &self,
        scope: &UsageScope,
        request_id: &str,
    ) -> UserClientResult<Option<ClientRequestRecord>>;

    fn options(&self, scope: &UsageScope) -> UserClientResult<ClientDiagnosticOptions>;
}
