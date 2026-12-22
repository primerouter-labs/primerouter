use std::sync::OnceLock;
use tokio::sync::watch;

fn signal() -> &'static watch::Sender<()> {
    static SIGNAL: OnceLock<watch::Sender<()>> = OnceLock::new();
    SIGNAL.get_or_init(|| watch::channel(()).0)
}

pub(crate) fn notify_activated() {
    signal().send_replace(());
}

pub(crate) fn subscribe() -> watch::Receiver<()> {
    signal().subscribe()
}
