use super::ClientUserDatabase;
use primerouter_transport::http::client_content::ClientContentCache;
use sha2::{Digest, Sha256};
use sqlx::{Column, Row, any::AnyTypeInfoKind};
use std::io;
impl ClientContentCache for ClientUserDatabase {
    fn read_content(&self, key: &str, owner: Option<&str>) -> io::Result<Option<String>> {
        let db = self.clone();
        let key = format!("{:x}", Sha256::digest(key));
        let owner = owner.map(str::to_owned);
        self.execute(async move {
            let row=sqlx::query("SELECT payload_json FROM client_content_cache WHERE cache_key=? AND (user_id=? OR (user_id IS NULL AND ? IS NULL))")
                .bind(key).bind(owner.clone()).bind(owner).fetch_optional(&db.pool).await.map_err(io::Error::other)?;
            row.map(|row| match row.try_column("payload_json").map_err(io::Error::other)?.type_info().kind() {
                AnyTypeInfoKind::Blob => String::from_utf8(row.try_get::<Vec<u8>,_>("payload_json").map_err(io::Error::other)?).map_err(io::Error::other),
                _=> row.try_get("payload_json").map_err(io::Error::other)
            }).transpose()
        }).map_err(|error|io::Error::other(error.to_string()))
    }
    fn write_content(&self, key: &str, owner: Option<&str>, value: &str) -> io::Result<()> {
        let db = self.clone();
        let key = format!("{:x}", Sha256::digest(key));
        let owner = owner.map(str::to_owned);
        let value = value.to_owned();
        self.execute(async move {
            let _guard = db.acquire_write_guard().await;
            let mysql=db.driver==crate::domain::client_config::ClientStorageDriver::Mysql;
            let sql=if mysql {"INSERT INTO client_content_cache(cache_key,user_id,payload_json,updated_at) VALUES(?,?,?,?) ON DUPLICATE KEY UPDATE payload_json=VALUES(payload_json),updated_at=VALUES(updated_at)"} else {"INSERT INTO client_content_cache(cache_key,user_id,payload_json,updated_at) VALUES(?,?,?,?) ON CONFLICT(cache_key) DO UPDATE SET payload_json=excluded.payload_json,updated_at=excluded.updated_at"};
            let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as i64;
            sqlx::query(sql).bind(key).bind(owner).bind(value).bind(now).execute(&db.pool).await.map_err(io::Error::other)?;
            Ok(())
        }).map_err(|error|io::Error::other(error.to_string()))
    }
}
