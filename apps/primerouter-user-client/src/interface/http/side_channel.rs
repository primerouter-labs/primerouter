use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use primerouter_transport::http::request::HttpRequest;
use primerouter_transport::http::response::{write_empty_response, write_http_response};
use serde_json::{Value, json};
use std::net::TcpStream;

pub(super) fn handle_client_side_channel(
    request: &HttpRequest,
    stream: &mut TcpStream,
) -> UserClientResult<bool> {
    let route = request
        .path
        .split('?')
        .next()
        .unwrap_or(request.path.as_str())
        .trim_end_matches('/');
    let route = if route.is_empty() { "/" } else { route };
    let method = request.method.as_str();

    if method == "HEAD" && route == "/" {
        write_empty_side_channel_response(stream, 204)?;
        return Ok(true);
    }

    if method == "POST"
        && (route == "/api/event_logging/batch"
            || route == "/api/event_logging/v2/batch"
            || route.starts_with("/api/eval/sdk-"))
    {
        write_json_bytes(stream, 200, b"{}")?;
        return Ok(true);
    }

    if method == "GET" && route == "/api/web/domain_info" {
        write_json_bytes(stream, 200, br#"{"can_fetch":true}"#)?;
        return Ok(true);
    }

    if method == "GET" && route == "/mcp-registry/v0/servers" {
        write_json_bytes(stream, 200, br#"{"servers":[]}"#)?;
        return Ok(true);
    }

    if method == "GET" && route == "/api/claude_code/policy_limits" {
        write_json_bytes(stream, 200, br#"{"claudeMaxTokens":null}"#)?;
        return Ok(true);
    }

    if method == "GET" && route == "/api/claude_code/settings" {
        write_empty_side_channel_response(stream, 204)?;
        return Ok(true);
    }

    if method == "POST" && is_external_error_intake_route(route) {
        write_empty_side_channel_response(stream, 204)?;
        return Ok(true);
    }

    if method == "GET"
        && (route == "/backend-api/ps/plugins/installed" || route == "/backend-api/ps/plugins/list")
    {
        write_json_bytes(
            stream,
            200,
            br#"{"plugins":[],"pagination":{"next_page_token":null}}"#,
        )?;
        return Ok(true);
    }

    if method == "POST" && route == "/backend-api/ps/mcp" {
        let body = codex_mcp_response_body(&request.body)?;
        write_json_bytes(stream, 200, body.as_bytes())?;
        return Ok(true);
    }

    if method == "POST"
        && (route == "/backend-api/codex/analytics-events/events"
            || route == "/codex/analytics-events/events")
    {
        write_json_bytes(stream, 200, br#"{"success":true}"#)?;
        return Ok(true);
    }

    if method == "GET" && route == "/backend-api/plugins/featured" {
        write_json_bytes(stream, 200, b"[]")?;
        return Ok(true);
    }

    if method == "GET" && route == "/backend-api/plugins/export/curated" {
        write_json_bytes(stream, 200, br#"{"download_url":""}"#)?;
        return Ok(true);
    }

    if method == "GET" && route == "/repos/openai/plugins/git/ref/heads/main" {
        write_json_bytes(
            stream,
            200,
            br#"{"ref":"refs/heads/main","node_id":"","url":"","object":{"sha":"","type":"commit","url":""}}"#,
        )?;
        return Ok(true);
    }

    if method == "GET" && route == "/repos/openai/plugins" {
        write_json_bytes(
            stream,
            200,
            br#"{"id":0,"name":"plugins","full_name":"openai/plugins","default_branch":"main"}"#,
        )?;
        return Ok(true);
    }

    Ok(false)
}

fn write_json_bytes(stream: &mut TcpStream, status: u16, body: &[u8]) -> UserClientResult<()> {
    write_http_response(stream, status, "application/json", body).map_err(|error| {
        let disconnected = error.is_peer_disconnect();
        UserClientError::new(
            UserClientApiStatus::SideChannelJsonResponseWriteFailed,
            error.to_string(),
        )
        .with_response_write_failure(status, disconnected)
        .with_source(error)
    })
}

fn write_empty_side_channel_response(stream: &mut TcpStream, status: u16) -> UserClientResult<()> {
    write_empty_response(stream, status).map_err(|error| {
        let disconnected = error.is_peer_disconnect();
        UserClientError::new(
            UserClientApiStatus::SideChannelEmptyResponseWriteFailed,
            error.to_string(),
        )
        .with_response_write_failure(status, disconnected)
        .with_source(error)
    })
}

fn is_external_error_intake_route(route: &str) -> bool {
    route == "/api/v2/logs"
        || route == "/api/v2/spans"
        || route == "/api/v2/series"
        || route.ends_with("/envelope")
        || route.ends_with("/store")
        || route.ends_with("/minidump")
}

fn codex_mcp_response_body(body: &[u8]) -> UserClientResult<String> {
    let value = serde_json::from_slice::<Value>(body).unwrap_or(Value::Null);
    let response = if let Some(items) = value.as_array() {
        Value::Array(items.iter().map(codex_mcp_response_value).collect())
    } else {
        codex_mcp_response_value(&value)
    };
    serde_json::to_string(&response).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::SideChannelResponseSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })
}

fn codex_mcp_response_value(request: &Value) -> Value {
    let request_id = request.get("id").cloned().unwrap_or(Value::Null);
    let method = request.get("method").and_then(Value::as_str).unwrap_or("");
    let result = match method {
        "initialize" => json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "serverInfo": {
                "name": "primerouter-local-mcp-registry",
                "version": "0.0.0"
            }
        }),
        "tools/list" => json!({ "tools": [] }),
        "resources/list" => json!({ "resources": [] }),
        "resources/templates/list" => json!({ "resourceTemplates": [] }),
        "prompts/list" => json!({ "prompts": [] }),
        _ => json!({}),
    };
    json!({
        "jsonrpc": "2.0",
        "id": request_id,
        "result": result
    })
}
