use crate::domain::error::UserClientError;
use crate::domain::request_diagnostic::{
    ClientDiagnosticOptions, ClientDiagnosticPage, ClientDiagnosticQuery, ClientRequestRecord,
    ClientRequestStatus,
};
use crate::domain::usage::UsageScope;
use crate::ports::request_diagnostic::ClientRequestRecordRepository;

pub(crate) struct ClientRequestDiagnosticsService<'a> {
    pub(crate) evidence_store: std::sync::Arc<dyn crate::ports::usage::ClientRequestEvidenceStore>,
    pub(crate) repository: &'a dyn ClientRequestRecordRepository,
}

impl ClientRequestDiagnosticsService<'_> {
    pub(crate) fn start(
        &self,
        config: &crate::domain::client_config::ClientServiceConfig,
        record: &ClientRequestRecord,
    ) -> crate::domain::error::UserClientResult<()> {
        self.evidence_store
            .insert_diagnostic_and_observe(config, record)
    }

    pub(crate) fn succeed(
        &self,
        config: &crate::domain::client_config::ClientServiceConfig,
        record: &mut ClientRequestRecord,
        completed_at_ms: u64,
        status: u16,
    ) -> crate::domain::error::UserClientResult<()> {
        record.status = ClientRequestStatus::Succeeded;
        record.http_status = Some(status);
        record.public_http_status = Some(status);
        self.finish(config, record, completed_at_ms)
    }

    pub(crate) fn cancel(
        &self,
        config: &crate::domain::client_config::ClientServiceConfig,
        record: &mut ClientRequestRecord,
        completed_at_ms: u64,
        public_http_status: Option<u16>,
    ) -> crate::domain::error::UserClientResult<()> {
        record.status = ClientRequestStatus::Canceled;
        record.public_http_status = public_http_status;
        self.finish(config, record, completed_at_ms)
    }

    pub(crate) fn update_target(
        &self,
        config: &crate::domain::client_config::ClientServiceConfig,
        record: &mut ClientRequestRecord,
        provider: &str,
        model: &str,
    ) -> crate::domain::error::UserClientResult<()> {
        let mut changed = false;
        if !provider.is_empty() && record.provider != provider {
            record.provider = provider.to_string();
            changed = true;
        }
        if !model.is_empty() && record.model.as_deref() != Some(model) {
            record.model = Some(model.to_string());
            changed = true;
        }
        if changed {
            let _ = self
                .repository
                .replace(&crate::application::usage::scope(config), record)?;
        }
        Ok(())
    }

    pub(crate) fn fail(
        &self,
        config: &crate::domain::client_config::ClientServiceConfig,
        record: &mut ClientRequestRecord,
        error: &UserClientError,
        completed_at_ms: u64,
        committed_status: Option<u16>,
    ) -> crate::domain::error::UserClientResult<()> {
        record.status = ClientRequestStatus::Failed;
        record.http_status = (!error.is_downstream_disconnect()).then(|| error.http_code());
        let public = crate::domain::provider_error::ProviderError::internal(
            error.biz_code(),
            error.http_code(),
        );
        record.public_http_status = committed_status;
        record.public_message = Some(if error.is_response_write_failure() {
            error.safe_message().into()
        } else {
            public.message.into()
        });
        record.error_code = Some(error.error_code().to_string());
        record.biz_code = Some(error.biz_code());
        record.message = Some(error.safe_message().to_string());
        let evidence = error.diagnostic_evidence();
        record.diagnostic = Some(match error.request_id() {
            Some(id) if id != record.request_id.as_str() => {
                format!("request_id={id}\n{evidence}")
            }
            _ => evidence,
        });
        record.remote_error = error.remote_error().cloned();
        self.finish(config, record, completed_at_ms)
    }

    pub(crate) fn record_error_delivery(
        &self,
        scope: &UsageScope,
        request_id: &str,
        public_status: Option<u16>,
        delivery_error: Option<&UserClientError>,
    ) -> crate::domain::error::UserClientResult<()> {
        let Some(mut record) = self.repository.get(scope, request_id)? else {
            return Ok(());
        };
        record.public_http_status = public_status;
        if let Some(error) = delivery_error {
            let primary = record.diagnostic.get_or_insert_with(String::new);
            primary.push_str(&format!(
                "\nError response delivery failed:\n{}",
                error.diagnostic_evidence()
            ));
        }
        self.repository.replace(scope, &record)?;
        Ok(())
    }

    pub(crate) fn query(
        &self,
        scope: &UsageScope,
        query: &ClientDiagnosticQuery,
    ) -> crate::domain::error::UserClientResult<ClientDiagnosticPage> {
        let mut query = query.clone();
        query.page_no = query.page_no.max(1);
        query.page_size = query.page_size.clamp(1, 100);
        self.repository.query(scope, &query)
    }

    pub(crate) fn get(
        &self,
        scope: &UsageScope,
        request_id: &str,
    ) -> crate::domain::error::UserClientResult<ClientRequestRecord> {
        let record = self.repository.get(scope, request_id)?.ok_or_else(|| {
            UserClientError::new(
                crate::domain::error::UserClientApiStatus::RequestRecordNotFound,
                "The diagnostic record does not belong to this local user",
            )
        })?;
        Ok(record)
    }

    pub(crate) fn options(
        &self,
        scope: &UsageScope,
    ) -> crate::domain::error::UserClientResult<ClientDiagnosticOptions> {
        self.repository.options(scope)
    }

    fn finish(
        &self,
        config: &crate::domain::client_config::ClientServiceConfig,
        record: &mut ClientRequestRecord,
        completed_at_ms: u64,
    ) -> crate::domain::error::UserClientResult<()> {
        record.completed_at_ms = Some(completed_at_ms);
        record.duration_ms = Some(completed_at_ms.saturating_sub(record.started_at_ms));
        let _ = self
            .evidence_store
            .replace_diagnostic_and_observe(config, record)?;
        Ok(())
    }
}
