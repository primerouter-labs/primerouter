//! Reusable transport primitives for PrimeRouter.
//!
//! This crate must stay free of account, credential, provider, and routing
//! business decisions.

pub(crate) mod connection_observation;
pub mod content_transfer;
pub mod dns;
pub mod error;
#[cfg(feature = "transport-fingerprint")]
pub(crate) mod fingerprint;
pub mod grpc;
pub mod http;
pub mod io;
pub(crate) mod observation;
pub mod proxy;
pub mod ssrf;
pub mod tcp;
pub mod tls;
pub mod websocket;
