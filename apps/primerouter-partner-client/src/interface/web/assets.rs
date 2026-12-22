use axum::body::Body;
use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

use super::response::ApiError;

#[derive(RustEmbed)]
#[folder = "$PRIMEROUTER_PARTNER_WEB_DIST"]
#[allow_missing = true]
struct PartnerWebAssets;

pub async fn static_assets(uri: Uri) -> Response {
    if uri.path().starts_with("/api/") {
        return ApiError::not_found("Resource not found").into_response();
    }

    let requested_path = normalize_asset_path(uri.path());
    let requested_asset = PartnerWebAssets::get(&requested_path);
    let (asset_path, asset) = match requested_asset {
        Some(asset) => (requested_path.as_str(), Some(asset)),
        None if requested_path != "index.html" => {
            ("index.html", PartnerWebAssets::get("index.html"))
        }
        None => ("index.html", None),
    };

    match asset {
        Some(content) => {
            let content_type = if asset_path == "index.html" {
                "text/html; charset=utf-8".to_string()
            } else {
                mime_guess::from_path(asset_path)
                    .first_or_octet_stream()
                    .as_ref()
                    .to_string()
            };
            let mut response = Response::new(Body::from(content.data.into_owned()));
            if let Ok(header_value) = HeaderValue::from_str(&content_type) {
                response
                    .headers_mut()
                    .insert(header::CONTENT_TYPE, header_value);
            }
            let cache_control = if asset_path == "index.html" {
                "no-cache, must-revalidate"
            } else {
                "public, max-age=31536000, immutable"
            };
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static(cache_control),
            );
            response
        }
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            "LlmProvider web assets are not built. Run `npm run build` in apps/primerouter-partner-client/web before building the Rust binary.",
        )
            .into_response(),
    }
}

fn normalize_asset_path(path: &str) -> String {
    let path = path.trim_start_matches('/');
    if path.is_empty() {
        "index.html".to_string()
    } else {
        path.to_string()
    }
}
