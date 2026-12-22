ALTER TABLE client_platform_key RENAME COLUMN codex_service_tier TO openai_speed_mode;
ALTER TABLE client_platform_key ADD COLUMN anthropic_speed_mode varchar(32) NULL;
