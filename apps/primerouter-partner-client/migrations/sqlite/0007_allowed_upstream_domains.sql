ALTER TABLE local_account ADD COLUMN allowed_upstream_domains_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE local_account ADD COLUMN allowed_upstream_domains_exact INTEGER NOT NULL DEFAULT 0;
ALTER TABLE local_byok_account ADD COLUMN allowed_upstream_domains_json TEXT NOT NULL DEFAULT '[]';
