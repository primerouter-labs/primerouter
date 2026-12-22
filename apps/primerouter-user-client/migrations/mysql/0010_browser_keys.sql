-- Only extra keys explicitly linked to this login, never the server's entire inventory.
CREATE TABLE client_session_key (
    session_token_hash char(64) COLLATE utf8mb4_bin NOT NULL,
    api_key_id varchar(191) COLLATE utf8mb4_bin NOT NULL,
    PRIMARY KEY (session_token_hash, api_key_id),
    FOREIGN KEY (session_token_hash) REFERENCES client_web_session(session_token_hash) ON DELETE CASCADE,
    FOREIGN KEY (api_key_id) REFERENCES client_platform_key(api_key_id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;
