use crate::application::observation;
use crate::domain::{
    completion_request::CompletionRequest,
    error::{AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus},
    fingerprint_bundle::{ActiveFingerprintBundle, CompatibilityArtifact},
};
use primerouter_compat_contract::{Failure, HostContext, operation::Operation};
use primerouter_compat_runtime::{RuntimeError, RuntimeModule, Session};
use primerouter_error_contract::ErrorCause;
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Arc, Condvar, Mutex, OnceLock, Weak},
    time::{SystemTime, UNIX_EPOCH},
};

const REUSABLE_STREAM_SESSION_MAX_LINEAR_MEMORY_BYTES: usize = 64 * 1024 * 1024;

/// Bind immutable configuration and observation identity, never a live Store.
/// Each synchronous operation owns and releases its own instance.
pub(crate) fn bind_request(
    mut request: CompletionRequest,
) -> AttestedWorkerResult<CompletionRequest> {
    let pinned = request.pinned_configuration()?;
    request.compatibility_bundle = OnceLock::from(pinned.clone());
    if let Some(context) = &mut request.request_fingerprint {
        context.bind_configuration(pinned);
    }
    Ok(request)
}

/// Protocol calls retain the prepared execution identity; mutable protocol state
/// is owned by the caller. Streaming operations may opt into bounded-memory session
/// reuse to avoid per-chunk Wasmtime Store creation/teardown overhead.
pub(crate) struct ProtocolExecution {
    pinned: crate::domain::compatibility::PinnedFingerprintBundle,
    selector: Value,
    reusable_session: Option<CompatibilitySession>,
}

impl ProtocolExecution {
    fn for_request(request: &CompletionRequest) -> AttestedWorkerResult<Self> {
        Ok(Self {
            pinned: request.pinned_configuration()?,
            selector: request_selector_value(request),
            reusable_session: None,
        })
    }

    fn session(&self) -> AttestedWorkerResult<CompatibilitySession> {
        let mut session = session_for_bundle(&self.pinned.0, Some(&self.pinned.2))?;
        session.observed = Some(self.pinned.1.clone());
        session.selector = Some(self.selector.clone());
        Ok(session)
    }

    fn take_or_create_reusable_session(&mut self) -> AttestedWorkerResult<CompatibilitySession> {
        if let Some(session) = self.reusable_session.take()
            && !session.is_poisoned()
            && session.linear_memory_bytes() <= REUSABLE_STREAM_SESSION_MAX_LINEAR_MEMORY_BYTES
        {
            return Ok(session);
        }
        self.session()
    }

    pub(crate) fn call_typed_owned<O: Operation>(
        &mut self,
        input: O::Input,
    ) -> AttestedWorkerResult<O::Output> {
        record_pinned(&self.pinned);
        self.session()?.call_typed_owned::<O>(input)
    }

    pub(crate) fn call_reusable_typed<O: Operation>(
        &mut self,
        input: &O::Input,
    ) -> AttestedWorkerResult<O::Output> {
        record_pinned(&self.pinned);
        let mut session = self.take_or_create_reusable_session()?;
        let result = session.call_reusable_typed::<O>(input);
        if result.is_ok()
            && !session.is_poisoned()
            && session.linear_memory_bytes() <= REUSABLE_STREAM_SESSION_MAX_LINEAR_MEMORY_BYTES
        {
            self.reusable_session = Some(session);
        }
        result
    }

    pub(crate) fn call_reusable_typed_owned<O: Operation>(
        &mut self,
        input: O::Input,
    ) -> AttestedWorkerResult<O::Output> {
        record_pinned(&self.pinned);
        let mut session = self.take_or_create_reusable_session()?;
        let result = session.call_reusable_typed_owned::<O>(input);
        if result.is_ok()
            && !session.is_poisoned()
            && session.linear_memory_bytes() <= REUSABLE_STREAM_SESSION_MAX_LINEAR_MEMORY_BYTES
        {
            self.reusable_session = Some(session);
        }
        result
    }

    pub(crate) fn finish_reusable_typed_owned<O: Operation>(
        &mut self,
        input: O::Input,
    ) -> AttestedWorkerResult<O::Output> {
        record_pinned(&self.pinned);
        let mut session = self.take_or_create_reusable_session()?;
        session.call_typed_owned::<O>(input)
    }
}

pub(crate) fn protocol_session(
    request: &CompletionRequest,
) -> AttestedWorkerResult<ProtocolExecution> {
    ProtocolExecution::for_request(request)
}

fn request_selector_value(request: &CompletionRequest) -> Value {
    serde_json::json!({
        "provider": request.llm_provider_code(),
        "channel": request.channel_code(),
        "model": request.model(),
        "operation": request.inbound_operation().wire_name(),
        "reasoningEffort": request.reasoning_effort,
        "sourceAgent": request.agent_context.source,
        "platform": request
            .request_fingerprint
            .as_ref()
            .and_then(|context| context.platform)
            .map(primerouter_compat_contract::PlatformKey::as_str),
        "clientSurface": request
            .request_fingerprint
            .as_ref()
            .map(|context| context.client_surface().as_str()),
    })
}

type CompileKey = (String, String);
type Cache = Vec<(Weak<CompatibilityArtifact>, CompileKey, Arc<RuntimeModule>)>;

enum SingleflightState {
    Compiling,
    Done(Result<Arc<RuntimeModule>, String>),
}

struct SingleflightCompile {
    state: Mutex<SingleflightState>,
    ready: Condvar,
}

fn in_flight_compiles() -> &'static Mutex<HashMap<CompileKey, Arc<SingleflightCompile>>> {
    static IN_FLIGHT: OnceLock<Mutex<HashMap<CompileKey, Arc<SingleflightCompile>>>> =
        OnceLock::new();
    IN_FLIGHT.get_or_init(|| Mutex::new(HashMap::new()))
}

struct InFlightGuard {
    key: CompileKey,
    slot: Arc<SingleflightCompile>,
    completed: bool,
}

impl InFlightGuard {
    fn finish(mut self, result: Result<Arc<RuntimeModule>, String>) {
        self.completed = true;
        if let Ok(mut map) = in_flight_compiles().lock() {
            map.remove(&self.key);
        }
        let mut state = self
            .slot
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *state = SingleflightState::Done(result);
        self.slot.ready.notify_all();
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        if let Ok(mut map) = in_flight_compiles().lock() {
            map.remove(&self.key);
        }
        let mut state = self
            .slot
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *state = SingleflightState::Done(Err("compatibility module compilation aborted".to_string()));
        self.slot.ready.notify_all();
    }
}

fn run_blocking_work<T>(work: impl FnOnce() -> T) -> T {
    if let Ok(handle) = tokio::runtime::Handle::try_current()
        && handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread
    {
        tokio::task::block_in_place(work)
    } else {
        work()
    }
}

struct ObservedSession {
    inner: Session,
    bytes: usize,
    _instance: observation::ResourceGuard,
}

impl ObservedSession {
    fn new(inner: Session) -> Self {
        let mut session = Self {
            inner,
            bytes: 0,
            _instance: observation::ResourceGuard::new("wasm_instance"),
        };
        session.observe_memory();
        session
    }

    fn observe_memory(&mut self) {
        let bytes = self.inner.linear_memory_bytes();
        observation::resource_bytes("wasm_linear", bytes as i64 - self.bytes as i64);
        self.bytes = bytes;
    }
}

impl std::ops::Deref for ObservedSession {
    type Target = Session;
    fn deref(&self) -> &Session {
        &self.inner
    }
}

impl std::ops::DerefMut for ObservedSession {
    fn deref_mut(&mut self) -> &mut Session {
        &mut self.inner
    }
}

impl Drop for ObservedSession {
    fn drop(&mut self) {
        observation::resource_bytes("wasm_linear", -(self.bytes as i64));
    }
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

#[track_caller]
fn module_error(detail: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(
        AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
        "execute compatibility module",
        detail,
    )
}

pub(crate) fn prepare_bundle(
    bundle: &ActiveFingerprintBundle,
) -> AttestedWorkerResult<Arc<RuntimeModule>> {
    observation::measure_sync("configuration.load_wasm", || {
        prepare_bundle_inner(bundle).map_err(|error| {
            let wasm_sha256 = bundle
                .compatibility_artifact
                .as_ref()
                .map(|artifact| artifact.manifest.wasm_sha256.as_str());
            error
                .with_fingerprint_module_diagnostic(
                    "compatibility.prepare",
                    "module_prepare",
                    &bundle.payload_sha256,
                    wasm_sha256.unwrap_or_default(),
                )
                .with_fingerprint_configuration(
                    primerouter_compat_contract::ABI_VERSION,
                    &bundle.document.bundle_set_id,
                    bundle.revision,
                    None,
                    None,
                )
        })
    })
}

fn lookup_cached_module(
    identity: &Weak<CompatibilityArtifact>,
    compile_key: &CompileKey,
) -> AttestedWorkerResult<Option<Arc<RuntimeModule>>> {
    let mut cache = cache()
        .lock()
        .map_err(|_| module_error(ErrorCause::message("synchronization lock is poisoned")))?;
    cache.retain(|(owner, _, _)| owner.strong_count() != 0);
    Ok(cache
        .iter()
        .find(|(key, stored_key, _)| key.ptr_eq(identity) || stored_key == compile_key)
        .map(|(_, _, module)| module.clone()))
}

fn prepare_bundle_inner(
    bundle: &ActiveFingerprintBundle,
) -> AttestedWorkerResult<Arc<RuntimeModule>> {
    let artifact = bundle.compatibility_artifact.as_ref().ok_or_else(|| {
        module_error(ErrorCause::message(
            "compatibility artifact has not been obtained",
        ))
    })?;
    let identity = Arc::downgrade(artifact);
    let compile_key = (
        bundle.payload_sha256.clone(),
        artifact.manifest.wasm_sha256.clone(),
    );
    if let Some(module) = lookup_cached_module(&identity, &compile_key)? {
        return Ok(module);
    }

    // Deduplicate concurrent cold compilations for the same (bundle_sha256, wasm_sha256)
    // and ensure compilation/waiting does not starve Tokio worker threads.
    let (slot, is_leader) = {
        let mut map = in_flight_compiles()
            .lock()
            .map_err(|_| module_error(ErrorCause::message("synchronization lock is poisoned")))?;
        if let Some(module) = lookup_cached_module(&identity, &compile_key)? {
            return Ok(module);
        }
        if let Some(existing) = map.get(&compile_key).cloned() {
            (existing, false)
        } else {
            let slot = Arc::new(SingleflightCompile {
                state: Mutex::new(SingleflightState::Compiling),
                ready: Condvar::new(),
            });
            map.insert(compile_key.clone(), Arc::clone(&slot));
            (slot, true)
        }
    };

    if !is_leader {
        return run_blocking_work(|| {
            let mut state = slot
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            while matches!(*state, SingleflightState::Compiling) {
                state = slot
                    .ready
                    .wait(state)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
            match &*state {
                SingleflightState::Done(Ok(module)) => Ok(Arc::clone(module)),
                SingleflightState::Done(Err(message)) => {
                    Err(module_error(ErrorCause::message(message.clone())))
                }
                SingleflightState::Compiling => unreachable!(),
            }
        });
    }

    let guard = InFlightGuard {
        key: compile_key.clone(),
        slot: Arc::clone(&slot),
        completed: false,
    };
    let compiled = run_blocking_work(|| -> AttestedWorkerResult<Arc<RuntimeModule>> {
        let module = Arc::new(RuntimeModule::compile(&artifact.bytes).map_err(|error| {
            AttestedWorkerError::compatibility("compile compatibility module", error)
        })?);
        // Validate the module's auto-bound static bundle & schema ONCE at load time.
        let mut validation_session = create_session(&module, bundle, None)?;
        validation_session.call_typed::<primerouter_compat_contract::auxiliary::ConfigValidate>(
            &primerouter_compat_contract::auxiliary::ConfigValidateInput {},
        )?;
        cache()
            .lock()
            .map_err(|_| module_error(ErrorCause::message("synchronization lock is poisoned")))?
            .push((identity, compile_key, Arc::clone(&module)));
        Ok(module)
    });
    match &compiled {
        Ok(module) => guard.finish(Ok(Arc::clone(module))),
        Err(error) => guard.finish(Err(error.to_string())),
    }
    compiled
}

pub(crate) struct CompatibilitySession {
    // Retain the verified executable, even when a later activation evicts its cache entry.
    _module: Arc<RuntimeModule>,
    session: ObservedSession,
    _in_use: observation::ResourceGuard,
    identity: primerouter_trust::UsageReceiptCompatibility,
    observed: Option<Arc<OnceLock<primerouter_trust::UsageReceiptCompatibility>>>,
    bundle_revision: u64,
    schema: Option<(String, u64)>,
    selector: Option<Value>,
}

impl CompatibilitySession {
    fn call_typed<O: Operation>(&mut self, input: &O::Input) -> AttestedWorkerResult<O::Output> {
        self.execute(O::NAME, None, |session| {
            session.finish_call_typed::<O>(input)
        })
    }

    fn call_typed_owned<O: Operation>(
        &mut self,
        input: O::Input,
    ) -> AttestedWorkerResult<O::Output> {
        self.execute(O::NAME, None, |session| {
            session.finish_call_typed_owned::<O>(input)
        })
    }

    fn call_reusable_typed<O: Operation>(
        &mut self,
        input: &O::Input,
    ) -> AttestedWorkerResult<O::Output> {
        self.execute(O::NAME, None, |session| session.call_typed::<O>(input))
    }

    fn call_reusable_typed_owned<O: Operation>(
        &mut self,
        input: O::Input,
    ) -> AttestedWorkerResult<O::Output> {
        self.execute(O::NAME, None, |session| {
            session.call_typed_owned::<O>(input)
        })
    }

    fn linear_memory_bytes(&self) -> usize {
        self.session.linear_memory_bytes()
    }

    fn is_poisoned(&self) -> bool {
        self.session.is_poisoned()
    }

    fn execute<T>(
        &mut self,
        operation: &str,
        selector: Option<&Value>,
        call: impl FnOnce(&mut Session) -> Result<Result<T, Failure>, RuntimeError>,
    ) -> AttestedWorkerResult<T> {
        observation::measure_sync(wasm_stage(operation), || {
            observation::configuration(
                &[
                    ("bundle_sha256", &self.identity.fingerprint_payload_sha256),
                    ("wasm_sha256", &self.identity.wasm_sha256),
                ],
                &[],
            );
            if let Some(observed) = &self.observed {
                observed.get_or_init(|| self.identity.clone());
            }
            let session = &mut self.session;
            let reply = call(session);
            session.observe_memory();
            let reply = reply.map_err(|error| {
                let kind = error.diagnostic_kind();
                self.diagnostic_context(
                    AttestedWorkerError::compatibility("execute compatibility module", error)
                        .with_fingerprint_module_diagnostic(
                            operation,
                            kind,
                            &self.identity.fingerprint_payload_sha256,
                            &self.identity.wasm_sha256,
                        ),
                    selector,
                )
            })?;
            let result = match reply {
                Ok(value) => Ok(value),
                Err(error) => Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::from_compatibility_code(&error.code)
                        .unwrap_or(AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid),
                    "execute compatibility module",
                    error.message.clone(),
                )
                .with_fingerprint_module_diagnostic(
                    operation,
                    "module_reply",
                    &self.identity.fingerprint_payload_sha256,
                    &self.identity.wasm_sha256,
                )
                .with_fingerprint_failure(&error)),
            };
            result.map_err(|error| self.diagnostic_context(error, selector))
        })
    }

    fn diagnostic_context(
        &self,
        error: AttestedWorkerError,
        selector: Option<&Value>,
    ) -> AttestedWorkerError {
        error.with_fingerprint_configuration(
            self.identity.abi_version,
            &self.identity.bundle_set_id,
            self.bundle_revision,
            self.schema
                .as_ref()
                .map(|(sha256, revision)| (sha256.as_str(), *revision)),
            selector.or(self.selector.as_ref()),
        )
    }
}

fn create_session(
    module: &Arc<RuntimeModule>,
    bundle: &ActiveFingerprintBundle,
    schema: Option<&crate::domain::protocol_schema::ActiveProtocolSchemaBundle>,
) -> AttestedWorkerResult<CompatibilitySession> {
    let context = HostContext {
        now_unix_millis: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| module_error(ErrorCause::source(error)))?
            .as_millis() as u64,
        id_seed: uuid::Uuid::now_v7().to_string(),
    };
    let identity = primerouter_trust::UsageReceiptCompatibility {
        abi_version: primerouter_compat_contract::ABI_VERSION,
        wasm_sha256: module.sha256().to_string(),
        bundle_set_id: bundle.document.bundle_set_id.clone(),
        fingerprint_payload_sha256: bundle.payload_sha256.clone(),
    };
    // Reuse compiled code and immutable module data, not a Store whose linear
    // memory cannot shrink after a large call. Fresh call-owned stores release
    // their guest heap immediately, including on traps and early returns.
    // Static bundle & schema auto-bind inside WASM on first access (pure ABI v1).
    let session = observation::measure_sync("configuration.session", || module.session(context))
        .map_err(|error| {
            let kind = error.diagnostic_kind();
            AttestedWorkerError::compatibility("create compatibility session", error)
                .with_fingerprint_module_diagnostic(
                    "compatibility.session",
                    kind,
                    &bundle.payload_sha256,
                    module.sha256(),
                )
                .with_fingerprint_configuration(
                    identity.abi_version,
                    &identity.bundle_set_id,
                    bundle.revision,
                    None,
                    None,
                )
        })?;
    let session = ObservedSession::new(session);
    Ok(CompatibilitySession {
        _module: Arc::clone(module),
        session,
        _in_use: observation::ResourceGuard::new("wasm_instance_in_use"),
        identity,
        observed: None,
        bundle_revision: bundle.revision,
        schema: schema.map(|schema| (schema.payload_sha256.clone(), schema.revision)),
        selector: None,
    })
}

fn session_for_bundle(
    bundle: &ActiveFingerprintBundle,
    schema: Option<&crate::domain::protocol_schema::ActiveProtocolSchemaBundle>,
) -> AttestedWorkerResult<CompatibilitySession> {
    let module = prepare_bundle(bundle)?;
    create_session(&module, bundle, schema)
}

pub(crate) fn invoke_typed<O: Operation>(
    request: &CompletionRequest,
    input: &O::Input,
) -> AttestedWorkerResult<O::Output> {
    let pinned = request.pinned_configuration()?;
    record_pinned(&pinned);
    let mut session = session_for_bundle(&pinned.0, Some(&pinned.2))?;
    session.observed = Some(pinned.1.clone());
    session.selector = Some(request_selector_value(request));
    session.call_typed::<O>(input)
}

pub(crate) fn invoke_typed_owned<O: Operation>(
    request: &CompletionRequest,
    input: O::Input,
) -> AttestedWorkerResult<O::Output> {
    let pinned = request.pinned_configuration()?;
    record_pinned(&pinned);
    let mut session = session_for_bundle(&pinned.0, Some(&pinned.2))?;
    session.observed = Some(pinned.1.clone());
    session.selector = Some(request_selector_value(request));
    session.call_typed_owned::<O>(input)
}

pub(crate) fn invoke_pinned_typed<O: Operation>(
    pinned: &crate::domain::compatibility::PinnedFingerprintBundle,
    input: &O::Input,
) -> AttestedWorkerResult<O::Output> {
    record_pinned(pinned);
    let mut session = session_for_bundle(&pinned.0, Some(&pinned.2))?;
    session.observed = Some(pinned.1.clone());
    session.call_typed::<O>(input)
}

pub(crate) fn invoke_pinned_typed_owned<O: Operation>(
    pinned: &crate::domain::compatibility::PinnedFingerprintBundle,
    input: O::Input,
) -> AttestedWorkerResult<O::Output> {
    record_pinned(pinned);
    let mut session = session_for_bundle(&pinned.0, Some(&pinned.2))?;
    session.observed = Some(pinned.1.clone());
    session.call_typed_owned::<O>(input)
}

pub(crate) fn invoke_context_typed_owned<O: Operation>(
    context: &crate::domain::request_fingerprint::RequestFingerprintContext,
    input: O::Input,
) -> AttestedWorkerResult<O::Output> {
    invoke_pinned_typed_owned::<O>(&context.pinned_compatibility()?, input)
}

fn record_pinned(pinned: &crate::domain::compatibility::PinnedFingerprintBundle) {
    observation::configuration(
        &[
            ("bundle_sha256", &pinned.0.payload_sha256),
            ("schema_sha256", &pinned.2.payload_sha256),
        ],
        &[
            ("bundle_revision", pinned.0.revision),
            ("schema_revision", pinned.2.revision),
        ],
    );
}

pub(crate) fn wasm_stage(operation: &str) -> &'static str {
    match operation {
        name if name.starts_with("config.") => "wasm.config",
        name if name.starts_with("request.") => "wasm.request",
        name if name.starts_with("response.") => "wasm.response",
        name if name.starts_with("stream.") => "wasm.stream",
        name if name.starts_with("ws.") => "wasm.websocket",
        name if name.starts_with("aux.") => "wasm.auxiliary",
        _ => "wasm.execute",
    }
}
