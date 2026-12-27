use crate::domain::error::PartnerClientResult;
use crate::domain::partner_context::PartnerClientContext;
use crate::domain::tee_trust::{
    PartnerTrustReleaseHistoryPage, PartnerTrustReleaseHistoryQuery, TeeRegistryDocument,
};
use crate::infrastructure::relay::{decode_api_response, get_json_from_relay};
use crate::infrastructure::trust::model::TeeRegistryResponse;
use crate::ports::tee_trust::PartnerTeeRegistryReader;

pub(crate) struct HttpPartnerTeeRegistryReader;

impl PartnerTeeRegistryReader for HttpPartnerTeeRegistryReader {
    fn load_registry(
        &self,
        config: &PartnerClientContext,
    ) -> PartnerClientResult<TeeRegistryDocument> {
        let url = format!(
            "{}/tee/registry",
            config.relay_service_url.trim_end_matches('/')
        );
        let response = get_json_from_relay(config, &url)?;
        let registry: TeeRegistryResponse = decode_api_response(&response, "TEE registry")?;
        Ok(TeeRegistryDocument {
            available: registry.available,
            registry_json: registry.registry_json,
            published_at: registry.published_at,
        })
    }

    fn load_release_history_page(
        &self,
        config: &PartnerClientContext,
        query: &PartnerTrustReleaseHistoryQuery,
    ) -> PartnerClientResult<PartnerTrustReleaseHistoryPage> {
        let mut params = url::form_urlencoded::Serializer::new(String::new());
        params.append_pair("kind", query.normalized_kind().as_wire_name());
        if let Some(status) = query.normalized_status() {
            params.append_pair("status", status.as_wire_name());
        }
        params.append_pair("pageNo", &query.normalized_page_no().to_string());
        params.append_pair("pageSize", &query.normalized_page_size().to_string());
        let url = format!(
            "{}/tee/release-history/page?{}",
            config.relay_service_url.trim_end_matches('/'),
            params.finish()
        );
        let response = get_json_from_relay(config, &url)?;
        decode_api_response(&response, "TEE trust release history")
    }
}
