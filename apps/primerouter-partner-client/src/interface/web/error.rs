use crate::domain::error::PartnerClientError;
use primerouter_error_contract::RemoteErrorIdentity;

pub type PartnerWebResult<T> = Result<T, PartnerWebError>;

#[derive(Debug, Clone)]
pub struct PartnerWebError {
    error_code: String,
    biz_code: i32,
    http_code: u16,
    message: String,
    diagnostic_message: String,
    remote_error: Option<Box<RemoteErrorIdentity>>,
    source: std::sync::Arc<PartnerClientError>,
}

impl PartnerWebError {
    pub fn http_code(&self) -> u16 {
        self.http_code
    }

    pub fn error_code(&self) -> &str {
        &self.error_code
    }

    pub fn biz_code(&self) -> i32 {
        self.biz_code
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn diagnostic_message(&self) -> &str {
        &self.diagnostic_message
    }

    pub fn remote_error(&self) -> Option<&RemoteErrorIdentity> {
        self.remote_error.as_deref()
    }
}

impl std::fmt::Display for PartnerWebError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for PartnerWebError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}
impl primerouter_error_contract::ErrorContract for PartnerWebError {
    fn identity(&self) -> RemoteErrorIdentity {
        primerouter_error_contract::ErrorContract::identity(self.source.as_ref())
    }
    fn parameters(&self) -> primerouter_error_contract::ErrorParameters {
        self.failure_record().params
    }
    fn failure_record(&self) -> primerouter_error_contract::FailureRecord {
        primerouter_error_contract::ErrorContract::failure_record(self.source.as_ref())
    }
}

impl From<PartnerClientError> for PartnerWebError {
    fn from(error: PartnerClientError) -> Self {
        Self {
            error_code: error.public_error_code().to_string(),
            biz_code: error.public_biz_code(),
            http_code: error.public_http_code(),
            message: error.public_safe_message().to_string(),
            diagnostic_message: error.to_string(),
            remote_error: error.remote_error().cloned().map(Box::new),
            source: std::sync::Arc::new(error),
        }
    }
}
