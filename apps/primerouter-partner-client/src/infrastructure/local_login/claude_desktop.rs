use super::{ReadError, digest, environment, read_text, snapshot};
use crate::domain::local_login::{LocalLoginProvider, LocalLoginReadMode, LocalLoginSnapshot};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const OFFICIAL_CLAUDE_DESKTOP_CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
const OFFICIAL_ANTHROPIC_API_HOST: &str = "https://api.anthropic.com";
const CACHE_KEY_V2: &str = "oauth:tokenCacheV2";
const CACHE_KEY_LEGACY: &str = "oauth:tokenCache";
const ACCOUNT_KEY_PREFIX: &str = "acct:";

#[cfg(target_os = "macos")]
const MACOS_KEYCHAIN_SERVICE: &str = "Claude Safe Storage";
#[cfg(target_os = "macos")]
const MACOS_KEYCHAIN_ACCOUNT: &str = "Claude Key";

struct Candidate {
    account_uuid: String,
    org_id: String,
    access_token: String,
    expires_at: u64,
    email: Option<String>,
    has_sessions_scope: bool,
}

pub(super) fn watch_files(home: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for dir in desktop_dirs(home) {
        files.extend([
            dir.join("config.json"),
            dir.join("ant-did"),
            dir.join("Cookies"),
            dir.join("Cookies-wal"),
            dir.join("Network/Cookies"),
            dir.join("Network/Cookies-wal"),
            dir.join("Local State"),
        ]);
    }
    files
}

pub(super) fn read(home: &Path, mode: LocalLoginReadMode) -> Result<LocalLoginSnapshot, ReadError> {
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (home, mode);
        return Err(ReadError::Unsupported);
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let dirs = desktop_dirs(home);
        if dirs.is_empty() {
            return Err(ReadError::Unsupported);
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| ReadError::Unavailable)?
            .as_secs();
        let mut best_snapshot: Option<LocalLoginSnapshot> = None;
        let mut best_error: Option<ReadError> = None;
        for dir in dirs {
            match read_dir(&dir, mode, now) {
                Ok(snap) => {
                    let replace = best_snapshot.as_ref().is_none_or(|current| {
                        let snap_exp = snap.credential.access_token_expires_at_unix.unwrap_or(0);
                        let cur_exp = current.credential.access_token_expires_at_unix.unwrap_or(0);
                        (snap_exp > now, snap_exp) > (cur_exp > now, cur_exp)
                    });
                    if replace {
                        best_snapshot = Some(snap);
                    }
                }
                Err(error) => {
                    if best_error.is_none() || matches!(best_error, Some(ReadError::Missing)) {
                        best_error = Some(error);
                    }
                }
            }
        }
        if let Some(snap) = best_snapshot {
            Ok(snap)
        } else {
            Err(best_error.unwrap_or(ReadError::Missing))
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn read_dir(
    dir: &Path,
    mode: LocalLoginReadMode,
    now: u64,
) -> Result<LocalLoginSnapshot, ReadError> {
    let raw_config = read_text(&dir.join("config.json"))?;
    let config: Value = serde_json::from_str(&raw_config).map_err(|_| ReadError::Invalid)?;
    if !config.is_object() {
        return Err(ReadError::Invalid);
    }

    let v2_encoded = encoded_cache_value(&config, CACHE_KEY_V2)?;
    let legacy_encoded = encoded_cache_value(&config, CACHE_KEY_LEGACY)?;
    if v2_encoded.is_none() && legacy_encoded.is_none() {
        return Err(ReadError::Missing);
    }

    let account_uuid = config
        .get("lastKnownAccountUuid")
        .and_then(Value::as_str)
        .ok_or(ReadError::Missing)?;
    let account_uuid = uuid::Uuid::parse_str(account_uuid)
        .map_err(|_| ReadError::Invalid)?
        .to_string();
    let mut decryptor = SafeStorageDecryptor::new(mode);
    let cookies = match read_desktop_cookies(dir, &mut decryptor) {
        Ok(cookies) => cookies,
        Err(error @ (ReadError::Missing | ReadError::Unavailable)) => {
            let Some(org_id) = config
                .get("lastActiveOrgUuid")
                .and_then(Value::as_str)
                .and_then(|raw| uuid::Uuid::parse_str(raw.trim()).ok())
                .map(|id| id.to_string())
            else {
                return Err(error);
            };
            tracing::debug!(
                dir = %dir.display(),
                ?error,
                "Falling back to lastActiveOrgUuid from Claude Desktop config.json"
            );
            DesktopCookies {
                org_id,
                session_key: None,
            }
        }
        Err(error) => return Err(error),
    };
    let mut cache = serde_json::Map::new();

    // Desktop's scoped cache is authoritative for a key, including null
    // tombstones and explicitly expired entries. Never resurrect those
    // entries from its older cache.
    for encoded in [legacy_encoded, v2_encoded].into_iter().flatten() {
        let plaintext = decryptor.decrypt_base64(dir, encoded)?;
        let decoded: Value = serde_json::from_str(&plaintext).map_err(|_| ReadError::Invalid)?;
        cache.extend(decoded.as_object().ok_or(ReadError::Invalid)?.clone());
    }

    let mut candidates = Vec::new();
    let mut saw_non_official = false;
    let mut saw_token_missing = false;

    collect_candidates(
        &cache,
        &account_uuid,
        &cookies.org_id,
        &mut candidates,
        &mut saw_non_official,
        &mut saw_token_missing,
    );

    let selected = candidates
        .into_iter()
        .max_by_key(|candidate| {
            (
                candidate.expires_at > now,
                candidate.has_sessions_scope,
                candidate.expires_at,
            )
        })
        .ok_or_else(|| {
            if saw_non_official {
                ReadError::NonOfficialProvider
            } else if saw_token_missing {
                ReadError::TokenMissing
            } else {
                ReadError::Missing
            }
        })?;

    let identity = format!("{}:{}", selected.account_uuid, selected.org_id);
    let mut snap = snapshot(
        LocalLoginProvider::ClaudeDesktop,
        dir,
        identity,
        selected.account_uuid,
        selected.access_token,
        selected.email,
        selected.expires_at,
    );
    let ant_did =
        read_text(&dir.join("ant-did")).map_err(|_| ReadError::FingerprintUnavailable)?;
    let ant_did = ant_did.trim();
    if ant_did.is_empty() {
        return Err(ReadError::FingerprintUnavailable);
    }
    let installation_id = digest(ant_did);
    snap.credential.web_session_cookie = cookies.session_key;
    snap.credential.organization_id = Some(selected.org_id);
    snap.credential.local_installation = Some(environment::capture(
        &snap.source_id,
        installation_id,
        primerouter_trust::PartnerCredentialAuthMode::ClaudeOAuth,
        "desktop",
        dir,
    )?);
    Ok(snap)
}

pub(super) fn desktop_dirs(home: &Path) -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        vec![
            home.join("Library/Application Support/Claude"),
            home.join("Library/Application Support/Claude-3p"),
        ]
    }
    #[cfg(target_os = "windows")]
    {
        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Local"));
        let app_data = std::env::var_os("APPDATA")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Roaming"));
        let mut dirs = Vec::new();
        push_claude_data_dirs(&mut dirs, local_app_data.join("Claude-Data"));
        for candidate in [local_app_data.join("Claude-3p"), app_data.join("Claude")] {
            if !dirs.contains(&candidate) {
                dirs.push(candidate);
            }
        }
        if let Ok(entries) = std::fs::read_dir(local_app_data.join("Packages")) {
            let mut msix_dirs = Vec::new();
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(name) = name.to_str() else {
                    continue;
                };
                if !name
                    .get(..7)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("Claude_"))
                {
                    continue;
                }
                let cache = entry.path().join("LocalCache");
                let local_claude_data = cache.join("Local/Claude-Data");
                if local_claude_data.is_dir() {
                    push_claude_data_dirs(&mut msix_dirs, local_claude_data);
                }
                for candidate in [cache.join("Local/Claude-3p"), cache.join("Roaming/Claude")] {
                    if candidate.is_dir() && !msix_dirs.contains(&candidate) {
                        msix_dirs.push(candidate);
                    }
                }
            }
            msix_dirs.sort();
            for candidate in msix_dirs {
                if !dirs.contains(&candidate) {
                    dirs.push(candidate);
                }
            }
        }
        dirs
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = home;
        Vec::new()
    }
}

#[cfg(target_os = "windows")]
fn push_claude_data_dirs(dirs: &mut Vec<PathBuf>, root: PathBuf) {
    if !dirs.contains(&root) {
        dirs.push(root.clone());
    }
    let Ok(entries) = std::fs::read_dir(&root) else {
        return;
    };
    let mut children: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|ft| ft.is_dir()))
        .map(|entry| entry.path())
        .collect();
    children.sort();
    for child in children {
        if !dirs.contains(&child) {
            dirs.push(child);
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn encoded_cache_value<'a>(config: &'a Value, key: &str) -> Result<Option<&'a str>, ReadError> {
    match config.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => {
            let trimmed = value.trim();
            Ok((!trimmed.is_empty()).then_some(trimmed))
        }
        Some(_) => Err(ReadError::Invalid),
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
struct DesktopCookies {
    org_id: String,
    session_key: Option<String>,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn read_desktop_cookies(
    dir: &Path,
    decryptor: &mut SafeStorageDecryptor,
) -> Result<DesktopCookies, ReadError> {
    // Electron moves network data into Network when its network-service
    // sandbox/migration is enabled (in particular on Windows). An existing
    // migrated database is authoritative; errors must not revive the old store.
    let network_cookie_path = dir.join("Network/Cookies");
    let cookie_path = if network_cookie_path.is_file() {
        network_cookie_path
    } else {
        dir.join("Cookies")
    };
    if !cookie_path.is_file() {
        return Err(ReadError::Missing);
    }
    let (version, org_cookie, session_cookie) =
        crate::infrastructure::database::execute_on_database_runtime(async move {
            use sqlx::Connection;
            let options = sqlx::sqlite::SqliteConnectOptions::new()
                .filename(cookie_path)
                .read_only(true);
            let mut connection = sqlx::SqliteConnection::connect_with(&options)
                .await
                .map_err(std::io::Error::other)?;
            let version: i64 =
                sqlx::query_scalar("SELECT CAST(value AS INTEGER) FROM meta WHERE key = 'version'")
                    .fetch_one(&mut connection)
                    .await
                    .map_err(std::io::Error::other)?;
            // Electron chooses an exact-domain cookie, then the later expiration.
            // Chromium stores expiration in microseconds since 1601-01-01.
            let now = chrono::Utc::now().timestamp_micros() + 11_644_473_600_000_000;
            let org_cookie: Option<(String, String, Vec<u8>)> = sqlx::query_as(
                "SELECT host_key, value, encrypted_value FROM cookies
             WHERE name = 'lastActiveOrg' AND path = '/'
               AND host_key IN ('claude.ai', '.claude.ai')
               AND (has_expires = 0 OR expires_utc > ?)
             ORDER BY expires_utc DESC LIMIT 1",
            )
            .bind(now)
            .fetch_optional(&mut connection)
            .await
            .map_err(std::io::Error::other)?;
            let session_cookie: Option<(String, String, Vec<u8>)> = sqlx::query_as(
                "SELECT host_key, value, encrypted_value FROM cookies
             WHERE name = 'sessionKey' AND path = '/'
               AND host_key IN ('claude.ai', '.claude.ai')
               AND (has_expires = 0 OR expires_utc > ?)
             ORDER BY expires_utc DESC LIMIT 1",
            )
            .bind(now)
            .fetch_optional(&mut connection)
            .await
            .map_err(std::io::Error::other)?;
            Ok((version, org_cookie, session_cookie))
        })
        .map_err(|error| {
            tracing::warn!(%error, "read Claude Desktop cookies failed");
            ReadError::Unavailable
        })?;
    let (org_host, org_value, org_encrypted) = org_cookie.ok_or(ReadError::Missing)?;
    let org_raw = decrypt_cookie_value(dir, decryptor, version, &org_host, org_value, &org_encrypted)?;
    let org_id = uuid::Uuid::parse_str(&org_raw)
        .map(|id| id.to_string())
        .map_err(|_| ReadError::Invalid)?;
    let session_key = match session_cookie {
        Some((session_host, session_value, session_encrypted)) => {
            match decrypt_cookie_value(
                dir,
                decryptor,
                version,
                &session_host,
                session_value,
                &session_encrypted,
            ) {
                Ok(value) => {
                    let trimmed = value.trim();
                    (!trimmed.is_empty() && !trimmed.chars().any(char::is_control))
                        .then(|| trimmed.to_string())
                }
                Err(error) => {
                    tracing::warn!(?error, "decrypt Claude Desktop sessionKey cookie failed");
                    None
                }
            }
        }
        None => None,
    };
    Ok(DesktopCookies {
        org_id,
        session_key,
    })
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn decrypt_cookie_value(
    dir: &Path,
    decryptor: &mut SafeStorageDecryptor,
    version: i64,
    host: &str,
    value: String,
    encrypted: &[u8],
) -> Result<String, ReadError> {
    if encrypted.is_empty() {
        return Ok(value);
    }
    let plaintext = decryptor.decrypt_bytes(dir, encrypted)?;
    let bytes = if version >= 24 {
        // Chromium cookie schema 24 binds the decrypted value to its host.
        let hash = Sha256::digest(host.as_bytes());
        plaintext
            .strip_prefix(&hash[..])
            .ok_or(ReadError::Invalid)?
    } else {
        plaintext.as_slice()
    };
    String::from_utf8(bytes.to_vec()).map_err(|_| ReadError::Invalid)
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
struct SafeStorageDecryptor {
    #[cfg(target_os = "macos")]
    mode: LocalLoginReadMode,
    #[cfg(target_os = "macos")]
    macos_key: Option<[u8; 16]>,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
impl SafeStorageDecryptor {
    fn new(mode: LocalLoginReadMode) -> Self {
        #[cfg(target_os = "macos")]
        {
            Self {
                mode,
                macos_key: None,
            }
        }
        #[cfg(target_os = "windows")]
        {
            let _ = mode;
            Self {}
        }
    }

    fn decrypt_base64(&mut self, dir: &Path, encoded_b64: &str) -> Result<String, ReadError> {
        let ciphertext = STANDARD
            .decode(encoded_b64)
            .map_err(|_| ReadError::Invalid)?;
        String::from_utf8(self.decrypt_bytes(dir, &ciphertext)?).map_err(|_| ReadError::Invalid)
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn collect_candidates(
    map: &serde_json::Map<String, Value>,
    active_account_uuid: &str,
    active_org_id: &str,
    candidates: &mut Vec<Candidate>,
    saw_non_official: &mut bool,
    saw_token_missing: &mut bool,
) {
    for (cache_key, entry) in map {
        let Some(entry) = entry.as_object() else {
            continue;
        };
        let Some(parsed) = parse_cache_key(cache_key) else {
            continue;
        };
        if parsed
            .account_uuid
            .is_none_or(|id| !id.eq_ignore_ascii_case(active_account_uuid))
            || !parsed.org_id.eq_ignore_ascii_case(active_org_id)
        {
            continue;
        }
        if parsed.client_id != OFFICIAL_CLAUDE_DESKTOP_CLIENT_ID {
            continue;
        }
        if !parsed
            .api_host
            .eq_ignore_ascii_case(OFFICIAL_ANTHROPIC_API_HOST)
        {
            *saw_non_official = true;
            continue;
        }
        let scopes: Vec<&str> = parsed.scope.split_whitespace().collect();
        if !scopes.contains(&"user:inference") || !scopes.contains(&"user:profile") {
            continue;
        }
        let token = entry
            .get("token")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let Some(access_token) = token else {
            *saw_token_missing = true;
            continue;
        };
        let Some(expires_ms) = entry.get("expiresAt").and_then(Value::as_u64) else {
            continue;
        };
        let expires_at = expires_ms / 1000;
        if expires_at == 0 {
            continue;
        }
        let email = entry
            .get("email")
            .or_else(|| entry.get("emailAddress"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        candidates.push(Candidate {
            account_uuid: active_account_uuid.to_string(),
            org_id: active_org_id.to_string(),
            access_token: access_token.to_string(),
            expires_at,
            email,
            has_sessions_scope: scopes.contains(&"user:sessions:claude_code"),
        });
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
struct ParsedCacheKey<'a> {
    account_uuid: Option<&'a str>,
    client_id: &'a str,
    org_id: &'a str,
    api_host: &'a str,
    scope: &'a str,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn parse_cache_key(key: &str) -> Option<ParsedCacheKey<'_>> {
    let (account_uuid, rest) = if let Some(after_prefix) = key.strip_prefix(ACCOUNT_KEY_PREFIX) {
        let (acct, rest) = after_prefix.split_once('|')?;
        let acct = acct.trim();
        (if acct.is_empty() { None } else { Some(acct) }, rest)
    } else {
        (None, key)
    };
    let (client_id, rest) = rest.split_once(':')?;
    let (org_id, rest) = rest.split_once(':')?;
    let (api_host, scope) = if let Some(after_scheme) = rest.strip_prefix("https://") {
        let (host_rest, scope) = after_scheme.split_once(':')?;
        let api_host_len = "https://".len() + host_rest.len();
        (&rest[..api_host_len], scope)
    } else if let Some(after_scheme) = rest.strip_prefix("http://") {
        let (host_rest, scope) = after_scheme.split_once(':')?;
        let api_host_len = "http://".len() + host_rest.len();
        (&rest[..api_host_len], scope)
    } else {
        rest.split_once(':')?
    };
    Some(ParsedCacheKey {
        account_uuid,
        client_id,
        org_id,
        api_host,
        scope,
    })
}

#[cfg(target_os = "macos")]
impl SafeStorageDecryptor {
    fn key(&mut self) -> Result<[u8; 16], ReadError> {
        if let Some(key) = self.macos_key {
            return Ok(key);
        }
        let secret =
            super::keychain::read(MACOS_KEYCHAIN_SERVICE, MACOS_KEYCHAIN_ACCOUNT, self.mode)?;
        let mut key = [0u8; 16];
        openssl::pkcs5::pbkdf2_hmac(
            secret.as_bytes(),
            b"saltysalt",
            1003,
            openssl::hash::MessageDigest::sha1(),
            &mut key,
        )
        .map_err(|_| ReadError::Unavailable)?;
        self.macos_key = Some(key);
        Ok(key)
    }

    fn decrypt_bytes(&mut self, _dir: &Path, ciphertext: &[u8]) -> Result<Vec<u8>, ReadError> {
        let encrypted_body = ciphertext
            .strip_prefix(b"v10")
            .ok_or(ReadError::Unsupported)?;
        let key = self.key()?;
        let iv = [b' '; 16];
        openssl::symm::decrypt(
            openssl::symm::Cipher::aes_128_cbc(),
            &key,
            Some(&iv),
            encrypted_body,
        )
        .map_err(|_| ReadError::Invalid)
    }
}

#[cfg(target_os = "windows")]
impl SafeStorageDecryptor {
    fn decrypt_bytes(&mut self, dir: &Path, ciphertext: &[u8]) -> Result<Vec<u8>, ReadError> {
        decrypt_safe_storage_bytes(dir, ciphertext)
    }
}

#[cfg(target_os = "windows")]
fn decrypt_safe_storage_bytes(dir: &Path, ciphertext: &[u8]) -> Result<Vec<u8>, ReadError> {
    let plaintext = if let Some(body) = ciphertext.strip_prefix(b"v10") {
        if body.len() < 12 + 16 {
            return Err(ReadError::Invalid);
        }
        let local_state_raw = read_text(&dir.join("Local State"))?;
        let local_state: Value =
            serde_json::from_str(&local_state_raw).map_err(|_| ReadError::Invalid)?;
        let encrypted_key_b64 = local_state
            .pointer("/os_crypt/encrypted_key")
            .and_then(Value::as_str)
            .ok_or(ReadError::Invalid)?;
        let encrypted_key = STANDARD
            .decode(encrypted_key_b64)
            .map_err(|_| ReadError::Invalid)?;
        let dpapi_blob = encrypted_key
            .strip_prefix(b"DPAPI")
            .ok_or(ReadError::Unsupported)?;
        let aes_key = dpapi_unprotect(dpapi_blob)?;
        let nonce = &body[..12];
        let tag_start = body.len() - 16;
        let data = &body[12..tag_start];
        let tag = &body[tag_start..];
        openssl::symm::decrypt_aead(
            openssl::symm::Cipher::aes_256_gcm(),
            &aes_key,
            Some(nonce),
            &[],
            data,
            tag,
        )
        .map_err(|_| ReadError::Invalid)?
    } else {
        dpapi_unprotect(ciphertext)?
    };
    Ok(plaintext)
}

#[cfg(target_os = "windows")]
fn dpapi_unprotect(ciphertext: &[u8]) -> Result<Vec<u8>, ReadError> {
    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptUnprotectData(
            data_in: *mut DataBlob,
            data_descr: *mut *mut u16,
            optional_entropy: *mut DataBlob,
            reserved: *mut core::ffi::c_void,
            prompt_struct: *mut core::ffi::c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(hmem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;
    let mut input = DataBlob {
        cb_data: u32::try_from(ciphertext.len()).map_err(|_| ReadError::Invalid)?,
        pb_data: ciphertext.as_ptr().cast_mut(),
    };
    let mut output = DataBlob {
        cb_data: 0,
        pb_data: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &mut input,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 || output.pb_data.is_null() {
        return Err(ReadError::Unavailable);
    }
    let bytes = unsafe {
        let slice = std::slice::from_raw_parts(output.pb_data, output.cb_data as usize);
        let result = slice.to_vec();
        LocalFree(output.pb_data.cast());
        result
    };
    Ok(bytes)
}
