use super::read_yaml;
use crate::domain::mihomo::Node;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Component, Path};

pub(super) fn apply_names(
    source: &Path,
    document: &Value,
    definitions: &BTreeMap<String, Value>,
    nodes: &mut BTreeMap<String, Node>,
) {
    if source.file_name().and_then(|name| name.to_str()) != Some("clash-verge.yaml") {
        return;
    }
    let Some(root) = source.parent() else {
        return;
    };
    let Ok(index) = read_yaml(&root.join("profiles.yaml")) else {
        return;
    };
    let Some(current) = index["current"].as_str() else {
        return;
    };
    let Some(profile) = index["items"].as_array().and_then(|items| {
        items
            .iter()
            .find(|item| item["uid"].as_str() == Some(current))
    }) else {
        return;
    };
    if !matches!(profile["type"].as_str(), Some("local" | "remote")) {
        return;
    }
    let Some(name) = profile["name"]
        .as_str()
        .filter(|name| !name.trim().is_empty())
    else {
        return;
    };
    let Some(file) = profile["file"].as_str().filter(|file| !file.is_empty()) else {
        return;
    };
    if !Path::new(file)
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        return;
    }
    let Ok(profiles_root) = root.join("profiles").canonicalize() else {
        return;
    };
    let Ok(profile_path) = profiles_root.join(file).canonicalize() else {
        return;
    };
    if !profile_path.starts_with(&profiles_root) {
        return;
    }
    let Ok(original) = read_yaml(&profile_path) else {
        return;
    };
    for node in nodes.values_mut() {
        // Attribution is display-only; provider keys still select the actual route.
        let matched = match node.provider.as_deref() {
            Some(provider) => original["proxy-providers"]
                .get(provider)
                .is_some_and(|value| {
                    value.is_object() && document["proxy-providers"].get(provider) == Some(value)
                }),
            None => definitions.get(&node.id).is_some_and(|definition| {
                original["proxies"]
                    .as_array()
                    .is_some_and(|items| items.contains(definition))
            }),
        };
        if matched {
            node.source_name = Some(name.to_owned());
        }
    }
}
