-- Old registrations have no local proof of the revision used by their Worker.
ALTER TABLE local_byok_account ADD COLUMN runtime_config_revision INTEGER;
CREATE INDEX idx_byok_egress_binding ON local_byok_account(user_id, proxy_id, credential_registration_id, runtime_config_revision);
