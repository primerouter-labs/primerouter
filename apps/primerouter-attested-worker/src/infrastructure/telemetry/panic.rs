//! Record source metadata through the runtime's existing tracing/OTel/local sinks.
pub(super) fn install_hook() {
    let main_thread = std::thread::current().id();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let thread_class = if thread.id() == main_thread {
            "main"
        } else if thread.name() == Some("primerouter-tokio") {
            "tokio"
        } else {
            "other"
        };
        let location = info.location();
        let file = location.map(|location| {
            location
                .file()
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(location.file())
        });
        // Panic payloads may contain credentials or request content. Record only
        // the actual source location and the runtime thread class.
        tracing::error!(name: "worker.observation", target: crate::application::observation::TARGET,
            observation = "runtime_failure", stage = "runtime.panic", result = "panic",
            panic_file = file,
            panic_line = location.map(|location| u64::from(location.line())),
            panic_column = location.map(|location| u64::from(location.column())),
            thread_class);
    }));
}
