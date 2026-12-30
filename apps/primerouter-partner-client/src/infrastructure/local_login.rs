use crate::domain::{
    credential::ProvisionCredentialRequest,
    local_login::{
        LocalLoginProvider, LocalLoginReadError as ReadError, LocalLoginReadMode,
        LocalLoginSnapshot,
    },
};
use crate::ports::local_login::LocalLoginReader;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

mod claude_desktop;
mod environment;
#[cfg(target_os = "macos")]
mod keychain;
pub(crate) mod monitor;
mod provider;
pub(crate) mod renewal;
pub(crate) mod repository;

#[derive(Clone)]
pub struct OfficialLocalLoginReader {
    home: PathBuf,
    codex_home: PathBuf,
    claude_home: PathBuf,
    gemini_home: PathBuf,
    claude_custom: bool,
}

impl OfficialLocalLoginReader {
    pub(crate) fn watch_files(&self) -> Vec<PathBuf> {
        let mut files = vec![
            self.codex_home.join("config.toml"),
            self.codex_home.join("auth.json"),
            self.codex_home.join("installation_id"),
            self.codex_home.join("secrets/codex_auth.age"),
            self.claude_home.join(".credentials.json"),
            self.claude_home.join("settings.json"),
            if self.claude_custom {
                self.claude_home.join(".claude.json")
            } else {
                self.home.join(".claude.json")
            },
            self.gemini_home.join("jetski-standalone-oauth-token"),
            self.gemini_home.join("credential-user-scope"),
            self.gemini_home
                .join("antigravity")
                .join("credential-user-scope"),
            self.home.join(".kiro/auth.json"),
            self.home.join(".aws/sso/cache/kiro-auth-token.json"),
        ];
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        files.push(self.antigravity_app_storage());
        files.extend(claude_desktop::watch_files(&self.home));
        files.extend(json_files_in(&self.home.join(".aws/sso/cache")));
        files.extend(json_files_in(&self.home.join(".cli-proxy-api")));
        if let Some(cpa_dir) = std::env::var_os("CPA_AUTH_DIR").map(PathBuf::from) {
            files.extend(json_files_in(&cpa_dir));
        }
        files
    }
    pub fn from_environment() -> Option<Self> {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)?;
        let codex_home = std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".codex"));
        let custom = std::env::var_os("CLAUDE_CONFIG_DIR");
        let claude_home = custom
            .clone()
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".claude"));
        let gemini_home = home.join(".gemini");
        if !codex_home.is_absolute() || !claude_home.is_absolute() || !gemini_home.is_absolute() {
            return None;
        }
        Some(Self {
            home,
            codex_home,
            claude_home,
            gemini_home,
            claude_custom: custom.is_some(),
        })
    }

    fn codex(&self, mode: LocalLoginReadMode) -> Result<LocalLoginSnapshot, ReadError> {
        let config = match read_text(&self.codex_home.join("config.toml")) {
            Ok(text) => text
                .parse::<toml::Table>()
                .map_err(|_| ReadError::Invalid)?,
            Err(ReadError::Missing) => toml::Table::new(),
            Err(error) => return Err(error),
        };
        let storage_mode = config
            .get("cli_auth_credentials_store")
            .and_then(toml::Value::as_str)
            .map(CodexCredentialStoreMode::parse)
            .unwrap_or(Some(CodexCredentialStoreMode::File))
            .ok_or(ReadError::Unsupported)?;
        provider::require_official_codex(&config)?;
        let canonical = self
            .codex_home
            .canonicalize()
            .unwrap_or_else(|_| self.codex_home.clone());
        let key = format!("cli|{}", &digest(&canonical.to_string_lossy())[..16]);
        let raw = match storage_mode {
            CodexCredentialStoreMode::File => read_text(&self.codex_home.join("auth.json"))?,
            CodexCredentialStoreMode::Keyring => self.codex_keyring(&canonical, &key, mode)?,
            CodexCredentialStoreMode::Auto => match self.codex_keyring(&canonical, &key, mode) {
                Ok(raw) => raw,
                Err(ReadError::Missing) => read_text(&self.codex_home.join("auth.json"))?,
                Err(error) => return Err(error),
            },
        };
        let value: Value = serde_json::from_str(&raw).map_err(|_| ReadError::Invalid)?;
        if value
            .get("OPENAI_API_KEY")
            .and_then(Value::as_str)
            .is_some_and(|key| !key.is_empty())
            || value.get("auth_mode").and_then(Value::as_str) == Some("apikey")
        {
            return Err(ReadError::ApiKey);
        }
        if value
            .get("auth_mode")
            .and_then(Value::as_str)
            .is_some_and(|mode| mode != "chatgpt")
        {
            return Err(ReadError::Unsupported);
        }
        let tokens = value.get("tokens").ok_or(ReadError::Unsupported)?;
        let access = login_access_token(tokens, "access_token")?;
        let claims = jwt_claims(&access)?;
        let claim_account = claims
            .pointer("/https:~1~1api.openai.com~1auth/chatgpt_account_id")
            .and_then(Value::as_str)
            .ok_or(ReadError::Invalid)?;
        let account = tokens
            .get("account_id")
            .and_then(Value::as_str)
            .unwrap_or(claim_account);
        if account != claim_account {
            return Err(ReadError::Invalid);
        }
        let expires = claims
            .get("exp")
            .and_then(Value::as_u64)
            .ok_or(ReadError::Invalid)?;
        let id_claims = tokens
            .get("id_token")
            .and_then(Value::as_str)
            .and_then(|value| jwt_claims(value).ok());
        if id_claims
            .as_ref()
            .and_then(|claims| claims.pointer("/https:~1~1api.openai.com~1auth/chatgpt_account_id"))
            .and_then(Value::as_str)
            .is_some_and(|id| id != account)
        {
            return Err(ReadError::Invalid);
        }
        let email = claims
            .get("email")
            .or_else(|| id_claims.as_ref().and_then(|v| v.get("email")))
            .and_then(Value::as_str)
            .map(str::to_string);
        let mut snapshot = snapshot(
            LocalLoginProvider::Codex,
            &canonical,
            account.to_string(),
            account.to_string(),
            access,
            email,
            expires,
        );
        let installation_id = uuid::Uuid::parse_str(
            read_text(&self.codex_home.join("installation_id"))
                .map_err(|_| ReadError::FingerprintUnavailable)?
                .trim(),
        )
        .map_err(|_| ReadError::FingerprintUnavailable)?
        .to_string();
        snapshot.credential.local_installation = Some(environment::capture(
            &snapshot.source_id,
            installation_id,
            primerouter_trust::PartnerCredentialAuthMode::Codex,
            "cli",
            &self.codex_home,
        )?);
        Ok(snapshot)
    }

    fn codex_keyring(
        &self,
        canonical: &Path,
        direct_key: &str,
        mode: LocalLoginReadMode,
    ) -> Result<String, ReadError> {
        if !cfg!(windows) {
            return read_keyring("Codex Auth", direct_key, mode);
        }
        let file = fs::File::open(self.codex_home.join("secrets/codex_auth.age")).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                ReadError::Missing
            } else {
                ReadError::Unavailable
            }
        })?;
        if !file
            .metadata()
            .map_err(|_| ReadError::Unavailable)?
            .is_file()
        {
            return Err(ReadError::Invalid);
        }
        let mut ciphertext = Vec::new();
        file.take(2 * 1024 * 1024 + 1)
            .read_to_end(&mut ciphertext)
            .map_err(|_| ReadError::Unavailable)?;
        if ciphertext.len() > 2 * 1024 * 1024 {
            return Err(ReadError::Invalid);
        }
        let canonical_hash = &digest(&canonical.to_string_lossy())[..16];
        let stripped = renewal::strip_windows_verbatim_path(canonical.to_path_buf());
        let passphrase = match read_keyring("codex", &format!("secrets|{canonical_hash}"), mode) {
            Ok(passphrase) => passphrase,
            Err(ReadError::Missing) if stripped != canonical => {
                let stripped_hash = &digest(&stripped.to_string_lossy())[..16];
                read_keyring("codex", &format!("secrets|{stripped_hash}"), mode)?
            }
            Err(error) => return Err(error),
        };
        let mut identity = age::scrypt::Identity::new(passphrase.into());
        identity.set_max_work_factor(20);
        let decryptor =
            age::Decryptor::new(ciphertext.as_slice()).map_err(|_| ReadError::Invalid)?;
        let mut reader = decryptor
            .decrypt(std::iter::once(&identity as &dyn age::Identity))
            .map_err(|_| ReadError::Unavailable)?;
        let mut plaintext = Vec::new();
        reader
            .read_to_end(&mut plaintext)
            .map_err(|_| ReadError::Invalid)?;
        let secrets: Value = serde_json::from_slice(&plaintext).map_err(|_| ReadError::Invalid)?;
        if secrets
            .get("version")
            .and_then(Value::as_u64)
            .is_none_or(|v| v > 1)
        {
            return Err(ReadError::Unsupported);
        }
        secrets
            .pointer("/secrets/global~1CODEX_AUTH")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or(ReadError::Missing)
    }

    fn claude(&self, mode: LocalLoginReadMode) -> Result<LocalLoginSnapshot, ReadError> {
        #[cfg(not(target_os = "macos"))]
        let _ = mode;
        let config = provider::official_claude_configuration(
            &self.home,
            &self.claude_home,
            self.claude_custom,
        )?;
        let file = self.claude_home.join(".credentials.json");
        #[cfg(target_os = "macos")]
        let raw = {
            let suffix = if self.claude_custom {
                format!("-{}", &digest(&self.claude_home.to_string_lossy())[..8])
            } else {
                String::new()
            };
            let account = std::env::var("USER")
                .ok()
                .filter(|value| !value.is_empty())
                .unwrap_or_else(whoami::username);
            let account = if account
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
            {
                account
            } else {
                "claude-code-user".into()
            };
            match read_keyring(&format!("Claude Code-credentials{suffix}"), &account, mode) {
                Ok(raw) => raw,
                Err(ReadError::Missing) => read_text(&file)?,
                Err(error) => return Err(error),
            }
        };
        #[cfg(not(target_os = "macos"))]
        let raw = read_text(&file)?;
        let value: Value = serde_json::from_str(&raw).map_err(|_| ReadError::Invalid)?;
        let tokens = value.get("claudeAiOauth").ok_or(ReadError::Unsupported)?;
        let access = login_access_token(tokens, "accessToken")?;
        if !tokens
            .get("scopes")
            .and_then(Value::as_array)
            .is_some_and(|scopes| {
                scopes
                    .iter()
                    .any(|scope| scope.as_str() == Some("user:inference"))
                    && scopes
                        .iter()
                        .any(|scope| scope.as_str() == Some("user:profile"))
            })
        {
            return Err(ReadError::Unsupported);
        }
        let account = config.get("oauthAccount").ok_or(ReadError::Invalid)?;
        let account_id = string(account, "accountUuid")?;
        let org_id = account
            .get("organizationUuid")
            .filter(|value| !value.is_null())
            .map(|_| string(account, "organizationUuid"))
            .transpose()?;
        let org_role = account
            .get("organizationRole")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let identity = org_id
            .as_deref()
            .map(|org| format!("{account_id}:{org}"))
            .unwrap_or_else(|| account_id.clone());
        let expires = tokens
            .get("expiresAt")
            .and_then(Value::as_u64)
            .ok_or(ReadError::Invalid)?
            / 1000;
        let email = account
            .get("emailAddress")
            .and_then(Value::as_str)
            .map(str::to_string);
        let mut snapshot = snapshot(
            LocalLoginProvider::Claude,
            &self.claude_home,
            identity,
            account_id,
            access,
            email,
            expires,
        );
        snapshot.credential.organization_id = org_id;
        snapshot.credential.organization_role = org_role;
        snapshot.credential.local_installation = Some(environment::capture(
            &snapshot.source_id,
            string(&config, "userID").map_err(|_| ReadError::FingerprintUnavailable)?,
            primerouter_trust::PartnerCredentialAuthMode::ClaudeOAuth,
            "cli",
            &self.claude_home,
        )?);
        Ok(snapshot)
    }

    fn parse_antigravity_stored_token(
        &self,
        value: &Value,
        root: &Path,
    ) -> Result<LocalLoginSnapshot, ReadError> {
        match value.get("auth_method").and_then(Value::as_str) {
            Some("consumer") | Some("standalone") | None => {}
            Some(_) => return Err(ReadError::Unsupported),
        }
        let token = value.get("token").ok_or(ReadError::Invalid)?;
        let access = login_access_token(token, "access_token")?;
        let id_claims = token
            .get("id_token")
            .and_then(Value::as_str)
            .and_then(|jwt| jwt_claims(jwt).ok());
        let email = value
            .get("id_token_email")
            .and_then(Value::as_str)
            .or_else(|| {
                id_claims
                    .as_ref()
                    .and_then(|claims| claims.get("email").and_then(Value::as_str))
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let account_id = value
            .pointer("/userinfo/id")
            .or_else(|| value.get("user_id"))
            .or_else(|| value.get("account_id"))
            .and_then(Value::as_str)
            .or_else(|| {
                id_claims
                    .as_ref()
                    .and_then(|claims| claims.get("sub").and_then(Value::as_str))
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| email.as_deref().map(|e| e.to_ascii_lowercase()))
            .ok_or(ReadError::Invalid)?;
        let expires = token
            .get("expiry")
            .and_then(Value::as_str)
            .and_then(|ts| chrono::DateTime::parse_from_rfc3339(ts).ok())
            .and_then(|dt| u64::try_from(dt.timestamp()).ok())
            .ok_or(ReadError::Invalid)?;
        self.antigravity_snapshot(root, account_id, access, email, expires)
    }

    fn antigravity_native(&self) -> Result<LocalLoginSnapshot, ReadError> {
        let raw = read_text(&self.gemini_home.join("jetski-standalone-oauth-token"))?;
        let value: Value = serde_json::from_str(&raw).map_err(|_| ReadError::Invalid)?;
        self.parse_antigravity_stored_token(&value, &self.gemini_home)
    }

    fn antigravity(&self, mode: LocalLoginReadMode) -> Result<LocalLoginSnapshot, ReadError> {
        if std::env::var("GEMINI_API_KEY")
            .ok()
            .is_some_and(|v| !v.trim().is_empty())
        {
            return Err(ReadError::ApiKey);
        }
        if std::env::var("GOOGLE_APPLICATION_CREDENTIALS")
            .ok()
            .is_some_and(|v| !v.trim().is_empty())
        {
            return Err(ReadError::NonOfficialProvider);
        }
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        {
            match self.antigravity_keychain(mode) {
                Ok(snapshot) => Ok(snapshot),
                Err(ReadError::Missing) => self.antigravity_native(),
                Err(
                    keychain_error @ (ReadError::Unavailable | ReadError::AuthorizationRequired),
                ) => match self.antigravity_native() {
                    Ok(snapshot) => Ok(snapshot),
                    Err(ReadError::Missing) => Err(keychain_error),
                    Err(file_error) => Err(file_error),
                },
                Err(error) => Err(error),
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        {
            let _ = mode;
            self.antigravity_native()
        }
    }

    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    fn antigravity_keychain(
        &self,
        mode: LocalLoginReadMode,
    ) -> Result<LocalLoginSnapshot, ReadError> {
        #[cfg(target_os = "macos")]
        let raw = read_keyring("gemini", "antigravity", mode)?.into_bytes();
        #[cfg(target_os = "windows")]
        let raw = {
            let _ = mode;
            keyring::Entry::new_with_target("gemini:antigravity", "gemini", "antigravity")
                .map_err(keyring_read_error)?
                .get_secret()
                .map_err(keyring_read_error)?
        };
        #[cfg(target_os = "linux")]
        let raw = {
            let _ = mode;
            keyring::Entry::new("gemini", "antigravity")
                .map_err(keyring_read_error)?
                .get_secret()
                .map_err(keyring_read_error)?
        };
        let profile: Value = if let Some(encoded) = raw.strip_prefix(b"go-keyring-base64:") {
            let decoded = base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|_| ReadError::Invalid)?;
            serde_json::from_slice(&decoded)
        } else {
            serde_json::from_slice(&raw)
        }
        .map_err(|_| ReadError::Invalid)?;
        let root = self
            .antigravity_app_storage()
            .parent()
            .ok_or(ReadError::Missing)?
            .to_path_buf();
        self.parse_antigravity_stored_token(&profile, &root)
    }

    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    fn antigravity_app_storage(&self) -> PathBuf {
        #[cfg(target_os = "macos")]
        let app_data = self.home.join("Library/Application Support");
        #[cfg(target_os = "windows")]
        let app_data = std::env::var_os("APPDATA")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| self.home.join("AppData/Roaming"));
        #[cfg(target_os = "linux")]
        let app_data = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|value| value.is_absolute())
            .unwrap_or_else(|| self.home.join(".config"));
        app_data.join("Antigravity/app_storage.json")
    }

    fn antigravity_snapshot(
        &self,
        root: &Path,
        account: String,
        access: String,
        email: Option<String>,
        expires: u64,
    ) -> Result<LocalLoginSnapshot, ReadError> {
        let mut scope_paths = vec![
            root.join("credential-user-scope"),
            self.gemini_home.join("credential-user-scope"),
            self.gemini_home.join("antigravity/credential-user-scope"),
        ];
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        scope_paths.push(
            self.antigravity_app_storage()
                .with_file_name("credential-user-scope"),
        );
        let installation_id = scope_paths
            .iter()
            .find_map(|path| read_text(path).ok())
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty())
            .ok_or(ReadError::FingerprintUnavailable)?;

        let mut snapshot = snapshot(
            LocalLoginProvider::Antigravity,
            root,
            account.clone(),
            account,
            access,
            email,
            expires,
        );
        snapshot.credential.local_installation = Some(environment::capture(
            &snapshot.source_id,
            installation_id,
            primerouter_trust::PartnerCredentialAuthMode::AntigravityOAuth,
            "desktop",
            root,
        )?);
        Ok(snapshot)
    }

    fn kiro(&self, _mode: LocalLoginReadMode) -> Result<LocalLoginSnapshot, ReadError> {
        let mut candidates = vec![
            self.home.join(".aws/sso/cache/kiro-auth-token.json"),
            self.home.join(".kiro/auth.json"),
        ];
        candidates.extend(json_files_in(&self.home.join(".aws/sso/cache")));
        candidates.extend(json_files_in(&self.home.join(".cli-proxy-api")));
        if let Some(cpa_dir) = std::env::var_os("CPA_AUTH_DIR").map(PathBuf::from) {
            candidates.extend(json_files_in(&cpa_dir));
        }

        let mut best: Option<(PathBuf, Value, u64)> = None;
        for path in candidates {
            let Ok(raw) = read_text(&path) else {
                continue;
            };
            let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            let looks_like_kiro_or_sso = parsed.get("accessToken").is_some()
                && (parsed.get("startUrl").is_some()
                    || parsed.get("kiroProvider").is_some()
                    || parsed.get("authMethod").is_some()
                    || parsed.get("profileArn").is_some());
            if !looks_like_kiro_or_sso {
                continue;
            }
            let Some(expires) = parsed
                .get("expiresAt")
                .and_then(Value::as_str)
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.timestamp().max(0) as u64)
            else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|(_, _, current_exp)| expires > *current_exp)
            {
                best = Some((path, parsed, expires));
            }
        }

        let (root, value, expires) = best.ok_or(ReadError::Missing)?;
        let access = login_access_token(&value, "accessToken")?;
        let email = value
            .get("email")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let profile_arn = value
            .get("profileArn")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let user_id = value
            .get("userId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let start_url = value
            .get("startUrl")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let client_id_hash = value
            .get("clientIdHash")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let raw_provider = value
            .get("kiroProvider")
            .or_else(|| value.get("provider"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let arn_region = profile_arn.as_deref().and_then(aws_arn_region);
        let region = value
            .get("authRegion")
            .or_else(|| value.get("idcRegion"))
            .or_else(|| value.get("region"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(arn_region)
            .unwrap_or("us-east-1")
            .to_string();
        let api_region = value
            .get("apiRegion")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(arn_region)
            .unwrap_or(&region)
            .to_string();
        let auth_method = value
            .get("authMethod")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|method| {
                crate::domain::oauth::KiroAuthMethod::parse(method)
                    .map(|parsed| parsed.as_str().to_string())
                    .unwrap_or_else(|| method.to_string())
            })
            .unwrap_or_else(|| {
                if raw_provider.is_some_and(|provider| {
                    provider.eq_ignore_ascii_case("google")
                        || provider.eq_ignore_ascii_case("github")
                }) || (profile_arn.is_some() && start_url.is_none() && client_id_hash.is_none())
                {
                    crate::domain::oauth::KiroAuthMethod::Social
                        .as_str()
                        .to_string()
                } else {
                    crate::domain::oauth::KiroAuthMethod::Idc
                        .as_str()
                        .to_string()
                }
            });
        let kiro_provider = raw_provider.map(str::to_string).or_else(|| {
            if start_url
                .as_deref()
                .is_some_and(|u| u.contains("view.awsapps.com"))
            {
                Some("BuilderId".to_string())
            } else if auth_method == crate::domain::oauth::KiroAuthMethod::Idc.as_str() {
                Some("Enterprise".to_string())
            } else {
                None
            }
        });
        let account = email
            .clone()
            .or_else(|| user_id.clone())
            .or_else(|| profile_arn.clone())
            .or_else(|| start_url.clone())
            .or_else(|| client_id_hash.clone())
            .unwrap_or_else(|| digest(&access)[..16].to_string());
        let config_dir = root.parent().unwrap_or(&self.home);
        let canonical = config_dir
            .canonicalize()
            .unwrap_or_else(|_| config_dir.to_path_buf());
        let expires_rfc3339 = chrono::DateTime::<chrono::Utc>::from_timestamp(expires as i64, 0)
            .map(|dt| dt.to_rfc3339())
            .unwrap_or_default();
        // Strictly omit refreshToken and clientSecret so Worker/CPA cannot refresh AWS SSO cache.
        let sanitized_auth_json = serde_json::json!({
            "accessToken": access,
            "expiresAt": expires_rfc3339,
            "authMethod": auth_method,
            "kiroProvider": kiro_provider,
            "profileArn": profile_arn,
            "region": region,
            "authRegion": region,
            "apiRegion": api_region,
            "startUrl": start_url,
            "email": email,
            "userId": user_id,
        })
        .to_string();

        let mut snap = snapshot(
            LocalLoginProvider::Kiro,
            &canonical,
            account.clone(),
            account,
            access,
            email,
            expires,
        );
        if snap.credential.email.is_none() {
            snap.credential.label = match kiro_provider.as_deref() {
                Some(provider) => format!("Kiro ({provider})"),
                None => "Kiro".to_string(),
            };
        }
        snap.credential.cpa_provider = Some(
            crate::domain::oauth::LlmProviderOAuthFlow::KiroBuilderId
                .llm_provider_code()
                .to_string(),
        );
        snap.credential.cpa_auth_json = Some(sanitized_auth_json);
        Ok(snap)
    }
}

pub(crate) fn require_current_login_for_upload(
    database: &crate::infrastructure::database::PartnerDatabase,
    context: &crate::domain::partner_context::PartnerClientContext,
    account: &crate::domain::oauth_account::StoredOAuthAccount,
) -> crate::domain::error::PartnerClientResult<()> {
    use crate::domain::error::{PartnerClientApiStatus, PartnerClientError};
    use crate::ports::local_login::LocalLoginRepository;
    if account.credential.refresh_owner
        != primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
    {
        return Ok(());
    }
    let reader = database.local_login_reader.as_ref().ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::LocalLoginMonitorUnavailable,
            "local login uploads are waiting for the desktop monitor",
        )
    })?;
    let binding = database
        .bindings(&context.user_id)?
        .into_iter()
        .find(|binding| binding.account_key == account.account_key && binding.enabled)
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::LocalLoginChanged,
                "local synchronization consent is inactive",
            )
        })?;
    let snapshot = reader
        .read(binding.provider, LocalLoginReadMode::Silent)
        .map_err(ReadError::into_client_error)?;
    if !snapshot.matches_source(&binding.source_id)
        || snapshot.identity != binding.identity
        || snapshot.credential.access_token != account.credential.access_token
        || snapshot.credential.access_token_expires_at_unix
            != account.credential.access_token_expires_at_unix
        || snapshot.credential.local_installation != account.credential.local_installation
        || snapshot.credential.web_session_cookie != account.credential.web_session_cookie
        || snapshot.credential.organization_id != account.credential.organization_id
        || snapshot.credential.organization_role != account.credential.organization_role
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialOperationSuperseded,
            "local login changed before credential upload",
        ));
    }
    Ok(())
}

impl LocalLoginReader for OfficialLocalLoginReader {
    fn read(
        &self,
        provider: LocalLoginProvider,
        mode: LocalLoginReadMode,
    ) -> Result<LocalLoginSnapshot, ReadError> {
        match provider {
            LocalLoginProvider::Codex => self.codex(mode),
            LocalLoginProvider::Claude => self.claude(mode),
            LocalLoginProvider::ClaudeDesktop => claude_desktop::read(&self.home, mode),
            LocalLoginProvider::Antigravity => self.antigravity(mode),
            LocalLoginProvider::Kiro => self.kiro(mode),
        }
    }

    fn antigravity_login_record(&self) -> Result<Option<String>, ReadError> {
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        {
            let raw = match read_text(&self.antigravity_app_storage()) {
                Ok(raw) => raw,
                Err(ReadError::Missing) => return Ok(None),
                Err(error) => return Err(error),
            };
            let value: Value = serde_json::from_str(&raw).map_err(|_| ReadError::Invalid)?;
            Ok(value
                .get("agy.onboarding.lastLoginUsername")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned))
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        Ok(None)
    }
}

fn json_files_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("json"))
        .collect();
    files.sort();
    files
}

fn aws_arn_region(arn: &str) -> Option<&str> {
    let region = arn.split(':').nth(3)?.trim();
    (!region.is_empty()).then_some(region)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum CodexCredentialStoreMode {
    File,
    Keyring,
    Auto,
}

impl CodexCredentialStoreMode {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "file" => Some(Self::File),
            "keyring" => Some(Self::Keyring),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }
}

fn snapshot(
    provider: LocalLoginProvider,
    root: &Path,
    identity: String,
    account: String,
    access: String,
    email: Option<String>,
    expires: u64,
) -> LocalLoginSnapshot {
    let llm_provider_code = provider.llm_provider_code();
    let channel_code = provider.channel_code();
    let auth_mode = provider.auth_mode().as_wire_name();
    LocalLoginSnapshot {
        source_id: digest(&format!("{}:{}", provider.key(), root.display())),
        identity,
        credential: ProvisionCredentialRequest {
            local_installation: None,
            egress_source: Some(primerouter_trust::PartnerAccountEgressSource::PartnerClient),
            refresh_owner: primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient,
            moderation: false,
            llm_provider_code: Some(llm_provider_code.into()),
            channel_id: None,
            channel_code: Some(channel_code.into()),
            upstream_account_id: Some(account.clone()),
            label: email.clone().unwrap_or_else(|| account.clone()),
            email,
            access_token: access,
            refresh_token: None,
            id_token: None,
            account_id: Some(account),
            auth_mode: Some(auth_mode.into()),
            access_token_expires_at_unix: Some(expires),
            cpa_provider: None,
            cpa_auth_json: None,
            web_session_cookie: None,
            organization_id: None,
            organization_role: None,
            access_token_expires_in_seconds: None,
            replaces_account_key: None,
            replaces_registration_id: None,
            initial_public_route_enabled: Some(false),
            proxy: None,
            confirmed_allowed_upstream_domains: Vec::new(),
            allowed_upstream_domains: Vec::new(),
            allowed_upstream_domains_exact: false,
        },
    }
}

fn read_text(path: &Path) -> Result<String, ReadError> {
    let file = fs::File::open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ReadError::Missing
        } else {
            ReadError::Unavailable
        }
    })?;
    let metadata = file.metadata().map_err(|_| ReadError::Unavailable)?;
    if !metadata.is_file() || metadata.len() > 2 * 1024 * 1024 {
        return Err(ReadError::Invalid);
    }
    let mut value = String::new();
    file.take(2 * 1024 * 1024 + 1)
        .read_to_string(&mut value)
        .map_err(|_| ReadError::Invalid)?;
    if value.len() > 2 * 1024 * 1024 {
        return Err(ReadError::Invalid);
    }
    Ok(value)
}

#[cfg(target_os = "macos")]
fn read_keyring(
    service: &str,
    account: &str,
    mode: LocalLoginReadMode,
) -> Result<String, ReadError> {
    keychain::read(service, account, mode)
}

#[cfg(not(target_os = "macos"))]
fn read_keyring(
    service: &str,
    account: &str,
    _mode: LocalLoginReadMode,
) -> Result<String, ReadError> {
    let entry = keyring::Entry::new(service, account).map_err(|_| ReadError::Unavailable)?;
    let value = entry.get_password().map_err(keyring_read_error)?;
    if value.len() > 2 * 1024 * 1024 {
        return Err(ReadError::Invalid);
    }
    Ok(value)
}
#[cfg(not(target_os = "macos"))]
fn keyring_read_error(error: keyring::Error) -> ReadError {
    if matches!(error, keyring::Error::NoEntry) {
        return ReadError::Missing;
    }
    ReadError::Unavailable
}

fn string(value: &Value, key: &str) -> Result<String, ReadError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or(ReadError::Invalid)
}
fn login_access_token(value: &Value, key: &str) -> Result<String, ReadError> {
    match value.get(key) {
        None | Some(Value::Null) => Err(ReadError::TokenMissing),
        Some(Value::String(token)) if token.trim().is_empty() => Err(ReadError::TokenMissing),
        Some(Value::String(token)) => Ok(token.trim().to_string()),
        _ => Err(ReadError::Invalid),
    }
}

fn jwt_claims(token: &str) -> Result<Value, ReadError> {
    let payload = token.split('.').nth(1).ok_or(ReadError::Invalid)?;
    serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(payload)
            .map_err(|_| ReadError::Invalid)?,
    )
    .map_err(|_| ReadError::Invalid)
}
fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
