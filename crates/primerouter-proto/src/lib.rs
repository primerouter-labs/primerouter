//! Generated protobuf and tonic wire contracts for PrimeRouter.
//!
//! This crate is intentionally limited to generated wire types. Domain
//! conversion belongs at app interface or infrastructure boundaries.

pub mod relay_partner {
    include!("generated/primerouter.relay.partner.rs");
}

pub mod relay_user {
    include!("generated/primerouter.relay.user.rs");
}

pub mod attested_worker {
    include!("generated/primerouter.attested_worker.rs");

    pub mod coordinator {
        include!("generated/primerouter.attested_worker.coordinator.rs");
    }
}

pub use attested_worker::coordinator as attested_worker_coordinator;
