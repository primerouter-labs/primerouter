UPDATE account_command cmd
JOIN local_account_credential c USING (user_id, local_account_id)
SET cmd.phase = 'CANCELLED', cmd.recovery = 'NONE', cmd.next_attempt_at = NULL,
    cmd.claim_id = NULL, cmd.executor_instance_id = NULL, cmd.lease_expires_at = NULL,
    cmd.completed_at = CAST(UNIX_TIMESTAMP(CURRENT_TIMESTAMP(3)) * 1000 AS UNSIGNED),
    cmd.updated_at = CAST(UNIX_TIMESTAMP(CURRENT_TIMESTAMP(3)) * 1000 AS UNSIGNED)
WHERE cmd.phase IN ('QUEUED', 'RUNNING', 'WAITING') AND c.auth_mode = 'antigravityCpaOAuth';

DELETE sync FROM local_login_sync sync
JOIN local_account a ON a.user_id = sync.user_id
    AND a.account_key = JSON_UNQUOTE(JSON_EXTRACT(sync.binding_json, '$.accountKey'))
JOIN local_account_credential c ON c.user_id = a.user_id AND c.local_account_id = a.local_account_id
WHERE sync.provider = 'antigravity' AND c.auth_mode = 'antigravityCpaOAuth';

DELETE a FROM local_account a
JOIN local_account_credential c USING (user_id, local_account_id)
WHERE c.auth_mode = 'antigravityCpaOAuth';
