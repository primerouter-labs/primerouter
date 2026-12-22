-- A global account may have a different display name in each organization.
-- Only a session resolved for this credential can supply its name.
ALTER TABLE client_platform_key ADD COLUMN display_name VARCHAR(255) NULL;
