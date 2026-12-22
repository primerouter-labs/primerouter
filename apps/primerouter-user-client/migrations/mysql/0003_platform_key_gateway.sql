ALTER TABLE client_platform_key ADD COLUMN gateway_credential varchar(96) COLLATE utf8mb4_bin NULL;
CREATE UNIQUE INDEX idx_client_platform_key_gateway ON client_platform_key (gateway_credential);
DROP TABLE client_local_key;
