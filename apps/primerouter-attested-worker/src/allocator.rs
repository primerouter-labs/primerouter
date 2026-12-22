#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

// Use jemalloc's documented application configuration symbol. Unused dirty and
// muzzy pages are returned immediately rather than surviving a request burst.
#[used]
#[unsafe(export_name = "_rjem_malloc_conf")]
pub static ALLOCATOR_CONFIGURATION: Option<&'static std::ffi::c_char> = Some(unsafe {
    // SAFETY: the C string literal is NUL-terminated and has static storage.
    &*c"dirty_decay_ms:0,muzzy_decay_ms:0".as_ptr()
});
