use super::{Error, ErrorCode, Result, invalid};
use toml_edit::{DocumentMut, Item, Table, TableLike};

pub(crate) const CODEX_DEFAULT_PROVIDER_ID: &str = "openai";
pub(crate) const SHARED_PROVIDER: &str = "primerouter-shared";
pub(super) const PROVIDER_PREFIX: &str = "primerouter-";

fn tables(doc: &DocumentMut) -> Option<&dyn TableLike> {
    doc.get("model_providers")?.as_table_like()
}

pub(super) fn managed(id: &str) -> bool {
    id.starts_with(PROVIDER_PREFIX) && id != SHARED_PROVIDER
}

pub(super) fn enabled(doc: &DocumentMut) -> bool {
    tables(doc).is_some_and(|providers| providers.contains_key(SHARED_PROVIDER))
}

pub(super) fn active(doc: &DocumentMut) -> Result<&str> {
    let id = doc
        .get("model_provider")
        .and_then(Item::as_str)
        .unwrap_or(CODEX_DEFAULT_PROVIDER_ID);
    if id != SHARED_PROVIDER {
        return Ok(id);
    }
    let providers = tables(doc).ok_or_else(invalid)?;
    let shared = providers.get(SHARED_PROVIDER).ok_or_else(invalid)?;
    let key = shared
        .get("experimental_bearer_token")
        .and_then(Item::as_str);
    if let Some(key) = key {
        return providers
            .iter()
            .find(|(id, item)| {
                managed(id)
                    && item.get("experimental_bearer_token").and_then(Item::as_str) == Some(key)
            })
            .map(|(id, _)| id)
            .ok_or_else(invalid);
    }
    if shared.get("name").and_then(Item::as_str) == Some("OpenAI")
        && shared.get("base_url").is_none()
        && shared.get("requires_openai_auth").and_then(Item::as_bool) == Some(true)
    {
        return Ok(CODEX_DEFAULT_PROVIDER_ID);
    }
    Err(Error::new(ErrorCode::OwnershipConflict))
}

fn table_for(doc: &DocumentMut, id: &str) -> Result<Table> {
    let mut result = Table::new();
    if id == CODEX_DEFAULT_PROVIDER_ID {
        result.insert("name", toml_edit::value("OpenAI"));
        result.insert("wire_api", toml_edit::value("responses"));
        result.insert("requires_openai_auth", toml_edit::value(true));
        result.insert("supports_websockets", toml_edit::value(true));
    } else {
        let provider = tables(doc)
            .and_then(|items| items.get(id))
            .and_then(Item::as_table_like)
            .ok_or_else(invalid)?;
        for (key, value) in provider.iter() {
            result.insert(key, value.clone());
        }
    }
    Ok(result)
}

pub(super) fn select(doc: &mut DocumentMut, id: &str, unify: bool) -> Result<()> {
    let selection = if unify && (id == CODEX_DEFAULT_PROVIDER_ID || managed(id)) {
        let table = table_for(doc, id)?;
        if doc.get("model_providers").is_none() {
            let mut providers = Table::new();
            providers.set_implicit(true);
            doc["model_providers"] = Item::Table(providers);
        }
        let mut item = Item::Table(table);
        if doc
            .get("model_providers")
            .and_then(Item::as_inline_table)
            .is_some()
        {
            item.make_value();
        }
        doc.get_mut("model_providers")
            .and_then(Item::as_table_like_mut)
            .ok_or_else(invalid)?
            .insert(SHARED_PROVIDER, item);
        SHARED_PROVIDER
    } else {
        id
    };
    let mut item = toml_edit::value(selection);
    if let (Some(old), Some(new)) = (
        doc.get("model_provider").and_then(Item::as_value),
        item.as_value_mut(),
    ) {
        *new.decor_mut() = old.decor().clone();
    }
    doc["model_provider"] = item;
    Ok(())
}

pub(super) fn set(doc: &mut DocumentMut, unify: bool) -> Result<()> {
    if enabled(doc) == unify {
        return Ok(());
    }
    let active_id = active(doc)?.to_owned();
    if unify && active_id != CODEX_DEFAULT_PROVIDER_ID && !managed(&active_id) {
        return Err(Error::new(ErrorCode::OwnershipConflict));
    }
    select(doc, &active_id, unify)?;
    if !unify
        && let Some(providers) = doc
            .get_mut("model_providers")
            .and_then(Item::as_table_like_mut)
    {
        providers.remove(SHARED_PROVIDER);
    }
    Ok(())
}

pub(super) fn refresh(doc: &mut DocumentMut, updated_id: &str) -> Result<()> {
    if doc.get("model_provider").and_then(Item::as_str) == Some(SHARED_PROVIDER)
        && active(doc)? == updated_id
    {
        select(doc, updated_id, true)?;
    }
    Ok(())
}

pub(crate) fn migration_sources(doc: &DocumentMut) -> Vec<String> {
    let mut sources = vec![CODEX_DEFAULT_PROVIDER_ID.to_string()];
    if let Some(providers) = tables(doc) {
        sources.extend(
            providers
                .iter()
                .filter(|(id, _)| managed(id))
                .map(|(id, _)| id.to_string()),
        );
    }
    sources
}
