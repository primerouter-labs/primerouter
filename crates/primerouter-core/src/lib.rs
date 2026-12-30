//! Shared domain kernel for PrimeRouter bounded contexts.
//!
//! Keep this crate small: only pure domain concepts shared by multiple
//! bounded contexts belong here.

pub mod account;
pub mod account_benefits;
pub mod client_content;
pub mod credential;
pub mod egress;
pub mod error;
pub mod model;
pub mod observation;
pub mod protocol;
pub mod provider;
pub mod relay;
pub mod responses_websocket;

pub use model::{CanonicalReasoningEffort, ModelType};
pub use observation::ObservationOutcome;
