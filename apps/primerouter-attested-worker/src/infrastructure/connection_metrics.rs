use primerouter_trust::UsageReceiptLatencyMetrics;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
pub(crate) struct ConnectionMetrics {
    started_at_unix_millis: Option<u64>,
    sample: Arc<Mutex<UsageReceiptLatencyMetrics>>,
    attachment: Arc<
        Mutex<
            Option<
                tokio::sync::watch::Receiver<
                    primerouter_transport::grpc::resumable::AttachmentState,
                >,
            >,
        >,
    >,
}

impl ConnectionMetrics {
    pub(crate) fn new(host: &str, port: u16, proxy_id: Option<&str>) -> Self {
        Self {
            started_at_unix_millis: unix_millis(),
            attachment: Arc::new(Mutex::new(None)),
            sample: Arc::new(Mutex::new(UsageReceiptLatencyMetrics {
                target_host: Some(host.to_owned()),
                target_port: Some(port),
                proxy_id: proxy_id.map(str::to_owned),
                ..Default::default()
            })),
        }
    }

    pub(crate) fn bind_attachment(
        &self,
        attachment: tokio::sync::watch::Receiver<
            primerouter_transport::grpc::resumable::AttachmentState,
        >,
    ) {
        *self.attachment.lock().unwrap_or_else(|p| p.into_inner()) = Some(attachment);
    }

    pub(crate) fn attachment(
        &self,
    ) -> Option<tokio::sync::watch::Receiver<primerouter_transport::grpc::resumable::AttachmentState>>
    {
        self.attachment
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub(crate) fn proxy_connected(&self, millis: u64) {
        self.sample
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .proxy_connect_millis = Some(millis);
    }

    pub(crate) fn partner_session(&self, connection_id: &str, generation: u64) {
        let mut sample = self.sample.lock().unwrap_or_else(|p| p.into_inner());
        sample.partner_connection_id = Some(connection_id.to_owned());
        sample.partner_generation = Some(generation);
    }

    pub(crate) fn tunnel_pong(&self, sent_at: Instant) {
        let mut sample = self.sample.lock().unwrap_or_else(|p| p.into_inner());
        if sample.partner_tunnel_rtt_millis.is_none() {
            sample.partner_tunnel_rtt_millis =
                Some(sent_at.elapsed().as_millis().min(u64::MAX as u128) as u64);
        }
    }

    pub(crate) fn finish_tls(&self, elapsed: Option<u64>) -> UsageReceiptLatencyMetrics {
        let mut sample = self
            .sample
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        sample.upstream_connect_millis = elapsed;
        sample.connect_measured_at_unix_millis = self
            .started_at_unix_millis
            .zip(elapsed)
            .and_then(|(start, millis)| start.checked_add(millis));
        sample
    }
}

fn unix_millis() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis()
        .try_into()
        .ok()
}
