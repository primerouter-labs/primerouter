use opentelemetry::metrics::Meter;
use std::{fs, io};

/// Linux kernel measurements. Failed reads remain unknown, never zero.
fn bytes(path: &str, field: &str) -> io::Result<u64> {
    let text = fs::read_to_string(path)?;
    let value = text
        .lines()
        .find_map(|line| line.strip_prefix(field))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "kernel memory field missing"))?;
    let mut words = value.split_whitespace();
    let kib = words
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "kernel memory value missing"))?
        .parse::<u64>()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if words.next() != Some("kB") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported kernel memory unit",
        ));
    }
    Ok(kib * 1024)
}

pub(super) fn register(meter: &Meter) {
    meter
        .i64_observable_gauge("process.allocator.decay")
        .with_unit("ms")
        .with_description("Actual native allocator dirty and muzzy page decay; zero returns unused pages immediately")
        .with_callback(|observer| {
            for (state, key) in [
                ("dirty", b"opt.dirty_decay_ms\0".as_slice()),
                ("muzzy", b"opt.muzzy_decay_ms\0".as_slice()),
            ] {
                // SAFETY: these documented mallctl options have type ssize_t;
                // both keys are static NUL-terminated strings.
                match unsafe { tikv_jemalloc_ctl::raw::read::<isize>(key) } {
                    Ok(value) => observer.observe(value as i64, &[opentelemetry::KeyValue::new("state", state)]),
                    Err(error) => tracing::warn!(stage = "telemetry.memory.allocator", state,
                        error = %error, "Allocator reclamation observation failed"),
                }
            }
        })
        .build();
    meter
        .u64_observable_gauge("process.allocator.memory")
        .with_unit("By")
        .with_description("Native allocator allocated, active, resident and retained virtual bytes; excludes WASM mmap memory")
        .with_callback(|observer| {
            let snapshot = (|| -> Result<_, tikv_jemalloc_ctl::Error> {
                tikv_jemalloc_ctl::epoch::advance()?;
                Ok([
                    ("allocated", tikv_jemalloc_ctl::stats::allocated::read()?),
                    ("active", tikv_jemalloc_ctl::stats::active::read()?),
                    ("resident", tikv_jemalloc_ctl::stats::resident::read()?),
                    ("retained_virtual", tikv_jemalloc_ctl::stats::retained::read()?),
                ])
            })();
            match snapshot {
                Ok(values) => {
                    for (state, bytes) in values {
                        observer.observe(bytes as u64, &[opentelemetry::KeyValue::new("state", state)]);
                    }
                }
                Err(error) => tracing::warn!(stage = "telemetry.memory.allocator", error = %error,
                    "Allocator memory observation failed"),
            }
        })
        .build();
    for (name, path, field, description) in [
        (
            "process.memory.usage",
            "/proc/self/status",
            "VmRSS:",
            "Current resident process memory",
        ),
        (
            "process.memory.peak",
            "/proc/self/status",
            "VmHWM:",
            "Process resident memory high-water mark",
        ),
        (
            "system.memory.limit",
            "/proc/meminfo",
            "MemTotal:",
            "Guest kernel total usable physical memory",
        ),
        (
            "system.memory.available",
            "/proc/meminfo",
            "MemAvailable:",
            "Guest kernel available physical memory",
        ),
    ] {
        meter
            .u64_observable_gauge(name)
            .with_unit("By")
            .with_description(description)
            .with_callback(move |observer| match bytes(path, field) {
                Ok(value) => observer.observe(value, &[]),
                Err(error) => tracing::warn!(stage = "telemetry.memory", path, field,
                    error = %error, "Kernel memory observation failed"),
            })
            .build();
    }
    meter
        .u64_observable_gauge("worker.cpa.memory.usage")
        .with_unit("By")
        .with_description("Current resident memory of the isolated CPA sidecar process")
        .with_callback(|observer| {
            let snapshot = crate::infrastructure::cpa::runtime_snapshot();
            if let Some(pid) = snapshot.pid
                && let Ok(rss) = crate::infrastructure::cpa::sidecar::cpa_process_rss_bytes(pid)
            {
                observer.observe(rss, &[]);
            }
        })
        .build();
}
