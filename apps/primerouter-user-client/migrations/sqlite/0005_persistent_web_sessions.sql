-- Preserve valid logins across the transition; do not revive expired tokens.
CREATE TABLE client_web_session_persistent (
       session_token_hash TEXT PRIMARY KEY,
       api_key_id TEXT NOT NULL REFERENCES client_platform_key(api_key_id),
       user_id TEXT NOT NULL,
       created_at INTEGER NOT NULL CHECK(created_at >= 0),
       last_seen_at INTEGER NOT NULL CHECK(last_seen_at >= created_at),
       FOREIGN KEY(user_id) REFERENCES client_user(user_id) ON DELETE CASCADE
);
INSERT INTO client_web_session_persistent (session_token_hash, user_id, api_key_id, created_at, last_seen_at)
SELECT session_token_hash, user_id, api_key_id, created_at, last_seen_at FROM client_web_session
WHERE expires_at > unixepoch();
DROP TABLE client_web_session;
ALTER TABLE client_web_session_persistent RENAME TO client_web_session;
CREATE INDEX idx_client_web_session_user ON client_web_session(user_id);
