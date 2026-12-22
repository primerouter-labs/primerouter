-- Release baseline: current schema for fresh installations.
CREATE TABLE "account_command" (
    command_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    command_id TEXT NOT NULL UNIQUE,
    user_id TEXT NOT NULL,
    command_type TEXT NOT NULL CHECK(command_type IN ('ENSURE_DEPLOYED','DELETE_ACCOUNT','SYNC_CONFIGURATION','TEE_ROLLOUT')),
    aggregate_key TEXT NOT NULL,
    local_account_id TEXT,
    account_key_snapshot TEXT,
    credential_registration_id_snapshot TEXT,
    runtime_config_revision INTEGER CHECK(runtime_config_revision IS NULL OR runtime_config_revision >= 1),
    runtime_config_revision_id TEXT,
    token_revision INTEGER CHECK(token_revision IS NULL OR token_revision >= 1),
    secret_fingerprint TEXT,
    target_worker_name TEXT,
    idempotency_key TEXT NOT NULL,
    priority INTEGER NOT NULL CHECK(priority >= 0),
    payload_json TEXT NOT NULL CHECK(json_valid(payload_json)),
    phase TEXT NOT NULL CHECK(phase IN ('QUEUED','RUNNING','WAITING','SUCCEEDED','SUPERSEDED','CANCELLED','TERMINAL')),
    recovery TEXT NOT NULL CHECK(recovery IN ('NONE','TIMER','WORKER_ONLINE','RELAY_RECONCILIATION','POLICY_CHANGE','PARTNER_AUTHENTICATION','REAUTHORIZE','REPLACE_CREDENTIAL','CLIENT_UPDATE','OPERATOR_INTERVENTION')),
    attempt_count INTEGER NOT NULL DEFAULT 0 CHECK(attempt_count >= 0),
    next_attempt_at INTEGER,
    claim_id TEXT,
    executor_instance_id TEXT,
    lease_expires_at INTEGER,
    error_code TEXT,
    error_message TEXT,
    remote_error_json TEXT,
    current_failure_attempt_id TEXT,
    completed_at INTEGER,
    created_at INTEGER NOT NULL CHECK(created_at >= 0),
    updated_at INTEGER NOT NULL CHECK(updated_at >= created_at), biz_code INTEGER, http_code INTEGER,
    FOREIGN KEY(user_id) REFERENCES partner_client_user(user_id) ON DELETE CASCADE,
    UNIQUE(user_id, command_id),
    UNIQUE(user_id, idempotency_key),
    CHECK((phase = 'RUNNING' AND claim_id IS NOT NULL AND executor_instance_id IS NOT NULL AND lease_expires_at IS NOT NULL)
       OR (phase <> 'RUNNING' AND claim_id IS NULL AND executor_instance_id IS NULL AND lease_expires_at IS NULL))
);

CREATE TABLE account_command_aggregate_lock (
    user_id TEXT NOT NULL,
    aggregate_key TEXT NOT NULL,
    updated_at INTEGER NOT NULL CHECK(updated_at >= 0),
    PRIMARY KEY(user_id, aggregate_key),
    FOREIGN KEY(user_id) REFERENCES partner_client_user(user_id) ON DELETE CASCADE
);

CREATE TABLE "account_command_attempt" (
    attempt_id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL,
    command_id TEXT NOT NULL,
    attempt_number INTEGER NOT NULL CHECK(attempt_number >= 1),
    claim_id TEXT NOT NULL,
    executor_instance_id TEXT NOT NULL,
    payload_json TEXT NOT NULL CHECK(json_valid(payload_json)),
    runtime_config_revision_id TEXT,
    token_revision INTEGER,
    outcome TEXT NOT NULL CHECK(outcome IN ('RUNNING','SUCCEEDED','WAITING','SUPERSEDED','CANCELLED','TERMINAL','LEASE_EXPIRED')),
    recovery TEXT NOT NULL,
    error_code TEXT,
    error_message TEXT,
    remote_error_json TEXT,
    failure_json TEXT CHECK(failure_json IS NULL OR json_valid(failure_json)),
    retry_at INTEGER,
    started_at INTEGER NOT NULL CHECK(started_at >= 0),
    finished_at INTEGER, biz_code INTEGER, http_code INTEGER,
    UNIQUE(user_id, attempt_id),
    UNIQUE(user_id, claim_id),
    UNIQUE(user_id, command_id, attempt_number),
    FOREIGN KEY(user_id, command_id) REFERENCES "account_command"(user_id, command_id) ON DELETE CASCADE
);

CREATE TABLE "account_configuration_intent" (
    user_id TEXT NOT NULL,
    credential_registration_id TEXT NOT NULL,
    local_account_id TEXT,
    routing_enabled INTEGER NOT NULL CHECK(routing_enabled IN (0,1)),
    public_route_enabled INTEGER NOT NULL CHECK(public_route_enabled IN (0,1)),
    codex_ws_mode TEXT,
    desired_revision INTEGER NOT NULL CHECK(desired_revision >= 1),
    applied_revision INTEGER NOT NULL DEFAULT 0 CHECK(applied_revision >= 0),
    account_display_name TEXT,
    created_at INTEGER NOT NULL CHECK(created_at >= 0),
    updated_at INTEGER NOT NULL CHECK(updated_at >= created_at), private_space_ids_json TEXT,
    PRIMARY KEY(user_id, credential_registration_id),
    UNIQUE(user_id, local_account_id),
    FOREIGN KEY(user_id) REFERENCES partner_client_user(user_id) ON DELETE CASCADE,
    FOREIGN KEY(user_id, local_account_id)
        REFERENCES local_account(user_id, local_account_id)
        ON DELETE CASCADE
);

CREATE TABLE attested_worker_binding_snapshot (
       binding_id TEXT PRIMARY KEY,
       user_id TEXT NOT NULL,
       credential_registration_id TEXT NOT NULL,
       worker_name TEXT,
       attested_worker_generation INTEGER CHECK(attested_worker_generation IS NULL OR attested_worker_generation >= 1),
       runtime_config_revision INTEGER NOT NULL CHECK(runtime_config_revision >= 1),
       created_at INTEGER NOT NULL CHECK(created_at >= 0),
       updated_at INTEGER NOT NULL CHECK(updated_at >= created_at),
       UNIQUE(user_id, binding_id),
       UNIQUE(user_id, credential_registration_id),
       FOREIGN KEY(user_id, credential_registration_id) REFERENCES relay_credential_registration(user_id, credential_registration_id) ON DELETE CASCADE
     );

CREATE TABLE credential_refresh_result_rejection (
    operation_id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL,
    credential_registration_id TEXT NOT NULL,
    runtime_config_revision INTEGER NOT NULL,
    previous_token_revision INTEGER NOT NULL,
    token_revision INTEGER NOT NULL,
    reason_code TEXT NOT NULL,
    reason_message TEXT NOT NULL,
    rejected_at INTEGER NOT NULL,
    FOREIGN KEY(user_id) REFERENCES partner_client_user(user_id) ON DELETE CASCADE
);

CREATE TABLE local_account (
       local_account_id TEXT PRIMARY KEY,
       user_id TEXT NOT NULL,
       account_key TEXT NOT NULL,
       llm_provider_code TEXT NOT NULL,
       channel_id TEXT,
       channel_code TEXT,
       upstream_account_id TEXT NOT NULL,
       provider_account_id TEXT,
       email TEXT,
       display_name TEXT NOT NULL,
       created_at INTEGER NOT NULL CHECK(created_at >= 0),
       updated_at INTEGER NOT NULL CHECK(updated_at >= created_at), account_purpose TEXT NOT NULL DEFAULT 'STANDARD'
    CHECK(account_purpose IN ('STANDARD', 'MODERATION')), moderation_model TEXT, desired_intent TEXT NOT NULL DEFAULT 'LOCAL_ONLY'
    CHECK(desired_intent IN ('LOCAL_ONLY','ACTIVE','DELETE_REQUESTED')), target_worker_name TEXT,
       FOREIGN KEY(user_id) REFERENCES partner_client_user(user_id) ON DELETE CASCADE,
       UNIQUE(user_id, local_account_id),
       UNIQUE(user_id, account_key)
     );

CREATE TABLE "local_account_credential" (
    user_id TEXT NOT NULL,
    local_account_id TEXT NOT NULL,
    credential_json TEXT NOT NULL CHECK(json_valid(credential_json)),
    credential_type TEXT NOT NULL CHECK(credential_type IN ('API_KEY','OAUTH')),
    auth_mode TEXT,
    credential_identity TEXT NOT NULL,
    credential_identity_type TEXT NOT NULL,
    secret_fingerprint TEXT NOT NULL,
    runtime_config_revision INTEGER NOT NULL CHECK(runtime_config_revision >= 1),
    token_revision INTEGER NOT NULL CHECK(token_revision >= 1),
    runtime_config_revision_id TEXT NOT NULL,
    revision_action TEXT NOT NULL CHECK(revision_action IN ('register','rotate','restore','egress_change','takeover')),
    access_token_expires_at INTEGER NOT NULL CHECK(access_token_expires_at >= 0),
    last_refresh_at INTEGER,
    created_at INTEGER NOT NULL CHECK(created_at >= 0),
    updated_at INTEGER NOT NULL CHECK(updated_at >= created_at),
    PRIMARY KEY(user_id, local_account_id),
    UNIQUE(user_id, runtime_config_revision_id),
    FOREIGN KEY(user_id, local_account_id) REFERENCES local_account(user_id, local_account_id) ON DELETE CASCADE
);

CREATE TABLE local_account_proxy_binding (
       user_id TEXT NOT NULL, local_account_id TEXT NOT NULL, proxy_id TEXT NOT NULL,
       created_at INTEGER NOT NULL CHECK(created_at >= 0), updated_at INTEGER NOT NULL CHECK(updated_at >= created_at),
       PRIMARY KEY(user_id, local_account_id),
       FOREIGN KEY(user_id, local_account_id) REFERENCES local_account(user_id, local_account_id) ON DELETE CASCADE,
       FOREIGN KEY(user_id, proxy_id) REFERENCES partner_proxy(user_id, proxy_id) ON DELETE RESTRICT
     );

CREATE TABLE local_login_sync (
    user_id TEXT NOT NULL,
    provider TEXT NOT NULL,
    binding_json TEXT NOT NULL CHECK(json_valid(binding_json)),
    PRIMARY KEY(user_id, provider),
    FOREIGN KEY(user_id) REFERENCES partner_client_user(user_id) ON DELETE CASCADE
);

CREATE TABLE oauth_authorization_session (
       session_id TEXT PRIMARY KEY,
       user_id TEXT NOT NULL,
       state TEXT NOT NULL,
       code_verifier TEXT NOT NULL,
       llm_provider_code TEXT NOT NULL,
       channel_code TEXT NOT NULL,
       flow TEXT NOT NULL,
       redirect_uri TEXT NOT NULL,
       scope TEXT NOT NULL,
       created_at INTEGER NOT NULL CHECK(created_at >= 0),
       expires_at INTEGER NOT NULL CHECK(expires_at > created_at),
       consumed_at INTEGER,
       UNIQUE(user_id, session_id),
       FOREIGN KEY(user_id) REFERENCES partner_client_user(user_id) ON DELETE CASCADE
     );

CREATE TABLE partner_account_deletion_tombstone (
       operation_id TEXT PRIMARY KEY,
       user_id TEXT NOT NULL,
       credential_registration_id TEXT NOT NULL,
       runtime_config_revision INTEGER NOT NULL CHECK(runtime_config_revision >= 1),
       runtime_config_revision_id TEXT NOT NULL,
       completed_at INTEGER NOT NULL CHECK(completed_at >= 0),
       UNIQUE(user_id, credential_registration_id),
       FOREIGN KEY(user_id) REFERENCES partner_client_user(user_id) ON DELETE CASCADE
     );

CREATE TABLE partner_client_update_owner (
    singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1),
    user_id TEXT NOT NULL
);

CREATE TABLE partner_client_user (
       user_id TEXT PRIMARY KEY,
       username TEXT,
       partner_api_key TEXT NOT NULL,
       api_key_fingerprint TEXT NOT NULL UNIQUE,
       status TEXT NOT NULL CHECK(status IN ('ACTIVE','REVOKED')),
       last_validated_at INTEGER NOT NULL CHECK(last_validated_at >= 0),
       created_at INTEGER NOT NULL CHECK(created_at >= 0),
       updated_at INTEGER NOT NULL CHECK(updated_at >= created_at)
     );

CREATE TABLE partner_client_web_session (
       session_token_hash TEXT PRIMARY KEY,
       user_id TEXT NOT NULL,
       expires_at INTEGER NOT NULL CHECK(expires_at > created_at),
       created_at INTEGER NOT NULL CHECK(created_at >= 0),
       last_seen_at INTEGER NOT NULL CHECK(last_seen_at >= created_at),
       FOREIGN KEY(user_id) REFERENCES partner_client_user(user_id) ON DELETE CASCADE
     );

CREATE TABLE partner_client_write_lock (
    singleton_id INTEGER PRIMARY KEY CHECK(singleton_id = 1)
);

CREATE TABLE partner_content_cache (
  cache_key VARCHAR(64) PRIMARY KEY,
  user_id VARCHAR(36), payload_json TEXT NOT NULL,
  updated_at BIGINT NOT NULL,
  FOREIGN KEY(user_id) REFERENCES partner_client_user(user_id) ON DELETE CASCADE
);

CREATE TABLE partner_credential_sync_key (
       user_id TEXT NOT NULL,
       client_instance_id TEXT NOT NULL,
       sync_key_id TEXT NOT NULL,
       private_key_b64 TEXT NOT NULL,
       public_key_b64 TEXT NOT NULL,
       created_at INTEGER NOT NULL CHECK(created_at >= 0),
       updated_at INTEGER NOT NULL CHECK(updated_at >= created_at),
       PRIMARY KEY(user_id, client_instance_id),
       UNIQUE(user_id, sync_key_id),
       FOREIGN KEY(user_id) REFERENCES partner_client_user(user_id) ON DELETE CASCADE
     );

CREATE TABLE partner_proxy (
       user_id TEXT NOT NULL, proxy_id TEXT NOT NULL, display_name TEXT NOT NULL,
       protocol TEXT NOT NULL CHECK(protocol IN ('HTTP','HTTPS','SOCKS5','SOCKS5H')),
       host TEXT NOT NULL, port INTEGER NOT NULL CHECK(port BETWEEN 1 AND 65535),
       username TEXT, password TEXT, expires_at INTEGER,
       expiry_warn_days INTEGER NOT NULL DEFAULT 7 CHECK(expiry_warn_days BETWEEN 0 AND 365),
       fallback_mode TEXT NOT NULL CHECK(fallback_mode IN ('NONE','DIRECT','PROXY')),
       fallback_proxy_id TEXT, created_at INTEGER NOT NULL CHECK(created_at >= 0),
       updated_at INTEGER NOT NULL CHECK(updated_at >= created_at),
       PRIMARY KEY(user_id, proxy_id),
       FOREIGN KEY(user_id) REFERENCES partner_client_user(user_id) ON DELETE CASCADE,
       FOREIGN KEY(user_id, fallback_proxy_id) REFERENCES partner_proxy(user_id, proxy_id),
       CHECK(expires_at IS NULL OR expires_at >= 0),
       CHECK((fallback_mode = 'PROXY' AND fallback_proxy_id IS NOT NULL) OR
             (fallback_mode != 'PROXY' AND fallback_proxy_id IS NULL)),
       CHECK(fallback_proxy_id IS NULL OR fallback_proxy_id != proxy_id)
     );

CREATE TABLE partner_proxy_runtime (
       user_id TEXT NOT NULL, proxy_id TEXT NOT NULL,
       enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1)),
       probe_status TEXT NOT NULL DEFAULT 'UNTESTED' CHECK(probe_status IN ('UNTESTED','SUCCESS','FAILED')),
       observed_exit_ip TEXT, country TEXT, country_code TEXT, region TEXT, city TEXT,
       latency_ms INTEGER CHECK(latency_ms IS NULL OR latency_ms >= 0),
       last_probe_message TEXT, last_probed_at INTEGER CHECK(last_probed_at IS NULL OR last_probed_at >= 0),
       quality_status TEXT CHECK(quality_status IS NULL OR quality_status IN ('HEALTHY','WARNING','FAILED','CHALLENGE')),
       quality_summary TEXT, quality_items_json TEXT,
       quality_checked_at INTEGER CHECK(quality_checked_at IS NULL OR quality_checked_at >= 0),
       updated_at INTEGER NOT NULL CHECK(updated_at >= 0),
       PRIMARY KEY(user_id, proxy_id),
       FOREIGN KEY(user_id, proxy_id) REFERENCES partner_proxy(user_id, proxy_id) ON DELETE CASCADE
     );

CREATE TABLE partner_tee_trust_policy (
       user_id TEXT PRIMARY KEY,
       policy_json TEXT NOT NULL CHECK(json_valid(policy_json)),
       updated_at INTEGER NOT NULL CHECK(updated_at >= 0),
       FOREIGN KEY(user_id) REFERENCES partner_client_user(user_id) ON DELETE CASCADE
     );

CREATE TABLE relay_credential_registration (
       credential_registration_id TEXT PRIMARY KEY,
       user_id TEXT NOT NULL,
       local_account_id TEXT,
       accepted_runtime_config_revision INTEGER CHECK(accepted_runtime_config_revision IS NULL OR accepted_runtime_config_revision >= 1),
       created_at INTEGER NOT NULL CHECK(created_at >= 0),
       updated_at INTEGER NOT NULL CHECK(updated_at >= created_at),
       UNIQUE(user_id, credential_registration_id),
       UNIQUE(user_id, local_account_id),
       FOREIGN KEY(user_id) REFERENCES partner_client_user(user_id) ON DELETE CASCADE,
       FOREIGN KEY(user_id, local_account_id) REFERENCES local_account(user_id, local_account_id) ON DELETE CASCADE
     );

CREATE INDEX idx_account_command_account
    ON account_command(user_id, local_account_id, command_seq DESC);

CREATE INDEX idx_account_command_attempt
    ON account_command_attempt(user_id, command_id, attempt_number DESC);

CREATE INDEX idx_account_command_due
    ON account_command(user_id, phase, next_attempt_at, priority, command_seq);

CREATE INDEX idx_account_proxy_binding_proxy ON local_account_proxy_binding(user_id, proxy_id);

CREATE INDEX idx_local_account_credential_expiry ON local_account_credential(user_id, access_token_expires_at);

CREATE INDEX idx_local_account_intent
    ON local_account(user_id, desired_intent, updated_at DESC);

CREATE INDEX idx_local_account_provider_channel ON local_account(user_id, llm_provider_code, channel_code, updated_at DESC);

CREATE INDEX idx_local_account_purpose
    ON local_account(user_id, account_purpose, updated_at);

CREATE INDEX idx_oauth_authorization_session_expiry ON oauth_authorization_session(user_id, expires_at);

CREATE INDEX idx_partner_client_web_session_user_expiry
       ON partner_client_web_session(user_id, expires_at);

CREATE INDEX idx_partner_proxy_name ON partner_proxy(user_id, display_name);

CREATE UNIQUE INDEX uq_account_command_running
    ON account_command(user_id, aggregate_key) WHERE phase = 'RUNNING';

INSERT INTO partner_client_write_lock(singleton_id) VALUES (1);
