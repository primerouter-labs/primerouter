#!/usr/bin/env bash
set -euo pipefail

PARTNER_DB="${MYSQL_PARTNER_DATABASE:-primerouter_partner}"
USER_DB="${MYSQL_USER_DATABASE:-primerouter_user}"
APP_USER="${MYSQL_USER:-primerouter}"

mysql -u root -p"${MYSQL_ROOT_PASSWORD}" <<SQL
CREATE DATABASE IF NOT EXISTS \`${PARTNER_DB}\` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
CREATE DATABASE IF NOT EXISTS \`${USER_DB}\` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
GRANT ALL PRIVILEGES ON \`${PARTNER_DB}\`.* TO '${APP_USER}'@'%';
GRANT ALL PRIVILEGES ON \`${USER_DB}\`.* TO '${APP_USER}'@'%';
FLUSH PRIVILEGES;
SQL
