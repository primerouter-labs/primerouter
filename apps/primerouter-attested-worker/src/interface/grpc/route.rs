use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::upstream_route::{AttestedWorkerUpstreamRoute, AttestedWorkerUpstreamRouteMode};
use primerouter_proto::attested_worker as pb;

pub(crate) fn attested_worker_upstream_route_from_grpc(
    mode: i32,
    selected_partner_owner_user_id: impl Into<String>,
    selected_partner_instance_id: impl Into<String>,
) -> AttestedWorkerResult<AttestedWorkerUpstreamRoute> {
    let mode = attested_worker_upstream_route_mode_from_grpc(mode)?;
    AttestedWorkerUpstreamRoute::new(
        mode,
        selected_partner_owner_user_id,
        selected_partner_instance_id,
    )
}

fn attested_worker_upstream_route_mode_from_grpc(
    value: i32,
) -> AttestedWorkerResult<AttestedWorkerUpstreamRouteMode> {
    match pb::AttestedWorkerUpstreamRouteMode::try_from(value) {
        Ok(pb::AttestedWorkerUpstreamRouteMode::AttestedWorker) => {
            Ok(AttestedWorkerUpstreamRouteMode::AttestedWorker)
        }
        Ok(pb::AttestedWorkerUpstreamRouteMode::Partner) => {
            Ok(AttestedWorkerUpstreamRouteMode::Partner)
        }
        Ok(pb::AttestedWorkerUpstreamRouteMode::Unspecified) => {
            Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::UpstreamRouteModeMissing,
                "decode upstream route",
                "worker upstream route mode is required",
            ))
        }
        Err(_) => Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::UpstreamRouteModeUnsupported,
            "decode upstream route",
            "worker upstream route mode is not recognized",
        )),
    }
}
