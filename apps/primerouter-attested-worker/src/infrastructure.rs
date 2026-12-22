//! AttestedWorker outbound adapters and concrete infrastructure.

pub(crate) mod account_probe;
pub(crate) mod account_status;
pub(crate) mod attestation;
pub(crate) mod compat_session;
pub(crate) mod compatibility;
pub(crate) mod compatibility_artifacts;
pub(crate) mod completion;
pub(crate) mod connection_metrics;
pub(crate) mod coordinator;
pub(crate) mod coordinator_error;
pub(crate) mod cpa;
pub(crate) mod cpa_binary_control;
pub(crate) mod cpa_config_control;
pub(crate) mod credential;
pub(crate) mod egress;
pub(crate) mod fingerprint_control;
pub(crate) mod http_transport;
pub(crate) mod message_context;
pub(crate) mod moderation_config;
pub(crate) mod moderation_result;
pub(crate) mod oauth_refresh;
pub(crate) mod partner_upstream;
pub(crate) mod protocol_schema_control;
pub(crate) mod provider;
pub(crate) mod proxy_transport;
pub(crate) mod realtime;
pub(crate) mod registry;
pub(crate) mod relay;
pub(crate) mod route_latency;
pub(crate) mod supervision;
pub(crate) mod telemetry;
pub(crate) mod upstream_bundle_activation;
pub(crate) mod upstream_error_rules_control;
pub(crate) mod upstream_websocket;
pub(crate) mod worker_control;
pub(crate) mod worker_runtime_policy_control;

pub(crate) mod completion_ingress;

pub(crate) mod network_route;
