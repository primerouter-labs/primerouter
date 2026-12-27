use crate::application::usage::{ClientUsageSyncService, scope};
use crate::domain::{
    client_config::ClientServiceConfig,
    error::UserClientResult,
    usage::{ClientUsageSyncStatus, UsageScope},
};
use crate::ports::usage::{ClientUsageRelay, ClientUsageStore, ClientUsageSyncScheduler};
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MIN_INTERVAL: Duration = Duration::from_secs(5);
struct Job {
    config: ClientServiceConfig,
    queued: bool,
    detail_ids: std::collections::BTreeSet<String>,
    running_detail_ids: std::collections::BTreeSet<String>,
    running: bool,
    due: Instant,
    eligible: Instant,
    processed: u64,
    failures: u32,
    error: Option<(String, String, i32)>,
}
impl Job {
    fn new(config: &ClientServiceConfig, now: Instant) -> Self {
        Self {
            config: config.clone(),
            queued: false,
            detail_ids: Default::default(),
            running_detail_ids: Default::default(),
            running: false,
            due: now,
            eligible: now + Duration::from_secs(2),
            processed: 0,
            failures: 0,
            error: None,
        }
    }
}

struct Inner {
    relay: Arc<dyn ClientUsageRelay + Send + Sync>,
    store: Arc<dyn ClientUsageStore>,
    evidence: Arc<dyn crate::ports::usage::ClientRequestEvidenceStore>,
    jobs: Mutex<HashMap<UsageScope, Job>>,
    wake: Condvar,
}
pub(crate) struct UsageSyncRuntime {
    inner: Arc<Inner>,
}
impl UsageSyncRuntime {
    pub fn new(
        relay: Arc<dyn ClientUsageRelay + Send + Sync>,
        store: Arc<dyn ClientUsageStore>,
        evidence: Arc<dyn crate::ports::usage::ClientRequestEvidenceStore>,
    ) -> io::Result<Self> {
        let inner = Arc::new(Inner {
            relay,
            store,
            evidence,
            jobs: Mutex::new(HashMap::new()),
            wake: Condvar::new(),
        });
        let weak = Arc::downgrade(&inner);
        std::thread::Builder::new()
            .name("user-usage-sync".into())
            .spawn(move || {
                while let Some(inner) = weak.upgrade() {
                    let task = {
                        let mut jobs = inner.jobs.lock().unwrap_or_else(|error| error.into_inner());
                        let now = Instant::now();
                        let next = jobs
                            .iter()
                            .filter(|(_, job)| {
                                !job.running
                                    && (!job.detail_ids.is_empty()
                                        || (job.queued && job.due <= now))
                            })
                            .min_by_key(|(_, job)| {
                                if !job.detail_ids.is_empty() {
                                    (0u8, now)
                                } else {
                                    (1u8, job.due)
                                }
                            })
                            .map(|(key, _)| key.clone());
                        if let Some(key) = next {
                            let job = jobs.get_mut(&key).expect("selected usage job exists");
                            let run_page = job.queued && job.due <= now;
                            if run_page {
                                job.queued = false;
                                job.eligible = now + MIN_INTERVAL;
                            }
                            job.running = true;
                            let detail_ids = std::mem::take(&mut job.detail_ids);
                            job.running_detail_ids = detail_ids.clone();
                            Some((key, job.config.clone(), run_page, detail_ids))
                        } else {
                            let _ = inner.wake.wait_timeout(jobs, Duration::from_secs(1));
                            None
                        }
                    };
                    let Some((key, config, run_page, detail_ids)) = task else {
                        continue;
                    };
                    let now_ms = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as u64;
                    let sync_service = ClientUsageSyncService {
                        relay: inner.relay.as_ref(),
                        store: inner.store.as_ref(),
                        evidence_store: inner.evidence.as_ref(),
                    };
                    let outcome = run_page.then(|| sync_service.pull_page(&config, now_ms));
                    for id in detail_ids {
                        // Local details remain immediately available while platform evidence loads
                        // in the background; network failures must not overwrite local records.
                        if let Err(error) = sync_service.pull_detail(&config, &id, now_ms) {
                            tracing::warn!(
                                request_id = %id,
                                error_code = error.error_code(),
                                biz_code = error.biz_code(),
                                diagnostic = %error,
                                "background usage detail sync failed"
                            );
                        }
                    }
                    let mut jobs = inner.jobs.lock().unwrap_or_else(|error| error.into_inner());
                    let Some(job) = jobs.get_mut(&key) else {
                        continue;
                    };
                    job.running = false;
                    job.running_detail_ids.clear();
                    if let Some(outcome) = outcome {
                        match outcome {
                            Ok(progress) => {
                                job.failures = 0;
                                job.error = None;
                                job.processed += progress.processed;
                                if progress.has_more {
                                    job.queued = true;
                                    job.due = Instant::now() + Duration::from_millis(1);
                                } else if progress.has_pending || job.queued {
                                    job.queued = true;
                                    job.due = job.eligible;
                                }
                            }
                            Err(error) => {
                                tracing::warn!(
                                    user_id = %key.user_id,
                                    error_code = error.error_code(),
                                    biz_code = error.biz_code(),
                                    diagnostic = %error,
                                    "background usage page sync failed"
                                );
                                job.failures = job.failures.saturating_add(1);
                                job.eligible = Instant::now()
                                    + Duration::from_secs(
                                        (15u64.saturating_mul(1u64 << job.failures.min(5)))
                                            .min(300),
                                    );
                                job.error = Some((
                                    error.error_code().into(),
                                    error.safe_message().into(),
                                    error.biz_code(),
                                ));
                                // Retrying is driven by visible-page activity or a new model request.
                                job.queued = false;
                            }
                        }
                    }
                }
            })?;
        Ok(Self { inner })
    }
}
impl ClientUsageSyncScheduler for UsageSyncRuntime {
    fn request(&self, config: &ClientServiceConfig, force: bool) {
        let now = Instant::now();
        let mut jobs = self
            .inner
            .jobs
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let job = jobs
            .entry(scope(config))
            .or_insert_with(|| Job::new(config, now));
        job.config = config.clone();
        if force {
            job.error = None;
        }
        if !job.running && !job.queued {
            job.processed = 0;
        }
        if !job.queued {
            job.due = if force { now } else { now.max(job.eligible) };
        } else if force {
            job.due = now;
        }
        job.queued = true;
        self.inner.wake.notify_one();
    }
    fn request_detail(&self, config: &ClientServiceConfig, request_id: &str) {
        let now = Instant::now();
        let mut jobs = self
            .inner
            .jobs
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let job = jobs
            .entry(scope(config))
            .or_insert_with(|| Job::new(config, now));
        if job.detail_ids.contains(request_id) || job.running_detail_ids.contains(request_id) {
            return;
        }
        job.config = config.clone();
        job.detail_ids.insert(request_id.to_string());
        self.inner.wake.notify_one();
    }
    fn detail_pending(&self, config: &ClientServiceConfig, request_id: &str) -> bool {
        self.inner
            .jobs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&scope(config))
            .is_some_and(|job| {
                job.detail_ids.contains(request_id) || job.running_detail_ids.contains(request_id)
            })
    }
    fn status(&self, config: &ClientServiceConfig) -> UserClientResult<ClientUsageSyncStatus> {
        let scope = scope(config);
        let state = self.inner.store.state(&scope)?;
        let count = self.inner.store.count(&scope)?;
        let jobs = self
            .inner
            .jobs
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let job = jobs.get(&scope);
        Ok(ClientUsageSyncStatus {
            phase: if job.is_some_and(|job| job.running || !job.detail_ids.is_empty()) {
                crate::domain::usage::UsageSyncPhase::Syncing
            } else if job.is_some_and(|job| job.error.is_some()) {
                crate::domain::usage::UsageSyncPhase::Offline
            } else if job.is_some_and(|job| job.queued) {
                crate::domain::usage::UsageSyncPhase::Syncing
            } else {
                crate::domain::usage::UsageSyncPhase::Idle
            },
            initial_complete: state.initial_complete,
            synced_at_ms: state.synced_at_ms,
            record_count: count,
            processed: job.map_or(0, |job| job.processed),
            error_code: job.and_then(|job| job.error.as_ref().map(|error| error.0.clone())),
            biz_code: job.and_then(|job| job.error.as_ref().map(|error| error.2)),
            message: job.and_then(|job| job.error.as_ref().map(|error| error.1.clone())),
        })
    }
    fn forget(&self, user_id: &str) {
        self.inner
            .jobs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .retain(|scope, _| scope.user_id != user_id);
    }
}
