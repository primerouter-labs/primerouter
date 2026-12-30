use crate::account::ClientProduct;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fmt;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Locale {
    Zh,
    #[default]
    En,
    Ru,
}

impl Locale {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Zh => "zh",
            Self::En => "en",
            Self::Ru => "ru",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "zh" => Some(Self::Zh),
            "en" => Some(Self::En),
            "ru" => Some(Self::Ru),
            _ => None,
        }
    }

    pub fn from_lang_tag(raw: &str) -> Self {
        let lower = raw.trim().to_ascii_lowercase();
        if lower.starts_with("zh") {
            Self::Zh
        } else if lower.starts_with("ru") {
            Self::Ru
        } else {
            Self::En
        }
    }
}

impl fmt::Display for Locale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ClientNoticeContentFormat {
    PlainText,
}

impl ClientNoticeContentFormat {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PlainText => "PLAIN_TEXT",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "PLAIN_TEXT" => Some(Self::PlainText),
            _ => None,
        }
    }
}

impl fmt::Display for ClientNoticeContentFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientContentDocument {
    pub schema_version: u32,
    pub links: Vec<ClientContentLink>,
    pub announcements: Vec<ClientAnnouncementRef>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientContentLink {
    pub id: String,
    pub labels: BTreeMap<String, String>,
    pub url: String,
    pub products: Vec<ClientProduct>,
    pub enabled: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientAnnouncementRef {
    pub id: String,
    pub products: Vec<ClientProduct>,
    pub enabled: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientContentEnvelope {
    pub revision: u64,
    pub payload_json: String,
    pub payload_sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientNotice {
    pub id: String,
    pub title: String,
    pub content: String,
    pub locale: String,
    pub content_format: String,
    pub updated_at: String,
    pub starts_at: Option<String>,
    pub ends_at: Option<String>,
}

impl ClientNotice {
    pub fn parsed_locale(&self) -> Option<Locale> {
        Locale::parse(&self.locale)
    }

    pub fn parsed_content_format(&self) -> Option<ClientNoticeContentFormat> {
        ClientNoticeContentFormat::parse(&self.content_format)
    }
}

impl Default for ClientContentDocument {
    fn default() -> Self {
        Self {
            schema_version: 1,
            links: vec![],
            announcements: vec![],
        }
    }
}
impl ClientContentDocument {
    pub fn validate(&self) -> Result<(), &'static str> {
        let scope = |products: &[ClientProduct]| {
            !products.is_empty()
                && products.len() <= 2
                && products.iter().collect::<HashSet<_>>().len() == products.len()
        };
        if self.schema_version != 1 || self.links.len() > 12 || self.announcements.len() > 12 {
            return Err("unsupported content document");
        }
        let mut ids = HashSet::new();
        for link in &self.links {
            if link.id.is_empty()
                || link.id.len() > 64
                || !link
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                || !ids.insert(&link.id)
                || !scope(&link.products)
                || link.labels.is_empty()
                || link.labels.iter().any(|(locale, text)| {
                    Locale::parse(locale).is_none()
                        || text.trim().is_empty()
                        || text.chars().count() > 80
                })
            {
                return Err("invalid content link");
            }
            if !link.url.starts_with("https://")
                || link.url.len() > 2048
                || link.url.chars().any(char::is_control)
            {
                return Err("invalid content URL");
            }
        }
        ids.clear();
        for notice in &self.announcements {
            if notice.id.is_empty()
                || notice.id.len() > 64
                || !scope(&notice.products)
                || !ids.insert(&notice.id)
            {
                return Err("invalid announcement reference");
            }
        }
        Ok(())
    }
    pub fn for_product(&self, product: ClientProduct) -> Self {
        Self {
            schema_version: self.schema_version,
            links: self
                .links
                .iter()
                .filter(|l| l.enabled && l.products.contains(&product))
                .cloned()
                .collect(),
            announcements: self
                .announcements
                .iter()
                .filter(|l| l.enabled && l.products.contains(&product))
                .cloned()
                .collect(),
        }
    }
}
