use crate::domain::account_benefits::BenefitQuery;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::infrastructure::http_transport::{UpstreamHttpClient, UpstreamHttpRequest};
use crate::infrastructure::provider::fingerprint::{
    claude::ClaudeFingerprintPolicy, codex::chatgpt_account_endpoint,
};
use crate::ports::account_probe::AccountBenefitsReport;
use primerouter_compat_contract::{
    ProviderId,
    auxiliary::{
        AccountProbeKind, AuxObserve, AuxiliaryOperation, EndpointParams, ObserveOpInput,
        ObserveOpOutput,
    },
};
use primerouter_core::account_benefits::{AccountResetOutcome, AccountResetResult};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn invalid(detail: &str) -> AttestedWorkerError {
    AttestedWorkerError::runtime_message(
        AttestedWorkerRuntimeStatus::AccountBenefitsFailed,
        "account benefits",
        detail,
    )
}

/// Strip credential and real identity fields before any account content reaches WASM.
/// Token/JWT parsing, identity comparisons and credential injection remain in the host.
pub(crate) fn non_secret_response(value: &mut Value) {
    match value {
        Value::Object(object) => {
            object.retain(|key, _| {
                let key: String = key
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .flat_map(char::to_lowercase)
                    .collect();
                !matches!(
                    key.as_str(),
                    "authorization"
                        | "proxyauthorization"
                        | "cookie"
                        | "setcookie"
                        | "credential"
                        | "credentials"
                        | "password"
                        | "secret"
                        | "clientsecret"
                        | "apikey"
                        | "email"
                        | "uuid"
                        | "accountid"
                        | "organizationid"
                        | "userid"
                        | "subject"
                        | "sub"
                        | "token"
                        | "accesstoken"
                        | "refreshtoken"
                        | "idtoken"
                        | "oauthtoken"
                        | "bearertoken"
                        | "sessiontoken"
                        | "fallbackcredittoken"
                )
            });
            for value in object.values_mut() {
                non_secret_response(value);
            }
        }
        Value::Array(items) => {
            for value in items {
                non_secret_response(value);
            }
        }
        _ => {}
    }
}

pub(crate) fn probe_account_json<T: serde::de::DeserializeOwned>(
    context: &RequestFingerprintContext,
    provider: ProviderId,
    kind: AccountProbeKind,
) -> AttestedWorkerResult<T> {
    let output = crate::infrastructure::compatibility::invoke_context_typed_owned::<AuxObserve>(
        context,
        ObserveOpInput::AccountProbe { provider, kind },
    )?;
    match output {
        ObserveOpOutput::AccountJson { value } => {
            serde_json::from_value(value).map_err(|_| invalid("invalid account module result"))
        }
        ObserveOpOutput::AccountText { text } => {
            serde_json::from_value(Value::from(text))
                .map_err(|_| invalid("invalid account module result"))
        }
        _ => Err(invalid("unexpected account probe output variant")),
    }
}

async fn call_operation(
    client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    context: &RequestFingerprintContext,
    operation: AuxiliaryOperation,
    params: EndpointParams,
    body: Option<&Value>,
) -> AttestedWorkerResult<(u16, Value)> {
    let (url, headers, transport) = if credential.auth_mode.is_codex_subscription_token() {
        let account = super::openai::service::codex::chatgpt_account_id_from_credential(credential)
            .ok_or_else(|| invalid("account ID unavailable"))?;
        let (resolved, headers, transport) = chatgpt_account_endpoint(
            Some(&account),
            Some(&credential.access_token),
            context,
            operation,
            params,
        )?;
        (resolved.url, headers, transport)
    } else {
        let (resolved, headers, transport) =
            ClaudeFingerprintPolicy::for_context(credential, Some(context))
                .resolve_endpoint(operation, params)?;
        (resolved.url, headers, transport)
    };
    let request = if body.is_some() {
        UpstreamHttpRequest::post(url)
    } else {
        UpstreamHttpRequest::get(url)
    };
    let mut request = request
        .headers(headers)
        .transport_profile(transport)
        .fingerprint_pool_partition_for_credential(credential);
    if !credential.access_token.trim().is_empty() {
        request = request.bearer_auth(&credential.access_token)?;
    }
    if let Some(body) = body {
        request = request.json(body)?;
    }
    // Mutation requests have no transport retry: a timeout may follow a successful redemption.
    let policy = crate::domain::worker_runtime_policy::current()?;
    let response = tokio::time::timeout(
        Duration::from_millis(if body.is_some() {
            policy.document.probe.benefits_mutation_timeout_ms
        } else {
            policy.document.probe.benefits_query_timeout_ms
        }),
        async {
            if body.is_some() {
                client.send(request).await
            } else {
                client.send_probe(request).await
            }
        },
    )
    .await
    .map_err(|_| invalid("upstream request timed out"))??;
    let status = response.status();
    if body.is_none() && !response.is_success() {
        let headers = response.headers().clone();
        let body = response.text()?;
        let pinned = context.pinned_compatibility().ok();
        return Err(super::failure_funnel::http_error_for_credential(
            credential,
            "account benefits",
            status,
            &body,
            &headers,
            pinned.as_ref(),
        ));
    }
    let value = serde_json::from_slice(response.bytes())
        .map_err(|_| invalid("invalid upstream benefit response"))?;
    Ok((status, value))
}

async fn query(
    client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    context: &RequestFingerprintContext,
    now: u64,
) -> AttestedWorkerResult<(BenefitQuery, String)> {
    if credential.auth_mode.is_codex_subscription_token() {
        let (usage, details) = tokio::join!(
            call_operation(
                client,
                credential,
                context,
                AuxiliaryOperation::CodexWhamUsage,
                EndpointParams::default(),
                None,
            ),
            call_operation(
                client,
                credential,
                context,
                AuxiliaryOperation::ResetCredits,
                EndpointParams::default(),
                None,
            ),
        );
        let (_, mut usage) = usage?;
        let mut details = match details {
            Ok((_, details)) => Some(details),
            Err(error) => {
                tracing::warn!(error = %error, "Codex reset credit query failed");
                None
            }
        };
        non_secret_response(&mut usage);
        if let Some(details) = details.as_mut() {
            non_secret_response(details);
        }
        let scope = super::openai::service::codex::chatgpt_account_id_from_credential(credential)
            .ok_or_else(|| invalid("account ID unavailable"))?;
        let benefits = probe_account_json(
            context,
            ProviderId::OpenAi,
            AccountProbeKind::Benefits {
                usage,
                details,
                now_unix_seconds: now,
            },
        )?;
        Ok((benefits, scope))
    } else if credential.auth_mode.is_claude_oauth_token() {
        let (usage, profile) = tokio::join!(
            call_operation(
                client,
                credential,
                context,
                AuxiliaryOperation::OAuthBenefitsUsage,
                EndpointParams::default(),
                None,
            ),
            call_operation(
                client,
                credential,
                context,
                AuxiliaryOperation::OAuthBenefitsProfile,
                EndpointParams::default(),
                None,
            ),
        );
        let (_, mut usage) = usage?;
        let (_, profile) = profile?;
        let org = profile
            .pointer("/organization/uuid")
            .and_then(Value::as_str)
            .and_then(|id| uuid::Uuid::parse_str(id).ok())
            .filter(|id| !id.is_nil())
            .ok_or_else(|| {
                invalid("Claude organization unavailable; user:profile permission is required")
            })?;
        non_secret_response(&mut usage);
        let benefits = probe_account_json(
            context,
            ProviderId::Anthropic,
            AccountProbeKind::Benefits {
                usage,
                details: None,
                now_unix_seconds: now,
            },
        )?;
        Ok((benefits, org.to_string()))
    } else {
        Err(invalid("OAuth subscription account required"))
    }
}

pub(crate) async fn execute(
    client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    context: &RequestFingerprintContext,
    reset_operation: Option<(&str, &str)>,
) -> AttestedWorkerResult<AccountBenefitsReport> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| invalid("clock unavailable"))?
        .as_secs();
    let (mut snapshot, scope) = query(client, credential, context, now).await?;
    let scope_key = format!(
        "{}:{:x}",
        snapshot.benefits.provider,
        Sha256::digest(scope.as_bytes())
    );
    let mut reset_result = None;
    if let Some((operation, expected_scope)) = reset_operation {
        if uuid::Uuid::parse_str(operation).is_err() || expected_scope != scope_key {
            return Err(invalid(
                "reset operation identity does not match the selected account",
            ));
        }
        let mut outcome = AccountResetOutcome::NotAvailable;
        if snapshot.benefits.can_reset {
            let provider_id = super::endpoints::provider_id_for_code(&snapshot.benefits.provider)
                .unwrap_or_else(|_| {
                    if credential.auth_mode.is_codex_subscription_token() {
                        ProviderId::OpenAi
                    } else {
                        ProviderId::Anthropic
                    }
                });
            let params = if credential.auth_mode.is_codex_subscription_token() {
                EndpointParams::default()
            } else {
                if snapshot.credit_id.is_none() {
                    return Err(invalid("Claude grant unavailable"));
                }
                EndpointParams {
                    organization: Some(scope.clone()),
                    ..Default::default()
                }
            };
            let body: Value = probe_account_json(
                context,
                provider_id,
                AccountProbeKind::ResetRequest {
                    operation_id: operation.to_string(),
                    credit_id: snapshot.credit_id.clone(),
                },
            )?;
            outcome = match call_operation(
                client,
                credential,
                context,
                AuxiliaryOperation::ResetConsume,
                params,
                Some(&body),
            )
            .await
            {
                Ok((status, mut value)) => {
                    non_secret_response(&mut value);
                    probe_account_json::<String>(
                        context,
                        provider_id,
                        AccountProbeKind::ResetOutcome {
                            status,
                            body: value,
                        },
                    )
                    .ok()
                    .and_then(|raw| AccountResetOutcome::parse(&raw))
                    .unwrap_or(AccountResetOutcome::Unconfirmed)
                }
                Err(_) => AccountResetOutcome::Unconfirmed,
            };
            match tokio::time::timeout(
                Duration::from_millis(
                    crate::domain::worker_runtime_policy::current()?
                        .document
                        .probe
                        .reset_verification_timeout_ms,
                ),
                query(client, credential, context, now),
            )
            .await
            {
                Ok(Ok((fresh, _))) => snapshot = fresh,
                _ => snapshot.benefits.query_incomplete = true,
            }
        }
        reset_result = Some(AccountResetResult {
            operation_id: operation.to_string(),
            outcome,
            benefits: Some(snapshot.benefits.clone()),
            quota_refreshed: false,
            replayed: false,
        });
    }
    Ok(AccountBenefitsReport {
        benefits: snapshot.benefits,
        reset_scope_key: scope_key,
        reset_result,
    })
}
