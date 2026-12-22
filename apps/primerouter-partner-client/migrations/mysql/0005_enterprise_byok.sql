-- Enterprise org partner key metadata and isolated BYOK account metadata.
ALTER TABLE `partner_client_user`
    ADD COLUMN `org_id` varchar(64) DEFAULT NULL,
    ADD COLUMN `org_slug` varchar(128) DEFAULT NULL,
    ADD COLUMN `org_name` varchar(255) DEFAULT NULL;

CREATE TABLE `local_byok_account` (
  `byok_account_id` char(36) NOT NULL,
  `user_id` varchar(64) NOT NULL,
  `org_id` varchar(64) NOT NULL,
  `llm_provider_code` varchar(64) NOT NULL,
  `channel_id` varchar(64) NOT NULL,
  `channel_code` varchar(64) NOT NULL,
  `custom_channel_id` varchar(64) DEFAULT NULL,
  `account_display_name` varchar(255) NOT NULL,
  `credential_registration_id` char(36) DEFAULT NULL,
  `egress_source` varchar(32) NOT NULL,
  `proxy_id` char(36) DEFAULT NULL,
  `created_at` bigint NOT NULL,
  `updated_at` bigint NOT NULL,
  PRIMARY KEY (`byok_account_id`),
  UNIQUE KEY `uq_local_byok_account_registration` (`user_id`, `credential_registration_id`),
  KEY `idx_local_byok_account_user_org` (`user_id`, `org_id`, `updated_at`),
  CONSTRAINT `fk_local_byok_account_user` FOREIGN KEY (`user_id`) REFERENCES `partner_client_user` (`user_id`) ON DELETE CASCADE,
  CONSTRAINT `chk_local_byok_account_created` CHECK ((`created_at` >= 0)),
  CONSTRAINT `chk_local_byok_account_updated` CHECK ((`updated_at` >= `created_at`))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;
