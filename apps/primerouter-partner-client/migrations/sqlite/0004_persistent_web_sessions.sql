-- Preserve valid logins across the transition; do not revive expired tokens.
CREATE TABLE partner_client_web_session_persistent (
       session_token_hash TEXT PRIMARY KEY,
       user_id TEXT NOT NULL,
       created_at INTEGER NOT NULL CHECK(created_at >= 0),
       last_seen_at INTEGER NOT NULL CHECK(last_seen_at >= created_at),
       FOREIGN KEY(user_id) REFERENCES partner_client_user(user_id) ON DELETE CASCADE
);
INSERT INTO partner_client_web_session_persistent (session_token_hash, user_id, created_at, last_seen_at)
SELECT session_token_hash, user_id, created_at, last_seen_at FROM partner_client_web_session
WHERE expires_at > unixepoch();
DROP TABLE partner_client_web_session;
ALTER TABLE partner_client_web_session_persistent RENAME TO partner_client_web_session;
CREATE INDEX idx_partner_client_web_session_user ON partner_client_web_session(user_id);
