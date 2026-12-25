use crate::ports::local_login::LocalLoginSyncWake;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher, event::ModifyKind};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, RwLock, atomic::AtomicBool},
};
use tokio::sync::Notify;

#[derive(Default)]
pub(crate) struct LoginMonitorSignals {
    pub local: Notify,
    pub remote: Notify,
    pub renewal: Notify,
    pub wake_renewal: AtomicBool,
}

impl LocalLoginSyncWake for LoginMonitorSignals {
    fn reconcile(&self) {
        self.remote.notify_one();
    }
}

pub(crate) struct LoginFileWatcher {
    watcher: RecommendedWatcher,
    watch_files: Box<dyn Fn() -> Vec<PathBuf> + Send>,
    watched: HashSet<PathBuf>,
    relevant: Arc<RwLock<Vec<PathBuf>>>,
}

impl LoginFileWatcher {
    pub(crate) fn new(
        watch_files: Box<dyn Fn() -> Vec<PathBuf> + Send>,
        signals: Arc<LoginMonitorSignals>,
    ) -> notify::Result<Self> {
        let initial_files = watch_files();
        let relevant = Arc::new(RwLock::new(initial_files));
        let callback_paths = relevant.clone();
        let watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| match event {
                Ok(event)
                    if !matches!(event.kind, EventKind::Access(_))
                        && event.paths.iter().any(|path| {
                            callback_paths
                                .read()
                                .unwrap_or_else(|error| error.into_inner())
                                .iter()
                                .any(|file| {
                                    path == file
                                        || (matches!(
                                            event.kind,
                                            EventKind::Create(_)
                                                | EventKind::Remove(_)
                                                | EventKind::Modify(ModifyKind::Name(_))
                                        ) && file.starts_with(path))
                                })
                        }) =>
                {
                    signals.local.notify_one()
                }
                Err(_) => signals.local.notify_one(),
                _ => {}
            })?;
        let mut watcher = Self {
            watcher,
            watch_files,
            watched: HashSet::new(),
            relevant,
        };
        watcher.refresh();
        Ok(watcher)
    }

    pub(crate) fn refresh(&mut self) {
        let mut directories = HashSet::new();
        let configured_files = (self.watch_files)();
        let mut files = configured_files.clone();
        for file in &configured_files {
            if let Ok(resolved) = file.canonicalize() {
                files.push(resolved);
            } else if let Some(parent) = file.parent()
                && let Ok(parent) = parent.canonicalize()
                && let Some(name) = file.file_name()
            {
                files.push(parent.join(name));
            }
        }
        *self
            .relevant
            .write()
            .unwrap_or_else(|error| error.into_inner()) = files.clone();
        for file in &files {
            let mut parent = file.parent();
            while let Some(path) = parent {
                if path.is_dir() {
                    directories.insert(path.to_path_buf());
                    break;
                }
                parent = path.parent();
            }
        }
        for directory in directories {
            // Recreated directories may have the same path but a different OS watch.
            if self.watched.remove(&directory) {
                let _ = self.watcher.unwatch(&directory);
            }
            if self
                .watcher
                .watch(&directory, RecursiveMode::NonRecursive)
                .is_ok()
            {
                self.watched.insert(directory);
            }
        }
    }
}
