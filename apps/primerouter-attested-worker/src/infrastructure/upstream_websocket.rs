use crate::domain::error::{AttestedWorkerApiStatus, AttestedWorkerError};
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, frame::coding::CloseCode};

/// A received service-restart Close is an upstream fact, not an egress failure.
pub(crate) fn service_restart(frame: Option<&CloseFrame>) -> Option<AttestedWorkerError> {
    let frame = frame.filter(|frame| frame.code == CloseCode::Restart)?;
    Some(AttestedWorkerError::UpstreamEvent {
        upstream_status_code: None,
        provider: "upstream websocket".into(),
        failure: AttestedWorkerApiStatus::UpstreamWebSocketServiceRestarted,
        reason: format!(
            "upstream websocket close: code={} reason={:?}",
            u16::from(frame.code),
            frame.reason.as_ref()
        ),
        details: None,
    })
}
