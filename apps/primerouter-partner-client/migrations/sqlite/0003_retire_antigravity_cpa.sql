UPDATE account_command
SET phase = 'CANCELLED', recovery = 'NONE', next_attempt_at = NULL,
    claim_id = NULL, executor_instance_id = NULL, lease_expires_at = NULL,
    completed_at = CAST(strftime('%s', 'now') || substr(strftime('%f', 'now'), 4) AS INTEGER),
    updated_at = CAST(strftime('%s', 'now') || substr(strftime('%f', 'now'), 4) AS INTEGER)
WHERE phase IN ('QUEUED', 'RUNNING', 'WAITING')
  AND (user_id, local_account_id) IN (
      SELECT user_id, local_account_id FROM local_account_credential WHERE auth_mode = 'antigravityCpaOAuth'
  );

DELETE FROM local_login_sync
WHERE provider = 'antigravity' AND EXISTS (
    SELECT 1 FROM local_account a
    JOIN local_account_credential c USING (user_id, local_account_id)
    WHERE a.user_id = local_login_sync.user_id AND c.auth_mode = 'antigravityCpaOAuth'
      AND a.account_key = json_extract(local_login_sync.binding_json, '$.accountKey')
);

DELETE FROM local_account
WHERE (user_id, local_account_id) IN (
    SELECT user_id, local_account_id FROM local_account_credential WHERE auth_mode = 'antigravityCpaOAuth'
);
