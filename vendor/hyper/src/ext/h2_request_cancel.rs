use futures_channel::oneshot;
use std::sync::{Arc, Mutex};

/// Opt-in cancellation of an HTTP/2 request body, including after response headers.
///
/// Insert a clone in the request extensions and retain a handle for the RPC.
/// Cancellation resets only this stream, even while its sender has no capacity.
#[derive(Clone, Debug)]
pub struct H2RequestCancel {
    state: Arc<State>,
}

#[derive(Debug)]
struct State {
    sender: Mutex<Option<oneshot::Sender<()>>>,
    receiver: Mutex<Option<oneshot::Receiver<()>>>,
}

impl H2RequestCancel {
    /// Create a cancellation handle for one request.
    pub fn new() -> Self {
        let (sender, receiver) = oneshot::channel();
        Self {
            state: Arc::new(State {
                sender: Mutex::new(Some(sender)),
                receiver: Mutex::new(Some(receiver)),
            }),
        }
    }

    /// Reset a still-running HTTP/2 body sender without closing the connection.
    ///
    /// CONNECT and completed body pipes do not use this signal. Cancel or drop
    /// the response separately when its receive side is no longer needed.
    pub fn cancel(&self) {
        if let Some(sender) = self
            .state
            .sender
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = sender.send(());
        }
    }

    pub(crate) fn take_receiver(&self) -> Option<oneshot::Receiver<()>> {
        self.state
            .receiver
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }
}

impl Default for H2RequestCancel {
    fn default() -> Self {
        Self::new()
    }
}
