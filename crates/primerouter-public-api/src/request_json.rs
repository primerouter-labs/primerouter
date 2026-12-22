//! Read public selectors without materializing opaque request content.
use primerouter_compat_contract::source::SourceText;
use serde::Deserialize;
use serde_json::{Value, value::RawValue};
use std::{borrow::Cow, collections::BTreeMap};

/// Standard JSON syntax with borrowed child values. Object keys are decoded so
/// escaped names and duplicate fields have the same last-key-wins semantics as Value.
pub struct RequestJson<'a> {
    raw: &'a RawValue,
    source: Option<&'a SourceText>,
    fields: Option<BTreeMap<String, &'a RawValue>>,
}

#[derive(Deserialize)]
#[serde(transparent)]
struct JsonString<'a> {
    #[serde(borrow)]
    value: Cow<'a, str>,
}

impl<'a> RequestJson<'a> {
    pub fn parse(text: &'a str) -> Result<Self, serde_json::Error> {
        // RawValue deliberately skips numeric/string materialization. A standard
        // streaming visitor first preserves Value's scalar/recursion errors,
        // without retaining a tree or owning unescaped request strings.
        serde_json::from_str::<JsonSyntax>(text)?;
        serde_json::from_str::<&RawValue>(text).map(Self::from_raw)
    }

    /// Index a source-backed document without joining its string ranges. A rope's skeleton
    /// supplies container locations only; scalar values are read from their actual source range.
    pub fn parse_source(source: &'a SourceText) -> Result<Self, serde_json::Error> {
        let mut value = Self::parse(source.skeleton())?;
        value.source = Some(source);
        Ok(value)
    }

    fn from_raw(raw: &'a RawValue) -> Self {
        let fields = raw.get().starts_with('{').then(|| {
            serde_json::from_str(raw.get()).expect("RawValue contains a valid JSON object")
        });
        Self {
            raw,
            source: None,
            fields,
        }
    }

    /// Object member names and source-backed values, with duplicate keys resolved as Value does.
    pub fn object_fields(&self) -> Option<BTreeMap<String, Self>> {
        self.fields.as_ref().map(|fields| {
            fields
                .iter()
                .map(|(key, raw)| (key.clone(), self.child(raw)))
                .collect()
        })
    }

    /// The first object field or array position this document has that `after` lacks.
    /// Scalar values are never read, so opaque strings remain in their original sources.
    pub fn first_removed_path(&self, after: &RequestJson<'_>) -> Option<String> {
        fn removed(
            before: &RequestJson<'_>,
            after: &RequestJson<'_>,
            path: String,
        ) -> Option<String> {
            if let (Some(before), Some(after)) = (before.object_fields(), after.object_fields()) {
                return before.iter().find_map(|(key, value)| {
                    let child_path = format!("{path}.{key}");
                    match after.get(key) {
                        Some(after) => removed(value, after, child_path),
                        None => Some(child_path),
                    }
                });
            }
            if let (Some(before), Some(after)) = (before.array(), after.array()) {
                return before.iter().enumerate().find_map(|(index, value)| {
                    let child_path = format!("{path}[{index}]");
                    match after.get(index) {
                        Some(after) => removed(value, after, child_path),
                        None => Some(child_path),
                    }
                });
            }
            None
        }
        removed(self, after, "$".to_string())
    }

    fn child(&self, raw: &'a RawValue) -> Self {
        let mut child = Self::from_raw(raw);
        child.source = self.source;
        child
    }

    /// Exact JSON for this value. A source-backed scalar materializes only its own range.
    pub fn raw_text(&self) -> Cow<'a, str> {
        let Some(source) = self.source else {
            return Cow::Borrowed(self.raw.get());
        };
        if source.rope().is_none() {
            return Cow::Borrowed(self.raw.get());
        }
        let range = self.source_range();
        let mut bytes = vec![0; range.len()];
        assert!(source.read(range.start, &mut bytes));
        Cow::Owned(String::from_utf8(bytes).expect("source JSON range is valid UTF-8"))
    }

    /// The exact JSON value's range, including string quotes, in the source passed to parse_source.
    pub fn source_range(&self) -> std::ops::Range<usize> {
        let source = self.source.expect("source_range requires parse_source");
        let start = self.raw.get().as_ptr() as usize - source.skeleton().as_ptr() as usize;
        let end = start + self.raw.get().len();
        match source.rope() {
            Some(rope) => rope.to_rope(start)..rope.to_rope(end),
            None => start..end,
        }
    }

    pub fn get(&self, key: &str) -> Option<Self> {
        self.fields.as_ref()?.get(key).map(|raw| self.child(raw))
    }

    pub fn pointer(&self, pointer: &str) -> Option<Self> {
        if pointer.is_empty() {
            return Some(self.child(self.raw));
        }
        let mut value = self.child(self.raw);
        for segment in pointer.strip_prefix('/')?.split('/') {
            let key = segment.replace("~1", "/").replace("~0", "~");
            value = if value.is_array() {
                // JSON Pointer rejects leading-zero array indices, as Value does.
                if key.starts_with('+') || (key.starts_with('0') && key.len() != 1) {
                    return None;
                }
                value.array()?.into_iter().nth(key.parse::<usize>().ok()?)?
            } else {
                value.get(&key)?
            };
        }
        Some(value)
    }

    pub fn array(&self) -> Option<Vec<Self>> {
        self.is_array().then(|| {
            serde_json::from_str::<Vec<&RawValue>>(self.raw.get())
                .expect("RawValue contains a valid JSON array")
                .into_iter()
                .map(|raw| self.child(raw))
                .collect()
        })
    }

    pub fn as_str(&self) -> Option<Cow<'a, str>> {
        self.raw
            .get()
            .starts_with('"')
            .then(|| match self.raw_text() {
                Cow::Borrowed(raw) => {
                    serde_json::from_str::<JsonString<'a>>(raw)
                        .expect("RawValue contains a valid JSON string")
                        .value
                }
                Cow::Owned(raw) => Cow::Owned(
                    serde_json::from_str::<String>(&raw)
                        .expect("source range contains a valid JSON string"),
                ),
            })
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self.raw.get() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }

    pub fn is_null(&self) -> bool {
        self.raw.get() == "null"
    }

    pub fn is_object(&self) -> bool {
        self.fields.is_some()
    }

    pub fn is_array(&self) -> bool {
        self.raw.get().starts_with('[')
    }

    /// Only a field whose value is itself an owned business fact needs this conversion.
    pub fn to_value(&self) -> Value {
        serde_json::from_str(&self.raw_text()).expect("source range contains valid JSON")
    }
}

struct JsonSyntax;

impl<'de> Deserialize<'de> for JsonSyntax {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(JsonSyntaxVisitor)
    }
}

struct JsonSyntaxVisitor;

impl<'de> serde::de::Visitor<'de> for JsonSyntaxVisitor {
    type Value = JsonSyntax;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<JsonSyntax, E> {
        Ok(JsonSyntax)
    }
    fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<JsonSyntax, E> {
        Ok(JsonSyntax)
    }
    fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<JsonSyntax, E> {
        Ok(JsonSyntax)
    }
    fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<JsonSyntax, E> {
        Ok(JsonSyntax)
    }
    fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<JsonSyntax, E> {
        Ok(JsonSyntax)
    }
    fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<JsonSyntax, E> {
        Ok(JsonSyntax)
    }
    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut items: A) -> Result<JsonSyntax, A::Error> {
        while items.next_element::<JsonSyntax>()?.is_some() {}
        Ok(JsonSyntax)
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(
        self,
        mut fields: A,
    ) -> Result<JsonSyntax, A::Error> {
        while fields.next_key::<JsonSyntax>()?.is_some() {
            fields.next_value::<JsonSyntax>()?;
        }
        Ok(JsonSyntax)
    }
}
