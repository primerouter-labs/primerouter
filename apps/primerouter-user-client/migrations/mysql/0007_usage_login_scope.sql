-- A user's installations can sync more than one tenant. Partition the replica by
-- the authenticated platform key ID, independently of the key that made a request.
-- Local journal entries carry the originating key ID. Their details and evidence
-- follow that identity. An old shared cursor cannot establish key ownership.
-- Keep unassigned history under the empty ID, unreachable by authenticated keys.
ALTER TABLE client_usage_detail DROP FOREIGN KEY client_usage_detail_ibfk_1;

ALTER TABLE client_usage_record
    ADD login_key_id VARCHAR(191) COLLATE utf8mb4_bin NOT NULL DEFAULT '' AFTER instance_id,
    DROP PRIMARY KEY,
    ADD PRIMARY KEY (user_id,instance_id,login_key_id,request_id),
    DROP INDEX idx_usage_record_time,
    ADD INDEX idx_usage_record_time (user_id,instance_id,login_key_id,created_at_ms DESC,request_id DESC),
    DROP INDEX idx_usage_record_status,
    ADD INDEX idx_usage_record_status (user_id,instance_id,login_key_id,status),
    DROP INDEX idx_usage_record_pending,
    ADD INDEX idx_usage_record_pending (user_id,instance_id,login_key_id,pending);
ALTER TABLE client_usage_record ALTER COLUMN login_key_id DROP DEFAULT;

ALTER TABLE client_usage_detail
    ADD login_key_id VARCHAR(191) COLLATE utf8mb4_bin NOT NULL DEFAULT '' AFTER instance_id,
    DROP PRIMARY KEY,
    ADD PRIMARY KEY (user_id,instance_id,login_key_id,request_id),
    DROP INDEX idx_usage_detail_age,
    ADD INDEX idx_usage_detail_age (user_id,instance_id,login_key_id,fetched_at_ms);
ALTER TABLE client_usage_detail ALTER COLUMN login_key_id DROP DEFAULT;

ALTER TABLE client_usage_sync
    ADD login_key_id VARCHAR(191) COLLATE utf8mb4_bin NOT NULL DEFAULT '' AFTER instance_id,
    DROP PRIMARY KEY,
    ADD PRIMARY KEY (user_id,instance_id,login_key_id);
ALTER TABLE client_usage_sync ALTER COLUMN login_key_id DROP DEFAULT;

ALTER TABLE client_request_evidence
    ADD login_key_id VARCHAR(191) COLLATE utf8mb4_bin NOT NULL DEFAULT '' AFTER instance_id,
    DROP PRIMARY KEY,
    ADD PRIMARY KEY (user_id, instance_id,login_key_id, request_id, kind, payload_sha256);
ALTER TABLE client_request_evidence ALTER COLUMN login_key_id DROP DEFAULT;

CREATE INDEX idx_usage_migration_request ON client_usage_record(user_id,request_id,instance_id);
UPDATE client_usage_record
SET login_key_id = JSON_UNQUOTE(JSON_EXTRACT(local_record_json, '$.apiKeyId'))
WHERE JSON_TYPE(JSON_EXTRACT(local_record_json, '$.apiKeyId')) = 'STRING';
UPDATE client_usage_detail d JOIN client_usage_record r USING (user_id, instance_id, request_id)
SET d.login_key_id = r.login_key_id;
UPDATE client_request_evidence e JOIN client_usage_record r USING (user_id, instance_id, request_id)
SET e.login_key_id = r.login_key_id;

ALTER TABLE client_usage_detail
    ADD CONSTRAINT fk_usage_detail_record
    FOREIGN KEY (user_id,instance_id,login_key_id,request_id)
    REFERENCES client_usage_record(user_id,instance_id,login_key_id,request_id) ON DELETE CASCADE;

-- Diagnostics without a local journal match stay unassigned.
ALTER TABLE client_request_record ADD COLUMN login_key_id VARCHAR(191) COLLATE utf8mb4_bin;
UPDATE client_request_record SET login_key_id=(
    SELECT r.login_key_id FROM client_usage_record r
    WHERE r.user_id=client_request_record.user_id AND r.request_id=client_request_record.request_id
      AND r.login_key_id <> ''
);
DROP INDEX idx_usage_migration_request ON client_usage_record;
CREATE INDEX idx_client_diagnostic_login_time
    ON client_request_record(user_id,login_key_id,started_at_ms DESC,request_id DESC);
