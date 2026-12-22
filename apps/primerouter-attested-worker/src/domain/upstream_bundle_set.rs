use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::fingerprint_bundle::ActiveFingerprintBundle;
use crate::domain::protocol_schema::ActiveProtocolSchemaBundle;
use primerouter_error_contract::ErrorCause;
use std::sync::{Arc, OnceLock, RwLock};

struct ActiveSet {
    fingerprint: Arc<ActiveFingerprintBundle>,
    schema: Arc<ActiveProtocolSchemaBundle>,
}

impl ActiveSet {
    fn new(
        fingerprint: Arc<ActiveFingerprintBundle>,
        schema: Arc<ActiveProtocolSchemaBundle>,
    ) -> Self {
        Self {
            fingerprint,
            schema,
        }
    }
}

#[derive(Default)]
struct BundleState {
    active: Option<ActiveSet>,
    initial_fingerprint: Option<Arc<ActiveFingerprintBundle>>,
    initial_schema: Option<Arc<ActiveProtocolSchemaBundle>>,
    pending_fingerprint: Option<Arc<ActiveFingerprintBundle>>,
    pending_schema: Option<Arc<ActiveProtocolSchemaBundle>>,
}

fn state() -> &'static RwLock<BundleState> {
    static STATE: OnceLock<RwLock<BundleState>> = OnceLock::new();
    STATE.get_or_init(|| RwLock::new(BundleState::default()))
}

fn bundle_error(status: AttestedWorkerRuntimeStatus, detail: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(status, "activate upstream bundle set", detail)
}

fn same_set(fingerprint: &ActiveFingerprintBundle, schema: &ActiveProtocolSchemaBundle) -> bool {
    fingerprint.document.bundle_set_id == schema.document.bundle_set_id
}

pub(crate) fn selected_fingerprint(
    revision: u64,
    payload_sha256: &str,
) -> AttestedWorkerResult<Option<Arc<ActiveFingerprintBundle>>> {
    let state = state().read().map_err(|_| {
        bundle_error(
            AttestedWorkerRuntimeStatus::FingerprintBundleNotLoaded,
            ErrorCause::message("synchronization lock is poisoned"),
        )
    })?;
    Ok(state
        .active
        .as_ref()
        .map(|set| &set.fingerprint)
        .into_iter()
        .chain(state.initial_fingerprint.as_ref())
        .chain(state.pending_fingerprint.as_ref())
        .find(|bundle| bundle.revision == revision && bundle.payload_sha256 == payload_sha256)
        .cloned())
}

pub(crate) fn selected_schema(
    revision: u64,
    payload_sha256: &str,
) -> AttestedWorkerResult<Option<Arc<ActiveProtocolSchemaBundle>>> {
    let state = state().read().map_err(|_| {
        bundle_error(
            AttestedWorkerRuntimeStatus::ProtocolSchemaBundleNotLoaded,
            ErrorCause::message("synchronization lock is poisoned"),
        )
    })?;
    Ok(state
        .active
        .as_ref()
        .map(|set| &set.schema)
        .into_iter()
        .chain(state.initial_schema.as_ref())
        .chain(state.pending_schema.as_ref())
        .find(|bundle| bundle.revision == revision && bundle.payload_sha256 == payload_sha256)
        .cloned())
}

pub(crate) fn install_initial_fingerprint(
    bundle: ActiveFingerprintBundle,
) -> AttestedWorkerResult<Arc<ActiveFingerprintBundle>> {
    let bundle = Arc::new(bundle);
    let mut state = state().write().map_err(|_| {
        bundle_error(
            AttestedWorkerRuntimeStatus::FingerprintBundleNotLoaded,
            ErrorCause::message("synchronization lock is poisoned"),
        )
    })?;
    if state.active.is_some() || state.initial_fingerprint.is_some() {
        return Err(bundle_error(
            AttestedWorkerRuntimeStatus::FingerprintBundleRevisionStale,
            ErrorCause::message("initial fingerprint bundle is already installed"),
        ));
    }
    if let Some(schema) = state.initial_schema.as_ref() {
        if !same_set(&bundle, schema) {
            return Err(bundle_error(
                AttestedWorkerRuntimeStatus::UpstreamBundleSetMismatch,
                ErrorCause::message(
                    "initial fingerprint and protocol schema bundle set IDs differ",
                ),
            ));
        }
        state.active = Some(ActiveSet::new(bundle.clone(), schema.clone()));
        state.initial_schema = None;
    } else {
        state.initial_fingerprint = Some(bundle.clone());
    }
    Ok(bundle)
}

pub(crate) fn install_initial_schema(
    bundle: ActiveProtocolSchemaBundle,
) -> AttestedWorkerResult<()> {
    let bundle = Arc::new(bundle);
    let mut state = state().write().map_err(|_| {
        bundle_error(
            AttestedWorkerRuntimeStatus::ProtocolSchemaBundleNotLoaded,
            ErrorCause::message("synchronization lock is poisoned"),
        )
    })?;
    if state.active.is_some() || state.initial_schema.is_some() {
        return Err(bundle_error(
            AttestedWorkerRuntimeStatus::ProtocolSchemaBundleNotLoaded,
            ErrorCause::message("initial protocol schema bundle is already installed"),
        ));
    }
    if let Some(fingerprint) = state.initial_fingerprint.as_ref() {
        if !same_set(fingerprint, &bundle) {
            return Err(bundle_error(
                AttestedWorkerRuntimeStatus::UpstreamBundleSetMismatch,
                ErrorCause::message(
                    "initial fingerprint and protocol schema bundle set IDs differ",
                ),
            ));
        }
        state.active = Some(ActiveSet::new(fingerprint.clone(), bundle));
        state.initial_fingerprint = None;
    } else {
        state.initial_schema = Some(bundle);
    }
    Ok(())
}

pub(crate) fn fingerprint() -> AttestedWorkerResult<Arc<ActiveFingerprintBundle>> {
    let state = state().read().map_err(|_| {
        bundle_error(
            AttestedWorkerRuntimeStatus::FingerprintBundleNotLoaded,
            ErrorCause::message("synchronization lock is poisoned"),
        )
    })?;
    state
        .active
        .as_ref()
        .map(|set| set.fingerprint.clone())
        .ok_or_else(|| {
            bundle_error(
                AttestedWorkerRuntimeStatus::FingerprintBundleNotLoaded,
                ErrorCause::message("paired upstream bundles are not installed"),
            )
        })
}

pub(crate) fn schema() -> AttestedWorkerResult<Arc<ActiveProtocolSchemaBundle>> {
    let state = state().read().map_err(|_| {
        bundle_error(
            AttestedWorkerRuntimeStatus::ProtocolSchemaBundleNotLoaded,
            ErrorCause::message("synchronization lock is poisoned"),
        )
    })?;
    state
        .active
        .as_ref()
        .map(|set| set.schema.clone())
        .ok_or_else(|| {
            bundle_error(
                AttestedWorkerRuntimeStatus::ProtocolSchemaBundleNotLoaded,
                ErrorCause::message("paired upstream bundles are not installed"),
            )
        })
}

pub(crate) fn current_pair() -> AttestedWorkerResult<(
    Arc<ActiveFingerprintBundle>,
    Arc<ActiveProtocolSchemaBundle>,
)> {
    state()
        .read()
        .map_err(|_| {
            bundle_error(
                AttestedWorkerRuntimeStatus::ProtocolSchemaBundleNotLoaded,
                ErrorCause::message("synchronization lock is poisoned"),
            )
        })?
        .active
        .as_ref()
        .map(|set| (set.fingerprint.clone(), set.schema.clone()))
        .ok_or_else(|| {
            bundle_error(
                AttestedWorkerRuntimeStatus::ProtocolSchemaBundleNotLoaded,
                ErrorCause::message("paired upstream bundles are not installed"),
            )
        })
}

pub(crate) fn activate_fingerprint(bundle: ActiveFingerprintBundle) -> AttestedWorkerResult<bool> {
    let bundle = Arc::new(bundle);
    let mut state = state().write().map_err(|_| {
        bundle_error(
            AttestedWorkerRuntimeStatus::FingerprintBundleNotLoaded,
            ErrorCause::message("synchronization lock is poisoned"),
        )
    })?;
    let active = state.active.as_ref().ok_or_else(|| {
        bundle_error(
            AttestedWorkerRuntimeStatus::FingerprintBundleNotLoaded,
            ErrorCause::message("paired upstream bundles are not installed"),
        )
    })?;
    // The authenticated Relay stream selects the active payload. Revision is
    // descriptive; only Bundle set compatibility controls paired activation.
    let schema = state
        .pending_schema
        .as_ref()
        .unwrap_or(&active.schema)
        .clone();
    if same_set(&bundle, &schema) {
        state.active = Some(ActiveSet::new(bundle, schema));
        state.pending_fingerprint = None;
        state.pending_schema = None;
        Ok(true)
    } else {
        state.pending_fingerprint = Some(bundle);
        Ok(false)
    }
}

pub(crate) fn activate_schema(bundle: ActiveProtocolSchemaBundle) -> AttestedWorkerResult<bool> {
    let bundle = Arc::new(bundle);
    let mut state = state().write().map_err(|_| {
        bundle_error(
            AttestedWorkerRuntimeStatus::ProtocolSchemaBundleNotLoaded,
            ErrorCause::message("synchronization lock is poisoned"),
        )
    })?;
    let active = state.active.as_ref().ok_or_else(|| {
        bundle_error(
            AttestedWorkerRuntimeStatus::ProtocolSchemaBundleNotLoaded,
            ErrorCause::message("paired upstream bundles are not installed"),
        )
    })?;
    let fingerprint = state
        .pending_fingerprint
        .as_ref()
        .unwrap_or(&active.fingerprint)
        .clone();
    if same_set(&fingerprint, &bundle) {
        state.active = Some(ActiveSet::new(fingerprint, bundle));
        state.pending_schema = None;
        state.pending_fingerprint = None;
        Ok(true)
    } else {
        state.pending_schema = Some(bundle);
        Ok(false)
    }
}
