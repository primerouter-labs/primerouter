use super::{
    ClientUserDatabase, database_error,
    usage::{row_text, text_column},
};
use crate::domain::{client_config::ClientStorageDriver, error::UserClientResult};
use crate::ports::trust::ClientRouteTeeRegistryStore;

impl ClientRouteTeeRegistryStore for ClientUserDatabase {
    fn load_route_registry(&self, scope: &str) -> UserClientResult<Option<String>> {
        if let Some(cached) = self
            .caches
            .route_tee_registry
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .get(scope)
            .cloned()
        {
            return Ok(cached);
        }
        let database = self.clone();
        let scope = scope.to_owned();
        self.execute(async move {
            let statement = format!(
                "SELECT {} FROM client_route_tee_registry WHERE scope_sha256 = ?",
                text_column(database.driver, "registry_json"),
            );
            let loaded = sqlx::query(&statement)
                .bind(&scope)
                .fetch_optional(&database.pool)
                .await
                .map_err(database_error)?
                .map(|row| row_text(&row, "registry_json", database.driver))
                .transpose()?;
            database
                .caches
                .route_tee_registry
                .write()
                .unwrap_or_else(|error| error.into_inner())
                .insert(scope, loaded.clone());
            Ok(loaded)
        })
    }

    fn save_route_registry(&self, scope: &str, registry_json: &str) -> UserClientResult<()> {
        let database = self.clone();
        let scope = scope.to_owned();
        let registry_json = registry_json.to_owned();
        self.execute(async move {
            let _guard = database.acquire_write_guard().await;
            let statement = match database.driver {
                ClientStorageDriver::Sqlite => "INSERT INTO client_route_tee_registry(scope_sha256, registry_json) VALUES (?, ?) ON CONFLICT(scope_sha256) DO UPDATE SET registry_json=excluded.registry_json",
                ClientStorageDriver::Mysql => "INSERT INTO client_route_tee_registry(scope_sha256, registry_json) VALUES (?, ?) ON DUPLICATE KEY UPDATE registry_json=VALUES(registry_json)",
            };
            sqlx::query(statement)
                .bind(&scope)
                .bind(&registry_json)
                .execute(&database.pool)
                .await
                .map_err(database_error)?;
            database
                .caches
                .route_tee_registry
                .write()
                .unwrap_or_else(|error| error.into_inner())
                .insert(scope, Some(registry_json));
            Ok(())
        })
    }
}
