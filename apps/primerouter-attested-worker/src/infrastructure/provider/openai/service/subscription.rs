use crate::domain::account_status::SubscriptionObservation;
use crate::domain::error::AttestedWorkerResult;
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::infrastructure::http_transport::{UpstreamHttpClient, UpstreamHttpRequest};
use crate::infrastructure::provider::account_benefits::non_secret_response;
use crate::infrastructure::provider::fingerprint::{
    codex::codex_resolved_endpoint, headers_from_resolved,
};
use primerouter_compat_contract::{
    ProviderId,
    auxiliary::{
        AccountProbeKind, AuxObserve, AuxiliaryOperation, EndpointParams, ObserveOpInput,
        ObserveOpOutput,
    },
};
use primerouter_trust::PartnerCredentialPayload;
use serde_json::Value;

pub(crate) async fn query_subscription(
    client: &UpstreamHttpClient,
    credential: &PartnerCredentialPayload,
    expected_plan: &str,
    account_id: &str,
    context: &RequestFingerprintContext,
) -> AttestedWorkerResult<Option<SubscriptionObservation>> {
    let account_query: String = form_urlencoded::byte_serialize(account_id.as_bytes()).collect();
    let (resolved, transport) = codex_resolved_endpoint(
        context,
        AuxiliaryOperation::Subscriptions,
        None,
        EndpointParams {
            account_query: Some(account_query),
            ..Default::default()
        },
    )?;
    Ok(async {
        let headers = headers_from_resolved(
            &resolved,
            Some(&credential.access_token),
            Some(account_id),
            None,
        )
        .ok()?;
        let request = UpstreamHttpRequest::get(&resolved.url)
            .headers(headers)
            .transport_profile(transport);
        let response = client.send_probe(request).await.ok()?;
        if !response.is_success() {
            return None;
        }
        let mut body: Value = serde_json::from_str(&response.text().ok()?).ok()?;
        non_secret_response(&mut body);
        let output = crate::infrastructure::compatibility::invoke_context_typed_owned::<AuxObserve>(
            context,
            ObserveOpInput::AccountProbe {
                provider: ProviderId::OpenAi,
                kind: AccountProbeKind::Subscription {
                    body,
                    expected_plan: expected_plan.to_string(),
                },
            },
        )
        .ok()?;
        match output {
            ObserveOpOutput::SubscriptionStatus {
                status: Some(status),
            } => Some(SubscriptionObservation {
                active: status.active,
                will_renew: status.will_renew,
                expires_at_unix: status.expires_at_unix,
                renewal_at_unix: status.renewal_at_unix,
            }),
            _ => None,
        }
    }
    .await)
}
