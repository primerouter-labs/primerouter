use super::{StoredResponse, StoredResponseSessionBinding, StoredSessionState};
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::ports::response_store::ResponseHistoryPersistence;
use serde::ser::SerializeSeq;
use serde::{Deserialize, Serialize, Serializer};
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

pub(super) const JOURNAL_COMPACT_CHANGES: usize = 512;
pub(super) const JOURNAL_COMPACT_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Serialize)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub(super) enum Update {
    Response(#[serde(serialize_with = "serialize_response")] Arc<StoredResponse>),
    Session(StoredSessionState),
    Binding(StoredResponseSessionBinding),
}

#[derive(Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub(super) enum ReplayedUpdate {
    Response(StoredResponse),
    Session(StoredSessionState),
    Binding(StoredResponseSessionBinding),
}

fn serialize_response<S: Serializer>(
    record: &Arc<StoredResponse>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    record.as_ref().serialize(serializer)
}

fn serialize_records<S: Serializer>(
    records: &[Arc<StoredResponse>],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let mut sequence = serializer.serialize_seq(Some(records.len()))?;
    for record in records {
        sequence.serialize_element(record.as_ref())?;
    }
    sequence.end()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Snapshot {
    pub(super) revision: u64,
    #[serde(serialize_with = "serialize_records")]
    pub(super) records: Vec<Arc<StoredResponse>>,
    pub(super) session_states: Vec<StoredSessionState>,
    pub(super) response_sessions: Vec<StoredResponseSessionBinding>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Entry<T> {
    revision: u64,
    update: T,
}

#[derive(Debug)]
struct Pending {
    snapshot: Snapshot,
    updates: VecDeque<Entry<Update>>,
    journal_changes: usize,
    journal_bytes: u64,
    disabled: bool,
    repair_checkpoint: bool,
    compact_requested: bool,
    flush_requested: bool,
    shutting_down: bool,
}

impl Pending {
    fn has_any_pending_work(&self) -> bool {
        !self.updates.is_empty() || self.repair_checkpoint || self.compact_requested
    }

    fn has_work_to_flush(&self) -> bool {
        self.flush_requested && self.has_any_pending_work()
    }
}

#[derive(Debug)]
struct PersistenceInner {
    path: PathBuf,
    pending: Mutex<Pending>,
    wake: Condvar,
    io: Mutex<()>,
}

#[derive(Debug)]
pub(super) struct Persistence {
    inner: Arc<PersistenceInner>,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
}

impl Persistence {
    pub(super) fn new(
        path: PathBuf,
        snapshot: Snapshot,
        journal_changes: usize,
        journal_bytes: u64,
        compact_on_load: bool,
    ) -> Self {
        let compact_requested = compact_on_load
            || journal_changes >= JOURNAL_COMPACT_CHANGES
            || journal_bytes >= JOURNAL_COMPACT_BYTES;
        let inner = Arc::new(PersistenceInner {
            path,
            pending: Mutex::new(Pending {
                snapshot,
                updates: VecDeque::new(),
                journal_changes,
                journal_bytes,
                disabled: false,
                repair_checkpoint: false,
                compact_requested,
                flush_requested: compact_requested,
                shutting_down: false,
            }),
            wake: Condvar::new(),
            io: Mutex::new(()),
        });
        let worker_inner = Arc::clone(&inner);
        let worker = match thread::Builder::new()
            .name("responses-state-writer".to_string())
            .spawn(move || writer_loop(worker_inner))
        {
            Ok(handle) => Some(handle),
            Err(error) => {
                tracing::warn!(
                    %error,
                    "failed to spawn Responses background writer thread; falling back to synchronous flush"
                );
                None
            }
        };
        if worker.is_none() && compact_requested {
            if let Err(error) = inner.flush_step() {
                tracing::warn!(%error, "failed to compact Responses journal on load");
            }
        }
        Self {
            inner,
            worker: Mutex::new(worker),
        }
    }

    pub(super) fn queue(&self, update: Update, mut snapshot: Snapshot) {
        let mut pending = self
            .inner
            .pending
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if pending.disabled || pending.shutting_down {
            return;
        }
        snapshot.revision = pending.snapshot.revision + 1;
        pending.updates.push_back(Entry {
            revision: snapshot.revision,
            update,
        });
        pending.snapshot = snapshot;
    }

    pub(super) fn clear(&self) -> UserClientResult<()> {
        let _io = self
            .inner
            .io
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut pending = self
            .inner
            .pending
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let result = [
            self.inner.path.clone(),
            super::temp_snapshot_path(&self.inner.path),
            journal_path(&self.inner.path),
            journal_path(&self.inner.path).with_extension("journal.tmp"),
        ]
        .into_iter()
        .try_for_each(|path| match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        });
        if let Err(error) = result {
            // Keep a retryable Store and restore a complete checkpoint after a partial removal.
            if let Err(restore) = write_snapshot(&self.inner.path, &pending.snapshot) {
                tracing::warn!(error = %restore, "failed to restore Responses checkpoint after clear failed");
                pending.repair_checkpoint = true;
            }
            return Err(store_error(error));
        }
        pending.disabled = true;
        pending.updates.clear();
        pending.journal_changes = 0;
        pending.journal_bytes = 0;
        pending.repair_checkpoint = false;
        pending.compact_requested = false;
        pending.flush_requested = false;
        self.inner.wake.notify_all();
        Ok(())
    }
}

impl Drop for Persistence {
    fn drop(&mut self) {
        {
            let mut pending = self
                .inner
                .pending
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            pending.shutting_down = true;
            if !pending.disabled && pending.has_any_pending_work() {
                pending.flush_requested = true;
            }
            self.inner.wake.notify_all();
        }
        if let Some(worker) = self
            .worker
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
        {
            let _ = worker.join();
        }
    }
}

impl ResponseHistoryPersistence for Persistence {
    fn flush(&self) -> UserClientResult<()> {
        let has_worker = self
            .worker
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .is_some();
        if !has_worker {
            return self.inner.flush_all_sync();
        }
        let mut pending = self
            .inner
            .pending
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if pending.disabled || pending.shutting_down || !pending.has_any_pending_work() {
            return Ok(());
        }
        pending.flush_requested = true;
        self.inner.wake.notify_one();
        Ok(())
    }
}

fn writer_loop(inner: Arc<PersistenceInner>) {
    loop {
        {
            let mut pending = inner
                .pending
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            while !pending.disabled && !pending.shutting_down && !pending.has_work_to_flush() {
                pending = inner
                    .wake
                    .wait(pending)
                    .unwrap_or_else(|error| error.into_inner());
            }
            if pending.disabled {
                return;
            }
            if pending.shutting_down && !pending.has_any_pending_work() {
                return;
            }
        }
        if let Err(error) = inner.flush_step() {
            tracing::warn!(%error, "failed to persist Responses history");
            let mut pending = inner
                .pending
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            pending.flush_requested = false;
            if pending.shutting_down {
                return;
            }
        }
    }
}

enum FlushWork {
    None,
    Checkpoint(Snapshot),
    Append(VecDeque<Entry<Update>>),
}

impl PersistenceInner {
    fn flush_all_sync(&self) -> UserClientResult<()> {
        loop {
            self.flush_step()?;
            let pending = self
                .pending
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if pending.disabled || !pending.has_any_pending_work() {
                return Ok(());
            }
        }
    }

    fn flush_step(&self) -> UserClientResult<()> {
        let _io = self.io.lock().unwrap_or_else(|error| error.into_inner());
        let work = {
            let mut pending = self
                .pending
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if pending.disabled {
                pending.flush_requested = false;
                return Ok(());
            }
            if pending.repair_checkpoint || pending.compact_requested {
                pending.updates.clear();
                FlushWork::Checkpoint(pending.snapshot.clone())
            } else if !pending.updates.is_empty() {
                FlushWork::Append(std::mem::take(&mut pending.updates))
            } else {
                pending.flush_requested = false;
                FlushWork::None
            }
        };
        let path = journal_path(&self.path);
        match work {
            FlushWork::None => Ok(()),
            FlushWork::Checkpoint(snapshot) => {
                // The checkpoint revision makes a crash before journal truncation safe to replay.
                let result = write_snapshot(&self.path, &snapshot).and_then(|()| reset_journal(&path));
                let mut pending = self
                    .pending
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                if pending.disabled {
                    return Ok(());
                }
                match result {
                    Ok(()) => {
                        pending.repair_checkpoint = false;
                        pending.compact_requested = false;
                        pending.journal_changes = 0;
                        pending.journal_bytes = 0;
                        pending.flush_requested = pending.has_any_pending_work();
                        Ok(())
                    }
                    Err(error) => {
                        // The latest retained snapshot subsumes failed and newly queued mutations.
                        // A broken disk must not leave an ever-growing retry queue in memory.
                        pending.repair_checkpoint = true;
                        pending.updates.clear();
                        Err(store_error(error))
                    }
                }
            }
            FlushWork::Append(updates) => {
                let mut original_length = None;
                let result = (|| -> io::Result<u64> {
                    if let Some(parent) = path.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    let mut file = owner_file(&path, true)?;
                    original_length = Some(file.metadata()?.len());
                    let mut writer = BufWriter::new(&mut file);
                    for entry in &updates {
                        serde_json::to_writer(&mut writer, entry).map_err(io::Error::other)?;
                        writer.write_all(b"\n")?;
                    }
                    writer.flush()?;
                    drop(writer);
                    file.sync_all()?;
                    Ok(file.metadata()?.len())
                })();
                let mut pending = self
                    .pending
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                if pending.disabled {
                    return Ok(());
                }
                match result {
                    Ok(new_length) => {
                        pending.repair_checkpoint = false;
                        pending.journal_changes += updates.len();
                        pending.journal_bytes = new_length;
                        if pending.journal_changes >= JOURNAL_COMPACT_CHANGES
                            || pending.journal_bytes >= JOURNAL_COMPACT_BYTES
                        {
                            pending.compact_requested = true;
                        }
                        pending.flush_requested = pending.has_any_pending_work();
                        Ok(())
                    }
                    Err(error) => {
                        if let Some(length) = original_length {
                            let rollback = OpenOptions::new().write(true).open(&path).and_then(|file| {
                                file.set_len(length)?;
                                file.sync_all()
                            });
                            if let Err(rollback) = rollback {
                                tracing::warn!(
                                    error = %rollback,
                                    "failed to truncate an incomplete Responses journal"
                                );
                            }
                        }
                        pending.repair_checkpoint = true;
                        pending.updates.clear();
                        Err(store_error(error))
                    }
                }
            }
        }
    }
}

pub(super) fn journal_path(path: &Path) -> PathBuf {
    path.with_extension("journal")
}

pub(super) fn replay(
    path: &Path,
    revision: u64,
    mut apply: impl FnMut(ReplayedUpdate),
) -> io::Result<(u64, usize, u64)> {
    let path = journal_path(path);
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((revision, 0, 0)),
        Err(error) => return Err(error),
    };
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut revision = revision;
    let mut count = 0;
    let mut valid_length = 0_u64;
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if !line.ends_with(b"\n") {
            let file = OpenOptions::new().write(true).open(&path)?;
            file.set_len(valid_length)?;
            file.sync_all()?;
            break;
        }
        let entry: Entry<ReplayedUpdate> =
            serde_json::from_slice(&line).map_err(io::Error::other)?;
        valid_length += line.len() as u64;
        count += 1;
        if entry.revision <= revision {
            continue;
        }
        if entry.revision != revision + 1 {
            return Err(io::Error::other("Responses journal revision gap"));
        }
        apply(entry.update);
        revision = entry.revision;
    }
    Ok((revision, count, valid_length))
}

fn owner_file(path: &Path, append: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn write_snapshot(path: &Path, snapshot: &Snapshot) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = super::temp_snapshot_path(path);
    let mut file = owner_file(&temporary, false)?;
    let mut writer = BufWriter::new(&mut file);
    serde_json::to_writer(&mut writer, snapshot).map_err(io::Error::other)?;
    writer.flush()?;
    drop(writer);
    file.sync_all()?;
    drop(file);
    fs::rename(temporary, path)
}

fn reset_journal(path: &Path) -> io::Result<()> {
    let temporary = path.with_extension("journal.tmp");
    let file = owner_file(&temporary, false)?;
    file.sync_all()?;
    drop(file);
    fs::rename(temporary, path)
}

fn store_error(error: io::Error) -> UserClientError {
    UserClientError::new(
        UserClientApiStatus::ResponseStoreWriteFailed,
        error.to_string(),
    )
    .with_source(error)
}
