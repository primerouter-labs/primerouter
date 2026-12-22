//! Standard tracing stderr writer, with write failures included in telemetry health.
use std::{
    io::{self, Write},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use tracing_subscriber::fmt::MakeWriter;

#[derive(Clone, Debug, Default)]
pub(super) struct LocalLog {
    failed: Arc<AtomicU64>,
}

pub(super) struct LocalWriter {
    stderr: io::Stderr,
    failed: Arc<AtomicU64>,
}

impl<'a> MakeWriter<'a> for LocalLog {
    type Writer = LocalWriter;

    fn make_writer(&'a self) -> Self::Writer {
        LocalWriter {
            stderr: io::stderr(),
            failed: self.failed.clone(),
        }
    }
}

impl Write for LocalWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let result = self.stderr.write(bytes);
        if result.is_err() {
            self.failed.fetch_add(1, Ordering::Relaxed);
        }
        result
    }

    fn flush(&mut self) -> io::Result<()> {
        let result = self.stderr.flush();
        if result.is_err() {
            self.failed.fetch_add(1, Ordering::Relaxed);
        }
        result
    }
}

impl LocalLog {
    pub(super) fn failed(&self) -> u64 {
        self.failed.load(Ordering::Relaxed)
    }
}
