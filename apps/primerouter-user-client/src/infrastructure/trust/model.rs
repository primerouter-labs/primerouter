use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeeRegistryResponse {
    pub(crate) available: bool,
    pub(crate) registry_json: Option<String>,
    pub(crate) release_sequence: Option<u64>,
    pub(crate) bundle_sha256: Option<String>,
    pub(crate) signing_key_id: Option<String>,
    pub(crate) published_at: Option<String>,
}
