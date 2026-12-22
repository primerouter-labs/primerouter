//! Compatibility code executed with no WASI. Its only host imports read the immutable texts a
//! call carries (`source`).
#[cfg(unix)]
mod retired_memory;
mod source;
mod typed;
use primerouter_compat_contract::{ABI_VERSION, HostContext, Invocation, Reply};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use source::HostState;
pub use source::SourceStats;
use std::{fmt, sync::OnceLock};
use wasmtime::{Config, Engine, Linker, Memory, Module, Store, StoreLimitsBuilder, TypedFunc};

const MEMORY_BYTES: usize = 512 * 1024 * 1024;
const EPOCH_TICK_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);
const CALL_EPOCH_DEADLINE_TICKS: u64 = 300;

use primerouter_error_contract::{
    ApiStatus, ErrorCause, ErrorContract, FailureRecord, OperationContext,
};

#[derive(Debug, Clone, Copy, Eq, PartialEq, ApiStatus)]
pub enum RuntimeStatus {
    #[api_status(
        http = 500,
        biz = 370001,
        code = "COMPAT_RUNTIME_ENGINE_INITIALIZATION_FAILED",
        message = "Compatibility engine could not be initialized"
    )]
    Engine,
    #[api_status(
        http = 500,
        biz = 370004,
        code = "COMPAT_RUNTIME_COMPILATION_FAILED",
        message = "Compatibility module could not be compiled"
    )]
    Compilation,
    #[api_status(
        http = 500,
        biz = 370005,
        code = "COMPAT_RUNTIME_ABI_INVALID",
        message = "Compatibility module ABI is invalid"
    )]
    Abi,
    #[api_status(
        http = 500,
        biz = 370006,
        code = "COMPAT_RUNTIME_PAYLOAD_INVALID",
        message = "Compatibility module payload is invalid"
    )]
    Payload,
    #[api_status(
        http = 500,
        biz = 370007,
        code = "COMPAT_RUNTIME_MEMORY_ACCESS_FAILED",
        message = "Compatibility module memory access failed"
    )]
    Memory,
    #[api_status(
        http = 500,
        biz = 370008,
        code = "COMPAT_RUNTIME_EXECUTION_FAILED",
        message = "Compatibility module execution failed"
    )]
    Execution,
    #[api_status(
        http = 500,
        biz = 370009,
        code = "COMPAT_RUNTIME_MESSAGE_LIMIT_EXCEEDED",
        message = "Compatibility module message exceeds its limit"
    )]
    Limit,
    #[api_status(
        http = 500,
        biz = 370010,
        code = "COMPAT_RUNTIME_SESSION_TERMINATED",
        message = "Compatibility module session was terminated"
    )]
    Terminated,
}

#[derive(Debug, Clone)]
pub struct RuntimeError {
    status: RuntimeStatus,
    context: OperationContext,
    cause: ErrorCause,
}

#[derive(Debug)]
struct LibraryCause(Box<dyn std::error::Error + Send + Sync>);
impl fmt::Display for LibraryCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)?;
        let mut source = self.0.source();
        while let Some(error) = source {
            write!(f, ": {error}")?;
            source = error.source();
        }
        Ok(())
    }
}
impl std::error::Error for LibraryCause {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.0.as_ref())
    }
}
impl RuntimeError {
    fn message(status: RuntimeStatus, operation: &'static str, detail: impl Into<String>) -> Self {
        Self {
            status,
            context: OperationContext::new(operation),
            cause: ErrorCause::message(detail),
        }
    }
    fn source(
        status: RuntimeStatus,
        operation: &'static str,
        source: impl Into<Box<dyn std::error::Error + Send + Sync>>,
    ) -> Self {
        Self {
            status,
            context: OperationContext::new(operation),
            cause: ErrorCause::source(LibraryCause(source.into())),
        }
    }
    pub fn diagnostic_kind(&self) -> &'static str {
        match self.status {
            RuntimeStatus::Engine => "engine_initialization",
            RuntimeStatus::Compilation => "compile_failure",
            RuntimeStatus::Abi => "abi_invalid",
            RuntimeStatus::Payload => "payload_invalid",
            RuntimeStatus::Memory => "memory_access_failed",
            RuntimeStatus::Execution => "wasm_trap",
            RuntimeStatus::Limit => "message_limit",
            RuntimeStatus::Terminated => "session_poisoned",
        }
    }
    pub fn status(&self) -> RuntimeStatus {
        self.status
    }
}
impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {}: {}",
            self.status.error_code(),
            self.context.operation,
            self.cause
        )
    }
}
impl std::error::Error for RuntimeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.cause)
    }
}
impl ErrorContract for RuntimeError {
    fn identity(&self) -> primerouter_error_contract::RemoteErrorIdentity {
        self.status.descriptor_value().identity()
    }
    fn failure_record(&self) -> FailureRecord {
        FailureRecord::new(self.identity()).context(self.context.clone())
    }
}

static ENGINE: OnceLock<Result<Engine, RuntimeError>> = OnceLock::new();
#[cfg(feature = "compilation-cache")]
static CACHE_CONFIGURATION: std::sync::Mutex<Option<std::path::PathBuf>> =
    std::sync::Mutex::new(None);

/// Configure Wasmtime's native compiler cache before creating sessions.
/// The caller owns the explicit configuration and cache directory. Signature,
/// descriptor checks apply to verified loading; WASM import, ABI and per-session
/// checks apply to every loading path.
#[cfg(feature = "compilation-cache")]
pub fn configure_compiler_cache(path: &std::path::Path) -> Result<(), RuntimeError> {
    let path = path
        .canonicalize()
        .map_err(|error| RuntimeError::source(RuntimeStatus::Engine, "compiler_cache", error))?;
    let mut selected = CACHE_CONFIGURATION.lock().map_err(|_| {
        RuntimeError::message(
            RuntimeStatus::Engine,
            "compiler_cache",
            "cache configuration lock poisoned",
        )
    })?;
    if ENGINE.get().is_some() && selected.as_ref() != Some(&path) {
        return Err(RuntimeError::message(
            RuntimeStatus::Engine,
            "compiler_cache",
            "configure compiler cache before initializing the engine",
        ));
    }
    if selected.as_ref().is_some_and(|previous| previous != &path) {
        return Err(RuntimeError::message(
            RuntimeStatus::Engine,
            "compiler_cache",
            "compiler cache was configured with another path",
        ));
    }
    *selected = Some(path);
    initialized_engine(selected.as_deref()).map(|_| ())
}

fn engine() -> Result<&'static Engine, RuntimeError> {
    if let Some(engine) = ENGINE.get() {
        return engine.as_ref().map_err(Clone::clone);
    }
    #[cfg(feature = "compilation-cache")]
    {
        let selected = CACHE_CONFIGURATION.lock().map_err(|_| {
            RuntimeError::message(
                RuntimeStatus::Engine,
                "engine",
                "cache configuration lock poisoned",
            )
        })?;
        initialized_engine(selected.as_deref())
    }
    #[cfg(not(feature = "compilation-cache"))]
    {
        initialized_engine(None)
    }
}

/// The `source` imports every module may link, defined once for the engine.
fn linker() -> Result<&'static Linker<HostState>, RuntimeError> {
    static LINKER: OnceLock<Result<Linker<HostState>, RuntimeError>> = OnceLock::new();
    LINKER
        .get_or_init(|| {
            source::linker(engine()?)
                .map_err(|error| RuntimeError::source(RuntimeStatus::Engine, "linker", error))
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn initialized_engine(
    cache_config: Option<&std::path::Path>,
) -> Result<&'static Engine, RuntimeError> {
    let engine = ENGINE
        .get_or_init(|| engine_with(cache_config))
        .as_ref()
        .map_err(Clone::clone)?;
    ensure_epoch_ticker(engine);
    Ok(engine)
}

fn ensure_epoch_ticker(engine: &'static Engine) {
    static TICKER: OnceLock<()> = OnceLock::new();
    TICKER.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("compat-wasm-epoch".to_string())
            .spawn(move || {
                loop {
                    std::thread::sleep(EPOCH_TICK_INTERVAL);
                    engine.increment_epoch();
                }
            });
    });
}

/// The configuration of every Engine here. A module compiled by one can be loaded by another
/// only when they were configured identically.
fn engine_with(_cache_config: Option<&std::path::Path>) -> Result<Engine, RuntimeError> {
    let mut config = Config::new();
    config.max_wasm_stack(2 * 1024 * 1024);
    config.epoch_interruption(true);
    #[cfg(feature = "parallel-compilation")]
    config.parallel_compilation(true);
    #[cfg(feature = "compilation-cache")]
    if let Some(path) = _cache_config {
        let cache = wasmtime::Cache::from_file(Some(path)).map_err(|error| {
            RuntimeError::source(RuntimeStatus::Engine, "compiler_cache", error)
        })?;
        config.cache(Some(cache));
    }
    Engine::new(&config)
        .map_err(|error| RuntimeError::source(RuntimeStatus::Engine, "engine", error))
}

/// The compiler keeps its working memory, tens of MiB, in the Engine that compiled. Compiling
/// in an Engine of its own, which is dropped as soon as the machine code exists, leaves the
/// long-lived Engine with only what executing needs.
fn precompile(bytes: &[u8]) -> Result<Vec<u8>, RuntimeError> {
    #[cfg(feature = "compilation-cache")]
    let selected = CACHE_CONFIGURATION
        .lock()
        .map_err(|_| {
            RuntimeError::message(
                RuntimeStatus::Engine,
                "engine",
                "cache configuration lock poisoned",
            )
        })?
        .clone();
    #[cfg(not(feature = "compilation-cache"))]
    let selected: Option<std::path::PathBuf> = None;
    engine_with(selected.as_deref())?
        .precompile_module(bytes)
        .map_err(|error| RuntimeError::source(RuntimeStatus::Compilation, "compile", error))
}

pub struct RuntimeModule {
    module: Module,
    sha256: String,
}

impl fmt::Debug for RuntimeModule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuntimeModule")
            .field("sha256", &self.sha256)
            .finish()
    }
}

impl RuntimeModule {
    /// Compile the selected bytes. The engine enforces executable format and ABI.
    pub fn compile(bytes: &[u8]) -> Result<Self, RuntimeError> {
        let compiled = precompile(bytes)?;
        // SAFETY: `compiled` was produced by `precompile_module` of an identically configured
        // Engine a moment ago in this process, so it is the artifact the format requires.
        let module = unsafe { Module::deserialize(engine()?, &compiled) }
            .map_err(|error| RuntimeError::source(RuntimeStatus::Compilation, "compile", error))?;
        drop(compiled);
        if module.imports().any(|import| {
            import.module() != source::MODULE || !source::IMPORTS.contains(&import.name())
        }) {
            return Err(RuntimeError::message(
                RuntimeStatus::Compilation,
                "compile",
                "compatibility module imports anything but the call's sources",
            ));
        }
        let result = Self {
            module,
            sha256: Self::execution_digest(bytes),
        };
        // Instantiation and every ABI signature are checked before activation.
        result.session(HostContext::default())?;
        Ok(result)
    }

    pub fn execution_digest(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    pub fn session(&self, context: HostContext) -> Result<Session, RuntimeError> {
        let limits = StoreLimitsBuilder::new()
            .memory_size(MEMORY_BYTES)
            .memories(1)
            .instances(1)
            .tables(1)
            .table_elements(65_536)
            .trap_on_grow_failure(true)
            .build();
        let mut store = Store::new(engine()?, HostState::new(limits));
        store.limiter(|state| &mut state.limits);
        store.epoch_deadline_trap();
        store.set_epoch_deadline(CALL_EPOCH_DEADLINE_TICKS);
        let instance = linker()?
            .instantiate(&mut store, &self.module)
            .map_err(|error| RuntimeError::source(RuntimeStatus::Abi, "session", error))?;
        let version = instance
            .get_typed_func::<(), u32>(&mut store, "compat_abi_version")
            .map_err(|error| RuntimeError::source(RuntimeStatus::Abi, "session", error))?;
        store.set_epoch_deadline(CALL_EPOCH_DEADLINE_TICKS);
        let actual_version = version
            .call(&mut store, ())
            .map_err(|error| RuntimeError::source(RuntimeStatus::Abi, "session", error))?;
        if actual_version != ABI_VERSION {
            return Err(RuntimeError::message(
                RuntimeStatus::Abi,
                "session",
                format!(
                    "module ABI version mismatch: expected v{ABI_VERSION}, got v{actual_version}"
                ),
            ));
        }
        let memory = instance.get_memory(&mut store, "memory").ok_or_else(|| {
            RuntimeError::message(
                RuntimeStatus::Abi,
                "session",
                "module memory export missing",
            )
        })?;
        let alloc = instance
            .get_typed_func::<u32, u32>(&mut store, "compat_alloc")
            .map_err(|error| RuntimeError::source(RuntimeStatus::Abi, "session", error))?;
        let dealloc = instance
            .get_typed_func::<(u32, u32), ()>(&mut store, "compat_dealloc")
            .map_err(|error| RuntimeError::source(RuntimeStatus::Abi, "session", error))?;
        let call = instance
            .get_typed_func::<(u32, u32), u64>(&mut store, "compat_call")
            .map_err(|error| RuntimeError::source(RuntimeStatus::Abi, "session", error))?;
        Ok(Session {
            store,
            memory,
            alloc,
            dealloc,
            call,
            context,
            poisoned: false,
        })
    }
}

pub struct Session {
    store: Store<HostState>,
    memory: Memory,
    alloc: TypedFunc<u32, u32>,
    dealloc: TypedFunc<(u32, u32), ()>,
    call: TypedFunc<(u32, u32), u64>,
    context: HostContext,
    poisoned: bool,
}

impl Session {
    /// What the module has asked of the call's sources since this session began.
    pub fn source_stats(&self) -> SourceStats {
        self.store.data().stats
    }

    /// Reset per-session source access counters (for pooled sessions between cases).
    pub fn reset_source_stats(&mut self) {
        self.store.data_mut().stats = SourceStats::default();
    }

    /// Logical WebAssembly linear memory, not resident physical memory.
    pub fn linear_memory_bytes(&self) -> usize {
        self.memory.data_size(&self.store)
    }

    /// True if this session trapped or was retired via `finish_call`.
    pub fn is_poisoned(&self) -> bool {
        self.poisoned
    }

    /// Current invocation host context.
    pub fn context(&self) -> &HostContext {
        &self.context
    }

    /// Invocation context belongs to the current execution, not compiled code.
    /// Module-owned state changes remain explicit ABI operations.
    pub fn set_context(&mut self, context: HostContext) {
        self.context = context;
    }

    pub fn call<Payload: Serialize>(
        &mut self,
        operation: &str,
        payload: Payload,
    ) -> Result<Reply, RuntimeError> {
        self.call_output(operation, payload)
    }

    /// Decode directly into the host's public output type without a JSON DOM.
    /// Owned payloads are released before guest execution, as with `call`.
    pub fn call_output<Output: DeserializeOwned, Payload: Serialize>(
        &mut self,
        operation: &str,
        payload: Payload,
    ) -> Result<Reply<Output>, RuntimeError> {
        self.call_operation(operation, payload, false)
    }

    /// Execute the final operation of this instance. No further guest code runs,
    /// and the host result owns all of its data. Unix releases non-reply pages
    /// before decoding, instead of retaining dead guest objects alongside it.
    pub fn finish_call<Output: DeserializeOwned, Payload: Serialize>(
        &mut self,
        operation: &str,
        payload: Payload,
    ) -> Result<Reply<Output>, RuntimeError> {
        self.call_operation(operation, payload, true)
    }

    fn call_operation<Output: DeserializeOwned, Payload: Serialize>(
        &mut self,
        operation: &str,
        payload: Payload,
        finish: bool,
    ) -> Result<Reply<Output>, RuntimeError> {
        self.store.data_mut().clear_call_buffers();
        let result = self.call_operation_inner(operation, payload, finish);
        self.store.data_mut().clear_call_buffers();
        result
    }

    fn call_operation_inner<Output: DeserializeOwned, Payload: Serialize>(
        &mut self,
        operation: &str,
        payload: Payload,
        finish: bool,
    ) -> Result<Reply<Output>, RuntimeError> {
        if self.poisoned {
            return Err(RuntimeError::message(
                RuntimeStatus::Terminated,
                "call",
                "module session was terminated",
            ));
        }
        let invocation = Invocation {
            abi_version: ABI_VERSION,
            operation: operation.to_string(),
            context: self.context.clone(),
            payload: primerouter_compat_contract::source::Sourced(payload),
        };
        // The texts the payload carries as sources are registered while it is encoded, by both
        // passes below in the same order, and stay with the Store until the reply is decoded.
        let (input_ptr, input_len, sources) = {
            let (encoded, sources) = primerouter_compat_contract::source::collect(|| {
                // MessagePack counts borrowed string-slice lengths without scanning the
                // content. Allocate the invocation once instead of copying a growing Vec.
                let mut size = EncodedSize(0);
                invocation
                    .serialize(&mut rmp_serde::Serializer::new(&mut size).with_struct_map())
                    .map_err(|error| {
                        RuntimeError::source(RuntimeStatus::Payload, "size invocation", error)
                    })?;
                let input_len = u32::try_from(size.0).map_err(|error| {
                    RuntimeError::source(RuntimeStatus::Limit, "encode ABI length", error)
                })?;
                self.poisoned = true;
                self.store.set_epoch_deadline(CALL_EPOCH_DEADLINE_TICKS);
                let input_ptr = self
                    .alloc
                    .call(&mut self.store, input_len)
                    .map_err(|error| {
                        RuntimeError::source(RuntimeStatus::Execution, "call", error)
                    })?;
                // Encode directly into the transferred guest allocation. A host Vec
                // followed by Memory::write would retain and copy the whole request.
                let mut input = self
                    .memory
                    .data_mut(&mut self.store)
                    .get_mut(input_ptr as usize..input_ptr as usize + size.0)
                    .ok_or_else(|| {
                        RuntimeError::message(
                            RuntimeStatus::Memory,
                            "call",
                            "module input is outside linear memory",
                        )
                    })?;
                invocation
                    .serialize(&mut rmp_serde::Serializer::new(&mut input).with_struct_map())
                    .map_err(|error| {
                        RuntimeError::source(RuntimeStatus::Payload, "serialize invocation", error)
                    })?;
                Ok::<_, RuntimeError>((input_ptr, input_len))
            });
            let (input_ptr, input_len) = encoded?;
            (input_ptr, input_len, sources)
        };
        self.store.data_mut().sources = sources.clone();
        drop(invocation);
        // ABI v1 transfers this allocation to compat_call. The module releases
        // it after decoding, before doing content work or allocating the reply.
        self.store.set_epoch_deadline(CALL_EPOCH_DEADLINE_TICKS);
        let packed = match self.call.call(&mut self.store, (input_ptr, input_len)) {
            Ok(packed) => packed,
            Err(cause) => {
                return Err(RuntimeError::source(
                    RuntimeStatus::Execution,
                    "compat_call",
                    cause,
                ));
            }
        };
        let output_ptr = (packed >> 32) as u32;
        let output_len = packed as u32;
        #[cfg(unix)]
        if finish {
            retired_memory::release_outside_reply(
                self.memory.data_mut(&mut self.store),
                output_ptr as usize,
                output_len as usize,
            )?;
        }
        // Decode the owned result directly from the guest's slice. No second
        // host byte buffer is needed; Reply has no references into guest memory.
        let reply: Reply<Output> = {
            let output = self
                .memory
                .data(&self.store)
                .get(output_ptr as usize..output_ptr as usize + output_len as usize)
                .ok_or_else(|| {
                    RuntimeError::message(
                        RuntimeStatus::Memory,
                        "decode reply",
                        "module output is outside linear memory",
                    )
                })?;
            primerouter_compat_contract::source::resolve(&sources, || rmp_serde::from_slice(output))
                .map_err(|error| {
                    RuntimeError::source(RuntimeStatus::Payload, "decode reply", error)
                })?
        };
        // A retired Unix instance has discarded its allocator and module state;
        // its Store owns the final unmap. Reusable sessions and other platforms
        // keep the existing guest deallocation path.
        if !finish || !cfg!(unix) {
            self.store.set_epoch_deadline(CALL_EPOCH_DEADLINE_TICKS);
            self.dealloc
                .call(&mut self.store, (output_ptr, output_len))
                .map_err(|error| RuntimeError::source(RuntimeStatus::Execution, "call", error))?;
        }
        self.poisoned = finish;
        Ok(reply)
    }
}

struct EncodedSize(usize);
impl std::io::Write for EncodedSize {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
