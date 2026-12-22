-- Release baseline: current schema for fresh installations.
CREATE TABLE `partner_client_update_owner` (
  `singleton_id` tinyint NOT NULL,
  `user_id` varchar(64) COLLATE utf8mb4_bin NOT NULL,
  PRIMARY KEY (`singleton_id`),
  CONSTRAINT `chk_partner_client_update_owner_singleton` CHECK ((`singleton_id` = 1))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;

CREATE TABLE `partner_client_user` (
  `user_id` varchar(64) NOT NULL,
  `username` varchar(255) DEFAULT NULL,
  `partner_api_key` text NOT NULL,
  `api_key_fingerprint` char(64) NOT NULL,
  `status` varchar(16) NOT NULL,
  `last_validated_at` bigint NOT NULL,
  `created_at` bigint NOT NULL,
  `updated_at` bigint NOT NULL,
  PRIMARY KEY (`user_id`),
  UNIQUE KEY `api_key_fingerprint` (`api_key_fingerprint`),
  CONSTRAINT `chk_partner_client_user_created` CHECK ((`created_at` >= 0)),
  CONSTRAINT `chk_partner_client_user_status` CHECK ((`status` in (_utf8mb4'ACTIVE',_utf8mb4'REVOKED'))),
  CONSTRAINT `chk_partner_client_user_updated` CHECK ((`updated_at` >= `created_at`)),
  CONSTRAINT `chk_partner_client_user_validated` CHECK ((`last_validated_at` >= 0))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `partner_client_web_session` (
  `session_token_hash` char(64) NOT NULL,
  `user_id` varchar(64) NOT NULL,
  `expires_at` bigint NOT NULL,
  `created_at` bigint NOT NULL,
  `last_seen_at` bigint NOT NULL,
  PRIMARY KEY (`session_token_hash`),
  KEY `idx_partner_client_web_session_user_expiry` (`user_id`,`expires_at`),
  CONSTRAINT `fk_web_session_user` FOREIGN KEY (`user_id`) REFERENCES `partner_client_user` (`user_id`) ON DELETE CASCADE,
  CONSTRAINT `chk_web_session_created` CHECK ((`created_at` >= 0)),
  CONSTRAINT `chk_web_session_expiry` CHECK ((`expires_at` > `created_at`)),
  CONSTRAINT `chk_web_session_seen` CHECK ((`last_seen_at` >= `created_at`))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `partner_client_write_lock` (
  `singleton_id` tinyint unsigned NOT NULL,
  PRIMARY KEY (`singleton_id`),
  CONSTRAINT `chk_partner_client_write_lock_singleton` CHECK ((`singleton_id` = 1))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;

CREATE TABLE `partner_content_cache` (
  `cache_key` varchar(64) NOT NULL,
  `user_id` varchar(64) DEFAULT NULL,
  `payload_json` longtext NOT NULL,
  `updated_at` bigint NOT NULL,
  PRIMARY KEY (`cache_key`),
  KEY `user_id` (`user_id`),
  CONSTRAINT `partner_content_cache_ibfk_1` FOREIGN KEY (`user_id`) REFERENCES `partner_client_user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `partner_credential_sync_key` (
  `user_id` varchar(64) NOT NULL,
  `client_instance_id` varchar(128) NOT NULL,
  `sync_key_id` char(64) NOT NULL,
  `private_key_b64` varchar(128) NOT NULL,
  `public_key_b64` varchar(128) NOT NULL,
  `created_at` bigint NOT NULL,
  `updated_at` bigint NOT NULL,
  PRIMARY KEY (`user_id`,`client_instance_id`),
  UNIQUE KEY `uq_partner_credential_sync_key_id` (`user_id`,`sync_key_id`),
  CONSTRAINT `fk_partner_credential_sync_key_user` FOREIGN KEY (`user_id`) REFERENCES `partner_client_user` (`user_id`) ON DELETE CASCADE,
  CONSTRAINT `chk_partner_credential_sync_key_created` CHECK ((`created_at` >= 0)),
  CONSTRAINT `chk_partner_credential_sync_key_updated` CHECK ((`updated_at` >= `created_at`))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `partner_proxy` (
  `user_id` varchar(64) NOT NULL,
  `proxy_id` char(36) NOT NULL,
  `display_name` varchar(128) NOT NULL,
  `protocol` varchar(16) NOT NULL,
  `host` varchar(255) NOT NULL,
  `port` int NOT NULL,
  `username` varchar(255) DEFAULT NULL,
  `password` text,
  `expires_at` bigint DEFAULT NULL,
  `expiry_warn_days` int NOT NULL DEFAULT '7',
  `fallback_mode` varchar(16) NOT NULL,
  `fallback_proxy_id` char(36) DEFAULT NULL,
  `created_at` bigint NOT NULL,
  `updated_at` bigint NOT NULL,
  PRIMARY KEY (`user_id`,`proxy_id`),
  KEY `idx_partner_proxy_name` (`user_id`,`display_name`),
  KEY `fk_partner_proxy_fallback` (`user_id`,`fallback_proxy_id`),
  CONSTRAINT `fk_partner_proxy_fallback` FOREIGN KEY (`user_id`, `fallback_proxy_id`) REFERENCES `partner_proxy` (`user_id`, `proxy_id`),
  CONSTRAINT `fk_partner_proxy_user` FOREIGN KEY (`user_id`) REFERENCES `partner_client_user` (`user_id`) ON DELETE CASCADE,
  CONSTRAINT `chk_partner_proxy_expiry_warn_days` CHECK ((`expiry_warn_days` between 0 and 365)),
  CONSTRAINT `chk_partner_proxy_fallback_mode` CHECK ((`fallback_mode` in (_utf8mb4'NONE',_utf8mb4'DIRECT',_utf8mb4'PROXY'))),
  CONSTRAINT `chk_partner_proxy_fallback_self` CHECK (((`fallback_proxy_id` is null) or (`fallback_proxy_id` <> `proxy_id`))),
  CONSTRAINT `chk_partner_proxy_fallback_value` CHECK ((((`fallback_mode` = _utf8mb4'PROXY') and (`fallback_proxy_id` is not null)) or ((`fallback_mode` <> _utf8mb4'PROXY') and (`fallback_proxy_id` is null)))),
  CONSTRAINT `chk_partner_proxy_port` CHECK ((`port` between 1 and 65535)),
  CONSTRAINT `chk_partner_proxy_protocol` CHECK ((`protocol` in (_utf8mb4'HTTP',_utf8mb4'HTTPS',_utf8mb4'SOCKS5',_utf8mb4'SOCKS5H')))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `partner_proxy_runtime` (
  `user_id` varchar(64) NOT NULL,
  `proxy_id` char(36) NOT NULL,
  `enabled` tinyint NOT NULL DEFAULT '1',
  `probe_status` varchar(16) NOT NULL DEFAULT 'UNTESTED',
  `observed_exit_ip` varchar(64) DEFAULT NULL,
  `country` varchar(128) DEFAULT NULL,
  `country_code` varchar(8) DEFAULT NULL,
  `region` varchar(128) DEFAULT NULL,
  `city` varchar(128) DEFAULT NULL,
  `latency_ms` bigint DEFAULT NULL,
  `last_probe_message` varchar(512) DEFAULT NULL,
  `last_probed_at` bigint DEFAULT NULL,
  `quality_status` varchar(16) DEFAULT NULL,
  `quality_summary` varchar(512) DEFAULT NULL,
  `quality_items_json` text,
  `quality_checked_at` bigint DEFAULT NULL,
  `updated_at` bigint NOT NULL,
  PRIMARY KEY (`user_id`,`proxy_id`),
  CONSTRAINT `fk_partner_proxy_runtime_proxy` FOREIGN KEY (`user_id`, `proxy_id`) REFERENCES `partner_proxy` (`user_id`, `proxy_id`) ON DELETE CASCADE,
  CONSTRAINT `chk_partner_proxy_runtime_enabled` CHECK ((`enabled` in (0,1))),
  CONSTRAINT `chk_partner_proxy_runtime_latency` CHECK (((`latency_ms` is null) or (`latency_ms` >= 0))),
  CONSTRAINT `chk_partner_proxy_runtime_probed` CHECK (((`last_probed_at` is null) or (`last_probed_at` >= 0))),
  CONSTRAINT `chk_partner_proxy_runtime_quality` CHECK (((`quality_status` is null) or (`quality_status` in (_utf8mb4'HEALTHY',_utf8mb4'WARNING',_utf8mb4'FAILED',_utf8mb4'CHALLENGE')))),
  CONSTRAINT `chk_partner_proxy_runtime_status` CHECK ((`probe_status` in (_utf8mb4'UNTESTED',_utf8mb4'SUCCESS',_utf8mb4'FAILED')))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `partner_tee_trust_policy` (
  `user_id` varchar(64) NOT NULL,
  `policy_json` json NOT NULL,
  `updated_at` bigint NOT NULL,
  PRIMARY KEY (`user_id`),
  CONSTRAINT `fk_tee_trust_policy_user` FOREIGN KEY (`user_id`) REFERENCES `partner_client_user` (`user_id`) ON DELETE CASCADE,
  CONSTRAINT `chk_tee_trust_policy_updated` CHECK ((`updated_at` >= 0))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `account_command` (
  `command_seq` bigint NOT NULL AUTO_INCREMENT,
  `command_id` char(36) NOT NULL,
  `user_id` varchar(64) NOT NULL,
  `command_type` varchar(32) NOT NULL,
  `aggregate_key` varchar(512) NOT NULL,
  `local_account_id` char(36) DEFAULT NULL,
  `account_key_snapshot` varchar(255) DEFAULT NULL,
  `credential_registration_id_snapshot` char(36) DEFAULT NULL,
  `runtime_config_revision` bigint DEFAULT NULL,
  `runtime_config_revision_id` char(36) DEFAULT NULL,
  `token_revision` bigint DEFAULT NULL,
  `secret_fingerprint` char(64) DEFAULT NULL,
  `target_worker_name` varchar(128) DEFAULT NULL,
  `idempotency_key` char(36) NOT NULL,
  `priority` int NOT NULL,
  `payload_json` longtext NOT NULL,
  `phase` varchar(32) NOT NULL,
  `recovery` varchar(32) NOT NULL,
  `attempt_count` int NOT NULL DEFAULT '0',
  `next_attempt_at` bigint DEFAULT NULL,
  `claim_id` char(36) DEFAULT NULL,
  `executor_instance_id` char(36) DEFAULT NULL,
  `lease_expires_at` bigint DEFAULT NULL,
  `error_code` varchar(128) DEFAULT NULL,
  `error_message` text,
  `remote_error_json` json DEFAULT NULL,
  `current_failure_attempt_id` varchar(36) DEFAULT NULL,
  `completed_at` bigint DEFAULT NULL,
  `created_at` bigint NOT NULL,
  `updated_at` bigint NOT NULL,
  `running_aggregate_key` varchar(512) GENERATED ALWAYS AS ((case when (`phase` = _utf8mb4'RUNNING') then `aggregate_key` else NULL end)) STORED,
  `biz_code` int DEFAULT NULL,
  `http_code` int DEFAULT NULL,
  PRIMARY KEY (`command_seq`),
  UNIQUE KEY `command_id` (`command_id`),
  UNIQUE KEY `uq_account_command_user_id` (`user_id`,`command_id`),
  UNIQUE KEY `uq_account_command_idempotency` (`user_id`,`idempotency_key`),
  UNIQUE KEY `uq_account_command_running` (`user_id`,`running_aggregate_key`),
  KEY `idx_account_command_due` (`user_id`,`phase`,`next_attempt_at`,`priority`,`command_seq`),
  KEY `idx_account_command_account` (`user_id`,`local_account_id`,`command_seq`),
  CONSTRAINT `fk_account_command_user` FOREIGN KEY (`user_id`) REFERENCES `partner_client_user` (`user_id`) ON DELETE CASCADE,
  CONSTRAINT `chk_account_command_claim` CHECK ((((`phase` = _utf8mb4'RUNNING') and (`claim_id` is not null) and (`executor_instance_id` is not null) and (`lease_expires_at` is not null)) or ((`phase` <> _utf8mb4'RUNNING') and (`claim_id` is null) and (`executor_instance_id` is null) and (`lease_expires_at` is null)))),
  CONSTRAINT `chk_account_command_payload` CHECK (json_valid(`payload_json`)),
  CONSTRAINT `chk_account_command_phase` CHECK ((`phase` in (_utf8mb4'QUEUED',_utf8mb4'RUNNING',_utf8mb4'WAITING',_utf8mb4'SUCCEEDED',_utf8mb4'SUPERSEDED',_utf8mb4'CANCELLED',_utf8mb4'TERMINAL'))),
  CONSTRAINT `chk_account_command_recovery` CHECK ((`recovery` in (_utf8mb4'NONE',_utf8mb4'TIMER',_utf8mb4'WORKER_ONLINE',_utf8mb4'RELAY_RECONCILIATION',_utf8mb4'POLICY_CHANGE',_utf8mb4'PARTNER_AUTHENTICATION',_utf8mb4'REAUTHORIZE',_utf8mb4'REPLACE_CREDENTIAL',_utf8mb4'CLIENT_UPDATE',_utf8mb4'OPERATOR_INTERVENTION'))),
  CONSTRAINT `chk_account_command_type` CHECK ((`command_type` in (_utf8mb4'ENSURE_DEPLOYED',_utf8mb4'DELETE_ACCOUNT',_utf8mb4'SYNC_CONFIGURATION',_utf8mb4'TEE_ROLLOUT')))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `account_command_aggregate_lock` (
  `user_id` varchar(64) NOT NULL,
  `aggregate_key` varchar(512) NOT NULL,
  `updated_at` bigint NOT NULL,
  PRIMARY KEY (`user_id`,`aggregate_key`),
  CONSTRAINT `fk_account_command_aggregate_lock_user` FOREIGN KEY (`user_id`) REFERENCES `partner_client_user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `account_command_attempt` (
  `attempt_id` char(36) NOT NULL,
  `user_id` varchar(64) NOT NULL,
  `command_id` char(36) NOT NULL,
  `attempt_number` int NOT NULL,
  `claim_id` char(36) NOT NULL,
  `executor_instance_id` char(36) NOT NULL,
  `payload_json` longtext NOT NULL,
  `runtime_config_revision_id` char(36) DEFAULT NULL,
  `token_revision` bigint DEFAULT NULL,
  `outcome` varchar(32) NOT NULL,
  `recovery` varchar(32) NOT NULL,
  `error_code` varchar(128) DEFAULT NULL,
  `error_message` text,
  `remote_error_json` json DEFAULT NULL,
  `failure_json` json DEFAULT NULL,
  `retry_at` bigint DEFAULT NULL,
  `started_at` bigint unsigned NOT NULL,
  `finished_at` bigint unsigned DEFAULT NULL,
  `biz_code` int DEFAULT NULL,
  `http_code` int DEFAULT NULL,
  PRIMARY KEY (`attempt_id`),
  UNIQUE KEY `uq_account_command_attempt_user_id` (`user_id`,`attempt_id`),
  UNIQUE KEY `uq_account_command_attempt_claim` (`user_id`,`claim_id`),
  UNIQUE KEY `uq_account_command_attempt_number` (`user_id`,`command_id`,`attempt_number`),
  KEY `idx_account_command_attempt` (`user_id`,`command_id`,`attempt_number`),
  CONSTRAINT `fk_account_command_attempt` FOREIGN KEY (`user_id`, `command_id`) REFERENCES `account_command` (`user_id`, `command_id`) ON DELETE CASCADE,
  CONSTRAINT `chk_account_command_attempt_outcome` CHECK ((`outcome` in (_utf8mb4'RUNNING',_utf8mb4'SUCCEEDED',_utf8mb4'WAITING',_utf8mb4'SUPERSEDED',_utf8mb4'CANCELLED',_utf8mb4'TERMINAL',_utf8mb4'LEASE_EXPIRED'))),
  CONSTRAINT `chk_account_command_attempt_payload` CHECK (json_valid(`payload_json`))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `credential_refresh_result_rejection` (
  `operation_id` char(36) NOT NULL,
  `user_id` varchar(64) NOT NULL,
  `credential_registration_id` char(36) NOT NULL,
  `runtime_config_revision` bigint NOT NULL,
  `previous_token_revision` bigint NOT NULL,
  `token_revision` bigint NOT NULL,
  `reason_code` varchar(128) NOT NULL,
  `reason_message` text NOT NULL,
  `rejected_at` bigint NOT NULL,
  PRIMARY KEY (`operation_id`),
  KEY `fk_refresh_rejection_user` (`user_id`),
  CONSTRAINT `fk_refresh_rejection_user` FOREIGN KEY (`user_id`) REFERENCES `partner_client_user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `local_account` (
  `local_account_id` char(36) NOT NULL,
  `user_id` varchar(64) NOT NULL,
  `account_key` varchar(255) NOT NULL,
  `llm_provider_code` varchar(64) NOT NULL,
  `channel_id` varchar(64) DEFAULT NULL,
  `channel_code` varchar(64) DEFAULT NULL,
  `upstream_account_id` varchar(255) NOT NULL,
  `provider_account_id` varchar(255) DEFAULT NULL,
  `email` varchar(320) DEFAULT NULL,
  `display_name` varchar(255) NOT NULL,
  `created_at` bigint NOT NULL,
  `updated_at` bigint NOT NULL,
  `account_purpose` varchar(24) NOT NULL DEFAULT 'STANDARD',
  `moderation_model` varchar(128) DEFAULT NULL,
  `desired_intent` varchar(32) NOT NULL DEFAULT 'LOCAL_ONLY',
  `target_worker_name` varchar(128) DEFAULT NULL,
  PRIMARY KEY (`local_account_id`),
  UNIQUE KEY `uq_local_account_user_id` (`user_id`,`local_account_id`),
  UNIQUE KEY `uq_local_account_user_key` (`user_id`,`account_key`),
  KEY `idx_local_account_purpose` (`user_id`,`account_purpose`,`updated_at`),
  KEY `idx_local_account_intent` (`user_id`,`desired_intent`,`updated_at` DESC),
  CONSTRAINT `fk_local_account_user` FOREIGN KEY (`user_id`) REFERENCES `partner_client_user` (`user_id`) ON DELETE CASCADE,
  CONSTRAINT `chk_local_account_created` CHECK ((`created_at` >= 0)),
  CONSTRAINT `chk_local_account_intent` CHECK ((`desired_intent` in (_utf8mb4'LOCAL_ONLY',_utf8mb4'ACTIVE',_utf8mb4'DELETE_REQUESTED'))),
  CONSTRAINT `chk_local_account_purpose` CHECK ((`account_purpose` in (_utf8mb4'STANDARD',_utf8mb4'MODERATION'))),
  CONSTRAINT `chk_local_account_updated` CHECK ((`updated_at` >= `created_at`))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `local_account_credential` (
  `user_id` varchar(64) NOT NULL,
  `local_account_id` char(36) NOT NULL,
  `credential_json` longtext NOT NULL,
  `credential_type` varchar(16) NOT NULL,
  `auth_mode` varchar(64) DEFAULT NULL,
  `credential_identity` varchar(255) NOT NULL,
  `credential_identity_type` varchar(64) NOT NULL,
  `secret_fingerprint` char(64) NOT NULL,
  `runtime_config_revision` bigint NOT NULL,
  `token_revision` bigint NOT NULL,
  `runtime_config_revision_id` char(36) NOT NULL,
  `revision_action` varchar(16) NOT NULL,
  `access_token_expires_at` bigint NOT NULL,
  `last_refresh_at` bigint DEFAULT NULL,
  `created_at` bigint NOT NULL,
  `updated_at` bigint NOT NULL,
  PRIMARY KEY (`user_id`,`local_account_id`),
  UNIQUE KEY `uq_runtime_config_revision_id` (`user_id`,`runtime_config_revision_id`),
  CONSTRAINT `fk_credential_account` FOREIGN KEY (`user_id`, `local_account_id`) REFERENCES `local_account` (`user_id`, `local_account_id`) ON DELETE CASCADE,
  CONSTRAINT `chk_credential_created` CHECK ((`created_at` >= 0)),
  CONSTRAINT `chk_credential_expiry` CHECK ((`access_token_expires_at` >= 0)),
  CONSTRAINT `chk_credential_json` CHECK (json_valid(`credential_json`)),
  CONSTRAINT `chk_credential_refresh` CHECK (((`last_refresh_at` is null) or (`last_refresh_at` >= 0))),
  CONSTRAINT `chk_credential_type` CHECK ((`credential_type` in (_utf8mb4'API_KEY',_utf8mb4'OAUTH'))),
  CONSTRAINT `chk_credential_updated` CHECK ((`updated_at` >= `created_at`)),
  CONSTRAINT `chk_revision_action` CHECK ((`revision_action` in (_utf8mb4'register',_utf8mb4'rotate',_utf8mb4'restore',_utf8mb4'egress_change',_utf8mb4'takeover'))),
  CONSTRAINT `chk_runtime_config_revision` CHECK ((`runtime_config_revision` >= 1)),
  CONSTRAINT `chk_token_revision` CHECK ((`token_revision` >= 1))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `local_account_proxy_binding` (
  `user_id` varchar(64) NOT NULL,
  `local_account_id` char(36) NOT NULL,
  `proxy_id` char(36) NOT NULL,
  `created_at` bigint NOT NULL,
  `updated_at` bigint NOT NULL,
  PRIMARY KEY (`user_id`,`local_account_id`),
  KEY `idx_account_proxy_binding_proxy` (`user_id`,`proxy_id`),
  CONSTRAINT `fk_account_proxy_binding_account` FOREIGN KEY (`user_id`, `local_account_id`) REFERENCES `local_account` (`user_id`, `local_account_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_account_proxy_binding_proxy` FOREIGN KEY (`user_id`, `proxy_id`) REFERENCES `partner_proxy` (`user_id`, `proxy_id`) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `local_login_sync` (
  `user_id` varchar(64) NOT NULL,
  `provider` varchar(16) NOT NULL,
  `binding_json` json NOT NULL,
  PRIMARY KEY (`user_id`,`provider`),
  CONSTRAINT `fk_local_login_sync_user` FOREIGN KEY (`user_id`) REFERENCES `partner_client_user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `oauth_authorization_session` (
  `session_id` char(32) NOT NULL,
  `user_id` varchar(64) NOT NULL,
  `state` varchar(255) NOT NULL,
  `code_verifier` varchar(255) NOT NULL,
  `llm_provider_code` varchar(64) NOT NULL,
  `channel_code` varchar(64) NOT NULL,
  `flow` varchar(64) NOT NULL,
  `redirect_uri` text NOT NULL,
  `scope` text NOT NULL,
  `created_at` bigint NOT NULL,
  `expires_at` bigint NOT NULL,
  `consumed_at` bigint DEFAULT NULL,
  PRIMARY KEY (`session_id`),
  UNIQUE KEY `uq_oauth_session_user_id` (`user_id`,`session_id`),
  KEY `idx_oauth_session_expiry` (`user_id`,`expires_at`),
  CONSTRAINT `fk_oauth_session_user` FOREIGN KEY (`user_id`) REFERENCES `partner_client_user` (`user_id`) ON DELETE CASCADE,
  CONSTRAINT `chk_oauth_session_consumed` CHECK (((`consumed_at` is null) or (`consumed_at` >= `created_at`))),
  CONSTRAINT `chk_oauth_session_created` CHECK ((`created_at` >= 0)),
  CONSTRAINT `chk_oauth_session_expiry` CHECK ((`expires_at` > `created_at`))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `partner_account_deletion_tombstone` (
  `operation_id` char(36) NOT NULL,
  `user_id` varchar(64) NOT NULL,
  `credential_registration_id` char(36) NOT NULL,
  `runtime_config_revision` bigint NOT NULL,
  `runtime_config_revision_id` char(36) NOT NULL,
  `completed_at` bigint NOT NULL,
  PRIMARY KEY (`operation_id`),
  UNIQUE KEY `uq_account_deletion_registration` (`user_id`,`credential_registration_id`),
  CONSTRAINT `fk_account_deletion_user` FOREIGN KEY (`user_id`) REFERENCES `partner_client_user` (`user_id`) ON DELETE CASCADE,
  CONSTRAINT `chk_account_deletion_completed` CHECK ((`completed_at` >= 0)),
  CONSTRAINT `chk_account_deletion_revision` CHECK ((`runtime_config_revision` >= 1))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `relay_credential_registration` (
  `credential_registration_id` char(36) NOT NULL,
  `user_id` varchar(64) NOT NULL,
  `local_account_id` char(36) DEFAULT NULL,
  `accepted_runtime_config_revision` bigint DEFAULT NULL,
  `created_at` bigint NOT NULL,
  `updated_at` bigint NOT NULL,
  PRIMARY KEY (`credential_registration_id`),
  UNIQUE KEY `uq_registration_user_id` (`user_id`,`credential_registration_id`),
  UNIQUE KEY `uq_registration_user_account` (`user_id`,`local_account_id`),
  CONSTRAINT `fk_registration_account` FOREIGN KEY (`user_id`, `local_account_id`) REFERENCES `local_account` (`user_id`, `local_account_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_registration_user` FOREIGN KEY (`user_id`) REFERENCES `partner_client_user` (`user_id`) ON DELETE CASCADE,
  CONSTRAINT `chk_registration_created` CHECK ((`created_at` >= 0)),
  CONSTRAINT `chk_registration_revision` CHECK (((`accepted_runtime_config_revision` is null) or (`accepted_runtime_config_revision` >= 1))),
  CONSTRAINT `chk_registration_updated` CHECK ((`updated_at` >= `created_at`))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `account_configuration_intent` (
  `user_id` varchar(64) NOT NULL,
  `credential_registration_id` char(36) NOT NULL,
  `local_account_id` char(36) DEFAULT NULL,
  `routing_enabled` int NOT NULL,
  `public_route_enabled` int NOT NULL,
  `codex_ws_mode` varchar(32) DEFAULT NULL,
  `desired_revision` bigint NOT NULL,
  `applied_revision` bigint NOT NULL DEFAULT '0',
  `account_display_name` varchar(128) DEFAULT NULL,
  `private_space_ids_json` longtext,
  `created_at` bigint NOT NULL,
  `updated_at` bigint NOT NULL,
  PRIMARY KEY (`user_id`,`credential_registration_id`),
  UNIQUE KEY `uq_routing_intent_local_account` (`user_id`,`local_account_id`),
  CONSTRAINT `fk_routing_intent_local_account` FOREIGN KEY (`user_id`, `local_account_id`) REFERENCES `local_account` (`user_id`, `local_account_id`) ON DELETE CASCADE,
  CONSTRAINT `chk_routing_intent_applied` CHECK ((`applied_revision` >= 0)),
  CONSTRAINT `chk_routing_intent_desired` CHECK ((`desired_revision` >= 1)),
  CONSTRAINT `chk_routing_intent_public` CHECK ((`public_route_enabled` in (0,1))),
  CONSTRAINT `chk_routing_intent_routing` CHECK ((`routing_enabled` in (0,1)))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE `attested_worker_binding_snapshot` (
  `binding_id` char(36) NOT NULL,
  `user_id` varchar(64) NOT NULL,
  `credential_registration_id` char(36) NOT NULL,
  `worker_name` varchar(128) DEFAULT NULL,
  `attested_worker_generation` bigint DEFAULT NULL,
  `runtime_config_revision` bigint NOT NULL,
  `created_at` bigint NOT NULL,
  `updated_at` bigint NOT NULL,
  PRIMARY KEY (`binding_id`),
  UNIQUE KEY `uq_binding_user_id` (`user_id`,`binding_id`),
  UNIQUE KEY `uq_binding_user_registration` (`user_id`,`credential_registration_id`),
  CONSTRAINT `fk_binding_registration` FOREIGN KEY (`user_id`, `credential_registration_id`) REFERENCES `relay_credential_registration` (`user_id`, `credential_registration_id`) ON DELETE CASCADE,
  CONSTRAINT `chk_binding_created` CHECK ((`created_at` >= 0)),
  CONSTRAINT `chk_binding_generation` CHECK (((`attested_worker_generation` is null) or (`attested_worker_generation` >= 1))),
  CONSTRAINT `chk_binding_revision` CHECK ((`runtime_config_revision` >= 1)),
  CONSTRAINT `chk_binding_updated` CHECK ((`updated_at` >= `created_at`))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

INSERT INTO partner_client_write_lock(singleton_id) VALUES (1);
