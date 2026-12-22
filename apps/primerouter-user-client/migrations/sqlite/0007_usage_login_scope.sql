-- A user's installations can sync more than one tenant. Partition the replica by
-- the authenticated platform key ID, independently of the key that made a request.
-- Local journal entries carry the originating key ID. Their details and evidence
-- follow that identity. An old shared cursor cannot establish key ownership.
-- Keep unassigned history under the empty ID, unreachable by authenticated keys.
ALTER TABLE client_request_evidence RENAME TO old_client_request_evidence;
ALTER TABLE client_usage_sync RENAME TO old_client_usage_sync;
ALTER TABLE client_usage_detail RENAME TO old_client_usage_detail;
ALTER TABLE client_usage_record RENAME TO old_client_usage_record;

CREATE TABLE client_usage_record (
 user_id TEXT NOT NULL, instance_id TEXT NOT NULL, login_key_id TEXT NOT NULL, request_id TEXT NOT NULL, revision INTEGER NOT NULL,
 record_json TEXT NOT NULL CHECK(json_valid(record_json)), created_at_ms INTEGER NOT NULL,
 local_record_json TEXT, relay_record_json TEXT,
 status TEXT NOT NULL, pending INTEGER NOT NULL DEFAULT 0, provider_id TEXT NOT NULL, provider_label TEXT NOT NULL,
 channel_id TEXT, channel_label TEXT, model TEXT NOT NULL, model_label TEXT NOT NULL,
 api_key_id TEXT, api_key_label TEXT, request_type TEXT NOT NULL, route_source_type TEXT NOT NULL,
 private_space_id TEXT, private_space_label TEXT, search_text TEXT NOT NULL,
 PRIMARY KEY(user_id,instance_id,login_key_id,request_id), FOREIGN KEY(user_id) REFERENCES client_user(user_id) ON DELETE CASCADE
);
INSERT INTO client_usage_record (user_id, instance_id, login_key_id, request_id, revision, record_json, created_at_ms, local_record_json, relay_record_json, status, pending, provider_id, provider_label, channel_id, channel_label, model, model_label, api_key_id, api_key_label, request_type, route_source_type, private_space_id, private_space_label, search_text)
SELECT user_id, instance_id, COALESCE(json_extract(local_record_json, '$.apiKeyId'), ''), request_id, revision, record_json, created_at_ms, local_record_json, relay_record_json, status, pending, provider_id, provider_label, channel_id, channel_label, model, model_label, api_key_id, api_key_label, request_type, route_source_type, private_space_id, private_space_label, search_text
FROM old_client_usage_record;

CREATE INDEX idx_usage_migration_request ON client_usage_record(user_id,request_id,instance_id,login_key_id);
CREATE TABLE client_usage_detail (
 user_id TEXT NOT NULL, instance_id TEXT NOT NULL, login_key_id TEXT NOT NULL, request_id TEXT NOT NULL, revision INTEGER NOT NULL,
 detail_json TEXT NOT NULL CHECK(json_valid(detail_json)), fetched_at_ms INTEGER NOT NULL,
 PRIMARY KEY(user_id,instance_id,login_key_id,request_id),
 FOREIGN KEY(user_id,instance_id,login_key_id,request_id) REFERENCES client_usage_record(user_id,instance_id,login_key_id,request_id) ON DELETE CASCADE
);
INSERT INTO client_usage_detail (user_id, instance_id, login_key_id, request_id, revision, detail_json, fetched_at_ms)
SELECT d.user_id, d.instance_id, r.login_key_id, d.request_id, d.revision, d.detail_json, d.fetched_at_ms
FROM old_client_usage_detail d
JOIN client_usage_record r INDEXED BY idx_usage_migration_request USING (user_id, instance_id, request_id);

CREATE TABLE client_usage_sync (
 user_id TEXT NOT NULL, instance_id TEXT NOT NULL, login_key_id TEXT NOT NULL, sync_cursor TEXT, epoch TEXT, revision INTEGER NOT NULL DEFAULT 0,
 initial_complete INTEGER NOT NULL DEFAULT 0, synced_at_ms INTEGER,
 PRIMARY KEY(user_id,instance_id,login_key_id), FOREIGN KEY(user_id) REFERENCES client_user(user_id) ON DELETE CASCADE
);
INSERT INTO client_usage_sync (user_id, instance_id, login_key_id, sync_cursor, epoch, revision, initial_complete, synced_at_ms)
SELECT user_id, instance_id, '', sync_cursor, epoch, revision, initial_complete, synced_at_ms
FROM old_client_usage_sync;

CREATE TABLE client_request_evidence (
    user_id VARCHAR(36) NOT NULL,
    instance_id VARCHAR(36) NOT NULL, login_key_id TEXT NOT NULL,
    request_id VARCHAR(128) NOT NULL,
    kind VARCHAR(24) NOT NULL,
    payload_sha256 VARCHAR(64) NOT NULL,
    payload_json TEXT NOT NULL,
    locally_verified INTEGER NOT NULL DEFAULT 0,
    recorded_at_ms BIGINT NOT NULL,
    PRIMARY KEY(user_id,instance_id,login_key_id, request_id, kind, payload_sha256),
    FOREIGN KEY(user_id) REFERENCES client_user(user_id) ON DELETE CASCADE
);
INSERT INTO client_request_evidence (user_id, instance_id, login_key_id, request_id, kind, payload_sha256, payload_json, locally_verified, recorded_at_ms)
SELECT e.user_id, e.instance_id, COALESCE(r.login_key_id,''), e.request_id, e.kind, e.payload_sha256, e.payload_json, e.locally_verified, e.recorded_at_ms
FROM old_client_request_evidence e
LEFT JOIN client_usage_record r INDEXED BY idx_usage_migration_request USING (user_id, instance_id, request_id);
DROP TABLE old_client_request_evidence;
DROP TABLE old_client_usage_sync;
DROP TABLE old_client_usage_detail;
DROP TABLE old_client_usage_record;
CREATE INDEX idx_usage_detail_age ON client_usage_detail(user_id,instance_id,login_key_id,fetched_at_ms);
CREATE INDEX idx_usage_record_pending ON client_usage_record(user_id,instance_id,login_key_id,pending);
CREATE INDEX idx_usage_record_status ON client_usage_record(user_id,instance_id,login_key_id,status);
CREATE INDEX idx_usage_record_time ON client_usage_record(user_id,instance_id,login_key_id,created_at_ms DESC,request_id DESC);

-- Diagnostics without a local journal match stay unassigned.
ALTER TABLE client_request_record ADD COLUMN login_key_id TEXT;
UPDATE client_request_record SET login_key_id=(
    SELECT r.login_key_id FROM client_usage_record r INDEXED BY idx_usage_migration_request
    WHERE r.user_id=client_request_record.user_id AND r.request_id=client_request_record.request_id
      AND r.login_key_id <> ''
);
DROP INDEX idx_usage_migration_request;
CREATE INDEX idx_client_diagnostic_login_time
    ON client_request_record(user_id,login_key_id,started_at_ms DESC,request_id DESC);
