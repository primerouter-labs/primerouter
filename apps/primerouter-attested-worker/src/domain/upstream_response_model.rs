use serde::Deserialize;
#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResponseModelObservation {
    pub(crate) model: Option<String>,
    pub(crate) model_terminal: bool,
}
