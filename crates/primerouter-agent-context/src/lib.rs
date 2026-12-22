//! Caller-local Agent context and inverse response mapping owned by User Client.
//! Supplier request mapping is owned independently by the private compatibility module.
mod automatic_context;
pub mod directory;
mod platform;
pub mod rules;

// Caller-context algorithms and these public carriers must use the same pinned contract.
pub use primerouter_compat_contract::agent::{AgentRequestContext, DirectoryMappingDescriptor};
