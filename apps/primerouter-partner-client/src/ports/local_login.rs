use crate::domain::error::PartnerClientResult;
use crate::domain::local_login::{
    LocalLoginBinding, LocalLoginProvider, LocalLoginReadError, LocalLoginReadMode,
    LocalLoginRenewalTarget, LocalLoginSnapshot,
};

pub trait LocalLoginReader: Send + Sync {
    fn read(
        &self,
        provider: LocalLoginProvider,
        mode: LocalLoginReadMode,
    ) -> Result<LocalLoginSnapshot, LocalLoginReadError>;

    fn antigravity_login_record(&self) -> Result<Option<String>, LocalLoginReadError>;
}

pub trait LocalLoginRepository: Send + Sync {
    fn bindings(&self, user_id: &str) -> PartnerClientResult<Vec<LocalLoginBinding>>;
    fn save(&self, user_id: &str, binding: &LocalLoginBinding) -> PartnerClientResult<()>;
    fn delete(&self, user_id: &str, provider: LocalLoginProvider) -> PartnerClientResult<()>;
}

pub trait LocalLoginSyncWake: Send + Sync {
    fn reconcile(&self);
}

pub trait OfficialLocalLoginRenewal: Send + Sync {
    fn renew(&self, target: &LocalLoginRenewalTarget) -> PartnerClientResult<()>;
}
