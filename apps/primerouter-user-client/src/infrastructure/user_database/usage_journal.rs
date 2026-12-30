use super::usage::{optional_row_text, payload_time, row_text, text_column, text_column_expr};
use super::{
    ClientUserDatabase, database_error, insert_request_record_in_tx, replace_request_record_in_tx,
};
use crate::domain::{
    client_config::{ClientServiceConfig, ClientStorageDriver},
    error::UserClientResult,
    provider_api::RelayRequestType,
    request_diagnostic::{ClientRequestProtocol, ClientRequestRecord, ClientRequestStatus},
    trust::HistoricalTeeProof,
    usage::{
        LocalEvidenceKind, ModerationFeeStatus, ModerationStatus, UsageRecordSource, UsageScope,
        merge_record,
    },
};
use crate::ports::usage::ClientRequestEvidenceStore;
use primerouter_core::relay::RelayRequestStatus;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{
    Any, Column, Row, Transaction,
    any::{AnyRow, AnyTypeInfoKind},
};
use std::collections::HashSet;
use std::io;

const EVIDENCE_BLOB_ENCODING_ZSTD: &str = "zstd";
const EVIDENCE_ZSTD_LEVEL: i32 = 3;

fn compress_evidence_payload(payload: &str) -> io::Result<Vec<u8>> {
    zstd::bulk::compress(payload.as_bytes(), EVIDENCE_ZSTD_LEVEL)
}

fn decompress_evidence_payload(encoding: &str, blob: &[u8]) -> io::Result<String> {
    let bytes = match encoding {
        EVIDENCE_BLOB_ENCODING_ZSTD => zstd::stream::decode_all(io::Cursor::new(blob))?,
        "plain" | "identity" => blob.to_vec(),
        other => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unsupported evidence blob encoding: {other}"),
            ));
        }
    };
    String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn optional_row_blob(row: &AnyRow, column: &str) -> io::Result<Option<Vec<u8>>> {
    match row
        .try_column(column)
        .map_err(database_error)?
        .type_info()
        .kind()
    {
        AnyTypeInfoKind::Null => Ok(None),
        _ => row
            .try_get::<Option<Vec<u8>>, _>(column)
            .map_err(database_error),
    }
}

pub(super) async fn components(
    db: &ClientUserDatabase,
    tx: &mut Transaction<'_, Any>,
    scope: &UsageScope,
    id: &str,
) -> io::Result<(Option<Value>, Option<Value>)> {
    let lock = if db.driver == ClientStorageDriver::Mysql {
        " FOR UPDATE"
    } else {
        ""
    };
    let sql = format!(
        "SELECT {},{} FROM client_usage_record WHERE user_id=? AND instance_id=? AND login_key_id=? AND request_id=?{lock}",
        text_column(db.driver, "local_record_json"),
        text_column(db.driver, "relay_record_json")
    );
    let Some(row) = sqlx::query(&sql)
        .bind(&scope.user_id)
        .bind(&scope.instance_id)
        .bind(&scope.login_key_id)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(database_error)?
    else {
        return Ok((None, None));
    };
    let parse = |name| {
        optional_row_text(&row, name, db.driver)?
            .map(|text| serde_json::from_str(&text).map_err(io::Error::other))
            .transpose()
    };
    Ok((parse("local_record_json")?, parse("relay_record_json")?))
}

pub(super) async fn write_index(
    db: &ClientUserDatabase,
    tx: &mut Transaction<'_, Any>,
    scope: &UsageScope,
    id: &str,
    local: Option<&Value>,
    relay: Option<&Value>,
) -> io::Result<()> {
    if local.is_none() && relay.is_none() {
        sqlx::query(
            "DELETE FROM client_usage_record WHERE user_id=? AND instance_id=? AND login_key_id=? AND request_id=?",
        )
        .bind(&scope.user_id)
        .bind(&scope.instance_id).bind(&scope.login_key_id)
        .bind(id)
        .execute(&mut **tx)
        .await
        .map_err(database_error)?;
        return Ok(());
    }
    let value = merge_record(local, relay);
    let text = |path: &[&str]| {
        let mut item = &value;
        for field in path {
            item = &item[*field];
        }
        item.as_str().unwrap_or_default().to_string()
    };
    let status = text(&["status"]);
    let remote_status = relay.and_then(|v| v["status"].as_str()).unwrap_or_default();
    let pending = RelayRequestStatus::parse(remote_status).is_some_and(RelayRequestStatus::is_pending)
        || relay.is_some_and(|v| {
            v["moderation"]["status"]
                .as_str()
                .and_then(ModerationStatus::parse)
                .is_some_and(ModerationStatus::is_pending)
                || v["moderation"]["feeStatus"]
                    .as_str()
                    .and_then(ModerationFeeStatus::parse)
                    .is_some_and(ModerationFeeStatus::is_pending)
        });
    let columns = "user_id,instance_id,login_key_id,request_id,revision,record_json,created_at_ms,status,pending,provider_id,provider_label,channel_id,channel_label,model,model_label,api_key_id,api_key_label,request_type,route_source_type,private_space_id,private_space_label,search_text,local_record_json,relay_record_json";
    let updates = columns
        .split(',')
        .filter(|f| !["user_id", "instance_id", "login_key_id", "request_id"].contains(f))
        .map(|f| {
            if f == "revision" {
                "revision=client_usage_record.revision+1".to_string()
            } else if db.driver == ClientStorageDriver::Mysql {
                format!("{f}=VALUES({f})")
            } else {
                format!("{f}=excluded.{f}")
            }
        })
        .collect::<Vec<_>>()
        .join(",");
    let conflict = if db.driver == ClientStorageDriver::Mysql {
        "ON DUPLICATE KEY UPDATE"
    } else {
        "ON CONFLICT(user_id,instance_id,login_key_id,request_id) DO UPDATE SET"
    };
    let sql = format!(
        "INSERT INTO client_usage_record({columns}) VALUES({}) {conflict} {updates}",
        vec!["?"; columns.split(',').count()].join(",")
    );
    let model_label = {
        let base = text(&["model", "effortVariant", "baseDisplayName"]);
        if base.is_empty() {
            text(&["model", "displayName"])
        } else {
            base
        }
    };
    let search = [
        id.to_string(),
        text(&["model", "model"]),
        model_label.clone(),
        text(&["model", "displayName"]),
        text(&["llmProvider", "name"]),
        text(&["localKeyLabel"]),
        text(&["errorCode"]),
        text(&["inboundEndpoint"]),
    ]
    .join(" ")
    .to_lowercase();
    sqlx::query(&sql)
        .bind(&scope.user_id)
        .bind(&scope.instance_id)
        .bind(&scope.login_key_id)
        .bind(id)
        .bind(1_i64)
        .bind(value.to_string())
        .bind(payload_time(&value)?)
        .bind(status)
        .bind(i32::from(pending))
        .bind(text(&["llmProvider", "id"]))
        .bind(text(&["llmProvider", "name"]))
        .bind(text(&["channel", "id"]))
        .bind(text(&["channel", "name"]))
        .bind(text(&["model", "model"]))
        .bind(model_label)
        .bind(text(&["apiKeyId"]))
        .bind(text(&["apiKeyName"]))
        .bind(text(&["requestType"]))
        .bind(text(&["routeSource", "type"]))
        .bind(text(&["routeSource", "privateSpaceId"]))
        .bind(text(&["routeSource", "privateSpaceName"]))
        .bind(search)
        .bind(local.map(Value::to_string))
        .bind(relay.map(Value::to_string))
        .execute(&mut **tx)
        .await
        .map_err(database_error)?;
    sqlx::query(
        "DELETE FROM client_usage_detail WHERE user_id=? AND instance_id=? AND login_key_id=? AND request_id=?",
    )
    .bind(&scope.user_id)
    .bind(&scope.instance_id).bind(&scope.login_key_id)
    .bind(id)
    .execute(&mut **tx)
    .await
    .map_err(database_error)?;
    Ok(())
}

async fn ensure_evidence_blob(
    db: &ClientUserDatabase,
    tx: &mut Transaction<'_, Any>,
    hash: &str,
    payload: &str,
) -> io::Result<()> {
    let exists: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM client_evidence_blob WHERE payload_sha256 = ?")
            .bind(hash)
            .fetch_optional(&mut **tx)
            .await
            .map_err(database_error)?;
    if exists.is_some() {
        return Ok(());
    }
    let compressed = compress_evidence_payload(payload)?;
    let insert_blob = if db.driver == ClientStorageDriver::Mysql {
        "INSERT IGNORE INTO client_evidence_blob(payload_sha256, encoding, payload_blob) VALUES (?, ?, ?)"
    } else {
        "INSERT OR IGNORE INTO client_evidence_blob(payload_sha256, encoding, payload_blob) VALUES (?, ?, ?)"
    };
    sqlx::query(insert_blob)
        .bind(hash)
        .bind(EVIDENCE_BLOB_ENCODING_ZSTD)
        .bind(compressed)
        .execute(&mut **tx)
        .await
        .map_err(database_error)?;
    Ok(())
}

async fn evidence_insert(
    db: &ClientUserDatabase,
    tx: &mut Transaction<'_, Any>,
    scope: &UsageScope,
    id: &str,
    kind: LocalEvidenceKind,
    payload: &str,
    verified: bool,
) -> io::Result<()> {
    let hash = Sha256::digest(payload.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    ensure_evidence_blob(db, tx, &hash, payload).await?;
    let conflict = if db.driver == ClientStorageDriver::Mysql {
        "ON DUPLICATE KEY UPDATE locally_verified=GREATEST(locally_verified,VALUES(locally_verified)), payload_json=''"
    } else {
        "ON CONFLICT(user_id,instance_id,login_key_id,request_id,kind,payload_sha256) DO UPDATE SET locally_verified=MAX(locally_verified,excluded.locally_verified), payload_json=''"
    };
    let sql = format!(
        "INSERT INTO client_request_evidence(user_id,instance_id,login_key_id,request_id,kind,payload_sha256,payload_json,locally_verified,recorded_at_ms) VALUES(?,?,?,?,?,?,?,?,?) {conflict}"
    );
    sqlx::query(&sql)
        .bind(&scope.user_id)
        .bind(&scope.instance_id)
        .bind(&scope.login_key_id)
        .bind(id)
        .bind(kind.as_str())
        .bind(hash)
        .bind("")
        .bind(i32::from(verified))
        .bind(chrono::Utc::now().timestamp_millis())
        .execute(&mut **tx)
        .await
        .map_err(database_error)?;
    Ok(())
}

pub(super) async fn migrate_compress_evidence_blobs(
    db: &ClientUserDatabase,
    now_ms: i64,
) -> io::Result<u64> {
    const KEY: &str = "compress_evidence_blobs_v1";
    if db.maintenance_value(KEY).await?.is_some() {
        return Ok(0);
    }
    let mut known_blobs: HashSet<String> = HashSet::new();
    let mut total = 0_u64;
    let select_sql = format!(
        "SELECT user_id, instance_id, login_key_id, request_id, kind, payload_sha256, {}
         FROM client_request_evidence
         WHERE payload_json <> ''
         LIMIT 200",
        text_column(db.driver, "payload_json")
    );
    loop {
        let rows = sqlx::query(&select_sql)
            .fetch_all(&db.pool)
            .await
            .map_err(database_error)?;
        if rows.is_empty() {
            break;
        }
        let mut wtx = db.begin_write().await?;
        let batch_len = rows.len() as u64;
        for row in rows {
            let user_id: String = row.try_get("user_id").map_err(database_error)?;
            let instance_id: String = row.try_get("instance_id").map_err(database_error)?;
            let request_id: String = row.try_get("request_id").map_err(database_error)?;
            let kind: String = row.try_get("kind").map_err(database_error)?;
            let payload_sha256: String = row.try_get("payload_sha256").map_err(database_error)?;
            let payload = row_text(&row, "payload_json", db.driver)?;
            if !known_blobs.contains(&payload_sha256) {
                ensure_evidence_blob(db, wtx.tx(), &payload_sha256, &payload).await?;
                known_blobs.insert(payload_sha256.clone());
            }
            sqlx::query(
                "UPDATE client_request_evidence
                 SET payload_json = ''
                 WHERE user_id = ? AND instance_id = ? AND login_key_id = ? AND request_id = ?
                   AND kind = ? AND payload_sha256 = ?",
            )
            .bind(user_id)
            .bind(instance_id)
            .bind(
                row.try_get::<String, _>("login_key_id")
                    .map_err(database_error)?,
            )
            .bind(request_id)
            .bind(kind)
            .bind(payload_sha256)
            .execute(&mut **wtx.tx())
            .await
            .map_err(database_error)?;
        }
        wtx.commit().await?;
        total += batch_len;
    }
    db.set_maintenance_value(KEY, &total.to_string(), now_ms)
        .await?;
    Ok(total)
}

fn has_local_receipt_flag(record: &Value) -> bool {
    record.get("hasUsageReceipt").and_then(Value::as_bool) == Some(true)
        || record.get("signedExecution").is_some_and(Value::is_object)
}

fn is_local_only_received(local: Option<&Value>, relay: Option<&Value>) -> bool {
    relay.is_none()
        && local.is_some_and(|record| {
            record["status"] == RelayRequestStatus::Received.as_str()
                && !has_local_receipt_flag(record)
        })
}

async fn has_usage_receipt_evidence(
    tx: &mut Transaction<'_, Any>,
    scope: &UsageScope,
    id: &str,
) -> io::Result<bool> {
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM client_request_evidence WHERE user_id=? AND instance_id=? AND login_key_id=? AND request_id=? AND kind='USAGE_RECEIPT'",
    )
    .bind(&scope.user_id)
    .bind(&scope.instance_id).bind(&scope.login_key_id)
    .bind(id)
    .fetch_one(&mut **tx)
    .await
    .map_err(database_error)?;
    Ok(count > 0)
}

async fn has_any_receipt_evidence(
    tx: &mut Transaction<'_, Any>,
    scope: &UsageScope,
    id: &str,
) -> io::Result<bool> {
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM client_request_evidence WHERE user_id=? AND instance_id=? AND login_key_id=? AND request_id=? AND kind IN ('USAGE_RECEIPT', 'MODERATION_RECEIPT')",
    )
    .bind(&scope.user_id)
    .bind(&scope.instance_id).bind(&scope.login_key_id)
    .bind(id)
    .fetch_one(&mut **tx)
    .await
    .map_err(database_error)?;
    Ok(count > 0)
}

async fn upsert_local_record(
    db: &ClientUserDatabase,
    tx: &mut Transaction<'_, Any>,
    scope: &UsageScope,
    record: &Value,
) -> io::Result<String> {
    let id = record["requestId"]
        .as_str()
        .ok_or_else(|| io::Error::other("Local request ID missing"))?
        .to_string();
    let (local, relay) = components(db, tx, scope, &id).await?;
    let mut local = local.unwrap_or_else(|| record.clone());
    if local["llmProvider"]["code"]
        .as_str()
        .is_none_or(str::is_empty)
    {
        local["llmProvider"] = record["llmProvider"].clone();
    }
    if local["model"]["model"].as_str().is_none_or(str::is_empty) {
        local["model"] = record["model"].clone();
    }
    local["requestType"] = record["requestType"].clone();
    for field in [
        "clientRequestSource",
        "clientRequestSourceVersion",
        "clientOperatingSystem",
        "requestedReasoningEffort",
    ] {
        if !record[field].is_null() && record[field] != crate::domain::usage::USAGE_UNKNOWN {
            local[field] = record[field].clone();
        }
    }
    write_index(db, tx, scope, &id, Some(&local), relay.as_ref()).await?;
    Ok(id)
}

pub(super) async fn reconcile_orphaned_local_records(
    db: &ClientUserDatabase,
    now_ms: i64,
) -> io::Result<()> {
    let scope_rows = sqlx::query("SELECT DISTINCT user_id, instance_id, login_key_id FROM client_usage_record WHERE login_key_id <> ''")
        .fetch_all(&db.pool)
        .await
        .map_err(database_error)?;
    let mut orphaned = Vec::new();
    for row in scope_rows {
        let scope = UsageScope {
            login_key_id: row.try_get("login_key_id").map_err(database_error)?,
            user_id: row.try_get("user_id").map_err(database_error)?,
            instance_id: row.try_get("instance_id").map_err(database_error)?,
        };
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT request_id FROM client_usage_record WHERE user_id=? AND instance_id=? AND login_key_id=? AND status='RECEIVED' AND relay_record_json IS NULL",
        )
        .bind(&scope.user_id)
        .bind(&scope.instance_id).bind(&scope.login_key_id)
        .fetch_all(&db.pool)
        .await
        .map_err(database_error)?;
        for id in ids {
            orphaned.push((scope.clone(), id));
        }
    }
    if orphaned.is_empty() {
        return Ok(());
    }
    let now_iso = chrono::DateTime::from_timestamp_millis(now_ms)
        .unwrap_or_else(chrono::Utc::now)
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let mut wtx = db.begin_write().await?;
    let mut updated = false;
    for (scope, id) in orphaned {
        let (local, relay) = components(db, wtx.tx(), &scope, &id).await?;
        if !is_local_only_received(local.as_ref(), relay.as_ref())
            || has_usage_receipt_evidence(wtx.tx(), &scope, &id).await?
        {
            continue;
        }
        let mut local = local.expect("checked local-only received record");
        local["status"] = json!(RelayRequestStatus::Cancelled.as_str());
        if local["errorReason"].is_null() {
            local["errorReason"] = json!("Request interrupted by User Client restart");
        }
        local["updatedAt"] = json!(&now_iso);
        write_index(db, wtx.tx(), &scope, &id, Some(&local), None).await?;
        updated = true;
    }
    wtx.commit().await?;
    if updated {
        db.caches.invalidate_all_usage();
    }
    Ok(())
}

fn should_observe_request_in_usage(record: &ClientRequestRecord) -> bool {
    // Keep connection and catalog queries in diagnostic logs only.
    // Create usage records for requests or turns that actually execute.
    !(record
        .protocol_kind()
        .is_some_and(ClientRequestProtocol::is_websocket)
        || ClientRequestProtocol::is_model_catalog_path(&record.path)
        || record.path == "/v1/messages/count_tokens"
        || record.path == "/v1/responses/input_tokens")
}

async fn observe_request_in_tx(
    db: &ClientUserDatabase,
    tx: &mut Transaction<'_, Any>,
    config: &ClientServiceConfig,
    scope: &UsageScope,
    record: &ClientRequestRecord,
) -> io::Result<bool> {
    if !should_observe_request_in_usage(record) {
        return Ok(false);
    }
    let (local, relay) = components(db, tx, scope, &record.request_id).await?;
    let mut local = local.unwrap_or_else(|| {
        crate::application::usage::local_request_record(
            config,
            &record.request_id,
            &record.provider,
            record.model.as_deref().unwrap_or_default(),
            if record
                .protocol_kind()
                .is_some_and(ClientRequestProtocol::is_websocket)
            {
                RelayRequestType::Websocket
            } else {
                RelayRequestType::Sync
            },
        )
    });
    let has_signed_receipt = has_local_receipt_flag(&local);
    if !has_signed_receipt {
        local["status"] = json!(match record.status {
            ClientRequestStatus::InProgress => RelayRequestStatus::Received.as_str(),
            ClientRequestStatus::Succeeded => RelayRequestStatus::Completed.as_str(),
            ClientRequestStatus::Failed => RelayRequestStatus::Failed.as_str(),
            ClientRequestStatus::Canceled => RelayRequestStatus::Cancelled.as_str(),
        });
        local["errorCode"] = json!(record.error_code);
        local["bizCode"] = json!(record.biz_code);
    }
    local["localObservation"] = serde_json::to_value(record).map_err(io::Error::other)?;
    local["localKeyId"] = json!(record.local_key_id);
    local["localKeyLabel"] = json!(record.local_key_label);
    local["inboundEndpoint"] = json!(record.path);
    local["createdAt"] = json!(
        chrono::DateTime::from_timestamp_millis(record.started_at_ms as i64)
            .ok_or_else(|| io::Error::other("Invalid local request time"))?
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    );
    local["updatedAt"] = json!(
        chrono::DateTime::from_timestamp_millis(
            record.completed_at_ms.unwrap_or(record.started_at_ms) as i64
        )
        .ok_or_else(|| io::Error::other("Invalid local completion time"))?
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    );
    write_index(
        db,
        tx,
        scope,
        &record.request_id,
        Some(&local),
        relay.as_ref(),
    )
    .await?;
    Ok(true)
}

impl ClientRequestEvidenceStore for ClientUserDatabase {
    fn insert_diagnostic_and_observe(
        &self,
        config: &ClientServiceConfig,
        record: &ClientRequestRecord,
    ) -> UserClientResult<()> {
        let scope = crate::application::usage::scope(config);
        let record = record.clone();
        let config = config.clone();
        let db = self.clone();
        self.execute(async move {
            let mut wtx = db.begin_write().await?;
            insert_request_record_in_tx(wtx.tx(), &scope, &record).await?;
            let observed = observe_request_in_tx(&db, wtx.tx(), &config, &scope, &record).await?;
            wtx.commit().await?;
            if observed {
                db.caches.invalidate_usage_scope(&scope);
            }
            Ok(())
        })
    }
    fn replace_diagnostic_and_observe(
        &self,
        config: &ClientServiceConfig,
        record: &ClientRequestRecord,
    ) -> UserClientResult<bool> {
        let scope = crate::application::usage::scope(config);
        let record = record.clone();
        let config = config.clone();
        let db = self.clone();
        self.execute(async move {
            let mut wtx = db.begin_write().await?;
            let updated = replace_request_record_in_tx(wtx.tx(), &scope, &record).await?;
            let observed = observe_request_in_tx(&db, wtx.tx(), &config, &scope, &record).await?;
            wtx.commit().await?;
            if observed {
                db.caches.invalidate_usage_scope(&scope);
            }
            Ok(updated)
        })
    }
    fn begin_record(&self, scope: &UsageScope, record: &Value) -> UserClientResult<()> {
        let db = self.clone();
        let scope = scope.clone();
        let record = record.clone();
        self.execute(async move {
            let mut wtx = db.begin_write().await?;
            upsert_local_record(&db, wtx.tx(), &scope, &record).await?;
            wtx.commit().await?;
            db.caches.invalidate_usage_scope(&scope);
            Ok(())
        })
    }
    fn begin_record_with_proof(
        &self,
        scope: &UsageScope,
        record: &Value,
        proof: &HistoricalTeeProof,
        verified: bool,
    ) -> UserClientResult<()> {
        let db = self.clone();
        let scope = scope.clone();
        let record = record.clone();
        let payload = serde_json::to_string(proof).map_err(|error| {
            crate::domain::error::UserClientError::new(
                crate::domain::error::UserClientApiStatus::UsageSyncInvalid,
                error.to_string(),
            )
            .with_source(error)
        })?;
        self.execute(async move {
            let mut wtx = db.begin_write().await?;
            let id = upsert_local_record(&db, wtx.tx(), &scope, &record).await?;
            evidence_insert(
                &db,
                wtx.tx(),
                &scope,
                &id,
                LocalEvidenceKind::TeeProof,
                &payload,
                verified,
            )
            .await?;
            wtx.commit().await?;
            db.caches.invalidate_usage_scope(&scope);
            Ok(())
        })
    }
    fn update_model(&self, scope: &UsageScope, id: &str, model: &str) -> UserClientResult<()> {
        let db = self.clone();
        let scope = scope.clone();
        let id = id.to_string();
        let model = model.to_string();
        self.execute(async move {
            let mut wtx = db.begin_write().await?;
            let (local, relay) = components(&db, wtx.tx(), &scope, &id).await?;
            let mut updated = false;
            if let Some(mut local) = local {
                local["model"]["model"] = json!(model);
                local["model"]["displayName"] = json!(model);
                write_index(&db, wtx.tx(), &scope, &id, Some(&local), relay.as_ref()).await?;
                updated = true;
            }
            wtx.commit().await?;
            if updated {
                db.caches.invalidate_usage_scope(&scope);
            }
            Ok(())
        })
    }
    fn update_target(
        &self,
        scope: &UsageScope,
        id: &str,
        provider: &str,
        model: &str,
    ) -> UserClientResult<()> {
        let db = self.clone();
        let scope = scope.clone();
        let id = id.to_string();
        let provider = provider.to_string();
        let model = model.to_string();
        self.execute(async move {
            let mut wtx = db.begin_write().await?;
            let (local, relay) = components(&db, wtx.tx(), &scope, &id).await?;
            let mut updated = false;
            if let Some(mut local) = local {
                if !provider.trim().is_empty() {
                    local["llmProvider"]["code"] = json!(provider.trim());
                }
                if !model.trim().is_empty() {
                    local["model"]["model"] = json!(model.trim());
                    local["model"]["displayName"] = json!(model.trim());
                }
                write_index(&db, wtx.tx(), &scope, &id, Some(&local), relay.as_ref()).await?;
                updated = true;
            }
            wtx.commit().await?;
            if updated {
                db.caches.invalidate_usage_scope(&scope);
            }
            Ok(())
        })
    }
    fn fail_preparation(
        &self,
        scope: &UsageScope,
        id: &str,
        error: &crate::domain::error::UserClientError,
    ) -> UserClientResult<()> {
        let db = self.clone();
        let scope = scope.clone();
        let id = id.to_string();
        let error_code = error.error_code().to_string();
        let biz_code = error.biz_code();
        let error_reason = error.safe_message().to_string();
        self.execute(async move {
            let mut wtx = db.begin_write().await?;
            let (local, relay) = components(&db, wtx.tx(), &scope, &id).await?;
            let mut updated = false;
            if is_local_only_received(local.as_ref(), relay.as_ref())
                && !has_usage_receipt_evidence(wtx.tx(), &scope, &id).await?
            {
                let mut local = local.expect("checked local-only received record");
                local["status"] = json!(RelayRequestStatus::Failed.as_str());
                local["errorCode"] = json!(error_code);
                local["bizCode"] = json!(biz_code);
                local["errorReason"] = json!(error_reason);
                local["updatedAt"] =
                    json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
                write_index(&db, wtx.tx(), &scope, &id, Some(&local), None).await?;
                updated = true;
            }
            wtx.commit().await?;
            if updated {
                db.caches.invalidate_usage_scope(&scope);
            }
            Ok(())
        })
    }
    fn cancel_local_record(
        &self,
        scope: &UsageScope,
        id: &str,
        reason: Option<&str>,
    ) -> UserClientResult<()> {
        let db = self.clone();
        let scope = scope.clone();
        let id = id.to_string();
        let reason = reason
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        self.execute(async move {
            let mut wtx = db.begin_write().await?;
            let (local, relay) = components(&db, wtx.tx(), &scope, &id).await?;
            let mut updated = false;
            if is_local_only_received(local.as_ref(), relay.as_ref())
                && !has_usage_receipt_evidence(wtx.tx(), &scope, &id).await?
            {
                let mut local = local.expect("checked local-only received record");
                local["status"] = json!(RelayRequestStatus::Cancelled.as_str());
                if let Some(reason) = reason {
                    local["errorReason"] = json!(reason);
                }
                local["updatedAt"] =
                    json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
                write_index(&db, wtx.tx(), &scope, &id, Some(&local), None).await?;
                updated = true;
            }
            wtx.commit().await?;
            if updated {
                db.caches.invalidate_usage_scope(&scope);
            }
            Ok(())
        })
    }
    fn discard_unsent_local_turn(&self, scope: &UsageScope, id: &str) -> UserClientResult<()> {
        let db = self.clone();
        let scope = scope.clone();
        let id = id.to_string();
        self.execute(async move {
            let mut wtx = db.begin_write().await?;
            let (local, relay) = components(&db, wtx.tx(), &scope, &id).await?;
            let mut deleted = false;
            if is_local_only_received(local.as_ref(), relay.as_ref())
                && !has_any_receipt_evidence(wtx.tx(), &scope, &id).await?
            {
                sqlx::query(
                    "DELETE FROM client_usage_record WHERE user_id=? AND instance_id=? AND login_key_id=? AND request_id=? AND status='RECEIVED' AND relay_record_json IS NULL",
                )
                .bind(&scope.user_id)
                .bind(&scope.instance_id).bind(&scope.login_key_id)
                .bind(&id)
                .execute(&mut **wtx.tx())
                .await
                .map_err(database_error)?;
                sqlx::query(
                    "DELETE FROM client_request_evidence WHERE user_id=? AND instance_id=? AND login_key_id=? AND request_id=? AND kind NOT IN ('USAGE_RECEIPT', 'MODERATION_RECEIPT')",
                )
                .bind(&scope.user_id)
                .bind(&scope.instance_id).bind(&scope.login_key_id)
                .bind(&id)
                .execute(&mut **wtx.tx())
                .await
                .map_err(database_error)?;
                deleted = true;
            }
            wtx.commit().await?;
            if deleted {
                db.caches.invalidate_usage_scope(&scope);
            }
            Ok(())
        })
    }
    fn save_proof(
        &self,
        scope: &UsageScope,
        id: &str,
        proof: &HistoricalTeeProof,
        verified: bool,
    ) -> UserClientResult<()> {
        let db = self.clone();
        let scope = scope.clone();
        let id = id.to_string();
        let proof = proof.clone();
        self.execute(async move {
            let payload = serde_json::to_string(&proof).map_err(io::Error::other)?;
            let mut wtx = db.begin_write().await?;
            evidence_insert(
                &db,
                wtx.tx(),
                &scope,
                &id,
                LocalEvidenceKind::TeeProof,
                &payload,
                verified,
            )
            .await?;
            wtx.commit().await
        })
    }
    fn save_receipt(&self, scope: &UsageScope, id: &str, original: &str) -> UserClientResult<()> {
        let db = self.clone();
        let scope = scope.clone();
        let id = id.to_string();
        let original = original.to_string();
        self.execute(async move {
            let mut wtx = db.begin_write().await?;
            evidence_insert(
                &db,
                wtx.tx(),
                &scope,
                &id,
                LocalEvidenceKind::UsageReceipt,
                &original,
                true,
            )
            .await?;
            let (local, relay) = components(&db, wtx.tx(), &scope, &id).await?;
            let mut local = local.or_else(|| relay.clone()).unwrap_or_else(|| {
                json!({
                    "requestId": id,
                    "userId": scope.user_id,
                    "userClient": {"id": scope.instance_id},
                    "createdAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                    "status": RelayRequestStatus::Completed.as_str(),
                    "requestType": RelayRequestType::Websocket.as_wire_name(),
                    "llmProvider": {"id": "", "code": "", "name": ""},
                    "model": {"id": "", "model": "", "displayName": ""}
                })
            });
            if local["recordSource"].is_null() {
                local["recordSource"] = json!(UsageRecordSource::Restored.as_str());
            }
            let receipt_status =
                crate::application::usage::apply_receipt_facts(&mut local, &original)
                    .map_err(io::Error::other)?;
            local["status"] = json!(receipt_status.as_str());
            local["updatedAt"] = json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
            write_index(&db, wtx.tx(), &scope, &id, Some(&local), relay.as_ref()).await?;
            wtx.commit().await?;
            db.caches.invalidate_usage_scope(&scope);
            Ok(())
        })
    }
    fn save_moderation_receipt(
        &self,
        scope: &UsageScope,
        id: &str,
        original: &str,
        verified: bool,
    ) -> UserClientResult<()> {
        let db = self.clone();
        let scope = scope.clone();
        let id = id.to_string();
        let original = original.to_string();
        self.execute(async move {
            let mut wtx = db.begin_write().await?;
            evidence_insert(
                &db,
                wtx.tx(),
                &scope,
                &id,
                LocalEvidenceKind::ModerationReceipt,
                &original,
                verified,
            )
            .await?;
            wtx.commit().await
        })
    }
    fn local_record(&self, scope: &UsageScope, id: &str) -> UserClientResult<Option<Value>> {
        let db = self.clone();
        let scope = scope.clone();
        let id = id.to_string();
        self.execute(async move {
            let sql=format!("SELECT {} FROM client_usage_record WHERE user_id=? AND instance_id=? AND login_key_id=? AND request_id=?",text_column(db.driver,"record_json"));
            sqlx::query(&sql).bind(&scope.user_id).bind(&scope.instance_id).bind(&scope.login_key_id).bind(id).fetch_optional(&db.pool).await.map_err(database_error)?
                .map(|row|serde_json::from_str(&row_text(&row,"record_json",db.driver)?).map_err(io::Error::other)).transpose()
        })
    }
    fn evidence(&self, scope: &UsageScope, id: &str) -> UserClientResult<Value> {
        let db = self.clone();
        let scope = scope.clone();
        let id = id.to_string();
        self.execute(async move {
            let sql = format!(
                "SELECT e.kind, {}, {}, b.payload_blob AS payload_blob, e.locally_verified, e.recorded_at_ms
                 FROM client_request_evidence e
                 LEFT JOIN client_evidence_blob b ON b.payload_sha256 = e.payload_sha256
                 WHERE e.user_id = ? AND e.instance_id = ? AND e.login_key_id = ? AND e.request_id = ?
                 ORDER BY e.recorded_at_ms, e.payload_sha256",
                text_column_expr(db.driver, "e.payload_json", "payload_json"),
                text_column_expr(db.driver, "b.encoding", "blob_encoding"),
            );
            let rows = sqlx::query(&sql)
                .bind(&scope.user_id)
                .bind(&scope.instance_id).bind(&scope.login_key_id)
                .bind(id)
                .fetch_all(&db.pool)
                .await
                .map_err(database_error)?;
            let mut proofs = Vec::new();
            let mut receipts = Vec::new();
            let mut moderation = Vec::new();
            for row in rows {
                let kind: String = row.try_get("kind").map_err(database_error)?;
                let blob = optional_row_blob(&row, "payload_blob")?;
                let encoding = optional_row_text(&row, "blob_encoding", db.driver)?;
                let payload = match (encoding, blob) {
                    (Some(encoding), Some(blob)) if !blob.is_empty() => {
                        decompress_evidence_payload(&encoding, &blob)?
                    }
                    _ => row_text(&row, "payload_json", db.driver)?,
                };
                let verified =
                    row.try_get::<i64, _>("locally_verified").map_err(database_error)? != 0;
                match LocalEvidenceKind::parse(&kind) {
                    Some(LocalEvidenceKind::TeeProof) => {
                        proofs.push(json!({
                            "proof": serde_json::from_str::<Value>(&payload).map_err(io::Error::other)?,
                            "locallyVerified": verified
                        }));
                    }
                    Some(LocalEvidenceKind::UsageReceipt) => {
                        receipts.push(json!({
                            "signedReceiptJson": payload,
                            "locallyVerified": verified,
                            "recordedAtMs": row.try_get::<i64, _>("recorded_at_ms").map_err(database_error)?
                        }));
                    }
                    Some(LocalEvidenceKind::ModerationReceipt) => {
                        moderation.push(json!({
                            "signedReceiptJson": payload,
                            "locallyVerified": verified,
                            "recordedAtMs": row.try_get::<i64, _>("recorded_at_ms").map_err(database_error)?
                        }));
                    }
                    None => {}
                }
            }
            Ok(json!({"proofs": proofs, "receipts": receipts, "moderationReceipts": moderation}))
        })
    }
}
