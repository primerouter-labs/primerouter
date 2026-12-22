use crate::{
    domain::{
        error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult},
        local_login::LocalLoginBinding,
    },
    infrastructure::database::PartnerDatabase,
    ports::local_login::LocalLoginRepository,
};
use sqlx::Row;

impl LocalLoginRepository for PartnerDatabase {
    fn bindings(&self, user_id: &str) -> PartnerClientResult<Vec<LocalLoginBinding>> {
        let pool = self.pool().clone();
        let user = user_id.to_string();
        let driver = self.driver();
        self.execute_blocking(async move {
            let rows = sqlx::query(
                "SELECT CAST(binding_json AS CHAR) FROM local_login_sync WHERE user_id = ?",
            )
            .bind(user)
            .fetch_all(&pool)
            .await
            .map_err(std::io::Error::other)?;
            rows.into_iter()
                .map(|row| {
                    let encoded = match driver {
                        crate::application::config::PartnerStorageDriver::Sqlite => {
                            row.try_get::<String, _>(0).map_err(std::io::Error::other)?
                        }
                        crate::application::config::PartnerStorageDriver::Mysql => {
                            String::from_utf8(
                                row.try_get::<Vec<u8>, _>(0)
                                    .map_err(std::io::Error::other)?,
                            )
                            .map_err(std::io::Error::other)?
                        }
                    };
                    serde_json::from_str(&encoded).map_err(std::io::Error::other)
                })
                .collect()
        })
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::LocalAccountStoreReadFailed,
                format!("local login bindings could not be read: {error}"),
            )
            .with_source(error)
        })
    }

    fn save(&self, user_id: &str, binding: &LocalLoginBinding) -> PartnerClientResult<()> {
        let pool = self.pool().clone();
        let user = user_id.to_string();
        let provider = binding.provider.key();
        let json = serde_json::to_string(binding).map_err(|_| {
            PartnerClientError::new(
                PartnerClientApiStatus::LocalAccountStoreWriteFailed,
                "invalid local login binding",
            )
        })?;
        let statement = match self.driver() {
            crate::application::config::PartnerStorageDriver::Sqlite => {
                "INSERT INTO local_login_sync(user_id, provider, binding_json) VALUES (?, ?, ?) ON CONFLICT(user_id, provider) DO UPDATE SET binding_json = excluded.binding_json"
            }
            crate::application::config::PartnerStorageDriver::Mysql => {
                "INSERT INTO local_login_sync(user_id, provider, binding_json) VALUES (?, ?, ?) ON DUPLICATE KEY UPDATE binding_json = VALUES(binding_json)"
            }
        };
        self.execute_blocking(async move {
            sqlx::query(statement)
                .bind(user)
                .bind(provider)
                .bind(json)
                .execute(&pool)
                .await
                .map_err(std::io::Error::other)?;
            Ok(())
        })
        .map_err(|_| {
            PartnerClientError::new(
                PartnerClientApiStatus::LocalAccountStoreWriteFailed,
                "local login binding could not be stored",
            )
        })
    }

    fn delete(
        &self,
        user_id: &str,
        provider: crate::domain::local_login::LocalLoginProvider,
    ) -> PartnerClientResult<()> {
        let pool = self.pool().clone();
        let user = user_id.to_string();
        let provider = provider.key();
        self.execute_blocking(async move {
            sqlx::query("DELETE FROM local_login_sync WHERE user_id = ? AND provider = ?")
                .bind(user)
                .bind(provider)
                .execute(&pool)
                .await
                .map_err(std::io::Error::other)?;
            Ok(())
        })
        .map_err(|_| {
            PartnerClientError::new(
                PartnerClientApiStatus::LocalAccountStoreWriteFailed,
                "local login binding could not be removed",
            )
        })
    }
}
