ALTER TABLE client_request_record RENAME TO client_request_record_old;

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
       status TEXT NOT NULL CHECK(status IN ('in_progress', 'succeeded', 'failed', 'canceled')),
       http_status INTEGER,
       error_code TEXT,
       biz_code INTEGER,
       message TEXT,
       diagnostic TEXT,
       remote_error_json TEXT CHECK(remote_error_json IS NULL OR json_valid(remote_error_json)), public_http_status INTEGER, public_message TEXT,
       PRIMARY KEY(user_id, request_id),
       FOREIGN KEY(user_id) REFERENCES client_user(user_id) ON DELETE CASCADE
     );

INSERT INTO client_request_record SELECT * FROM client_request_record_old;
DROP TABLE client_request_record_old;

CREATE INDEX idx_client_request_record_owner_key_started
       ON client_request_record(user_id, local_key_id, started_at_ms DESC)
       WHERE local_key_id IS NOT NULL;
CREATE INDEX idx_client_request_record_owner_started
       ON client_request_record(user_id, started_at_ms DESC);
