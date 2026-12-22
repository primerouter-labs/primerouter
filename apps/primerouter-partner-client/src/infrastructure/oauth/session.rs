use std::time::Duration;

use sqlx::Row;

use super::util::{now_unix, random_hex};
use crate::application::config::PartnerStorageDriver;
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::oauth::{
    LlmProviderOAuthAuthUrlView, LlmProviderOAuthFlow, LlmProviderOAuthSession,
};
use crate::infrastructure::database::PartnerDatabase;

const OAUTH_SESSION_TTL: Duration = Duration::from_secs(30 * 60);

#[allow(clippy::too_many_arguments)]
pub(super) fn save_session(
    database: &PartnerDatabase,
    user_id: &str,
    flow: LlmProviderOAuthFlow,
    state: String,
    code_verifier: String,
    redirect_uri: String,
    scope: String,
    auth_url: String,
) -> PartnerClientResult<LlmProviderOAuthAuthUrlView> {
    let session_id = random_hex(16)?;
    let now = now_unix();
    let expires_at_unix = now.saturating_add(OAUTH_SESSION_TTL.as_secs());
    let user_id = user_id.to_string();
    let llm_provider_code = flow.llm_provider_code().to_string();
    let channel_code = flow.channel_code().to_string();
    let flow_name = flow.flow().to_string();
    let runner = database.clone();
    let database = database.clone();
    let result_session_id = session_id.clone();
    let result_state = state.clone();
    let result_redirect_uri = redirect_uri.clone();
    let result_scope = scope.clone();
    let result_provider = llm_provider_code.clone();
    let result_channel = channel_code.clone();
    let result_flow = flow_name.clone();
    runner
        .execute_blocking(async move {
            let mut transaction = database.begin_write().await?;
            sqlx::query(
                "DELETE FROM oauth_authorization_session
                 WHERE user_id = ? AND (expires_at <= ? OR consumed_at IS NOT NULL)",
            )
            .bind(&user_id)
            .bind(to_i64(now)?)
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?;
            sqlx::query(
                "INSERT INTO oauth_authorization_session(
                   session_id, user_id, state, code_verifier, llm_provider_code, channel_code,
                   flow, redirect_uri, scope, created_at, expires_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(session_id)
            .bind(user_id)
            .bind(state)
            .bind(code_verifier)
            .bind(llm_provider_code)
            .bind(channel_code)
            .bind(flow_name)
            .bind(redirect_uri)
            .bind(scope)
            .bind(to_i64(now)?)
            .bind(to_i64(expires_at_unix)?)
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?;
            transaction.commit().await.map_err(database_error)
        })
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::OAuthSessionStoreWriteFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;

    Ok(LlmProviderOAuthAuthUrlView {
        auth_url,
        session_id: result_session_id,
        state: result_state,
        llm_provider_code: result_provider,
        channel_code: result_channel,
        flow: result_flow,
        redirect_uri: result_redirect_uri,
        scope: result_scope,
        expires_at_unix,
    })
}

pub(super) fn delete_session(
    database: &PartnerDatabase,
    user_id: &str,
    session_id: &str,
) -> PartnerClientResult<()> {
    let runner = database.clone();
    let database = database.clone();
    let user_id = user_id.to_string();
    let session_id = session_id.to_string();
    runner
        .execute_blocking(async move {
            sqlx::query(
                "DELETE FROM oauth_authorization_session WHERE user_id = ? AND session_id = ?",
            )
            .bind(user_id)
            .bind(session_id)
            .execute(database.pool())
            .await
            .map(|_| ())
            .map_err(database_error)
        })
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::OAuthSessionStoreDeleteFailed,
                error.to_string(),
            )
            .with_source(error)
        })
}

pub(super) fn oauth_session(
    database: &PartnerDatabase,
    user_id: &str,
    session_id: &str,
    expected_flow: LlmProviderOAuthFlow,
) -> PartnerClientResult<LlmProviderOAuthSession> {
    let session = load_session(database, user_id, session_id)?;
    if session.flow != expected_flow.flow() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::OAuthSessionFlowMismatch,
            "OAuth session flow does not match this LLM provider",
        ));
    }
    Ok(session)
}

pub(super) fn oauth_session_any_claude(
    database: &PartnerDatabase,
    user_id: &str,
    session_id: &str,
) -> PartnerClientResult<LlmProviderOAuthSession> {
    let session = load_session(database, user_id, session_id)?;
    if session.flow != LlmProviderOAuthFlow::ClaudeCode.flow()
        && session.flow != LlmProviderOAuthFlow::ClaudeSetupToken.flow()
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::OAuthSessionFlowMismatch,
            "oauth session flow does not match Claude",
        ));
    }
    Ok(session)
}

fn load_session(
    database: &PartnerDatabase,
    user_id: &str,
    session_id: &str,
) -> PartnerClientResult<LlmProviderOAuthSession> {
    let session_id = session_id.trim();
    if session_id.is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::OAuthSessionIdMissing,
            "oauth session id is required",
        ));
    }
    let now = now_unix();
    let runner = database.clone();
    let database = database.clone();
    let driver = database.driver();
    let user_id = user_id.to_string();
    let session_id = session_id.to_string();
    let session = runner
        .execute_blocking(async move {
            let row = sqlx::query(
                "SELECT state, code_verifier, llm_provider_code, channel_code,
                        flow, CAST(redirect_uri AS CHAR), expires_at
                 FROM oauth_authorization_session
                 WHERE user_id = ? AND session_id = ? AND expires_at > ? AND consumed_at IS NULL",
            )
            .bind(user_id)
            .bind(session_id)
            .bind(to_i64(now)?)
            .fetch_optional(database.pool())
            .await
            .map_err(database_error)?;
            row.map(|row| {
                Ok(LlmProviderOAuthSession {
                    state: row.try_get(0).map_err(database_error)?,
                    code_verifier: row.try_get(1).map_err(database_error)?,
                    llm_provider_code: row.try_get(2).map_err(database_error)?,
                    channel_code: row.try_get(3).map_err(database_error)?,
                    flow: row.try_get(4).map_err(database_error)?,
                    redirect_uri: text_column(&row, 5, driver)?,
                    expires_at_unix: non_negative(row.try_get(6).map_err(database_error)?)?,
                })
            })
            .transpose()
        })
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::OAuthSessionStoreReadFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;
    session
        .filter(|session| session.expires_at_unix > now)
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::OAuthSessionExpired,
                "oauth session was not found or expired",
            )
        })
}

fn to_i64(value: u64) -> std::io::Result<i64> {
    i64::try_from(value).map_err(|_| std::io::Error::other("timestamp exceeds database range"))
}

fn non_negative(value: i64) -> std::io::Result<u64> {
    u64::try_from(value).map_err(|_| std::io::Error::other("timestamp must not be negative"))
}

fn text_column(
    row: &sqlx::any::AnyRow,
    index: usize,
    driver: PartnerStorageDriver,
) -> std::io::Result<String> {
    match driver {
        PartnerStorageDriver::Sqlite => row.try_get(index).map_err(database_error),
        PartnerStorageDriver::Mysql => {
            let bytes: Vec<u8> = row.try_get(index).map_err(database_error)?;
            String::from_utf8(bytes)
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
        }
    }
}

fn database_error(error: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(error.to_string())
}
