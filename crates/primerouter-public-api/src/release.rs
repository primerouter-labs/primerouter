use crate::{MAX_PUBLIC_CONTRACT_BYTES, PublicProtocolContract};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicProtocolRelease {
    pub revision: u64,
    pub schema_version: u32,
    pub payload_json: String,
    pub payload_sha256: String,
}

pub fn verify_public_protocol_release(
    text: &str,
) -> Result<(PublicProtocolRelease, Arc<PublicProtocolContract>), String> {
    if text.len() > MAX_PUBLIC_CONTRACT_BYTES * 2 {
        return Err("public contract release exceeds size limit".into());
    }
    let release: PublicProtocolRelease =
        serde_json::from_str(text).map_err(|_| "invalid public contract release")?;
    if release.schema_version != 1 || release.revision == 0 {
        return Err("unsupported public contract release".into());
    }
    let contract = PublicProtocolContract::compile(&release.payload_json)?;
    if contract.hash() != release.payload_sha256 {
        return Err("public contract digest mismatch".into());
    }
    Ok((release, contract))
}
