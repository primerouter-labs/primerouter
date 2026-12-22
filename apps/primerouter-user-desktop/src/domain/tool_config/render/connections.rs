use super::*;
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Connections {
    entries: Vec<Connection>,
}

#[derive(Serialize, Deserialize)]
struct Connection {
    id: String,
    name: String,
    value: Value,
}

impl Connections {
    pub(crate) fn read(bytes: Option<&[u8]>) -> Result<Self> {
        bytes
            .map(serde_json::from_slice)
            .transpose()
            .map_err(|error| Error::new(ErrorCode::InvalidConfig).with_source(error))
            .map(Option::unwrap_or_default)
    }

    pub(crate) fn active_write_model_catalog(
        &self,
        tool: Tool,
        original: Option<&[u8]>,
    ) -> Result<Option<bool>> {
        if tool != Tool::Claude {
            return Ok(None);
        }
        let doc = json_document(tool, original)?;
        let current = fragment(tool, &doc);
        if empty(tool, &current) {
            return Ok(None);
        }
        let current_identity = identity(tool, &current);
        let active = self
            .entries
            .iter()
            .rev()
            .find(|entry| identity(tool, &entry.value) == current_identity);
        if active.is_none_or(|entry| !entry.id.starts_with("connection-primerouter-")) {
            return Ok(None);
        }
        let enabled = doc
            .pointer("/modelPicker/options")
            .and_then(Value::as_array)
            .is_some_and(|options| !options.is_empty());
        Ok(Some(enabled))
    }

    pub(crate) fn providers(&self, tool: Tool, original: Option<&[u8]>) -> Result<Vec<Provider>> {
        let current = fragment(tool, &json_document(tool, original)?);
        let current_identity = identity(tool, &current);
        let active_id = self
            .entries
            .iter()
            .rev()
            .find(|entry| identity(tool, &entry.value) == current_identity)
            .map(|entry| entry.id.as_str());
        let mut rows = super::providers(tool, original)?;
        if active_id.is_some() && tool == Tool::Claude {
            rows.clear();
        }
        if tool == Tool::Claude && !empty(tool, &current) {
            let mut official = super::providers(tool, None)?;
            for row in &mut official {
                row.active = false;
            }
            rows.extend(official);
        }
        for entry in &self.entries {
            let active = active_id == Some(entry.id.as_str());
            let mut row = super::providers(
                tool,
                Some(
                    &serde_json::to_vec(if active { &current } else { &entry.value })
                        .map_err(|error| Error::new(ErrorCode::InvalidConfig).with_source(error))?,
                ),
            )?
            .into_iter()
            .next()
            .ok_or_else(invalid)?;
            row.id = entry.id.clone();
            row.name = entry.name.clone();
            row.active = active;
            row.saved = true;
            rows.push(row);
        }
        Ok(rows)
    }

    pub(crate) fn add(
        mut self,
        tool: Tool,
        original: Option<&[u8]>,
        source: &Source,
        write_model_catalog: Option<bool>,
    ) -> Result<Rendered> {
        let current = fragment(tool, &json_document(tool, original)?);
        let generated = super::connect(source, tool, None, false, None, write_model_catalog, None)?;
        let value = fragment(tool, &json_document(tool, Some(&generated.bytes))?);
        if !empty(tool, &current)
            && identity(tool, &current) != identity(tool, &value)
            && !self
                .entries
                .iter()
                .any(|entry| identity(tool, &entry.value) == identity(tool, &current))
        {
            let name = super::providers(tool, original)?
                .into_iter()
                .next()
                .ok_or_else(invalid)?
                .name;
            self.entries.push(Connection {
                id: format!("connection-{}", fresh_id()),
                name,
                value: current,
            });
        }
        let id = format!("connection-primerouter-{}", source.key_id);
        let entry = Connection {
            id: id.clone(),
            name: source.label.clone(),
            value,
        };
        if let Some(index) = self.entries.iter().position(|item| item.id == id) {
            self.entries[index] = entry;
        } else {
            self.entries.push(entry);
        }
        self.render()
    }

    pub(crate) fn delete(
        mut self,
        tool: Tool,
        original: Option<&[u8]>,
        id: &str,
    ) -> Result<Rendered> {
        let current = identity(tool, &fragment(tool, &json_document(tool, original)?));
        let index = self
            .entries
            .iter()
            .position(|entry| entry.id == id)
            .ok_or_else(invalid)?;
        if identity(tool, &self.entries[index].value) == current {
            return Err(Error::new(ErrorCode::InvalidConfig));
        }
        self.entries.remove(index);
        self.render()
    }

    pub(crate) fn capture_current(&mut self, tool: Tool, original: Option<&[u8]>) -> Result<()> {
        let current = fragment(tool, &json_document(tool, original)?);
        if empty(tool, &current) {
            return Ok(());
        }
        if let Some(entry) = self
            .entries
            .iter_mut()
            .rev()
            .find(|entry| identity(tool, &entry.value) == identity(tool, &current))
        {
            entry.value = current;
        } else {
            let name = super::providers(tool, original)?
                .into_iter()
                .next()
                .ok_or_else(invalid)?
                .name;
            self.entries.push(Connection {
                id: format!("connection-{}", fresh_id()),
                name,
                value: current,
            });
        }
        Ok(())
    }

    pub(crate) fn switch(&self, tool: Tool, original: Option<&[u8]>, id: &str) -> Result<Rendered> {
        let entry = self
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .ok_or_else(invalid)?;
        let mut document = json_document(tool, original)?;
        let root = document.as_object_mut().ok_or_else(invalid)?;
        match tool {
            Tool::Claude => {
                let env = root
                    .entry("env")
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .ok_or_else(invalid)?;
                for key in [
                    "ANTHROPIC_BASE_URL",
                    "ANTHROPIC_AUTH_TOKEN",
                    "ANTHROPIC_API_KEY",
                ] {
                    env.remove(key);
                }
                env.extend(entry.value["env"].as_object().ok_or_else(invalid)?.clone());
                if let Some(picker) = entry.value.get("modelPicker") {
                    root.insert("modelPicker".into(), picker.clone());
                } else {
                    root.remove("modelPicker");
                }
            }
            Tool::Codex | Tool::ClaudeDesktop => return Err(Error::new(ErrorCode::InvalidConfig)),
        }
        render_json(tool, original, document)
    }

    pub(crate) fn render(self) -> Result<Rendered> {
        let names = self
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        Ok(Rendered {
            bytes: serde_json::to_vec_pretty(&self)
                .map_err(|error| Error::new(ErrorCode::InvalidConfig).with_source(error))?,
            changes: vec![Change {
                field: "connections".into(),
                before: None,
                after: Some(names),
                secret: false,
            }],
        })
    }
}

fn fragment(tool: Tool, document: &Value) -> Value {
    match tool {
        Tool::Claude => {
            let mut env = serde_json::Map::new();
            for key in [
                "ANTHROPIC_BASE_URL",
                "ANTHROPIC_AUTH_TOKEN",
                "ANTHROPIC_API_KEY",
            ] {
                if let Some(value) = document.get("env").and_then(|env| env.get(key)) {
                    env.insert(key.into(), value.clone());
                }
            }
            let mut out = serde_json::Map::new();
            out.insert("env".into(), Value::Object(env));
            if let Some(picker) = document.get("modelPicker") {
                out.insert("modelPicker".into(), picker.clone());
            }
            Value::Object(out)
        }
        Tool::Codex | Tool::ClaudeDesktop => Value::Null,
    }
}

fn empty(tool: Tool, value: &Value) -> bool {
    match tool {
        Tool::Claude => value["env"].as_object().is_none_or(|env| env.is_empty()),
        Tool::Codex | Tool::ClaudeDesktop => true,
    }
}

fn identity(tool: Tool, value: &Value) -> Value {
    match tool {
        Tool::Claude => value["env"].clone(),
        Tool::Codex | Tool::ClaudeDesktop => Value::Null,
    }
}
