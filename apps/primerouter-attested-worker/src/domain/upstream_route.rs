use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum AttestedWorkerUpstreamRouteMode {
    AttestedWorker,
    Partner,
}

impl AttestedWorkerUpstreamRouteMode {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::AttestedWorker => "attested_worker",
            Self::Partner => "partner",
        }
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct AttestedWorkerUpstreamRoute {
    pub(crate) mode: AttestedWorkerUpstreamRouteMode,
    pub(crate) selected_partner_owner_user_id: String,
    pub(crate) selected_partner_instance_id: String,
}

impl AttestedWorkerUpstreamRoute {
    pub(crate) fn attested_worker() -> Self {
        Self {
            mode: AttestedWorkerUpstreamRouteMode::AttestedWorker,
            selected_partner_owner_user_id: String::new(),
            selected_partner_instance_id: String::new(),
        }
    }

    pub(crate) fn new(
        mode: AttestedWorkerUpstreamRouteMode,
        selected_partner_owner_user_id: impl Into<String>,
        selected_partner_instance_id: impl Into<String>,
    ) -> AttestedWorkerResult<Self> {
        let selected_partner_owner_user_id = selected_partner_owner_user_id.into();
        let selected_partner_instance_id = selected_partner_instance_id.into();
        if mode == AttestedWorkerUpstreamRouteMode::Partner
            && selected_partner_owner_user_id.trim().is_empty()
        {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::PartnerRouteOwnerUserIdMissing,
                "build upstream route",
                "partner route requires selected partner owner user id",
            ));
        }
        if mode == AttestedWorkerUpstreamRouteMode::Partner
            && selected_partner_instance_id.trim().is_empty()
        {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::PartnerRouteInstanceIdMissing,
                "build upstream route",
                "partner route requires selected partner instance id",
            ));
        }
        Ok(Self {
            mode,
            selected_partner_owner_user_id,
            selected_partner_instance_id,
        })
    }
}

impl Default for AttestedWorkerUpstreamRoute {
    fn default() -> Self {
        Self::attested_worker()
    }
}
