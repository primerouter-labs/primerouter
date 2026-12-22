use primerouter_transport::http::request::HttpRequest;
use primerouter_transport::http::response::write_http_response_with_headers_without_cors;
use rust_embed::RustEmbed;
use std::net::TcpStream;

use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};

#[derive(RustEmbed)]
#[folder = "$PRIMEROUTER_USER_WEB_DIST"]
#[allow_missing = true]
struct UserWebAssets;

pub(super) fn handle_static_asset(
    request: &HttpRequest,
    stream: &mut TcpStream,
) -> UserClientResult<bool> {
    if request.method != "GET" {
        return Ok(false);
    }
    let path = request
        .path
        .split('?')
        .next()
        .unwrap_or("/")
        .trim_start_matches('/');
    if !(path.is_empty()
        || path == "index.html"
        || path == "favicon.ico"
        || path.starts_with("assets/")
        || matches!(
            path,
            "flags/1x1/cn.svg" | "flags/1x1/us.svg" | "flags/1x1/ru.svg"
        ))
    {
        return Ok(false);
    }
    let requested = if path.is_empty() { "index.html" } else { path };
    let Some(asset) = UserWebAssets::get(requested) else {
        return Ok(false);
    };
    let content_type = if requested == "index.html" {
        "text/html; charset=utf-8"
    } else {
        mime_guess::from_path(requested)
            .first_raw()
            .unwrap_or("application/octet-stream")
    };
    // The entry point must be revalidated when the installed frontend changes.
    let headers: &[(&str, &str)] = if requested == "index.html" {
        &[("cache-control", "no-cache, must-revalidate")]
    } else {
        &[]
    };
    write_http_response_with_headers_without_cors(
        stream,
        200,
        content_type,
        headers,
        asset.data.as_ref(),
    )
        .map_err(|error| {
            let disconnected = error.is_peer_disconnect();
            UserClientError::new(
                UserClientApiStatus::JsonUpstreamResponseWriteFailed,
                error.to_string(),
            )
            .with_response_write_failure(200, disconnected)
            .with_source(error)
        })?;
    Ok(true)
}
