//! Partner client outbound adapters and concrete infrastructure.

pub(crate) mod account;
pub(crate) mod account_deletion;
pub(crate) mod account_events;
pub(crate) mod client_content;
pub(crate) mod client_instance;
pub(crate) mod coordination;
pub(crate) mod credential;
pub(crate) mod credential_sync;
pub(crate) mod database;
pub(crate) mod egress;
pub(crate) mod local_login;
pub(crate) mod network_health;
pub(crate) mod oauth;
pub(crate) mod partner_config;
pub(crate) mod partner_llm_account;
pub(crate) mod proxy;
pub(crate) mod proxy_probe;
pub(crate) mod relay;
pub(crate) mod tee_rollout;
pub(crate) mod trust;
pub(crate) mod update_cleanup;
pub(crate) mod upstream_agent;
