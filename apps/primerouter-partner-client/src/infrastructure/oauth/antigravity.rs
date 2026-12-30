use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::oauth::{
    AntigravityOAuthSessionStatusView, LlmProviderOAuthAuthUrlView, OAuthCallbackStatus,
};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::util::{constant_time_eq, now_unix, query_unescape};

const ANTIGRAVITY_DEFAULT_PORT: u16 = 51121;

#[derive(Debug, Clone)]
struct AntigravityCallbackEntry {
    user_id: String,
    expected_state: String,
    status: OAuthCallbackStatus,
    code: Option<String>,
    state: Option<String>,
    email: Option<String>,
    error: Option<String>,
    expires_at_unix: u64,
}

fn callback_entries() -> &'static Mutex<HashMap<String, AntigravityCallbackEntry>> {
    static ENTRIES: OnceLock<Mutex<HashMap<String, AntigravityCallbackEntry>>> = OnceLock::new();
    ENTRIES.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn bind_callback(
    redirect_uri: Option<String>,
) -> PartnerClientResult<(Option<TcpListener>, String)> {
    let custom_redirect = redirect_uri
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let (listener, bound_redirect_uri) = if let Some(redirect) = custom_redirect {
        (None, redirect)
    } else {
        let listener = TcpListener::bind(("127.0.0.1", ANTIGRAVITY_DEFAULT_PORT))
            .or_else(|_| TcpListener::bind(("127.0.0.1", 0)))
            .map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::UpstreamTargetConnectionFailed,
                    format!("bind Antigravity local OAuth callback port: {error}"),
                )
                .with_source(error)
            })?;
        let port = listener
            .local_addr()
            .map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::UpstreamTargetConnectionFailed,
                    format!("inspect Antigravity callback port: {error}"),
                )
                .with_source(error)
            })?
            .port();
        (
            Some(listener),
            format!("http://localhost:{port}/oauth-callback"),
        )
    };

    Ok((listener, bound_redirect_uri))
}

pub(super) fn start_callback(
    listener: Option<TcpListener>,
    user_id: &str,
    state: String,
    view: &LlmProviderOAuthAuthUrlView,
) -> PartnerClientResult<()> {
    {
        let mut map = callback_entries().lock().map_err(|_| {
            PartnerClientError::new(
                PartnerClientApiStatus::OAuthSessionStoreReadFailed,
                "OAuth callback state lock poisoned",
            )
        })?;
        let now = now_unix();
        map.retain(|_, entry| entry.expires_at_unix > now);
        map.insert(
            view.session_id.clone(),
            AntigravityCallbackEntry {
                user_id: user_id.to_string(),
                expected_state: state,
                status: OAuthCallbackStatus::Pending,
                code: None,
                state: None,
                email: None,
                error: None,
                expires_at_unix: view.expires_at_unix,
            },
        );
    }

    if let Some(listener) = listener {
        let session_id = view.session_id.clone();
        std::thread::spawn(move || serve_local_oauth_callback(listener, &session_id));
    }

    Ok(())
}

pub fn antigravity_oauth_session_status(
    user_id: &str,
    session_id: &str,
) -> PartnerClientResult<AntigravityOAuthSessionStatusView> {
    let map = callback_entries().lock().map_err(|_| {
        PartnerClientError::new(
            PartnerClientApiStatus::OAuthSessionStoreReadFailed,
            "OAuth callback state lock poisoned",
        )
    })?;
    let Some(entry) = map.get(session_id.trim()) else {
        return Ok(AntigravityOAuthSessionStatusView {
            status: OAuthCallbackStatus::Pending,
            code: None,
            state: None,
            email: None,
            error: None,
        });
    };
    if entry.user_id != user_id {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::OAuthSessionExpired,
            "oauth session was not found or expired",
        ));
    }
    Ok(AntigravityOAuthSessionStatusView {
        status: entry.status,
        code: entry.code.clone(),
        state: entry.state.clone(),
        email: entry.email.clone(),
        error: entry.error.clone(),
    })
}

fn serve_local_oauth_callback(listener: TcpListener, session_id: &str) {
    let _ = listener.set_nonblocking(true);
    let deadline = Instant::now() + Duration::from_secs(15 * 60);
    while Instant::now() < deadline {
        let still_pending = callback_entries()
            .lock()
            .ok()
            .and_then(|map| {
                map.get(session_id)
                    .map(|entry| entry.status == OAuthCallbackStatus::Pending)
            })
            .unwrap_or(false);
        if !still_pending {
            return;
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let mut buffer = [0_u8; 8192];
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let Ok(read_len) = stream.read(&mut buffer) else {
                    continue;
                };
                if read_len == 0 {
                    continue;
                }
                let request_line = String::from_utf8_lossy(&buffer[..read_len]);
                let first_line = request_line.lines().next().unwrap_or_default();
                let target = first_line.split_whitespace().nth(1).unwrap_or_default();
                if !target.starts_with("/oauth-callback") {
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nNot Found",
                    );
                    continue;
                }
                let query = target.split_once('?').map(|(_, q)| q).unwrap_or_default();
                let mut code = None;
                let mut state = None;
                let mut oauth_error = None;
                for pair in query.split('&') {
                    let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                    let Ok(key) = query_unescape(k) else { continue };
                    let Ok(val) = query_unescape(v) else { continue };
                    match key.as_str() {
                        "code" if !val.trim().is_empty() => code = Some(val.trim().to_string()),
                        "state" if !val.trim().is_empty() => state = Some(val.trim().to_string()),
                        "error" if !val.trim().is_empty() => {
                            oauth_error = Some(val.trim().to_string())
                        }
                        _ => {}
                    }
                }
                let html = if let Some(err) = oauth_error.as_deref() {
                    if let Ok(mut map) = callback_entries().lock()
                        && let Some(entry) = map.get_mut(session_id)
                    {
                        entry.status = OAuthCallbackStatus::Failed;
                        entry.error = Some(err.to_string());
                    }
                    format!(
                        "<!doctype html><html><body style='font-family:system-ui;padding:32px'><h2>Authorization Failed</h2><p>{err}</p></body></html>"
                    )
                } else if let (Some(c), Some(s)) = (code, state) {
                    let matched = callback_entries()
                        .lock()
                        .ok()
                        .and_then(|mut map| {
                            let entry = map.get_mut(session_id)?;
                            if constant_time_eq(s.as_bytes(), entry.expected_state.as_bytes()) {
                                entry.status = OAuthCallbackStatus::CallbackReceived;
                                entry.code = Some(c);
                                entry.state = Some(s);
                                Some(true)
                            } else {
                                Some(false)
                            }
                        })
                        .unwrap_or(false);
                    if matched {
                        "<!doctype html><html><body style='font-family:system-ui;padding:32px'><h2>Google Authorization Complete</h2><p>You can close this window and return to PrimeRouter Partner Client.</p></body></html>".to_string()
                    } else {
                        "<!doctype html><html><body style='font-family:system-ui;padding:32px'><h2>State Mismatch</h2><p>The authorization state did not match this session.</p></body></html>".to_string()
                    }
                } else {
                    "<!doctype html><html><body style='font-family:system-ui;padding:32px'><h2>Missing Code</h2><p>No authorization code was returned.</p></body></html>".to_string()
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    html.len(),
                    html
                );
                let _ = stream.write_all(response.as_bytes());
                return;
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(120));
            }
            Err(_) => return,
        }
    }
}
