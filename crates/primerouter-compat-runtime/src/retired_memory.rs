//! Reclaim a terminal instance's dead pages while its complete reply is copied.
use crate::{RuntimeError, RuntimeStatus};

pub(super) fn release_outside_reply(
    memory: &mut [u8],
    reply_offset: usize,
    reply_len: usize,
) -> Result<(), RuntimeError> {
    let reply_end = reply_offset
        .checked_add(reply_len)
        .filter(|end| *end <= memory.len())
        .ok_or_else(|| {
            RuntimeError::message(
                RuntimeStatus::Memory,
                "retire instance",
                "module reply is outside linear memory",
            )
        })?;
    // These are native OS page boundaries, not an application size threshold.
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    let page_size = usize::try_from(page_size).map_err(|error| {
        RuntimeError::source(RuntimeStatus::Memory, "read native page size", error)
    })?;
    let prefix = reply_offset / page_size * page_size;
    let suffix = reply_end.div_ceil(page_size) * page_size;
    let end = memory.len() / page_size * page_size;
    release(&mut memory[..prefix])?;
    if suffix < end {
        release(&mut memory[suffix..end])?;
    }
    Ok(())
}

fn release(pages: &mut [u8]) -> Result<(), RuntimeError> {
    if pages.is_empty() {
        return Ok(());
    }
    // Wasmtime's linear mapping is OS-page aligned. The caller preserves every
    // page touching the validated reply and permanently retires the instance:
    // no guest allocator, cached document or other guest pointer is read again.
    let result =
        unsafe { libc::madvise(pages.as_mut_ptr().cast(), pages.len(), libc::MADV_DONTNEED) };
    if result != 0 {
        return Err(RuntimeError::source(
            RuntimeStatus::Memory,
            "release retired guest pages",
            std::io::Error::last_os_error(),
        ));
    }
    Ok(())
}
