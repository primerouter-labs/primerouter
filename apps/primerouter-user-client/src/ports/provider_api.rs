use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::{UserClientError, UserClientResult};
use crate::domain::provider_api::RelayCompletionFrame;
use std::sync::Arc;
use std::time::Duration;

pub(crate) trait CompletionCancellation: Send + Sync {
    fn cancellation_error(&self) -> Option<UserClientError>;
    fn is_cancelled(&self) -> bool {
        self.cancellation_error().is_some()
    }
}

pub(crate) struct RelayCompletionStream {
    inner: Box<dyn CompletionRelayStream + Send>,
}

impl RelayCompletionStream {
    pub(crate) fn new(inner: Box<dyn CompletionRelayStream + Send>) -> Self {
        Self { inner }
    }

    pub(crate) fn send_frame(&self, frame: RelayCompletionFrame) -> UserClientResult<()> {
        self.inner.send_frame(frame)
    }

    pub(crate) fn close(&self) -> UserClientResult<()> {
        self.inner.close()
    }

    pub(crate) fn cancel(&self) {
        self.inner.cancel();
    }
    pub(crate) fn is_recovering(&self) -> bool {
        self.inner.is_recovering()
    }

    pub(crate) fn recv_frame_or_timeout(
        &self,
        wait_timeout: Duration,
    ) -> UserClientResult<RelayCompletionFrameRead> {
        self.inner.recv_frame_or_timeout(wait_timeout)
    }
}

pub(crate) enum RelayCompletionFrameRead {
    Frame(RelayCompletionFrame),
    Timeout,
    Closed,
}

pub(crate) trait CompletionRelayStream {
    fn send_frame(&self, frame: RelayCompletionFrame) -> UserClientResult<()>;

    fn close(&self) -> UserClientResult<()>;
    fn cancel(&self);
    fn is_recovering(&self) -> bool;

    fn recv_frame_or_timeout(
        &self,
        wait_timeout: Duration,
    ) -> UserClientResult<RelayCompletionFrameRead>;
}

pub(crate) trait ProviderApiRelay {
    fn open_completion_stream(
        &self,
        config: &ClientServiceConfig,
        start_frame: RelayCompletionFrame,
        cancellation: Option<Arc<dyn CompletionCancellation>>,
    ) -> UserClientResult<(RelayCompletionStream, Vec<RelayCompletionFrame>)>;
}
