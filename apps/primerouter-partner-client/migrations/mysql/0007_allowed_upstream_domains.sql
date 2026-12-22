ALTER TABLE local_account ADD COLUMN allowed_upstream_domains_json TEXT NULL;
ALTER TABLE local_account ADD COLUMN allowed_upstream_domains_exact TINYINT(1) NOT NULL DEFAULT 0;
ALTER TABLE local_byok_account ADD COLUMN allowed_upstream_domains_json TEXT NULL;
