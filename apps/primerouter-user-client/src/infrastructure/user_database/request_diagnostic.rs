use super::{ClientUserDatabase, database_error, decode_request_record};
use crate::domain::client_config::ClientStorageDriver;
use crate::domain::error::UserClientResult;
use crate::domain::request_diagnostic::*;
use crate::domain::usage::UsageScope;
use sqlx::{Any, QueryBuilder, Row};
use std::collections::{BTreeMap, BTreeSet};

fn select_columns(driver: ClientStorageDriver) -> String {
    let evidence = if driver == ClientStorageDriver::Mysql {
        "CAST(message AS BINARY) AS message, CAST(diagnostic AS BINARY) AS diagnostic, CAST(public_message AS BINARY) AS public_message, CAST(remote_error_json AS BINARY) AS remote_error_json"
    } else {
        "message, diagnostic, public_message, remote_error_json"
    };
    format!(
        "request_id, started_at_ms, completed_at_ms, duration_ms, method, path, protocol, provider, model, local_key_id, local_key_label, status, http_status, error_code, biz_code, public_http_status, {evidence}"
    )
}

fn filtered_sql(
    prefix: &str,
    scope: &UsageScope,
    query: &ClientDiagnosticQuery,
    with_status: bool,
) -> QueryBuilder<'static, Any> {
    let mut sql = QueryBuilder::new(prefix.to_owned());
    sql.push(" WHERE user_id=")
        .push_bind(scope.user_id.clone())
        .push(" AND login_key_id=")
        .push_bind(scope.login_key_id.clone());
    for (column, value) in [
        ("path", &query.endpoint),
        ("local_key_id", &query.local_key_id),
    ] {
        if let Some(value) = value.as_ref().filter(|s| !s.is_empty()) {
            sql.push(format!(" AND {column}=")).push_bind(value.clone());
        }
    }
    if with_status && let Some(status) = query.status {
        sql.push(" AND status=").push_bind(status.as_str().to_owned());
    }
    for (operator, value) in [(">=", query.started_from), ("<=", query.started_to)] {
        if let Some(value) = value {
            sql.push(format!(" AND started_at_ms{operator}"))
                .push_bind(value.min(i64::MAX as u64) as i64);
        }
    }
    if let Some(keyword) = query.keyword.as_ref().filter(|s| !s.trim().is_empty()) {
        let pattern = format!(
            "%{}%",
            keyword
                .trim()
                .to_lowercase()
                .replace('^', "^^")
                .replace('%', "^%")
                .replace('_', "^_")
        );
        sql.push(" AND (");
        for (index, column) in [
            "request_id",
            "method",
            "path",
            "protocol",
            "provider",
            "model",
            "local_key_id",
            "local_key_label",
            "error_code",
            "message",
            "diagnostic",
            "public_message",
            "remote_error_json",
        ]
        .iter()
        .enumerate()
        {
            if index > 0 {
                sql.push(" OR ");
            }
            sql.push(format!("LOWER(COALESCE({column},'')) LIKE "))
                .push_bind(pattern.clone())
                .push(" ESCAPE '^'");
        }
        sql.push(")");
    }
    sql
}

pub(super) fn query(
    database: &ClientUserDatabase,
    scope: &UsageScope,
    query: &ClientDiagnosticQuery,
) -> UserClientResult<ClientDiagnosticPage> {
    let db = database.clone();
    let scope = scope.clone();
    let query = query.clone();
    database.execute(async move {
        let mut tx = db.pool.begin().await.map_err(database_error)?;
        let count = if db.driver == ClientStorageDriver::Mysql {
            "CAST(COUNT(*) AS SIGNED)"
        } else {
            "COUNT(*)"
        };
        let mut counts = filtered_sql(
            &format!("SELECT status,{count} AS record_count FROM client_request_record"),
            &scope,
            &query,
            false,
        );
        counts.push(" GROUP BY status");
        let rows = counts
            .build()
            .fetch_all(&mut *tx)
            .await
            .map_err(database_error)?;
        let mut summary = ClientDiagnosticSummary::default();
        for row in rows {
            let count = row
                .try_get::<i64, _>("record_count")
                .map_err(database_error)? as u64;
            summary.total += count;
            match ClientRequestStatus::from_database(
                row.try_get::<String, _>("status")
                    .map_err(database_error)?
                    .as_str(),
            ) {
                Some(ClientRequestStatus::Succeeded) => summary.succeeded = count,
                Some(ClientRequestStatus::Failed) => summary.failed = count,
                Some(ClientRequestStatus::Canceled) => summary.canceled = count,
                Some(ClientRequestStatus::InProgress) => summary.in_progress = count,
                None => {}
            }
        }
        let total = match query.status {
            None => summary.total,
            Some(ClientRequestStatus::Succeeded) => summary.succeeded,
            Some(ClientRequestStatus::Failed) => summary.failed,
            Some(ClientRequestStatus::Canceled) => summary.canceled,
            Some(ClientRequestStatus::InProgress) => summary.in_progress,
        };
        let page_size = query.page_size.clamp(1, 100);
        let total_pages = total.div_ceil(page_size).max(1);
        let page_no = query.page_no.clamp(1, total_pages);
        let mut records = filtered_sql(
            &format!(
                "SELECT {} FROM client_request_record",
                select_columns(db.driver)
            ),
            &scope,
            &query,
            true,
        );
        records
            .push(" ORDER BY started_at_ms DESC, request_id DESC LIMIT ")
            .push_bind(page_size as i64)
            .push(" OFFSET ")
            .push_bind(((page_no - 1) * page_size) as i64);
        let rows = records
            .build()
            .fetch_all(&mut *tx)
            .await
            .map_err(database_error)?;
        let items = rows
            .into_iter()
            .map(|row| decode_request_record(row, db.driver))
            .collect::<Result<Vec<_>, _>>()?;
        tx.commit().await.map_err(database_error)?;
        Ok(ClientDiagnosticPage {
            items,
            page_no,
            page_size,
            total,
            total_pages,
            summary,
        })
    })
}

pub(super) fn get(
    database: &ClientUserDatabase,
    scope: &UsageScope,
    request_id: &str,
) -> UserClientResult<Option<ClientRequestRecord>> {
    let db = database.clone();
    let scope = scope.clone();
    let request_id = request_id.to_owned();
    database.execute(async move {
        let sql = format!(
            "SELECT {} FROM client_request_record WHERE user_id=? AND login_key_id=? AND request_id=?",
            select_columns(db.driver)
        );
        sqlx::query(&sql)
            .bind(scope.user_id).bind(scope.login_key_id)
            .bind(request_id)
            .fetch_optional(&db.pool)
            .await
            .map_err(database_error)?
            .map(|row| decode_request_record(row, db.driver))
            .transpose()
    })
}

pub(super) fn options(
    database: &ClientUserDatabase,
    scope: &UsageScope,
) -> UserClientResult<ClientDiagnosticOptions> {
    let db = database.clone();
    let scope = scope.clone();
    database.execute(async move {
        let rows = sqlx::query("SELECT path,local_key_id,local_key_label,MAX(started_at_ms) AS last_seen FROM client_request_record WHERE user_id=? AND login_key_id=? GROUP BY path,local_key_id,local_key_label ORDER BY last_seen DESC")
            .bind(scope.user_id).bind(scope.login_key_id).fetch_all(&db.pool).await.map_err(database_error)?;
        let mut keys = BTreeMap::new();
        let mut endpoints = BTreeSet::new();
        for row in rows {
            endpoints.insert(row.try_get::<String, _>("path").map_err(database_error)?);
            if let Some(id) = row.try_get::<Option<String>, _>("local_key_id").map_err(database_error)? {
                let label = row.try_get::<Option<String>, _>("local_key_label").map_err(database_error)?.unwrap_or_else(|| id.clone());
                keys.entry(id).or_insert(label);
            }
        }
        Ok(ClientDiagnosticOptions {
            keys: keys.into_iter().map(|(id, label)| ClientDiagnosticOption { id, label }).collect(),
            endpoints: endpoints.into_iter().collect(),
        })
    })
}
