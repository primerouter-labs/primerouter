use super::{Change, Error, ErrorCode, Rendered, Result, Source, Tool, providers::Provider};
use serde_json::{Value, json};
use toml_edit::{DocumentMut, Item, Table, TableLike};
pub(crate) mod codex_history;
pub(crate) mod connections;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn fresh_id() -> uuid::Uuid {
    uuid::Uuid::now_v7()
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn fresh_id() -> uuid::Uuid {
    unsafe extern "C" { fn random_uuid(out: *mut u8); }
    let mut bytes = [0; 16];
    // The browser fills this local array synchronously with Web Crypto randomness.
    unsafe { random_uuid(bytes.as_mut_ptr()) };
    uuid::Builder::from_random_bytes(bytes).into_uuid()
}

use codex_history::PROVIDER_PREFIX as PRIMEROUTER_CODEX_PROVIDER_PREFIX;
const CODEX_STANDALONE_WEB_SEARCH: &str = "supports_standalone_web_search";
const CODEX_MODEL_CATALOG_URL: &str = "model_catalog_url";
const CODEX_MODEL_CATALOG_JSON: &str = "model_catalog_json";
pub(crate) const CODEX_MODEL_CATALOG_FILENAME: &str = "primerouter-model-catalog.json";
const CLAUDE_CODE_BEHAVES_AS_DEFAULT: &str = "claude-opus-4-7";

fn invalid() -> Error {
    Error::new(ErrorCode::InvalidConfig)
}
pub(crate) fn codex(original: Option<&[u8]>) -> Result<DocumentMut> {
    super::config_editor::parse(
        std::str::from_utf8(original.unwrap_or_default()).map_err(|_| invalid())?,
    )
    .map_err(|_| invalid())
}
fn codex_feature_bool(doc: &DocumentMut, key: &str) -> Option<bool> {
    doc.get("features")?
        .as_table_like()?
        .get(key)?
        .as_bool()
}
fn set_codex_feature_bool(doc: &mut DocumentMut, key: &str, value: bool) -> Result<()> {
    if doc.get("features").is_none() {
        let mut table = Table::new();
        table.set_implicit(true);
        doc["features"] = Item::Table(table);
    }
    doc.get_mut("features")
        .and_then(Item::as_table_like_mut)
        .ok_or_else(invalid)?
        .insert(key, toml_edit::value(value));
    Ok(())
}
fn active_codex_provider_table<'a>(doc: &'a DocumentMut, active: &str) -> Option<&'a dyn TableLike> {
    let effective = if doc.get("model_provider").and_then(Item::as_str)
        == Some(codex_history::SHARED_PROVIDER)
    {
        codex_history::SHARED_PROVIDER
    } else {
        active
    };
    doc.get("model_providers")?
        .as_table_like()?
        .get(effective)?
        .as_table_like()
}

fn provider_uses_official_login(provider: &dyn TableLike) -> bool {
    provider
        .get("requires_openai_auth")
        .and_then(Item::as_bool)
        == Some(true)
}

fn provider_writes_model_catalog(provider: &dyn TableLike) -> bool {
    provider
        .get(CODEX_MODEL_CATALOG_URL)
        .and_then(Item::as_str)
        .is_some_and(|value| !value.trim().is_empty())
}

fn is_managed_codex_catalog_path(value: &str, managed_catalog_path: Option<&str>) -> bool {
    managed_catalog_path.is_some_and(|path| value == path)
        || value
            .rsplit(['/', '\\'])
            .next()
            .is_some_and(|name| name == CODEX_MODEL_CATALOG_FILENAME)
}

fn sync_codex_top_level_model_catalog(
    doc: &mut DocumentMut,
    managed_catalog_path: Option<&str>,
) -> Result<()> {
    let active = codex_history::active(doc)?.to_owned();
    let active_managed = codex_history::managed(&active);
    let active_provider = active_managed
        .then(|| active_codex_provider_table(doc, &active))
        .flatten();
    let active_writes_catalog = active_provider.is_some_and(provider_writes_model_catalog);

    if active_managed && active_writes_catalog {
        if let Some(path) = managed_catalog_path {
            let mut item = toml_edit::value(path);
            if let (Some(old), Some(new)) = (
                doc.get(CODEX_MODEL_CATALOG_JSON).and_then(Item::as_value),
                item.as_value_mut(),
            ) {
                *new.decor_mut() = old.decor().clone();
            }
            doc[CODEX_MODEL_CATALOG_JSON] = item;
        }
        return Ok(());
    }

    let remove_existing = doc
        .get(CODEX_MODEL_CATALOG_JSON)
        .and_then(Item::as_str)
        .is_some_and(|value| is_managed_codex_catalog_path(value, managed_catalog_path));
    if remove_existing {
        doc.remove(CODEX_MODEL_CATALOG_JSON);
    }
    Ok(())
}

pub(crate) fn codex_uses_managed_model_catalog(
    original: Option<&[u8]>,
    managed_catalog_path: &str,
) -> Result<bool> {
    let doc = codex(original)?;
    let active = codex_history::active(&doc)?;
    if !codex_history::managed(active) {
        return Ok(false);
    }
    let Some(provider) = active_codex_provider_table(&doc, active) else {
        return Ok(false);
    };
    Ok(provider_writes_model_catalog(provider)
        && doc
            .get(CODEX_MODEL_CATALOG_JSON)
            .and_then(Item::as_str)
            == Some(managed_catalog_path))
}

pub(crate) fn codex_active_provider_token(original: Option<&[u8]>) -> Result<Option<String>> {
    let doc = codex(original)?;
    let active = codex_history::active(&doc)?;
    if !codex_history::managed(active) {
        return Ok(None);
    }
    Ok(active_codex_provider_table(&doc, active)
        .and_then(|provider| provider.get("experimental_bearer_token"))
        .and_then(Item::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned))
}

pub(crate) fn codex_write_model_catalog_state(
    original: Option<&[u8]>,
    managed_catalog_path: Option<&str>,
    catalog_present: bool,
) -> Result<Option<bool>> {
    let doc = codex(original)?;
    let active = codex_history::active(&doc)?;
    if !codex_history::managed(active) {
        return Ok(None);
    }
    let Some(provider) = active_codex_provider_table(&doc, active) else {
        return Ok(None);
    };
    let has_url = provider_writes_model_catalog(provider);
    let has_managed_file = catalog_present
        && managed_catalog_path.is_some_and(|path| {
            doc.get(CODEX_MODEL_CATALOG_JSON).and_then(Item::as_str) == Some(path)
        });
    let enabled = if provider_uses_official_login(provider) {
        has_url && has_managed_file
    } else {
        has_url
            && codex_feature_bool(&doc, "api_key_model_discovery") == Some(true)
            && has_managed_file
    };
    Ok(Some(enabled))
}
pub(crate) fn codex_settings(original: Option<&[u8]>) -> Result<super::providers::CodexSettings> {
    let doc = codex(original)?;
    let read = |key: &str, text: bool| {
        doc.get(key).map(|item| {
            if text && let Some(value) = item.as_str() {
                return value.to_string();
            }
            if let Some(value) = item.as_integer() {
                return value.to_string();
            }
            let mut item = item.clone();
            if let Some(value) = item.as_value_mut() {
                *value.decor_mut() = Default::default();
            }
            item.to_string().trim().to_string()
        })
    };
    let standalone_web_search = Some(codex_history::active(&doc)?)
        .filter(|id| codex_history::managed(id))
        .and_then(|id| {
            let effective = if doc.get("model_provider").and_then(Item::as_str)
                == Some(codex_history::SHARED_PROVIDER)
            {
                codex_history::SHARED_PROVIDER
            } else {
                id
            };
            doc.get("model_providers")?
                .as_table_like()?
                .get(effective)?
                .as_table_like()
        })
        .map(|provider| {
            provider
                .get(CODEX_STANDALONE_WEB_SEARCH)
                .and_then(Item::as_bool)
                == Some(true)
                && doc.get("web_search").and_then(Item::as_str) != Some("disabled")
        });
    Ok(super::providers::CodexSettings {
        standalone_web_search,
        unified_history: codex_history::enabled(&doc),
        context_window: read("model_context_window", false),
        compact_threshold: read("model_auto_compact_token_limit", false),
        model: read("model", true),
        reasoning_effort: read("model_reasoning_effort", true),
    })
}
fn json_document(tool: Tool, original: Option<&[u8]>) -> Result<Value> {
    let text = std::str::from_utf8(original.unwrap_or_default()).map_err(|_| invalid())?;
    let doc = if text.is_empty() {
        json!({})
    } else {
        super::config_editor::parse_json(tool, text).map_err(|_| invalid())?
    };
    Ok(doc)
}
fn value_text(value: Option<&Value>) -> Option<String> {
    value.map(|value| {
        value
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| value.to_string())
    })
}

pub(crate) fn settings(
    tool: Tool,
    original: Option<&[u8]>,
) -> Result<Vec<super::providers::Setting>> {
    if tool != Tool::Claude {
        return Ok(Vec::new());
    }
    let doc = json_document(tool, original)?;
    let configured = |env: &'static str, top_level: &'static str| {
        if doc.pointer(env).is_some() {
            env
        } else {
            top_level
        }
    };
    let fields = [
        ("contextWindow", "/env/CLAUDE_CODE_MAX_CONTEXT_TOKENS"),
        (
            "compactThreshold",
            configured("/env/CLAUDE_CODE_AUTO_COMPACT_WINDOW", "/autoCompactWindow"),
        ),
        ("model", configured("/env/ANTHROPIC_MODEL", "/model")),
        ("compactPercent", "/env/CLAUDE_AUTOCOMPACT_PCT_OVERRIDE"),
        ("disable1m", "/env/CLAUDE_CODE_DISABLE_1M_CONTEXT"),
    ];
    Ok(fields
        .iter()
        .map(|(label, pointer)| super::providers::Setting {
            label: (*label).into(),
            field: pointer.trim_start_matches('/').replace('/', "."),
            value: value_text(doc.pointer(pointer)),
        })
        .collect())
}

fn endpoint(raw: &str) -> Option<(String, super::providers::EndpointKind)> {
    use super::providers::EndpointKind;
    let mut url = url::Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str().unwrap_or_default();
    let local = host == "localhost"
        || url.host().is_some_and(|host| match host {
            url::Host::Ipv4(ip) => ip.is_loopback(),
            url::Host::Ipv6(ip) => ip.is_loopback(),
            _ => false,
        });
    let official = url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && (matches!(host, "api.openai.com" | "api.anthropic.com")
            || host == "chatgpt.com"
                && (url.path() == "/backend-api/codex"
                    || url.path().starts_with("/backend-api/codex/")));
    let kind = if local {
        EndpointKind::Local
    } else if official {
        EndpointKind::Official
    } else {
        EndpointKind::Custom
    };
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.set_query(None);
    url.set_fragment(None);
    Some((url.to_string(), kind))
}
pub(super) fn provider(
    id: String,
    name: String,
    active: bool,
    urls: &[&str],
    protocol: Option<&str>,
    default: bool,
) -> Provider {
    use super::providers::EndpointKind;
    let resolved: Vec<_> = urls.iter().filter_map(|raw| endpoint(raw)).collect();
    let kind = if default {
        EndpointKind::OfficialDefault
    } else if resolved.is_empty() || resolved.len() != urls.len() {
        EndpointKind::Unconfirmed
    } else if resolved.iter().all(|(_, kind)| *kind == resolved[0].1) {
        resolved[0].1
    } else {
        EndpointKind::Custom
    };
    let addresses = resolved
        .into_iter()
        .map(|(url, _)| url)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    Provider {
        id,
        name,
        active,
        saved: false,
        addresses,
        protocol: protocol.map(str::to_owned),
        endpoint_kind: kind,
        configuration: None,
    }
}
pub(crate) fn providers(tool: Tool, original: Option<&[u8]>) -> Result<Vec<Provider>> {
    if tool == Tool::Codex {
        let doc = codex(original)?;
        let active = Some(codex_history::active(&doc)?);
        let mut rows = std::collections::BTreeMap::new();
        rows.insert(
            codex_history::CODEX_DEFAULT_PROVIDER_ID.to_string(),
            provider(
                codex_history::CODEX_DEFAULT_PROVIDER_ID.into(),
                "OpenAI".into(),
                active == Some(codex_history::CODEX_DEFAULT_PROVIDER_ID),
                &[
                    "https://api.openai.com/v1",
                    "https://chatgpt.com/backend-api/codex",
                ],
                Some("responses"),
                true,
            ),
        );
        if let Some(table) = doc.get("model_providers").and_then(Item::as_table_like) {
            for (id, item) in table.iter() {
                if id == codex_history::SHARED_PROVIDER || !item.is_table_like() {
                    continue;
                }
                let name = item
                    .get("name")
                    .and_then(Item::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(id);
                let base = item.get("base_url").and_then(Item::as_str);
                if id == codex_history::CODEX_DEFAULT_PROVIDER_ID && base.is_none() {
                    continue;
                }
                let urls: Vec<_> = base.into_iter().collect();
                rows.insert(
                    id.into(),
                    provider(
                        id.into(),
                        name.into(),
                        active == Some(id),
                        &urls,
                        item.get("wire_api")
                            .and_then(Item::as_str)
                            .or(Some("responses")),
                        false,
                    ),
                );
            }
        }
        return Ok(rows.into_values().collect());
    }
    let doc = json_document(tool, original)?;
    if tool == Tool::Claude {
        let configured = doc
            .pointer("/env/ANTHROPIC_BASE_URL")
            .and_then(Value::as_str);
        let base = configured.unwrap_or("https://api.anthropic.com");
        let name = endpoint(base)
            .and_then(|(safe, _)| url::Url::parse(&safe).ok())
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_else(|| "Claude Code".into());
        return Ok(vec![provider(
            "anthropic".into(),
            if configured.is_none() {
                "Anthropic".into()
            } else {
                name
            },
            true,
            &[base],
            Some("anthropic-messages"),
            configured.is_none(),
        )]);
    }
    Ok(Vec::new())
}

fn secret_key(key: &str) -> bool {
    let k = key.to_lowercase();
    k == "key"
        || k.ends_with("apikey")
        || k == "api_key"
        || k.ends_with("token")
        || k.contains("password")
        || k.contains("secret")
        || k.contains("auth")
        || k.contains("header")
}
fn secret_toml(item: &Item) -> bool {
    if let Some(table) = item.as_table_like() {
        return table.iter().any(|(k, v)| secret_key(k) || secret_toml(v));
    }
    if let Some(array) = item.as_array_of_tables() {
        return array
            .iter()
            .any(|t| t.iter().any(|(k, v)| secret_key(k) || secret_toml(v)));
    }
    false
}
fn toml_label(item: Option<&Item>, secret: bool) -> Option<String> {
    item.map(|i| {
        if secret {
            "set".into()
        } else {
            i.as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| i.to_string().trim().into())
        }
    })
}
fn diff_toml(
    before: &dyn TableLike,
    after: &dyn TableLike,
    prefix: &[String],
    changes: &mut Vec<Change>,
) {
    let keys: std::collections::BTreeSet<_> = before
        .iter()
        .map(|(k, _)| k)
        .chain(after.iter().map(|(k, _)| k))
        .collect();
    for key in keys {
        let a = before.get(key);
        let b = after.get(key);
        let mut path = prefix.to_vec();
        path.push(key.into());
        if let (Some(a), Some(b)) = (
            a.and_then(Item::as_table_like),
            b.and_then(Item::as_table_like),
        ) {
            diff_toml(a, b, &path, changes);
            continue;
        }
        let empty = Table::new();
        if a.is_none()
            && let Some(b) = b.and_then(Item::as_table_like)
        {
            diff_toml(&empty, b, &path, changes);
            continue;
        }
        if b.is_none()
            && let Some(a) = a.and_then(Item::as_table_like)
        {
            diff_toml(a, &empty, &path, changes);
            continue;
        }
        if a.map(ToString::to_string) == b.map(ToString::to_string) {
            continue;
        }
        let secret = path.iter().any(|k| secret_key(k))
            || a.is_some_and(secret_toml)
            || b.is_some_and(secret_toml);
        changes.push(Change {
            field: path.join("."),
            before: toml_label(a, secret),
            after: toml_label(b, secret),
            secret,
        });
    }
}
fn render_toml(original: Option<&[u8]>, text: String) -> Result<Rendered> {
    let before = codex(original)?;
    let after = super::config_editor::parse(&text).map_err(|_| invalid())?;
    let mut changes = Vec::new();
    diff_toml(before.as_table(), after.as_table(), &[], &mut changes);
    Ok(Rendered {
        bytes: text.into_bytes(),
        changes,
    })
}
pub(crate) fn edit(tool: Tool, original: Option<&[u8]>, text: String) -> Result<Rendered> {
    if tool == Tool::Codex {
        return render_toml(original, text);
    }
    let before = json_document(tool, original)?;
    let after = super::config_editor::parse_json(tool, &text).map_err(|_| invalid())?;
    let mut changes = Vec::new();
    diff_json(Some(&before), Some(&after), &[], &mut changes);
    Ok(Rendered {
        bytes: text.into_bytes(),
        changes,
    })
}

pub(super) fn disambiguated_model_labels(models: &[&super::Model]) -> Vec<String> {
    let effective = |model: &super::Model| -> String {
        let name = model.name.trim();
        if name.is_empty() {
            model.id.trim().to_owned()
        } else {
            name.to_owned()
        }
    };
    let mut label_counts = std::collections::BTreeMap::<String, usize>::new();
    for model in models {
        let key = effective(model).to_ascii_lowercase();
        if !key.is_empty() {
            *label_counts.entry(key).or_default() += 1;
        }
    }
    let mut label_provider_counts = std::collections::BTreeMap::<(String, String), usize>::new();
    for model in models {
        let label_key = effective(model).to_ascii_lowercase();
        if label_counts.get(&label_key).copied().unwrap_or(0) <= 1 {
            continue;
        }
        let provider = model.provider.trim();
        if !provider.is_empty() {
            *label_provider_counts
                .entry((label_key, provider.to_ascii_lowercase()))
                .or_default() += 1;
        }
    }
    models
        .iter()
        .map(|model| {
            let label = effective(model);
            let label_key = label.to_ascii_lowercase();
            if label_counts.get(&label_key).copied().unwrap_or(0) <= 1 {
                return label;
            }
            let provider = model.provider.trim();
            if !provider.is_empty()
                && label_provider_counts
                    .get(&(label_key.clone(), provider.to_ascii_lowercase()))
                    .copied()
                    .unwrap_or(0)
                    == 1
            {
                append_label_qualifier(&label, provider)
            } else {
                append_label_qualifier(&label, &model.id)
            }
        })
        .collect()
}

fn append_label_qualifier(label: &str, qualifier: &str) -> String {
    let label = label.trim();
    let qualifier = qualifier.trim();
    if qualifier.is_empty() {
        return label.to_owned();
    }
    let suffix = format!("({qualifier})");
    if label
        .to_ascii_lowercase()
        .ends_with(&suffix.to_ascii_lowercase())
    {
        label.to_owned()
    } else {
        format!("{label} ({qualifier})")
    }
}

pub(crate) fn claude_official(original: Option<&[u8]>) -> Result<Rendered> {
    let mut doc = json_document(Tool::Claude, original)?;
    if let Some(root) = doc.as_object_mut() {
        if let Some(env) = root.get_mut("env").and_then(Value::as_object_mut) {
            for key in [
                "ANTHROPIC_BASE_URL",
                "ANTHROPIC_AUTH_TOKEN",
                "ANTHROPIC_API_KEY",
            ] {
                env.remove(key);
            }
        }
        root.remove("modelPicker");
    }
    render_json(Tool::Claude, original, doc)
}

pub(crate) fn claude_model_picker(source: &Source) -> Result<Value> {
    let eligible: Vec<&super::Model> = source
        .models
        .iter()
        .filter(|model| {
            model
                .reasoning_capabilities
                .contains_key(super::DesktopCapabilityOperation::ClaudeMessages.as_str())
        })
        .collect();
    if eligible.is_empty() {
        return Err(Error::new(ErrorCode::SourceUnavailable));
    }
    let labels = disambiguated_model_labels(&eligible);
    let options: Vec<Value> = eligible
        .into_iter()
        .zip(labels)
        .map(|(model, label)| {
            let mut row = serde_json::Map::new();
            row.insert("model".into(), json!(model.id));
            row.insert("label".into(), json!(label));
            row.insert("description".into(), json!("PrimeRouter"));
            if !model.id.to_ascii_lowercase().starts_with("claude-") {
                row.insert("behavesAs".into(), json!(CLAUDE_CODE_BEHAVES_AS_DEFAULT));
            }
            Value::Object(row)
        })
        .collect();
    Ok(json!({
        "replaceBuiltInOptions": true,
        "options": options,
    }))
}

pub(crate) fn claude_write_model_catalog(
    original: Option<&[u8]>,
    source: &Source,
    enabled: bool,
) -> Result<Rendered> {
    let mut doc = json_document(Tool::Claude, original)?;
    let root = doc.as_object_mut().ok_or_else(invalid)?;
    if enabled {
        root.insert("modelPicker".into(), claude_model_picker(source)?);
    } else {
        root.remove("modelPicker");
    }
    render_json(Tool::Claude, original, doc)
}

fn render_json(tool: Tool, original: Option<&[u8]>, doc: Value) -> Result<Rendered> {
    let before = json_document(tool, original)?;
    let mut changes = Vec::new();
    diff_json(Some(&before), Some(&doc), &[], &mut changes);
    let bytes = if changes.is_empty() {
        original.map(<[u8]>::to_vec).unwrap_or_default()
    } else {
        let mut bytes = serde_json::to_vec_pretty(&doc).map_err(|_| invalid())?;
        bytes.push(b'\n');
        bytes
    };
    Ok(Rendered { bytes, changes })
}
fn set_official_login(doc: &mut DocumentMut, id: &str, enabled: bool) -> Result<()> {
    if id == codex_history::CODEX_DEFAULT_PROVIDER_ID {
        return Ok(());
    }
    let provider = doc
        .get_mut("model_providers")
        .and_then(Item::as_table_like_mut)
        .and_then(|p| p.get_mut(id))
        .and_then(Item::as_table_like_mut)
        .ok_or_else(invalid)?;
    // Custom requests must keep an independent credential when official login is enabled.
    let independent_key = ["experimental_bearer_token", "env_key"].iter().any(|key| {
        provider
            .get(key)
            .and_then(Item::as_str)
            .is_some_and(|value| !value.trim().is_empty())
    });
    if enabled && !independent_key {
        return Err(Error::new(ErrorCode::OfficialLoginUnsafe));
    }
    let mut item = toml_edit::value(enabled);
    if let (Some(old), Some(new)) = (
        provider
            .get("requires_openai_auth")
            .and_then(Item::as_value),
        item.as_value_mut(),
    ) {
        *new.decor_mut() = old.decor().clone();
    }
    provider.insert("requires_openai_auth", item);
    Ok(())
}

fn set_codex_standalone_web_search(doc: &mut DocumentMut, id: &str, enabled: bool) -> Result<()> {
    let provider = doc
        .get_mut("model_providers")
        .and_then(Item::as_table_like_mut)
        .and_then(|providers| providers.get_mut(id))
        .and_then(Item::as_table_like_mut)
        .ok_or_else(invalid)?;
    if enabled {
        provider.insert(CODEX_STANDALONE_WEB_SEARCH, toml_edit::value(true));
        set_codex_feature_bool(doc, "standalone_web_search", true)?;
        if matches!(
            doc.get("web_search").and_then(Item::as_str),
            None | Some("disabled")
        ) {
            doc["web_search"] = toml_edit::value("live");
        }
    } else {
        provider.remove(CODEX_STANDALONE_WEB_SEARCH);
    }
    Ok(())
}

fn set_codex_model_catalog(
    doc: &mut DocumentMut,
    id: &str,
    gateway_url: &str,
    enabled: bool,
) -> Result<()> {
    let provider = doc
        .get_mut("model_providers")
        .and_then(Item::as_table_like_mut)
        .and_then(|providers| providers.get_mut(id))
        .and_then(Item::as_table_like_mut)
        .ok_or_else(invalid)?;
    if enabled {
        provider.insert(
            CODEX_MODEL_CATALOG_URL,
            toml_edit::value(format!("{gateway_url}/v1/models?format=codex")),
        );
        set_codex_feature_bool(doc, "api_key_model_discovery", true)?;
    } else {
        provider.remove(CODEX_MODEL_CATALOG_URL);
    }
    Ok(())
}

pub(crate) fn codex_standalone_web_search(
    original: Option<&[u8]>,
    enabled: bool,
) -> Result<Rendered> {
    let mut doc = codex(original)?;
    let id = codex_history::active(&doc)?.to_owned();
    if !codex_history::managed(&id) {
        return Err(invalid());
    }
    set_codex_standalone_web_search(&mut doc, &id, enabled)?;
    codex_history::refresh(&mut doc, &id)?;
    render_toml(original, doc.to_string())
}

pub(crate) fn codex_write_model_catalog(
    original: Option<&[u8]>,
    source: &Source,
    enabled: bool,
    managed_catalog_path: Option<&str>,
) -> Result<Rendered> {
    let mut doc = codex(original)?;
    let id = codex_history::active(&doc)?.to_owned();
    if !codex_history::managed(&id) {
        return Err(invalid());
    }
    set_codex_model_catalog(&mut doc, &id, &source.gateway_url, enabled)?;
    codex_history::refresh(&mut doc, &id)?;
    sync_codex_top_level_model_catalog(&mut doc, managed_catalog_path)?;
    render_toml(original, doc.to_string())
}

pub(crate) fn official_login_mode(
    original: Option<&[u8]>,
    enabled: bool,
    managed_catalog_path: Option<&str>,
) -> Result<Rendered> {
    let mut doc = codex(original)?;
    let id = codex_history::active(&doc)?.to_owned();
    set_official_login(&mut doc, &id, enabled)?;
    codex_history::refresh(&mut doc, &id)?;
    sync_codex_top_level_model_catalog(&mut doc, managed_catalog_path)?;
    render_toml(original, doc.to_string())
}

pub(crate) fn switch_codex(
    original: Option<&[u8]>,
    source: &Source,
    id: &str,
    delete: bool,
    preserve_official_login: bool,
    standalone_web_search: Option<bool>,
    write_model_catalog: Option<bool>,
    managed_catalog_path: Option<&str>,
) -> Result<Rendered> {
    let rows = providers(Tool::Codex, original)?;
    let row = rows.iter().find(|p| p.id == id).ok_or_else(invalid)?;
    let mut doc = codex(original)?;
    if delete {
        if id == codex_history::CODEX_DEFAULT_PROVIDER_ID || row.active {
            return Err(Error::new(ErrorCode::Busy));
        }
        doc.get_mut("model_providers")
            .and_then(Item::as_table_like_mut)
            .ok_or_else(invalid)?
            .remove(id);
    } else {
        set_official_login(&mut doc, id, preserve_official_login)?;
        if codex_history::managed(id) {
            if let Some(enabled) = standalone_web_search {
                set_codex_standalone_web_search(&mut doc, id, enabled)?;
            }
            if let Some(enabled) = write_model_catalog {
                set_codex_model_catalog(&mut doc, id, &source.gateway_url, enabled)?;
            }
        }
        let unify = codex_history::enabled(&doc);
        codex_history::select(&mut doc, id, unify)?;
        sync_codex_top_level_model_catalog(&mut doc, managed_catalog_path)?;
    }
    render_toml(original, doc.to_string())
}

pub(crate) fn codex_unified_history(
    original: Option<&[u8]>,
    enabled: bool,
    managed_catalog_path: Option<&str>,
) -> Result<Rendered> {
    let mut doc = codex(original)?;
    codex_history::set(&mut doc, enabled)?;
    sync_codex_top_level_model_catalog(&mut doc, managed_catalog_path)?;
    render_toml(original, doc.to_string())
}

fn secret_json(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(k, v)| secret_key(k) || secret_json(v)),
        Value::Array(values) => values.iter().any(secret_json),
        _ => false,
    }
}
fn diff_json(a: Option<&Value>, b: Option<&Value>, path: &[String], changes: &mut Vec<Change>) {
    if a == b {
        return;
    }
    let empty = serde_json::Map::new();
    if (a.is_none() || a.is_some_and(Value::is_object))
        && (b.is_none() || b.is_some_and(Value::is_object))
    {
        let a = a.and_then(Value::as_object).unwrap_or(&empty);
        let b = b.and_then(Value::as_object).unwrap_or(&empty);
        let keys: std::collections::BTreeSet<_> = a.keys().chain(b.keys()).collect();
        for key in keys {
            let mut child = path.to_vec();
            child.push(key.clone());
            diff_json(a.get(key), b.get(key), &child, changes);
        }
        return;
    }
    if (a.is_none() || a.is_some_and(Value::is_array))
        && (b.is_none() || b.is_some_and(Value::is_array))
    {
        let a = a
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let b = b
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for index in 0..a.len().max(b.len()) {
            let mut child = path.to_vec();
            child.push(index.to_string());
            diff_json(a.get(index), b.get(index), &child, changes);
        }
        return;
    }
    let secret = path.iter().any(|k| secret_key(k))
        || a.is_some_and(secret_json)
        || b.is_some_and(secret_json);
    let label = |v: Option<&Value>| {
        v.map(|v| {
            if secret {
                "set".into()
            } else {
                v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string())
            }
        })
    };
    changes.push(Change {
        field: path.join("."),
        before: label(a),
        after: label(b),
        secret,
    });
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn browser_official_login(original: Option<&[u8]>) -> Result<Option<bool>> {
    let doc = codex(original)?;
    let active = codex_history::active(&doc)?;
    Ok(active_codex_provider_table(&doc, active).filter(|_| codex_history::managed(active)).map(provider_uses_official_login))
}

pub(crate) fn codex_provider_id(source: &Source) -> String {
    format!("{PRIMEROUTER_CODEX_PROVIDER_PREFIX}{}", source.key_id)
}

pub(crate) fn connect(
    source: &Source,
    tool: Tool,
    original: Option<&[u8]>,
    preserve_official_login: bool,
    standalone_web_search: Option<bool>,
    write_model_catalog: Option<bool>,
    managed_catalog_path: Option<&str>,
) -> Result<Rendered> {
    let write_catalog = write_model_catalog.unwrap_or(true);
    if tool == Tool::Codex {
        let mut doc = codex(original)?;
        let id = codex_provider_id(source);
        let refresh_alias = codex_history::active(&doc)? == id;
        if doc.get("model_providers").is_none() {
            let mut table = Table::new();
            table.set_implicit(true);
            doc["model_providers"] = Item::Table(table);
        }
        let providers = doc
            .get_mut("model_providers")
            .and_then(Item::as_table_like_mut)
            .ok_or_else(invalid)?;
        if providers.get(&id).is_none() {
            providers.insert(&id, Item::Table(Table::new()));
        }
        let provider = providers
            .get_mut(&id)
            .and_then(Item::as_table_like_mut)
            .ok_or_else(invalid)?;
        for (key, value) in [
            ("name", toml_edit::value(&source.label)),
            (
                "base_url",
                toml_edit::value(format!("{}/v1", source.gateway_url)),
            ),
            ("wire_api", toml_edit::value("responses")),
            ("supports_websockets", toml_edit::value(true)),
            (
                "experimental_bearer_token",
                toml_edit::value(&source.credential),
            ),
        ] {
            provider.insert(key, value);
        }
        set_official_login(&mut doc, &id, preserve_official_login)?;
        set_codex_standalone_web_search(&mut doc, &id, standalone_web_search.unwrap_or(true))?;
        set_codex_model_catalog(&mut doc, &id, &source.gateway_url, write_catalog)?;
        if refresh_alias && codex_history::enabled(&doc) {
            codex_history::select(&mut doc, &id, true)?;
        }
        sync_codex_top_level_model_catalog(&mut doc, managed_catalog_path)?;
        return render_toml(original, doc.to_string());
    }
    let before = json_document(tool, original)?;
    let mut doc = before.clone();
    let root = doc.as_object_mut().ok_or_else(invalid)?;
    if tool == Tool::Claude {
        let env = root
            .entry("env")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(invalid)?;
        env.insert("ANTHROPIC_BASE_URL".into(), json!(source.gateway_url));
        env.insert("ANTHROPIC_AUTH_TOKEN".into(), json!(source.credential));
        env.remove("ANTHROPIC_API_KEY");
        if write_catalog {
            root.insert("modelPicker".into(), claude_model_picker(source)?);
        } else {
            root.remove("modelPicker");
        }
    } else {
        return Err(invalid());
    }
    render_json(tool, original, doc)
}

