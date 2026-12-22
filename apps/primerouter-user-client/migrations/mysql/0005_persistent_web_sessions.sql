-- Preserve valid logins across the transition; do not revive expired tokens.
DELETE FROM client_web_session WHERE expires_at <= UNIX_TIMESTAMP();
ALTER TABLE client_web_session
    ADD INDEX idx_client_web_session_user (user_id),
    DROP CHECK chk_client_web_session_expiry,
    DROP INDEX idx_client_web_session_owner_expiry,
    DROP COLUMN expires_at;
