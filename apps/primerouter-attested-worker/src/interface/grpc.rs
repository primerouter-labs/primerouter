//! AttestedWorker gRPC boundary adapters.

mod completion_attachment;
pub(crate) mod conversions;
pub(crate) mod error;
pub(crate) mod realtime;
pub(crate) mod route;
mod rpc;
pub(crate) mod service;

pub use rpc::serve_grpc_until;
pub use service::EnclaveAttestedWorkerService;
