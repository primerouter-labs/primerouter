use crate::domain::mihomo::{NodeDelayResult, NodeProbeStatus};
use serde_json::Value;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(super) const TEST_URL: &str = "https://www.gstatic.com/generate_204";
const TIMEOUT_MILLIS: u64 = 5_000;

pub(super) struct DelayPlan {
    pub node_id: String,
    pub revision: Option<String>,
    pub controller: Option<url::Url>,
    pub secret: String,
    pub node_name: String,
    pub provider: Option<String>,
}

pub(super) async fn measure(plan: &DelayPlan) -> NodeDelayResult {
    let (status, elapsed_millis) = match run(plan).await {
        Ok(elapsed) => (NodeProbeStatus::Success, Some(elapsed)),
        Err(status) => (status, None),
    };
    NodeDelayResult {
        node_id: plan.node_id.clone(),
        status,
        elapsed_millis,
        checked_at_unix: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        revision: plan.revision.clone(),
        test_url: TEST_URL,
    }
}

async fn run(plan: &DelayPlan) -> Result<f64, NodeProbeStatus> {
    let mut node_url = plan
        .controller
        .clone()
        .ok_or(NodeProbeStatus::Unavailable)?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(TIMEOUT_MILLIS + 2_000))
        .build()
        .map_err(|_| NodeProbeStatus::Unavailable)?;
    {
        let mut path = node_url
            .path_segments_mut()
            .map_err(|_| NodeProbeStatus::Unavailable)?;
        path.clear();
        if let Some(provider) = &plan.provider {
            path.extend(["providers", "proxies", provider, &plan.node_name]);
        } else {
            path.extend(["proxies", &plan.node_name]);
        }
    }
    let observed = get(&client, node_url.clone(), &plan.secret).await?;
    if observed["name"].as_str() != Some(plan.node_name.as_str()) || observed.get("all").is_some() {
        return Err(NodeProbeStatus::Unavailable);
    }
    let mut delay_url = node_url.clone();
    delay_url
        .path_segments_mut()
        .map_err(|_| NodeProbeStatus::Unavailable)?
        .push(if plan.provider.is_some() {
            "healthcheck"
        } else {
            "delay"
        });
    delay_url
        .query_pairs_mut()
        .append_pair("url", TEST_URL)
        .append_pair("timeout", &TIMEOUT_MILLIS.to_string())
        .append_pair("expected", "204");
    let result = get(&client, delay_url, &plan.secret).await?;
    let elapsed = result["delay"]
        .as_u64()
        .filter(|value| *value > 0 && *value <= TIMEOUT_MILLIS)
        .ok_or(NodeProbeStatus::Failed)?;
    // URLTest reports a delay even when its expected HTTP status did not match.
    let after = get(&client, node_url, &plan.secret).await?;
    if after["extra"][TEST_URL]["alive"].as_bool() != Some(true) {
        return Err(NodeProbeStatus::Failed);
    }
    Ok(elapsed as f64)
}

async fn get(
    client: &reqwest::Client,
    url: url::Url,
    secret: &str,
) -> Result<Value, NodeProbeStatus> {
    let response = client
        .get(url)
        .bearer_auth(secret)
        .send()
        .await
        .map_err(|error| {
            if error.is_timeout() {
                NodeProbeStatus::Timeout
            } else {
                NodeProbeStatus::Unavailable
            }
        })?;
    if response.status() == reqwest::StatusCode::GATEWAY_TIMEOUT {
        return Err(NodeProbeStatus::Timeout);
    }
    if !response.status().is_success() {
        return Err(if response.status() == reqwest::StatusCode::NOT_FOUND {
            NodeProbeStatus::Unavailable
        } else {
            NodeProbeStatus::Failed
        });
    }
    response.json().await.map_err(|_| NodeProbeStatus::Failed)
}
