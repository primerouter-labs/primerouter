use std::io;

use primerouter_trust::crypto::PartnerClientSyncKeypair;
use sha2::{Digest, Sha256};
use sqlx::Row;

use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::partner_context::PartnerClientContext;
use crate::infrastructure::credential::{OAuthAccountStore, RemoteRefreshCommit};
use crate::infrastructure::database::PartnerDatabase;
use crate::infrastructure::relay::{
    PartnerOAuthRefreshAckRequest, PartnerOAuthRefreshAckResponse,
    PartnerOAuthRefreshResultResponse, decode_api_response, get_json_from_relay, path_encode,
    post_json_to_relay,
};
use primerouter_trust::PartnerCredentialRefreshResultPayload;

#[derive(Clone)]
pub(crate) struct PartnerCredentialSyncKey {
    pub(crate) sync_key_id: String,
    pub(crate) keypair: PartnerClientSyncKeypair,
}

pub(crate) fn load_or_create_partner_credential_sync_key(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    now_unix: u64,
) -> io::Result<PartnerCredentialSyncKey> {
    let runner = database.clone();
    let database = database.clone();
    let user_id = config.user_id.trim().to_string();
    let client_instance_id = config.client_instance_id.trim().to_string();
    if user_id.is_empty() || client_instance_id.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "user id and client instance id are required for the credential sync key",
        ));
    }
    runner.execute_blocking(async move {
        if let Some(existing) = load_key(&database, &user_id, &client_instance_id).await? {
            return Ok(existing);
        }
        let keypair = PartnerClientSyncKeypair::generate().map_err(io::Error::other)?;
        let public_key_b64 = keypair.public_key_b64();
        let sync_key_id = format!("{:x}", Sha256::digest(public_key_b64.as_bytes()));
        let insert = match database.driver() {
            crate::application::config::PartnerStorageDriver::Sqlite => {
                "INSERT OR IGNORE INTO partner_credential_sync_key(
                   user_id, client_instance_id, sync_key_id, private_key_b64, public_key_b64,
                   created_at, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?)"
            }
            crate::application::config::PartnerStorageDriver::Mysql => {
                "INSERT IGNORE INTO partner_credential_sync_key(
                   user_id, client_instance_id, sync_key_id, private_key_b64, public_key_b64,
                   created_at, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?)"
            }
        };
        sqlx::query(insert)
            .bind(&user_id)
            .bind(&client_instance_id)
            .bind(&sync_key_id)
            .bind(keypair.private_key_b64())
            .bind(&public_key_b64)
            .bind(to_i64(now_unix)?)
            .bind(to_i64(now_unix)?)
            .execute(database.pool())
            .await
            .map_err(database_error)?;
        load_key(&database, &user_id, &client_instance_id)
            .await?
            .ok_or_else(|| io::Error::other("credential sync key was not persisted"))
    })
}

pub(crate) fn reconcile_partner_credential_refresh_results(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    now_unix: u64,
) -> PartnerClientResult<usize> {
    let url = format!(
        "{}/relay/partner-credential-refresh-results?partnerInstanceId={}",
        config.relay_service_url.trim_end_matches('/'),
        path_encode(&config.client_instance_id)
    );
    let body = get_json_from_relay(config, &url).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::CredentialRefreshResultFetchFailed,
            error.safe_message(),
        )
        .with_remote_error(error.remote_error().cloned())
    })?;
    let results: Vec<PartnerOAuthRefreshResultResponse> =
        decode_api_response(&body, "partner credential refresh results")?;
    if results.is_empty() {
        return Ok(0);
    }
    let sync_key = load_or_create_partner_credential_sync_key(database, config, now_unix).map_err(
        |error| {
            PartnerClientError::new(
                PartnerClientApiStatus::CredentialSyncKeyStoreFailed,
                error.to_string(),
            )
            .with_source(error)
        },
    )?;
    let mut committed = 0;
    let mut first_transient_error = None;
    for result in results {
        // A foreign recipient is not a poison message; ACK would erase its ciphertext.
        if result.sync_key_id != sync_key.sync_key_id {
            continue;
        }
        match commit_refresh_result(database, config, &sync_key, &result, now_unix) {
            Ok(outcome) => match acknowledge_refresh_result(config, &result) {
                Ok(()) if outcome == RemoteRefreshCommit::Applied => committed += 1,
                Ok(()) => {}
                Err(error) => {
                    first_transient_error.get_or_insert(error);
                }
            },
            Err(error) if permanent_refresh_result_error(&error) => {
                if let Err(store_error) =
                    persist_refresh_result_rejection(database, config, &result, &error, now_unix)
                {
                    first_transient_error.get_or_insert(store_error);
                    continue;
                }
                if let Err(ack_error) = acknowledge_refresh_result(config, &result) {
                    first_transient_error.get_or_insert(ack_error);
                }
            }
            Err(error) => {
                first_transient_error.get_or_insert(error);
            }
        }
    }
    first_transient_error.map_or(Ok(committed), Err)
}

fn commit_refresh_result(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    sync_key: &PartnerCredentialSyncKey,
    result: &PartnerOAuthRefreshResultResponse,
    now_unix: u64,
) -> PartnerClientResult<RemoteRefreshCommit> {
    if result.sync_key_id != sync_key.sync_key_id {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialRefreshResultInvalid,
            "credential refresh result targets a different sync key",
        ));
    }
    let payload: PartnerCredentialRefreshResultPayload = sync_key
        .keypair
        .open_refresh_result_json(&result.operation_id, &result.sealed_payload)
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::CredentialRefreshResultDecryptionFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;
    validate_refresh_result(result, &payload)?;
    OAuthAccountStore::load(database, config)
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::CredentialRefreshResultCommitFailed,
                error.to_string(),
            )
            .with_source(error)
        })?
        .apply_remote_refresh_result(payload, now_unix)
        .map_err(|error| {
            let status = if matches!(
                error.kind(),
                io::ErrorKind::InvalidData | io::ErrorKind::InvalidInput | io::ErrorKind::NotFound
            ) {
                PartnerClientApiStatus::CredentialRefreshResultInvalid
            } else {
                PartnerClientApiStatus::CredentialRefreshResultCommitFailed
            };
            PartnerClientError::new(status, error.to_string()).with_source(error)
        })
}

fn permanent_refresh_result_error(error: &PartnerClientError) -> bool {
    matches!(
        error.status(),
        PartnerClientApiStatus::CredentialRefreshResultInvalid
            | PartnerClientApiStatus::CredentialRefreshResultDecryptionFailed
    )
}

fn persist_refresh_result_rejection(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    result: &PartnerOAuthRefreshResultResponse,
    error: &PartnerClientError,
    now_unix: u64,
) -> PartnerClientResult<()> {
    let database = database.clone();
    let user_id = config.user_id.clone();
    let operation_id = result.operation_id.clone();
    let registration_id = result.credential_registration_id.clone();
    let runtime_revision = result.runtime_config_revision;
    let previous_token_revision = result.previous_token_revision;
    let token_revision = result.token_revision;
    let reason_code = error.error_code().to_string();
    let reason_message = error.safe_message().to_string();
    database
        .clone()
        .execute_blocking(async move {
            let mut tx = database.begin_write().await?;
            let exists: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM credential_refresh_result_rejection WHERE operation_id=?",
            )
            .bind(&operation_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(database_error)?;
            if exists.is_none() {
                sqlx::query(
                    "INSERT INTO credential_refresh_result_rejection(
                       operation_id,user_id,credential_registration_id,runtime_config_revision,
                       previous_token_revision,token_revision,reason_code,reason_message,rejected_at
                     ) VALUES(?,?,?,?,?,?,?,?,?)",
                )
                .bind(operation_id)
                .bind(user_id)
                .bind(registration_id)
                .bind(to_i64(runtime_revision)?)
                .bind(to_i64(previous_token_revision)?)
                .bind(to_i64(token_revision)?)
                .bind(reason_code)
                .bind(reason_message)
                .bind(to_i64(now_unix)?)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            }
            tx.commit().await.map_err(database_error)
        })
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::CredentialRefreshResultCommitFailed,
                error.to_string(),
            )
            .with_source(error)
        })
}

fn validate_refresh_result(
    result: &PartnerOAuthRefreshResultResponse,
    payload: &PartnerCredentialRefreshResultPayload,
) -> PartnerClientResult<()> {
    let valid = payload.operation_id == result.operation_id
        && payload.credential_registration_id == result.credential_registration_id
        && payload.binding_id == result.binding_id
        && payload.runtime_config_revision == result.runtime_config_revision
        && payload.attested_worker_generation == result.attested_worker_generation
        && payload.previous_token_revision == result.previous_token_revision
        && payload.token_revision == result.token_revision
        && payload.sync_key_id == result.sync_key_id
        && payload.access_token_expires_at_unix == result.access_token_expires_at_unix
        && payload.token_revision == payload.previous_token_revision.saturating_add(1);
    if !valid {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialRefreshResultInvalid,
            "credential refresh result metadata does not match its encrypted payload",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum CredentialRefreshAckStatus {
    Acked,
}

impl CredentialRefreshAckStatus {
    fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "ACKED" => Some(Self::Acked),
            _ => None,
        }
    }
}

fn acknowledge_refresh_result(
    config: &PartnerClientContext,
    result: &PartnerOAuthRefreshResultResponse,
) -> PartnerClientResult<()> {
    let request = PartnerOAuthRefreshAckRequest {
        partner_instance_id: config.client_instance_id.clone(),
        operation_id: result.operation_id.clone(),
        token_revision: result.token_revision,
    };
    let request_json = serde_json::to_vec(&request).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::CredentialRefreshResultAckFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let url = format!(
        "{}/relay/partner-credential-refresh-results/ack",
        config.relay_service_url.trim_end_matches('/')
    );
    let body = post_json_to_relay(config, &url, &request_json)?;
    let response: PartnerOAuthRefreshAckResponse =
        decode_api_response(&body, "partner credential refresh acknowledgement")?;
    if response.operation_id != result.operation_id
        || response.token_revision != result.token_revision
        || CredentialRefreshAckStatus::parse(&response.status)
            != Some(CredentialRefreshAckStatus::Acked)
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialRefreshResultAckFailed,
            "Relay returned a mismatched credential refresh acknowledgement",
        ));
    }
    Ok(())
}

async fn load_key(
    database: &PartnerDatabase,
    user_id: &str,
    client_instance_id: &str,
) -> io::Result<Option<PartnerCredentialSyncKey>> {
    let row = sqlx::query(
        "SELECT sync_key_id, CAST(private_key_b64 AS CHAR) AS private_key_b64,
                CAST(public_key_b64 AS CHAR) AS public_key_b64
         FROM partner_credential_sync_key
         WHERE user_id = ? AND client_instance_id = ?",
    )
    .bind(user_id)
    .bind(client_instance_id)
    .fetch_optional(database.pool())
    .await
    .map_err(database_error)?;
    let driver = database.driver();
    row.map(|row| {
        let sync_key_id: String = row.try_get("sync_key_id").map_err(database_error)?;
        let private_key_b64 = decode_cast_text(&row, "private_key_b64", driver)?;
        let public_key_b64 = decode_cast_text(&row, "public_key_b64", driver)?;
        let keypair =
            PartnerClientSyncKeypair::from_base64_parts(&private_key_b64, &public_key_b64)
                .map_err(io::Error::other)?;
        Ok(PartnerCredentialSyncKey {
            sync_key_id,
            keypair,
        })
    })
    .transpose()
}

fn decode_cast_text(
    row: &sqlx::any::AnyRow,
    column: &str,
    driver: crate::application::config::PartnerStorageDriver,
) -> io::Result<String> {
    match driver {
        crate::application::config::PartnerStorageDriver::Sqlite => {
            row.try_get(column).map_err(database_error)
        }
        crate::application::config::PartnerStorageDriver::Mysql => {
            let bytes: Vec<u8> = row.try_get(column).map_err(database_error)?;
            String::from_utf8(bytes)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
        }
    }
}

fn to_i64(value: u64) -> io::Result<i64> {
    i64::try_from(value).map_err(|_| io::Error::other("timestamp exceeds database integer range"))
}

fn database_error(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::other(error)
}
