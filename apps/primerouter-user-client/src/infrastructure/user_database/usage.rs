use super::{ClientUserDatabase, database_error};
use crate::domain::{client_config::ClientStorageDriver, error::UserClientResult, usage::*};
use crate::ports::usage::ClientUsageStore;
use serde_json::{Value, json};
use sqlx::{
    Any, Column, QueryBuilder, Row,
    any::{AnyRow, AnyTypeInfoKind},
};
use std::io;

pub(super) fn optional_row_text(
    row: &AnyRow,
    column: &str,
    _driver: ClientStorageDriver,
) -> io::Result<Option<String>> {
    match row
        .try_column(column)
        .map_err(database_error)?
        .type_info()
        .kind()
    {
        AnyTypeInfoKind::Blob => row
            .try_get::<Option<Vec<u8>>, _>(column)
            .map_err(database_error)?
            .map(|bytes| String::from_utf8(bytes).map_err(io::Error::other))
            .transpose(),
        _ => row.try_get(column).map_err(database_error),
    }
}
pub(super) fn row_text(
    row: &AnyRow,
    column: &str,
    driver: ClientStorageDriver,
) -> io::Result<String> {
    optional_row_text(row, column, driver)?
        .ok_or_else(|| io::Error::other("Required usage payload is missing"))
}

pub(super) fn text_column(driver: ClientStorageDriver, name: &str) -> String {
    text_column_expr(driver, name, name)
}

pub(super) fn text_column_expr(driver: ClientStorageDriver, expr: &str, alias: &str) -> String {
    if driver == ClientStorageDriver::Mysql {
        format!("CAST({expr} AS CHAR) AS {alias}")
    } else if expr == alias {
        alias.into()
    } else {
        format!("{expr} AS {alias}")
    }
}

fn record_usage_option(
    target: &mut std::collections::BTreeMap<String, String>,
    id: Option<String>,
    label: Option<String>,
) {
    let Some(id) = id.filter(|value| !value.is_empty()) else {
        return;
    };
    let label = label
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| id.clone());
    match target.entry(id) {
        std::collections::btree_map::Entry::Vacant(slot) => {
            slot.insert(label);
        }
        std::collections::btree_map::Entry::Occupied(mut slot) => {
            let key = slot.key();
            let current_is_raw = slot.get() == key;
            let incoming_is_raw = &label == key;
            if (current_is_raw && !incoming_is_raw)
                || (current_is_raw == incoming_is_raw && label < *slot.get())
            {
                *slot.get_mut() = label;
            }
        }
    }
}

fn usage_option_array(options: std::collections::BTreeMap<String, String>) -> Value {
    Value::Array(
        options
            .into_iter()
            .map(|(id, label)| json!({"id": id, "label": label}))
            .collect(),
    )
}
pub(super) fn payload_time(value: &Value) -> io::Result<i64> {
    let created_at = value["createdAt"].as_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Usage snapshot has no createdAt",
        )
    })?;
    chrono::DateTime::parse_from_rfc3339(created_at)
        .map(|date| date.timestamp_millis())
        .map_err(io::Error::other)
}
fn scoped_query(
    driver: ClientStorageDriver,
    prefix: &str,
    scope: &UsageScope,
    query: &ClientUsageQuery,
) -> QueryBuilder<'static, Any> {
    let mut sql = QueryBuilder::new(prefix.to_owned());
    sql.push(" WHERE user_id=")
        .push_bind(scope.user_id.clone())
        .push(" AND instance_id=")
        .push_bind(scope.instance_id.clone())
        .push(" AND login_key_id=")
        .push_bind(scope.login_key_id.clone());
    for (key, column) in [
        ("status", "status"),
        ("llmProviderId", "provider_id"),
        ("channelId", "channel_id"),
        ("model", "model"),
        ("apiKeyId", "api_key_id"),
        ("requestType", "request_type"),
        ("routeSourceType", "route_source_type"),
        ("privateSpaceId", "private_space_id"),
    ] {
        if let Some(value) = query.filters.get(key).filter(|value| !value.is_empty()) {
            sql.push(format!(" AND {column}=")).push_bind(value.clone());
        }
    }
    if let Some(tier) = query.filters.get("serviceTier") {
        // Match the frozen settlement tier first, including records synced before billedServiceTier.
        let extract = |path: &str| {
            let json = format!("json_extract(record_json, '{path}')");
            if driver == ClientStorageDriver::Mysql {
                format!("nullif(json_unquote({json}), 'null')")
            } else {
                json
            }
        };
        sql.push(format!(
            " AND lower(coalesce(nullif(trim({}), ''), nullif(trim({}), ''), nullif(trim({}), '')))",
            extract("$.billedServiceTier"),
            extract("$.chargeBreakdown.serviceTier"),
            extract("$.actualServiceTier"),
        ));
        if tier == crate::domain::usage::SERVICE_TIER_UNREPORTED {
            sql.push(" IS NULL");
        } else {
            use primerouter_core::protocol::ServiceTier;
            match ServiceTier::parse(tier) {
                Some(ServiceTier::Standard) if tier == ServiceTier::Standard.as_str() => {
                    sql.push(format!(" IN ('default', '{}')", ServiceTier::Standard.as_str()))
                }
                Some(ServiceTier::Fast) if tier == ServiceTier::Fast.as_str() => sql.push(
                    format!(
                        " IN ('{}', '{}')",
                        ServiceTier::Priority.as_str(),
                        ServiceTier::Fast.as_str()
                    ),
                ),
                _ => sql.push(" = ").push_bind(tier.clone()),
            };
        }
    }
    for (key, operator) in [("createdFrom", ">="), ("createdTo", "<=")] {
        if let Some(value) = query
            .filters
            .get(key)
            .and_then(|value| value.parse::<i64>().ok())
        {
            sql.push(format!(" AND created_at_ms{operator}"))
                .push_bind(value);
        }
    }
    if let Some(value) = query
        .filters
        .get("keyword")
        .filter(|value| !value.is_empty())
    {
        let pattern = value
            .to_lowercase()
            .replace('^', "^^")
            .replace('%', "^%")
            .replace('_', "^_");
        sql.push(" AND (search_text LIKE ")
            .push_bind(format!("%{pattern}%"))
            .push(" ESCAPE '^'");
        if !query.matching_model_ids.is_empty() {
            sql.push(" OR model IN (");
            let mut ids = sql.separated(", ");
            for id in &query.matching_model_ids {
                ids.push_bind(id.clone());
            }
            sql.push(")");
        }
        sql.push(")");
    }
    sql
}

impl ClientUsageStore for ClientUserDatabase {
    fn state(&self, scope: &UsageScope) -> UserClientResult<ClientUsageSyncState> {
        if let Some(cached) = self
            .caches
            .usage_sync_states
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .get(scope)
            .cloned()
        {
            return Ok(cached);
        }
        let db = self.clone();
        let scope = scope.clone();
        self.execute(async move {
            let gen_before = db.caches.usage_gen();
            let sql=format!("SELECT {},{},revision,CASE WHEN initial_complete THEN 1 ELSE 0 END AS initial_complete,synced_at_ms FROM client_usage_sync WHERE user_id=? AND instance_id=? AND login_key_id=?",text_column(db.driver,"sync_cursor"),text_column(db.driver,"epoch"));
            let row=sqlx::query(&sql).bind(&scope.user_id).bind(&scope.instance_id).bind(&scope.login_key_id).fetch_optional(&db.pool).await.map_err(database_error)?;
            let state = match row {
                None => ClientUsageSyncState::default(),
                Some(row) => ClientUsageSyncState {
                    cursor: optional_row_text(&row, "sync_cursor", db.driver)?,
                    epoch: optional_row_text(&row, "epoch", db.driver)?,
                    revision: row.try_get::<i64, _>("revision").map_err(database_error)? as u64,
                    initial_complete: row.try_get::<i64, _>("initial_complete").map_err(database_error)? != 0,
                    synced_at_ms: row.try_get::<Option<i64>, _>("synced_at_ms").map_err(database_error)?.map(|n| n as u64),
                },
            };
            if db.caches.usage_gen() == gen_before {
                db.caches
                    .usage_sync_states
                    .write()
                    .unwrap_or_else(|error| error.into_inner())
                    .insert(scope, state.clone());
            }
            Ok(state)
        })
    }
    fn apply(
        &self,
        scope: &UsageScope,
        expected_cursor: Option<&str>,
        batch: &ClientUsageSyncBatch,
        now_ms: u64,
    ) -> UserClientResult<bool> {
        let db = self.clone();
        let scope = scope.clone();
        let expected = expected_cursor.map(str::to_owned);
        let batch = batch.clone();
        self.execute(async move {
            let mut wtx = db.begin_write().await?;
            let insert=if db.driver==ClientStorageDriver::Mysql {"INSERT IGNORE"} else {"INSERT OR IGNORE"};
            sqlx::query(&format!("{insert} INTO client_usage_sync(user_id,instance_id,login_key_id) VALUES(?,?,?)")).bind(&scope.user_id).bind(&scope.instance_id).bind(&scope.login_key_id).execute(&mut **wtx.tx()).await.map_err(database_error)?;
            let locked=if db.driver==ClientStorageDriver::Mysql {" FOR UPDATE"} else {""};
            let sql=format!("SELECT {},{},CASE WHEN initial_complete THEN 1 ELSE 0 END AS initial_complete,synced_at_ms FROM client_usage_sync WHERE user_id=? AND instance_id=? AND login_key_id=?{locked}",text_column(db.driver,"sync_cursor"),text_column(db.driver,"epoch"));
            let row=sqlx::query(&sql).bind(&scope.user_id).bind(&scope.instance_id).bind(&scope.login_key_id).fetch_one(&mut **wtx.tx()).await.map_err(database_error)?;
            if optional_row_text(&row,"sync_cursor",db.driver)? != expected { return Ok(false); }
            let reset=batch.reset||optional_row_text(&row,"epoch",db.driver)?.as_deref().is_some_and(|epoch|epoch!=batch.epoch);
            let complete=!batch.has_more||(!reset&&row.try_get::<i64,_>("initial_complete").map_err(database_error)?!=0);
            let synced_at=if !batch.has_more {Some(now_ms as i64)} else if reset {None} else {row.try_get::<Option<i64>,_>("synced_at_ms").map_err(database_error)?};
            if reset {
                let ids = sqlx::query_scalar::<_,String>("SELECT request_id FROM client_usage_record WHERE user_id=? AND instance_id=? AND login_key_id=?")
                    .bind(&scope.user_id).bind(&scope.instance_id).bind(&scope.login_key_id).fetch_all(&mut **wtx.tx()).await.map_err(database_error)?;
                for id in ids {
                    let (local, _) = super::usage_journal::components(&db, wtx.tx(), &scope, &id).await?;
                    super::usage_journal::write_index(&db, wtx.tx(), &scope, &id, local.as_ref(), None).await?;
                }
            }
            for item in &batch.items {
                let (local, _) = super::usage_journal::components(&db, wtx.tx(), &scope, &item.request_id).await?;
                if local.is_none() { continue; }
                super::usage_journal::write_index(&db, wtx.tx(), &scope, &item.request_id,
                    local.as_ref(), if item.deleted { None } else { item.record.as_ref() }).await?;
            }
            sqlx::query("UPDATE client_usage_sync SET sync_cursor=?,epoch=?,revision=?,initial_complete=?,synced_at_ms=? WHERE user_id=? AND instance_id=? AND login_key_id=?")
                .bind(batch.cursor).bind(batch.epoch).bind(batch.through_revision as i64).bind(i32::from(complete))
                .bind(synced_at).bind(&scope.user_id).bind(&scope.instance_id).bind(&scope.login_key_id).execute(&mut **wtx.tx()).await.map_err(database_error)?;
            wtx.commit().await?;
            db.caches.invalidate_usage_sync_scope(&scope);
            Ok(true)
        })
    }
    fn list(
        &self,
        scope: &UsageScope,
        query: &ClientUsageQuery,
    ) -> UserClientResult<ClientUsagePage> {
        let db = self.clone();
        let scope = scope.clone();
        let query = query.clone();
        self.execute(async move {
            let gen_before = db.caches.usage_gen();
            let unfiltered = query.filters.values().all(String::is_empty);
            let mut tx = db.pool.begin().await.map_err(database_error)?;
            let total: i64 =
                scoped_query(db.driver, "SELECT COUNT(*) FROM client_usage_record", &scope, &query)
                    .build_query_scalar()
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(database_error)?;
            let projection = text_column(db.driver, "record_json");
            let mut sql = scoped_query(
                db.driver,
                &format!("SELECT {projection} FROM client_usage_record"),
                &scope,
                &query,
            );
            sql.push(" ORDER BY created_at_ms DESC,request_id DESC LIMIT ")
                .push_bind(query.page_size as i64)
                .push(" OFFSET ")
                .push_bind(
                    query
                        .page_no
                        .saturating_sub(1)
                        .saturating_mul(query.page_size)
                        .min(i64::MAX as u64) as i64,
                );
            let rows = sql
                .build()
                .fetch_all(&mut *tx)
                .await
                .map_err(database_error)?;
            let items = rows
                .into_iter()
                .map(|row| {
                    serde_json::from_str(&row_text(&row, "record_json", db.driver)?)
                        .map_err(io::Error::other)
                })
                .collect::<io::Result<Vec<Value>>>()?;
            tx.commit().await.map_err(database_error)?;
            if unfiltered && db.caches.usage_gen() == gen_before {
                db.caches
                    .usage_counts
                    .write()
                    .unwrap_or_else(|error| error.into_inner())
                    .insert(scope, total as u64);
            }
            Ok(ClientUsagePage {
                items,
                pagination: ClientUsagePagination {
                    page_no: query.page_no,
                    page_size: query.page_size,
                    total: total as u64,
                    total_pages: (total as u64).div_ceil(query.page_size),
                },
                sync: ClientUsageSyncStatus {
                    phase: crate::domain::usage::UsageSyncPhase::Idle,
                    initial_complete: false,
                    synced_at_ms: None,
                    record_count: 0,
                    processed: 0,
                    error_code: None,
                    biz_code: None,
                    message: None,
                },
            })
        })
    }
    fn options(&self, scope: &UsageScope) -> UserClientResult<Value> {
        if let Some(cached) = self
            .caches
            .usage_options
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .get(scope)
            .cloned()
        {
            return Ok(cached);
        }
        let db = self.clone();
        let scope = scope.clone();
        self.execute(async move {
            let gen_before = db.caches.usage_gen();
            // Single pass across client_usage_record instead of 5 separate DISTINCT scans.
            let rows = sqlx::query(
                "SELECT DISTINCT
                    provider_id, provider_label,
                    channel_id, channel_label,
                    model, model_label,
                    api_key_id, api_key_label,
                    private_space_id, private_space_label
                 FROM client_usage_record
                 WHERE user_id = ? AND instance_id = ? AND login_key_id = ?",
            )
            .bind(&scope.user_id)
            .bind(&scope.instance_id)
            .bind(&scope.login_key_id)
            .fetch_all(&db.pool)
            .await
            .map_err(database_error)?;
            let mut providers = std::collections::BTreeMap::new();
            let mut channels = std::collections::BTreeMap::new();
            let mut models = std::collections::BTreeMap::new();
            let mut api_keys = std::collections::BTreeMap::new();
            let mut private_spaces = std::collections::BTreeMap::new();
            for row in rows {
                record_usage_option(
                    &mut providers,
                    row.try_get::<Option<String>, _>("provider_id")
                        .map_err(database_error)?,
                    row.try_get::<Option<String>, _>("provider_label")
                        .map_err(database_error)?,
                );
                record_usage_option(
                    &mut channels,
                    row.try_get::<Option<String>, _>("channel_id")
                        .map_err(database_error)?,
                    row.try_get::<Option<String>, _>("channel_label")
                        .map_err(database_error)?,
                );
                record_usage_option(
                    &mut models,
                    row.try_get::<Option<String>, _>("model")
                        .map_err(database_error)?,
                    row.try_get::<Option<String>, _>("model_label")
                        .map_err(database_error)?,
                );
                record_usage_option(
                    &mut api_keys,
                    row.try_get::<Option<String>, _>("api_key_id")
                        .map_err(database_error)?,
                    row.try_get::<Option<String>, _>("api_key_label")
                        .map_err(database_error)?,
                );
                record_usage_option(
                    &mut private_spaces,
                    row.try_get::<Option<String>, _>("private_space_id")
                        .map_err(database_error)?,
                    row.try_get::<Option<String>, _>("private_space_label")
                        .map_err(database_error)?,
                );
            }
            let mut result = serde_json::Map::new();
            result.insert("providers".into(), usage_option_array(providers));
            result.insert("channels".into(), usage_option_array(channels));
            result.insert("models".into(), usage_option_array(models));
            result.insert("apiKeys".into(), usage_option_array(api_keys));
            result.insert("privateSpaces".into(), usage_option_array(private_spaces));
            let value = Value::Object(result);
            if db.caches.usage_gen() == gen_before {
                db.caches
                    .usage_options
                    .write()
                    .unwrap_or_else(|error| error.into_inner())
                    .insert(scope, value.clone());
            }
            Ok(value)
        })
    }
    fn record_revision(&self, scope: &UsageScope, id: &str) -> UserClientResult<Option<u64>> {
        let db = self.clone();
        let scope = scope.clone();
        let id = id.to_owned();
        self.execute(async move {sqlx::query_scalar::<_,i64>("SELECT revision FROM client_usage_record WHERE user_id=? AND instance_id=? AND login_key_id=? AND request_id=?").bind(scope.user_id).bind(scope.instance_id).bind(scope.login_key_id).bind(id).fetch_optional(&db.pool).await.map(|n|n.map(|n|n as u64)).map_err(database_error)})
    }
    fn cached_detail(
        &self,
        scope: &UsageScope,
        id: &str,
    ) -> UserClientResult<Option<CachedUsageDetail>> {
        let db = self.clone();
        let scope = scope.clone();
        let id = id.to_owned();
        self.execute(async move {
            let sql=format!("SELECT {},revision,fetched_at_ms FROM client_usage_detail WHERE user_id=? AND instance_id=? AND login_key_id=? AND request_id=?",text_column(db.driver,"detail_json"));
            let Some(row)=sqlx::query(&sql).bind(scope.user_id).bind(scope.instance_id).bind(scope.login_key_id).bind(id).fetch_optional(&db.pool).await.map_err(database_error)? else {return Ok(None);};
            Ok(Some(CachedUsageDetail{value:serde_json::from_str(&row_text(&row,"detail_json",db.driver)?).map_err(io::Error::other)?,revision:row.try_get::<i64,_>("revision").map_err(database_error)? as u64,fetched_at_ms:row.try_get::<i64,_>("fetched_at_ms").map_err(database_error)? as u64}))
        })
    }
    fn save_detail(
        &self,
        scope: &UsageScope,
        id: &str,
        detail: &CachedUsageDetail,
    ) -> UserClientResult<()> {
        let db = self.clone();
        let scope = scope.clone();
        let id = id.to_owned();
        let detail = detail.clone();
        self.execute(async move {
            let payload=detail.value.to_string();if payload.len()>4*1024*1024 {return Ok(());}
            let mut wtx = db.begin_write().await?;
            let conflict=if db.driver==ClientStorageDriver::Mysql {"ON DUPLICATE KEY UPDATE revision=VALUES(revision),detail_json=VALUES(detail_json),fetched_at_ms=VALUES(fetched_at_ms)"} else {"ON CONFLICT(user_id,instance_id,login_key_id,request_id) DO UPDATE SET revision=excluded.revision,detail_json=excluded.detail_json,fetched_at_ms=excluded.fetched_at_ms"};
            let sql=format!("INSERT INTO client_usage_detail(user_id,instance_id,login_key_id,request_id,revision,detail_json,fetched_at_ms) SELECT user_id,instance_id,login_key_id,request_id,revision,?,? FROM client_usage_record WHERE user_id=? AND instance_id=? AND login_key_id=? AND request_id=? AND revision=? {conflict}");
            sqlx::query(&sql).bind(payload).bind(detail.fetched_at_ms as i64).bind(&scope.user_id).bind(&scope.instance_id).bind(&scope.login_key_id).bind(id).bind(detail.revision as i64).execute(&mut **wtx.tx()).await.map_err(database_error)?;
            let expired=sqlx::query_scalar::<_,String>("SELECT request_id FROM client_usage_detail WHERE user_id=? AND instance_id=? AND login_key_id=? ORDER BY fetched_at_ms DESC,request_id DESC LIMIT 1000 OFFSET 250").bind(&scope.user_id).bind(&scope.instance_id).bind(&scope.login_key_id).fetch_all(&mut **wtx.tx()).await.map_err(database_error)?;
            for id in expired {sqlx::query("DELETE FROM client_usage_detail WHERE user_id=? AND instance_id=? AND login_key_id=? AND request_id=?").bind(&scope.user_id).bind(&scope.instance_id).bind(&scope.login_key_id).bind(id).execute(&mut **wtx.tx()).await.map_err(database_error)?;}
            wtx.commit().await
        })
    }
    fn has_pending(&self, scope: &UsageScope) -> UserClientResult<bool> {
        let db = self.clone();
        let scope = scope.clone();
        self.execute(async move {sqlx::query_scalar::<_,i64>("SELECT COUNT(*) FROM client_usage_record WHERE user_id=? AND instance_id=? AND login_key_id=? AND pending=1").bind(scope.user_id).bind(scope.instance_id).bind(scope.login_key_id).fetch_one(&db.pool).await.map(|n|n>0).map_err(database_error)})
    }
    fn count(&self, scope: &UsageScope) -> UserClientResult<u64> {
        if let Some(cached) = self
            .caches
            .usage_counts
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .get(scope)
            .copied()
        {
            return Ok(cached);
        }
        let db = self.clone();
        let scope = scope.clone();
        self.execute(async move {
            let gen_before = db.caches.usage_gen();
            let total = sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM client_usage_record WHERE user_id=? AND instance_id=? AND login_key_id=?",
            )
            .bind(&scope.user_id)
            .bind(&scope.instance_id).bind(&scope.login_key_id)
            .fetch_one(&db.pool)
            .await
            .map(|n| n as u64)
            .map_err(database_error)?;
            if db.caches.usage_gen() == gen_before {
                db.caches
                    .usage_counts
                    .write()
                    .unwrap_or_else(|error| error.into_inner())
                    .insert(scope, total);
            }
            Ok(total)
        })
    }
}
