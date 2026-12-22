#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Product {
    User,
    Partner,
}

impl Product {
    pub fn name(self) -> &'static str {
        match self {
            Self::User => "PrimeRouter",
            Self::Partner => "PrimeRouter Partner",
        }
    }
    pub fn confirmation(self) -> &'static str {
        match self {
            Self::User => "RESET-USER-CLIENT",
            Self::Partner => "RESET-PARTNER-CLIENT",
        }
    }
    pub fn identifier(self) -> &'static str {
        match (self, cfg!(debug_assertions)) {
            (Self::User, false) => "com.primerouter.user-client",
            (Self::User, true) => "com.primerouter.user-client.debug",
            (Self::Partner, false) => "com.primerouter.partner",
            (Self::Partner, true) => "com.primerouter.partner.debug",
        }
    }
}
