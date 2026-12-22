-- Preserve valid logins across the transition; do not revive expired tokens.
DELETE FROM partner_client_web_session WHERE expires_at <= UNIX_TIMESTAMP();
ALTER TABLE partner_client_web_session
    ADD INDEX idx_partner_client_web_session_user (user_id),
    DROP CHECK chk_web_session_expiry,
    DROP INDEX idx_partner_client_web_session_user_expiry,
    DROP COLUMN expires_at;
