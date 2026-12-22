-- Release baseline: current schema for fresh installations.
CREATE TABLE client_user (
    user_id TEXT PRIMARY KEY,
    username TEXT,
    created_at INTEGER NOT NULL CHECK(created_at >= 0),
    updated_at INTEGER NOT NULL CHECK(updated_at >= created_at)
);

CREATE TABLE client_platform_key (
    api_key_id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES client_user(user_id) ON DELETE CASCADE,
    api_key_name TEXT,
    client_api_key TEXT NOT NULL,
    api_key_fingerprint TEXT NOT NULL UNIQUE,
    created_at INTEGER NOT NULL CHECK(created_at >= 0),
    updated_at INTEGER NOT NULL CHECK(updated_at >= created_at)
);

CREATE TABLE client_agent_rule_cache (
    relay_url TEXT PRIMARY KEY NOT NULL,
    envelope_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE client_content_cache (
  cache_key VARCHAR(64) PRIMARY KEY,
  user_id VARCHAR(36), payload_json TEXT NOT NULL,
  updated_at BIGINT NOT NULL,
  FOREIGN KEY(user_id) REFERENCES client_user(user_id) ON DELETE CASCADE
);

CREATE TABLE client_local_key (
       user_id TEXT NOT NULL,
       local_key_id TEXT NOT NULL,
       api_key_id TEXT NOT NULL REFERENCES client_platform_key(api_key_id),
       label TEXT NOT NULL,
       local_key_value TEXT NOT NULL UNIQUE,
       policy_json TEXT NOT NULL CHECK(json_valid(policy_json)),
       created_at INTEGER NOT NULL CHECK(created_at >= 0),
       updated_at INTEGER NOT NULL CHECK(updated_at >= created_at),
       PRIMARY KEY(user_id, local_key_id),
       FOREIGN KEY(user_id) REFERENCES client_user(user_id) ON DELETE CASCADE
     );

CREATE TABLE client_public_protocol_cache (
    relay_url TEXT PRIMARY KEY NOT NULL,
    envelope_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE client_request_record (
       user_id TEXT NOT NULL,
       request_id TEXT NOT NULL,
       started_at_ms INTEGER NOT NULL CHECK(started_at_ms >= 0),
       completed_at_ms INTEGER,
       duration_ms INTEGER,
       method TEXT NOT NULL,
       path TEXT NOT NULL,
       protocol TEXT NOT NULL,
       provider TEXT NOT NULL,
       model TEXT,
       local_key_id TEXT,
       local_key_label TEXT,
       status TEXT NOT NULL CHECK(status IN ('in_progress', 'succeeded', 'failed')),
       http_status INTEGER,
       error_code TEXT,
       biz_code INTEGER,
       message TEXT,
       diagnostic TEXT,
       remote_error_json TEXT CHECK(remote_error_json IS NULL OR json_valid(remote_error_json)), public_http_status INTEGER, public_message TEXT,
       PRIMARY KEY(user_id, request_id),
       FOREIGN KEY(user_id) REFERENCES client_user(user_id) ON DELETE CASCADE
     );

CREATE TABLE client_tee_trust_policy (
       user_id TEXT PRIMARY KEY,
       policy_json TEXT NOT NULL CHECK(json_valid(policy_json)),
       updated_at INTEGER NOT NULL CHECK(updated_at >= 0),
       FOREIGN KEY(user_id) REFERENCES client_user(user_id) ON DELETE CASCADE
     );

CREATE TABLE client_update_owner (
    singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1),
    user_id TEXT NOT NULL
);

CREATE TABLE client_usage_detail (
 user_id TEXT NOT NULL, instance_id TEXT NOT NULL, request_id TEXT NOT NULL, revision INTEGER NOT NULL,
 detail_json TEXT NOT NULL CHECK(json_valid(detail_json)), fetched_at_ms INTEGER NOT NULL,
 PRIMARY KEY(user_id,instance_id,request_id),
 FOREIGN KEY(user_id,instance_id,request_id) REFERENCES client_usage_record(user_id,instance_id,request_id) ON DELETE CASCADE
);

CREATE TABLE client_usage_record (
 user_id TEXT NOT NULL, instance_id TEXT NOT NULL, request_id TEXT NOT NULL, revision INTEGER NOT NULL,
 record_json TEXT NOT NULL CHECK(json_valid(record_json)), created_at_ms INTEGER NOT NULL,
 local_record_json TEXT, relay_record_json TEXT,
 status TEXT NOT NULL, pending INTEGER NOT NULL DEFAULT 0, provider_id TEXT NOT NULL, provider_label TEXT NOT NULL,
 channel_id TEXT, channel_label TEXT, model TEXT NOT NULL, model_label TEXT NOT NULL,
 api_key_id TEXT, api_key_label TEXT, request_type TEXT NOT NULL, route_source_type TEXT NOT NULL,
 private_space_id TEXT, private_space_label TEXT, search_text TEXT NOT NULL,
 PRIMARY KEY(user_id,instance_id,request_id), FOREIGN KEY(user_id) REFERENCES client_user(user_id) ON DELETE CASCADE
);

CREATE TABLE client_usage_sync (
 user_id TEXT NOT NULL, instance_id TEXT NOT NULL, sync_cursor TEXT, epoch TEXT, revision INTEGER NOT NULL DEFAULT 0,
 initial_complete INTEGER NOT NULL DEFAULT 0, synced_at_ms INTEGER,
 PRIMARY KEY(user_id,instance_id), FOREIGN KEY(user_id) REFERENCES client_user(user_id) ON DELETE CASCADE
);

CREATE TABLE client_web_session (
       session_token_hash TEXT PRIMARY KEY,
       api_key_id TEXT NOT NULL REFERENCES client_platform_key(api_key_id),
       user_id TEXT NOT NULL,
       expires_at INTEGER NOT NULL CHECK(expires_at > created_at),
       created_at INTEGER NOT NULL CHECK(created_at >= 0),
       last_seen_at INTEGER NOT NULL CHECK(last_seen_at >= created_at),
       FOREIGN KEY(user_id) REFERENCES client_user(user_id) ON DELETE CASCADE
     );

CREATE INDEX idx_client_local_key_owner_created
       ON client_local_key(user_id, created_at DESC);

CREATE INDEX idx_client_request_record_owner_key_started
       ON client_request_record(user_id, local_key_id, started_at_ms DESC)
       WHERE local_key_id IS NOT NULL;

CREATE INDEX idx_client_request_record_owner_started
       ON client_request_record(user_id, started_at_ms DESC);

CREATE INDEX idx_client_web_session_owner_expiry
       ON client_web_session(user_id, expires_at);

CREATE INDEX idx_usage_detail_age ON client_usage_detail(user_id,instance_id,fetched_at_ms);

CREATE INDEX idx_usage_record_pending ON client_usage_record(user_id,instance_id,pending);

CREATE INDEX idx_usage_record_status ON client_usage_record(user_id,instance_id,status);

CREATE INDEX idx_usage_record_time ON client_usage_record(user_id,instance_id,created_at_ms DESC,request_id DESC);

CREATE INDEX idx_client_local_key_platform ON client_local_key(user_id, api_key_id, created_at);

CREATE TABLE client_request_evidence (
    user_id VARCHAR(36) NOT NULL,
    instance_id VARCHAR(36) NOT NULL,
    request_id VARCHAR(128) NOT NULL,
    kind VARCHAR(24) NOT NULL,
    payload_sha256 VARCHAR(64) NOT NULL,
    payload_json TEXT NOT NULL,
    locally_verified INTEGER NOT NULL DEFAULT 0,
    recorded_at_ms BIGINT NOT NULL,
    PRIMARY KEY(user_id, instance_id, request_id, kind, payload_sha256),
    FOREIGN KEY(user_id) REFERENCES client_user(user_id) ON DELETE CASCADE
);
