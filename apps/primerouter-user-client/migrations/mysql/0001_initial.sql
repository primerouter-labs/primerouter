-- Release baseline: current schema for fresh installations.
CREATE TABLE `client_agent_rule_cache` (
  `relay_url` varchar(512) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NOT NULL,
  `envelope_json` longtext COLLATE utf8mb4_bin NOT NULL,
  `updated_at` bigint NOT NULL,
  PRIMARY KEY (`relay_url`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;

CREATE TABLE `client_public_protocol_cache` (
  `relay_url` varchar(512) COLLATE utf8mb4_bin NOT NULL,
  `envelope_json` longtext COLLATE utf8mb4_bin NOT NULL,
  `updated_at` bigint NOT NULL,
  PRIMARY KEY (`relay_url`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;

CREATE TABLE `client_update_owner` (
  `singleton_id` tinyint NOT NULL,
  `user_id` varchar(191) COLLATE utf8mb4_bin NOT NULL,
  PRIMARY KEY (`singleton_id`),
  CONSTRAINT `chk_client_update_owner_singleton` CHECK ((`singleton_id` = 1))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;

CREATE TABLE `client_user` (
  `user_id` varchar(191) COLLATE utf8mb4_bin NOT NULL,
  `username` varchar(320) COLLATE utf8mb4_bin DEFAULT NULL,
  `created_at` bigint unsigned NOT NULL,
  `updated_at` bigint unsigned NOT NULL,
  PRIMARY KEY (`user_id`),
  CONSTRAINT `chk_client_user_updated` CHECK ((`updated_at` >= `created_at`))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;

CREATE TABLE client_platform_key (
    api_key_id varchar(191) COLLATE utf8mb4_bin PRIMARY KEY,
    user_id varchar(191) COLLATE utf8mb4_bin NOT NULL,
    api_key_name varchar(64) COLLATE utf8mb4_bin,
    client_api_key text COLLATE utf8mb4_bin NOT NULL,
    api_key_fingerprint char(64) COLLATE utf8mb4_bin NOT NULL UNIQUE,
    created_at bigint unsigned NOT NULL,
    updated_at bigint unsigned NOT NULL,
    FOREIGN KEY (user_id) REFERENCES client_user(user_id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;
CREATE TABLE `client_web_session` (
  `session_token_hash` char(64) COLLATE utf8mb4_bin NOT NULL,
  `api_key_id` varchar(191) COLLATE utf8mb4_bin NOT NULL,
  `user_id` varchar(191) COLLATE utf8mb4_bin NOT NULL,
  `expires_at` bigint unsigned NOT NULL,
  `created_at` bigint unsigned NOT NULL,
  `last_seen_at` bigint unsigned NOT NULL,
  PRIMARY KEY (`session_token_hash`),
  KEY `idx_client_web_session_owner_expiry` (`user_id`,`expires_at`),
  CONSTRAINT `fk_client_web_session_platform` FOREIGN KEY (`api_key_id`) REFERENCES client_platform_key(api_key_id),
  CONSTRAINT `fk_client_web_session_user` FOREIGN KEY (`user_id`) REFERENCES `client_user` (`user_id`) ON DELETE CASCADE,
  CONSTRAINT `chk_client_web_session_expiry` CHECK ((`expires_at` > `created_at`)),
  CONSTRAINT `chk_client_web_session_seen` CHECK ((`last_seen_at` >= `created_at`))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;

CREATE TABLE `client_content_cache` (
  `cache_key` varchar(64) COLLATE utf8mb4_bin NOT NULL,
  `user_id` varchar(191) COLLATE utf8mb4_bin DEFAULT NULL,
  `payload_json` longtext COLLATE utf8mb4_bin NOT NULL,
  `updated_at` bigint NOT NULL,
  PRIMARY KEY (`cache_key`),
  KEY `user_id` (`user_id`),
  CONSTRAINT `client_content_cache_ibfk_1` FOREIGN KEY (`user_id`) REFERENCES `client_user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;

CREATE TABLE `client_local_key` (
  `user_id` varchar(191) COLLATE utf8mb4_bin NOT NULL,
  `local_key_id` varchar(96) COLLATE utf8mb4_bin NOT NULL,
  `api_key_id` varchar(191) COLLATE utf8mb4_bin NOT NULL,
  `label` varchar(255) COLLATE utf8mb4_bin NOT NULL,
  `local_key_value` varchar(191) COLLATE utf8mb4_bin NOT NULL,
  `policy_json` json NOT NULL,
  `created_at` bigint unsigned NOT NULL,
  `updated_at` bigint unsigned NOT NULL,
  PRIMARY KEY (`user_id`,`local_key_id`),
  UNIQUE KEY `local_key_value` (`local_key_value`),
  KEY `idx_client_local_key_owner_created` (`user_id`,`created_at`),
  KEY `idx_client_local_key_platform` (`user_id`,`api_key_id`,`created_at`),
  CONSTRAINT `fk_client_local_key_platform` FOREIGN KEY (`api_key_id`) REFERENCES client_platform_key(api_key_id),
  CONSTRAINT `fk_client_local_key_user` FOREIGN KEY (`user_id`) REFERENCES `client_user` (`user_id`) ON DELETE CASCADE,
  CONSTRAINT `chk_client_local_key_updated` CHECK ((`updated_at` >= `created_at`))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;

CREATE TABLE `client_request_record` (
  `user_id` varchar(191) COLLATE utf8mb4_bin NOT NULL,
  `request_id` varchar(64) COLLATE utf8mb4_bin NOT NULL,
  `started_at_ms` bigint unsigned NOT NULL,
  `completed_at_ms` bigint unsigned DEFAULT NULL,
  `duration_ms` bigint unsigned DEFAULT NULL,
  `method` varchar(16) COLLATE utf8mb4_bin NOT NULL,
  `path` varchar(1024) COLLATE utf8mb4_bin NOT NULL,
  `protocol` varchar(32) COLLATE utf8mb4_bin NOT NULL,
  `provider` varchar(64) COLLATE utf8mb4_bin NOT NULL,
  `model` varchar(255) COLLATE utf8mb4_bin DEFAULT NULL,
  `local_key_id` varchar(96) COLLATE utf8mb4_bin DEFAULT NULL,
  `local_key_label` varchar(255) COLLATE utf8mb4_bin DEFAULT NULL,
  `status` varchar(16) COLLATE utf8mb4_bin NOT NULL,
  `http_status` smallint unsigned DEFAULT NULL,
  `error_code` varchar(128) COLLATE utf8mb4_bin DEFAULT NULL,
  `biz_code` int DEFAULT NULL,
  `message` text COLLATE utf8mb4_bin,
  `diagnostic` text COLLATE utf8mb4_bin,
  `remote_error_json` json DEFAULT NULL,
  `public_http_status` smallint unsigned DEFAULT NULL,
  `public_message` text COLLATE utf8mb4_bin,
  PRIMARY KEY (`user_id`,`request_id`),
  KEY `idx_client_request_record_owner_started` (`user_id`,`started_at_ms`),
  KEY `idx_client_request_record_owner_key_started` (`user_id`,`local_key_id`,`started_at_ms` DESC),
  CONSTRAINT `fk_client_request_record_user` FOREIGN KEY (`user_id`) REFERENCES `client_user` (`user_id`) ON DELETE CASCADE,
  CONSTRAINT `chk_client_request_record_status` CHECK ((`status` in (_utf8mb4'in_progress',_utf8mb4'succeeded',_utf8mb4'failed')))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;

CREATE TABLE `client_tee_trust_policy` (
  `user_id` varchar(191) COLLATE utf8mb4_bin NOT NULL,
  `policy_json` json NOT NULL,
  `updated_at` bigint unsigned NOT NULL,
  PRIMARY KEY (`user_id`),
  CONSTRAINT `fk_client_tee_trust_user` FOREIGN KEY (`user_id`) REFERENCES `client_user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;

CREATE TABLE `client_usage_record` (
  `user_id` varchar(191) COLLATE utf8mb4_bin NOT NULL,
  `instance_id` varchar(36) COLLATE utf8mb4_bin NOT NULL,
  `request_id` varchar(128) COLLATE utf8mb4_bin NOT NULL,
  `revision` bigint NOT NULL,
  `record_json` longtext COLLATE utf8mb4_bin NOT NULL,
  `local_record_json` longtext COLLATE utf8mb4_bin,
  `relay_record_json` longtext COLLATE utf8mb4_bin,
  `created_at_ms` bigint NOT NULL,
  `status` varchar(40) COLLATE utf8mb4_bin NOT NULL,
  `pending` tinyint(1) NOT NULL DEFAULT '0',
  `provider_id` varchar(128) COLLATE utf8mb4_bin NOT NULL,
  `provider_label` varchar(255) COLLATE utf8mb4_bin NOT NULL,
  `channel_id` varchar(128) COLLATE utf8mb4_bin DEFAULT NULL,
  `channel_label` varchar(255) COLLATE utf8mb4_bin DEFAULT NULL,
  `model` varchar(255) COLLATE utf8mb4_bin NOT NULL,
  `model_label` varchar(255) COLLATE utf8mb4_bin NOT NULL,
  `api_key_id` varchar(128) COLLATE utf8mb4_bin DEFAULT NULL,
  `api_key_label` varchar(255) COLLATE utf8mb4_bin DEFAULT NULL,
  `request_type` varchar(40) COLLATE utf8mb4_bin NOT NULL,
  `route_source_type` varchar(40) COLLATE utf8mb4_bin NOT NULL,
  `private_space_id` varchar(128) COLLATE utf8mb4_bin DEFAULT NULL,
  `private_space_label` varchar(255) COLLATE utf8mb4_bin DEFAULT NULL,
  `search_text` text COLLATE utf8mb4_bin NOT NULL,
  PRIMARY KEY (`user_id`,`instance_id`,`request_id`),
  KEY `idx_usage_record_time` (`user_id`,`instance_id`,`created_at_ms` DESC,`request_id` DESC),
  KEY `idx_usage_record_status` (`user_id`,`instance_id`,`status`),
  KEY `idx_usage_record_pending` (`user_id`,`instance_id`,`pending`),
  CONSTRAINT `client_usage_record_ibfk_1` FOREIGN KEY (`user_id`) REFERENCES `client_user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;

CREATE TABLE `client_usage_sync` (
  `user_id` varchar(191) COLLATE utf8mb4_bin NOT NULL,
  `instance_id` varchar(36) COLLATE utf8mb4_bin NOT NULL,
  `sync_cursor` text COLLATE utf8mb4_bin,
  `epoch` varchar(36) COLLATE utf8mb4_bin DEFAULT NULL,
  `revision` bigint NOT NULL DEFAULT '0',
  `initial_complete` tinyint(1) NOT NULL DEFAULT '0',
  `synced_at_ms` bigint DEFAULT NULL,
  PRIMARY KEY (`user_id`,`instance_id`),
  CONSTRAINT `client_usage_sync_ibfk_1` FOREIGN KEY (`user_id`) REFERENCES `client_user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;

CREATE TABLE `client_usage_detail` (
  `user_id` varchar(191) COLLATE utf8mb4_bin NOT NULL,
  `instance_id` varchar(36) COLLATE utf8mb4_bin NOT NULL,
  `request_id` varchar(128) COLLATE utf8mb4_bin NOT NULL,
  `revision` bigint NOT NULL,
  `detail_json` longtext COLLATE utf8mb4_bin NOT NULL,
  `fetched_at_ms` bigint NOT NULL,
  PRIMARY KEY (`user_id`,`instance_id`,`request_id`),
  KEY `idx_usage_detail_age` (`user_id`,`instance_id`,`fetched_at_ms`),
  CONSTRAINT `client_usage_detail_ibfk_1` FOREIGN KEY (`user_id`, `instance_id`, `request_id`) REFERENCES `client_usage_record` (`user_id`, `instance_id`, `request_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;

CREATE TABLE client_request_evidence (
    user_id VARCHAR(191) COLLATE utf8mb4_bin NOT NULL,
    instance_id VARCHAR(36) NOT NULL,
    request_id VARCHAR(128) NOT NULL,
    kind VARCHAR(24) NOT NULL,
    payload_sha256 VARCHAR(64) NOT NULL,
    payload_json LONGTEXT NOT NULL,
    locally_verified INTEGER NOT NULL DEFAULT 0,
    recorded_at_ms BIGINT NOT NULL,
    PRIMARY KEY(user_id, instance_id, request_id, kind, payload_sha256),
    FOREIGN KEY(user_id) REFERENCES client_user(user_id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;
