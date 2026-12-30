use crate::domain::{
    client_config::ClientServiceConfig,
    error::{UserClientApiStatus, UserClientError, UserClientResult},
    usage::*,
};
use crate::ports::usage::{ClientUsageRelay, ClientUsageStore, ClientUsageSyncScheduler};
use serde_json::Value;
use std::collections::BTreeMap;

pub(crate) fn scope(config: &ClientServiceConfig) -> UsageScope {
    UsageScope {
        login_key_id: config.api_key_id.clone(),
        user_id: config.user_id.clone(),
        instance_id: config.client_instance.id.clone(),
    }
}
pub(crate) struct ClientUsageService<'a> {
    pub(crate) evidence_store: std::sync::Arc<dyn crate::ports::usage::ClientRequestEvidenceStore>,
    pub relay: &'a dyn ClientUsageRelay,
    pub store: &'a dyn ClientUsageStore,
    pub scheduler: &'a dyn ClientUsageSyncScheduler,
}
impl ClientUsageService<'_> {
    pub fn options(
        &self,
        config: &ClientServiceConfig,
        catalog_names: &BTreeMap<String, String>,
        workspace_names: Option<&BTreeMap<String, String>>,
    ) -> UserClientResult<Value> {
        let mut options = self.store.options(&scope(config))?;
        if let Some(models) = options["models"].as_array_mut() {
            for model in models {
                if let Some(id) = model["id"].as_str()
                    && let Some(name) = workspace_names
                        .and_then(|names| names.get(id))
                        .or_else(|| catalog_names.get(id))
                {
                    model["label"] = Value::String(name.clone());
                }
            }
        }
        if workspace_names.is_some() {
            for field in ["providers", "channels", "privateSpaces"] {
                options[field] = Value::Array(Vec::new());
            }
        }
        Ok(options)
    }
    pub fn list(
        &self,
        config: &ClientServiceConfig,
        workspace_names: Option<&BTreeMap<String, String>>,
        mut query: ClientUsageQuery,
    ) -> UserClientResult<ClientUsagePage> {
        query.page_no = query.page_no.max(1);
        query.page_size = query.page_size.clamp(1, 100);
        query.filters.remove("clientInstanceId");
        if let Some(names) = workspace_names {
            if let Some(keyword) = query.filters.get("keyword").filter(|value| !value.is_empty()) {
                let keyword = keyword.to_lowercase();
                query.matching_model_ids = names
                    .iter()
                    .filter(|(_, name)| name.to_lowercase().contains(&keyword))
                    .map(|(id, _)| id.clone())
                    .collect();
            }
            for filter in ["channelId", "llmProviderId", "privateSpaceId", "routeSourceType"] {
                query.filters.remove(filter);
            }
        }
        let mut page = self.store.list(&scope(config), &query)?;
        if let Some(names) = workspace_names {
            for row in &mut page.items {
                member_record(row, names);
            }
        }
        page.sync = self.scheduler.status(config)?;
        Ok(page)
    }
    pub fn request_sync(&self, config: &ClientServiceConfig, force: bool) {
        self.scheduler.request(config, force);
    }
    pub fn status(&self, config: &ClientServiceConfig) -> UserClientResult<ClientUsageSyncStatus> {
        self.scheduler.status(config)
    }
    pub fn forget(&self, user_id: &str) {
        self.scheduler.forget(user_id);
    }
    pub fn detail(
        &self,
        config: &ClientServiceConfig,
        id: &str,
        refresh: bool,
        workspace_names: Option<&BTreeMap<String, String>>,
    ) -> UserClientResult<Value> {
        let scope = scope(config);
        let revision = self.store.record_revision(&scope, id)?.ok_or_else(|| {
            UserClientError::new(
                UserClientApiStatus::UsageRecordNotFound,
                "The request is not part of this Client's local journal",
            )
        })?;
        let cached = self.store.cached_detail(&scope, id)?;
        if refresh || cached.as_ref().is_none_or(|item| item.revision != revision) {
            self.scheduler.request_detail(config, id);
        }
        let local = self
            .evidence_store
            .local_record(&scope, id)?
            .ok_or_else(invalid_sync)?;
        if let Some(names) = workspace_names {
            let mut request = local;
            member_record(&mut request, names);
            return Ok(serde_json::json!({
                "request":request, "usageReceipt":null, "routeAttempts":[], "latencies":[],
                "routingVisible":false, "plaintextVisible":false,
                "platformDetailPending": self.scheduler.detail_pending(config, id)
            }));
        }
        let evidence = self.evidence_store.evidence(&scope, id)?;
        let platform_detail_pending = self.scheduler.detail_pending(config, id);
        let mut value = cached.map(|item| item.value).unwrap_or_else(|| {
            serde_json::json!({
                "usageReceipt":null,"routeAttempts":[],"latencies":[],"plaintextVisible":false
            })
        });
        value["platformDetailPending"] = Value::Bool(platform_detail_pending);
        value["request"] = local.clone();
        overlay_evidence(&mut value, &local, &evidence)?;
        Ok(value)
    }
    pub fn clients(&self, config: &ClientServiceConfig) -> UserClientResult<Vec<Value>> {
        Ok(self
            .relay
            .clients(config)?
            .into_iter()
            .filter(|client| {
                client["instanceId"].as_str() == Some(config.client_instance.id.as_str())
            })
            .collect())
    }
}

// Project merged journal rows as well as older cached rows. Keep the signed evidence intact.
fn member_record(row: &mut Value, names: &BTreeMap<String, String>) {
    // Local failures can precede route selection. The workspace catalog identifies
    // their models without needing a provider or changing the recorded wire ID.
    if let Some(name) = row["model"]["model"].as_str().and_then(|id| names.get(id)) {
        row["model"]["displayName"] = Value::String(name.clone());
    }
    if let Some(fields) = row.as_object_mut() {
        if let Some(tier) = fields.get("chargeBreakdown").and_then(|charge| charge.get("serviceTier")).and_then(Value::as_str) {
            fields.insert("billedServiceTier".into(), Value::String(tier.to_owned()));
        }
        for key in [
            "llmProvider", "channel", "plan", "upstreamEndpoint", "upstreamAccountId",
            "partnerLlmAccountKey", "partnerLlmAccountKeyType", "workerFingerprintPlatform",
            "upstreamResponseModel", "upstreamTransport", "attestedWorkerId", "localObservation",
            "signedExecution", "moderation", "errorReason", "transactionId", "transactionStatus",
            "walletTxId", "totalChargedAmount", "amount", "chargeBreakdown", "sellRatio",
        ] {
            fields.remove(key);
        }
        fields.insert(
            "routeSource".into(),
            serde_json::json!({"type": UsageRouteSourceType::Enterprise.as_str()}),
        );
    }
}

pub(crate) struct SyncProgress {
    pub processed: u64,
    pub has_more: bool,
    pub has_pending: bool,
}
pub(crate) struct ClientUsageSyncService<'a> {
    pub evidence_store: &'a dyn crate::ports::usage::ClientRequestEvidenceStore,
    pub relay: &'a dyn ClientUsageRelay,
    pub store: &'a dyn ClientUsageStore,
}
impl ClientUsageSyncService<'_> {
    pub fn pull_page(
        &self,
        config: &ClientServiceConfig,
        now_ms: u64,
    ) -> UserClientResult<SyncProgress> {
        let scope = scope(config);
        let before = self.store.state(&scope)?;
        let batch = self.relay.sync(config, before.cursor.as_deref())?;
        let changed_epoch = before
            .epoch
            .as_deref()
            .is_some_and(|epoch| epoch != batch.epoch);
        if batch.cursor.is_empty()
            || uuid::Uuid::parse_str(&batch.epoch).is_err()
            || batch.through_revision > i64::MAX as u64
            || (!batch.reset && !changed_epoch && batch.through_revision < before.revision)
        {
            return Err(invalid_sync());
        }
        let mut previous = if batch.reset || changed_epoch {
            0
        } else {
            before.revision
        };
        for item in &batch.items {
            if item.request_id.is_empty()
                || item.revision <= previous
                || item.revision > batch.through_revision
            {
                return Err(invalid_sync());
            }
            previous = item.revision;
            match (&item.record, item.deleted) {
                (None, true) => {}
                (Some(record), false)
                    if record["requestId"].as_str() == Some(item.request_id.as_str())
                        && record["userId"].as_str() == Some(config.user_id.as_str())
                        && record["userClient"]["id"].as_str()
                            == Some(config.client_instance.id.as_str()) => {}
                _ => return Err(invalid_sync()),
            }
        }
        if batch.has_more && batch.items.is_empty() {
            return Err(invalid_sync());
        }
        let applied = self
            .store
            .apply(&scope, before.cursor.as_deref(), &batch, now_ms)?;
        Ok(SyncProgress {
            processed: if applied { batch.items.len() as u64 } else { 0 },
            has_more: !applied || batch.has_more,
            has_pending: self.store.has_pending(&scope)?,
        })
    }
}
fn invalid_sync() -> UserClientError {
    UserClientError::new(
        UserClientApiStatus::UsageSyncInvalid,
        "Relay usage batch failed scope or cursor validation",
    )
}

/// Metadata captured before the request leaves this Client. It contains no credentials or input body.
pub(crate) fn local_request_record(
    config: &ClientServiceConfig,
    id: &str,
    provider: &str,
    model: &str,
    request_type: crate::domain::provider_api::RelayRequestType,
) -> Value {
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    serde_json::json!({
        "requestId":id, "userId":config.user_id, "userClient": config.client_instance,
        "apiKeyId":config.api_key_id, "apiKeyName":config.api_key_name,
        "llmProvider":{"id":"", "code":provider, "name":""},
        "model":{"id":"", "model":model, "displayName":model},
        "createdAt":now, "updatedAt":now,
        "status": primerouter_core::relay::RelayRequestStatus::Received.as_str(),
        "requestType": request_type.as_wire_name(),
        "recordSource": UsageRecordSource::Local.as_str(),
        "clientRequestSource": primerouter_compat_contract::agent::UNKNOWN_AGENT,
        "reasoningEffort": crate::domain::usage::USAGE_DEFAULT_REASONING_EFFORT,
        "inboundEndpoint":"", "upstreamEndpoint":"",
        "routeSource":{"type": UsageRouteSourceType::Unknown.as_str()}
    })
}

fn observed_speed(payload: &Value) -> &Value {
    let field =
        if payload["executedOperation"] == primerouter_core::protocol::operation::CLAUDE_MESSAGES {
            "speed"
        } else {
            "serviceTier"
        };
    &payload["observed"][field]
}

pub(crate) fn apply_receipt_facts(
    record: &mut Value,
    original: &str,
) -> Result<primerouter_core::relay::RelayRequestStatus, serde_json::Error> {
    let envelope: Value = serde_json::from_str(original)?;
    let payload = &envelope["payload"];
    if let Some(map) = record.as_object_mut() {
        map.remove("signedExecution");
    }
    record["hasUsageReceipt"] = Value::Bool(true);
    let receipt_status = match payload["outcome"]["status"]
        .as_str()
        .and_then(primerouter_trust::UsageReceiptOutcomeStatus::from_wire_name)
    {
        Some(primerouter_trust::UsageReceiptOutcomeStatus::Completed) => {
            primerouter_core::relay::RelayRequestStatus::Completed
        }
        Some(primerouter_trust::UsageReceiptOutcomeStatus::Cancelled) => {
            primerouter_core::relay::RelayRequestStatus::Cancelled
        }
        _ => primerouter_core::relay::RelayRequestStatus::Failed,
    };
    for (target, source) in [
        (
            "reasoningEffort",
            &payload["observed"]["effectiveReasoningEffort"],
        ),
        (
            "requestedReasoningEffort",
            &payload["observed"]["requestedReasoningEffort"],
        ),
        ("upstreamEndpoint", &payload["upstream"]["url"]),
        (
            "upstreamResponseModel",
            &payload["observed"]["upstreamResponseModel"],
        ),
        ("actualServiceTier", observed_speed(payload)),
        (
            "workerFingerprintPlatform",
            &payload["observed"]["workerFingerprintPlatform"],
        ),
        (
            "clientOperatingSystem",
            &payload["observed"]["clientOperatingSystem"],
        ),
        ("upstreamTransport", &payload["transport"]),
        ("thinking", &payload["upstream"]["thinking"]),
    ] {
        if !source.is_null() {
            record[target] = source.clone();
        }
    }
    if let Some(error_code) = payload["outcome"]["errorCode"].as_str() {
        record["errorCode"] = Value::String(error_code.to_string());
    }
    if let Some(biz_code) = payload["outcome"]["bizCode"].as_i64() {
        record["bizCode"] = Value::from(biz_code);
    }
    let parsed_usage = payload["rawUsageJson"]
        .as_str()
        .and_then(|text| serde_json::from_str::<Value>(text).ok());
    let usage_root = parsed_usage.as_ref().unwrap_or(&payload["rawUsageJson"]);
    let usage = usage_root
        .get("usage")
        .filter(|value| value.is_object())
        .or_else(|| {
            usage_root
                .get("usageMetadata")
                .filter(|value| value.is_object())
        })
        .or_else(|| {
            usage_root
                .get("metadataEvent")
                .and_then(|value| value.get("tokenUsage"))
                .filter(|value| value.is_object())
        })
        .unwrap_or(usage_root);
    if usage.get("promptTokenCount").is_some()
        || usage.get("toolUsePromptTokenCount").is_some()
        || usage.get("candidatesTokenCount").is_some()
        || usage.get("thoughtsTokenCount").is_some()
        || usage.get("totalTokenCount").is_some()
    {
        if usage.get("promptTokenCount").is_some() || usage.get("toolUsePromptTokenCount").is_some()
        {
            let input = usage["promptTokenCount"].as_u64().unwrap_or(0)
                + usage["toolUsePromptTokenCount"].as_u64().unwrap_or(0);
            record["inputTokens"] = Value::from(input);
        }
        if usage.get("candidatesTokenCount").is_some() || usage.get("thoughtsTokenCount").is_some()
        {
            let output = usage["candidatesTokenCount"].as_u64().unwrap_or(0)
                + usage["thoughtsTokenCount"].as_u64().unwrap_or(0);
            record["outputTokens"] = Value::from(output);
        }
        if let Some(total) = usage.get("totalTokenCount").filter(|v| v.is_number()) {
            record["totalTokens"] = total.clone();
        }
    } else if usage.get("uncachedInputTokens").is_some()
        || usage.get("outputTokens").is_some()
        || usage.get("cacheReadInputTokens").is_some()
        || usage.get("cacheWriteInputTokens").is_some()
        || usage.get("totalTokens").is_some()
    {
        let input = usage["uncachedInputTokens"].as_u64().unwrap_or(0)
            + usage["cacheReadInputTokens"].as_u64().unwrap_or(0)
            + usage["cacheWriteInputTokens"].as_u64().unwrap_or(0);
        if usage.get("uncachedInputTokens").is_some()
            || usage.get("cacheReadInputTokens").is_some()
            || usage.get("cacheWriteInputTokens").is_some()
        {
            record["inputTokens"] = Value::from(input);
        }
        if let Some(output) = usage.get("outputTokens").filter(|v| v.is_number()) {
            record["outputTokens"] = output.clone();
        }
        if let Some(total) = usage.get("totalTokens").filter(|v| v.is_number()) {
            record["totalTokens"] = total.clone();
        }
    } else {
        for (target, names) in [
            ("inputTokens", &["input_tokens", "prompt_tokens"][..]),
            ("outputTokens", &["output_tokens", "completion_tokens"][..]),
            ("totalTokens", &["total_tokens"][..]),
        ] {
            if let Some(value) = names
                .iter()
                .find_map(|name| usage.get(name).filter(|value| value.is_number()))
            {
                record[target] = value.clone();
            }
        }
    }
    Ok(receipt_status)
}

fn trusted_keys(evidence: &Value) -> Vec<String> {
    evidence["proofs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["locallyVerified"] == true)
        .filter_map(|item| item["proof"]["attestationDocumentJson"].as_str())
        .filter_map(|text| serde_json::from_str::<Value>(text).ok())
        .filter_map(|doc| doc["usageSigningPublicKeyB64"].as_str().map(str::to_owned))
        .collect()
}

fn verify_original_receipt(original: &str, id: &str, keys: &[String]) -> bool {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Envelope<'a> {
        #[serde(borrow)]
        payload: &'a serde_json::value::RawValue,
        signature_b64: String,
    }
    let Ok(envelope) = serde_json::from_str::<Envelope>(original) else {
        return false;
    };
    let Ok(payload) = serde_json::from_str::<Value>(envelope.payload.get()) else {
        return false;
    };
    if let Some(upstream) = payload.get("upstream").and_then(Value::as_object)
        && let Some(url) = upstream
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        && let Some(allowed_domains) = upstream
            .get("allowedDomains")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .filter(|domains| !domains.is_empty())
    {
        let exact_ok =
            primerouter_trust::domain_allowlist::allows_url(url, &allowed_domains, true).is_ok();
        let root_ok =
            primerouter_trust::domain_allowlist::allows_url(url, &allowed_domains, false).is_ok();
        if !exact_ok && !root_ok {
            return false;
        }
    }
    payload["requestId"] == id
        && payload["schema"] == primerouter_trust::ATTESTED_WORKER_USAGE_RECEIPT_SCHEMA
        && keys.iter().any(|key| {
            primerouter_trust::verify_usage_receipt_json_signature(
                envelope.payload,
                &envelope.signature_b64,
                key,
            )
            .is_ok()
        })
}

fn moderation_status(
    original: &str,
    id: &str,
    keys: &[String],
) -> ModerationVerificationStatus {
    let Ok(receipt) = serde_json::from_str::<primerouter_trust::SignedModerationReceipt>(original)
    else {
        return ModerationVerificationStatus::Invalid;
    };
    let Ok(payload) = serde_json::from_str::<Value>(&receipt.payload_json) else {
        return ModerationVerificationStatus::Invalid;
    };
    if payload["requestId"] != id {
        return ModerationVerificationStatus::Invalid;
    }
    let Some(key) = payload["usageSigningPublicKeyB64"].as_str() else {
        return ModerationVerificationStatus::Invalid;
    };
    if !keys.iter().any(|known| known == key) {
        return ModerationVerificationStatus::KeyUnconfirmed;
    }
    if primerouter_trust::verify_moderation_receipt(&receipt, key).is_ok() {
        ModerationVerificationStatus::Verified
    } else {
        ModerationVerificationStatus::Invalid
    }
}

fn overlay_evidence(detail: &mut Value, record: &Value, evidence: &Value) -> UserClientResult<()> {
    detail["localEvidence"] = evidence.clone();
    detail["historicalTeeProofs"] = Value::Array(
        evidence["proofs"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| item["proof"].clone())
            .collect(),
    );
    if let Some(receipt) = evidence["receipts"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| item["locallyVerified"] == true)
    {
        let original = receipt["signedReceiptJson"].as_str().unwrap_or_default();
        let envelope: Value = serde_json::from_str(original).map_err(|error| {
            UserClientError::new(UserClientApiStatus::UsageSyncInvalid, error.to_string())
        })?;
        let payload = &envelope["payload"];
        let received =
            chrono::DateTime::from_timestamp_millis(receipt["recordedAtMs"].as_i64().unwrap_or(0))
                .map(|time| time.to_rfc3339());
        let signed_receipt_sha256 = crate::application::user_session::sha256_hex(original);
        let usage_json = detail["usageReceipt"]
            .as_object()
            .filter(|relay_receipt| {
                relay_receipt
                    .get("signedReceiptSha256")
                    .and_then(Value::as_str)
                    == Some(signed_receipt_sha256.as_str())
            })
            .and_then(|relay_receipt| relay_receipt.get("usageJson"))
            .cloned()
            .unwrap_or(Value::Null);
        let mut view = serde_json::json!({
            "requestId":record["requestId"], "usageFormat":payload["usageFormat"],
            "usageSigningPublicKeyB64":payload["usageSigningPublicKeyB64"], "signatureB64":envelope["signatureB64"],
            "signedReceiptJson":original,"rawUsageJson":payload["rawUsageJson"].to_string(),"usageJson":usage_json,
            "signedReceiptSha256":signed_receipt_sha256,
            "receivedAt":received, "localSignatureVerified":true,
            "verifiedTier":payload["observed"]["verifiedTier"], "serviceTier":observed_speed(payload),
            "upstreamResponseModel":payload["observed"]["upstreamResponseModel"],
            "clientOperatingSystem":payload["observed"]["clientOperatingSystem"],
            "pathMappingStatus":payload["observed"]["pathMappingStatus"]
        });
        for key in [
            "inputTokens",
            "outputTokens",
            "totalTokens",
            "cachedTokens",
            "cacheCreationTokens",
            "cacheCreation5mTokens",
            "cacheCreation1hTokens",
            "cacheReadTokens",
            "cacheReadTextTokens",
            "cacheReadImageTokens",
            "reasoningTokens",
            "inputTextTokens",
            "inputImageTokens",
            "outputTextTokens",
            "outputImageTokens",
            "imageCount",
            "imageGenerationInputTokens",
            "imageGenerationInputTextTokens",
            "imageGenerationInputImageTokens",
            "imageGenerationOutputTokens",
            "imageGenerationOutputTextTokens",
            "imageGenerationOutputImageTokens",
            "imageGenerationTotalTokens",
        ] {
            view[key] = record[key].clone();
        }
        detail["usageReceipt"] = view;
    } else {
        detail["usageReceipt"] = Value::Null;
    }
    let keys = trusted_keys(evidence);
    let id = record["requestId"].as_str().unwrap_or_default();
    let mut receipts = Vec::new();
    for item in evidence["moderationReceipts"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let original = item["signedReceiptJson"].as_str().unwrap_or_default();
        let envelope: Value = serde_json::from_str(original).unwrap_or(Value::Null);
        let payload: Value =
            serde_json::from_str(envelope["payloadJson"].as_str().unwrap_or_default())
                .unwrap_or(Value::Null);
        let status = if item["locallyVerified"] == true {
            ModerationVerificationStatus::Verified
        } else {
            moderation_status(original, id, &keys)
        };
        receipts.push(serde_json::json!({
            "executionId":payload["executionId"],"signedReceiptJson":original,
            "payloadJson":envelope["payloadJson"],"signatureB64":envelope["signatureB64"],
            "localSignatureVerified": status == ModerationVerificationStatus::Verified,
            "localVerificationStatus": status.as_str(),
            "receivedAt":item["recordedAtMs"]
        }));
    }
    detail["moderationReceipts"] = json_array(receipts);
    Ok(())
}
fn json_array(values: Vec<Value>) -> Value {
    Value::Array(values)
}

impl ClientUsageSyncService<'_> {
    pub(crate) fn pull_detail(
        &self,
        config: &ClientServiceConfig,
        id: &str,
        now_ms: u64,
    ) -> UserClientResult<()> {
        let scope = scope(config);
        if self.evidence_store.local_record(&scope, id)?.is_none() {
            return Ok(());
        }
        let detail = self.relay.detail(config, id)?;
        if detail["request"]["requestId"] != id || detail["request"]["userId"] != config.user_id {
            return Err(invalid_sync());
        }
        let known_evidence = self.evidence_store.evidence(&scope, id)?;
        for value in detail["historicalTeeProofs"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let proof: crate::domain::trust::HistoricalTeeProof =
                serde_json::from_value(value.clone()).map_err(|_| invalid_sync())?;
            let already_known = known_evidence["proofs"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|item| {
                    item["locallyVerified"] == true
                        && item["proof"]["attestationDocumentJson"]
                            == value["attestationDocumentJson"]
                        && item["proof"]["attestedWorkerVersion"] == value["attestedWorkerVersion"]
                });
            if already_known {
                continue;
            }
            let verified =
                crate::application::trust::verify_historical_proof(config, &proof).is_ok();
            self.evidence_store
                .save_proof(&scope, id, &proof, verified)?;
        }
        let evidence = self.evidence_store.evidence(&scope, id)?;
        let keys = trusted_keys(&evidence);
        // Keep stored original receipts instead of overwriting them with Relay projections.
        // Accept late receipts after verifying them with locally trusted public keys.
        if evidence["receipts"].as_array().is_none_or(Vec::is_empty)
            && let Some(original) = detail["usageReceipt"]["signedReceiptJson"].as_str()
            && verify_original_receipt(original, id, &keys)
        {
            self.evidence_store.save_receipt(&scope, id, original)?;
        }
        for value in detail["moderationReceipts"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let original = value["signedReceiptJson"].as_str().unwrap_or_default();
            if evidence["moderationReceipts"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|known| {
                    known["locallyVerified"] == true && known["signedReceiptJson"] == original
                })
            {
                continue;
            }
            let valid =
                moderation_status(original, id, &keys) == ModerationVerificationStatus::Verified;
            self.evidence_store
                .save_moderation_receipt(&scope, id, original, valid)?;
        }
        let revision = self
            .store
            .record_revision(&scope, id)?
            .ok_or_else(invalid_sync)?;
        self.store.save_detail(
            &scope,
            id,
            &CachedUsageDetail {
                value: detail,
                revision,
                fetched_at_ms: now_ms,
            },
        )
    }
}
