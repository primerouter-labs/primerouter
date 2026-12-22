CREATE TABLE client_route_tee_registry (
    scope_sha256 CHAR(64) NOT NULL PRIMARY KEY,
    registry_json LONGTEXT NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
