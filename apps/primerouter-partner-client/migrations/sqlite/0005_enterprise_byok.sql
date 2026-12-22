-- Enterprise org partner key metadata and isolated BYOK account metadata.
ALTER TABLE partner_client_user ADD COLUMN org_id TEXT;
ALTER TABLE partner_client_user ADD COLUMN org_slug TEXT;
ALTER TABLE partner_client_user ADD COLUMN org_name TEXT;

CREATE TABLE local_byok_account (
    byok_account_id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL,
    org_id TEXT NOT NULL,
    llm_provider_code TEXT NOT NULL,
    channel_id TEXT NOT NULL,
    channel_code TEXT NOT NULL,
    custom_channel_id TEXT,
    account_display_name TEXT NOT NULL,
    credential_registration_id TEXT,
    egress_source TEXT NOT NULL,
    proxy_id TEXT,
    created_at INTEGER NOT NULL CHECK(created_at >= 0),
    updated_at INTEGER NOT NULL CHECK(updated_at >= created_at),
    FOREIGN KEY(user_id) REFERENCES partner_client_user(user_id) ON DELETE CASCADE
);

CREATE INDEX idx_local_byok_account_user_org ON local_byok_account(user_id, org_id, updated_at);
CREATE UNIQUE INDEX uq_local_byok_account_registration
    ON local_byok_account(user_id, credential_registration_id)
    WHERE credential_registration_id IS NOT NULL;
