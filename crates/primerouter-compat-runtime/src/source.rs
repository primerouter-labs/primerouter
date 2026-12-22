//! The `source` imports: read-only access to the immutable texts one call carries.
//!
//! A call's payload may carry texts as sources instead of copying them into the module
//! (`primerouter_compat_contract::source`). The module reads a slot's bytes with `read`, and asks
//! for the members of a JSON object or the elements of a JSON array in a slot with `children`, so
//! it can walk a large document and read only the values it needs. Both imports only read the
//! texts this call carries; they open no file, network, credential or other host state.
//!
//! `children` returns the encoded size and keeps the encoding until `take` copies it into
//! module memory, because an import cannot call back into the module's allocator.
use serde::de::{Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::value::RawValue;
use primerouter_compat_contract::source::SourceText;
use std::{borrow::Cow, fmt};
use wasmtime::{Caller, Engine, Linker, StoreLimits};

pub(crate) const MODULE: &str = "source";
pub(crate) const IMPORTS: [&str; 4] = ["len", "read", "children", "take"];

const UNKNOWN_SOURCE: i32 = -1;
const OUT_OF_RANGE: i32 = -2;
const MEMORY: i32 = -3;
const NOT_A_CONTAINER: i32 = -4;

/// What a call's Store holds: its limits and the texts its payload carried.
pub(crate) struct HostState {
    pub(crate) limits: StoreLimits,
    pub(crate) sources: Vec<SourceText>,
    pending: Vec<u8>,
    pub(crate) stats: SourceStats,
}

/// What the module asked of the call's sources since its session began.
#[derive(Clone, Copy, Debug, Default)]
pub struct SourceStats {
    /// Calls to `read` and the bytes they copied into module memory.
    pub reads: u64,
    pub read_bytes: u64,
    /// The longest single `read`.
    pub largest_read: u64,
    /// Calls to `children`.
    pub children: u64,
}

impl HostState {
    pub(crate) fn new(limits: StoreLimits) -> Self {
        Self {
            limits,
            sources: Vec::new(),
            pending: Vec::new(),
            stats: SourceStats::default(),
        }
    }

    pub(crate) fn clear_call_buffers(&mut self) {
        self.sources.clear();
        self.pending = Vec::new();
    }
}

pub(crate) fn linker(engine: &Engine) -> Result<Linker<HostState>, wasmtime::Error> {
    let mut linker = Linker::new(engine);
    linker.func_wrap(
        MODULE,
        "len",
        |caller: Caller<'_, HostState>, slot: u32| -> u64 {
            caller
                .data()
                .sources
                .get(slot as usize)
                .map_or(u64::MAX, |source| source.len() as u64)
        },
    )?;
    linker.func_wrap(
        MODULE,
        "read",
        |mut caller: Caller<'_, HostState>, slot: u32, offset: u64, len: u32, dst: u32| -> i32 {
            let Some(source) = caller.data().sources.get(slot as usize).cloned() else {
                return UNKNOWN_SOURCE;
            };
            let Ok(offset) = usize::try_from(offset) else {
                return OUT_OF_RANGE;
            };
            let Some(memory) = caller.get_export("memory").and_then(|export| export.into_memory())
            else {
                return MEMORY;
            };
            let start = dst as usize;
            // Copied from the source straight into module memory, whole text or rope.
            let copied = match memory
                .data_mut(&mut caller)
                .get_mut(start..start + len as usize)
            {
                Some(target) => source.read(offset, target),
                None => return MEMORY,
            };
            if !copied {
                return OUT_OF_RANGE;
            }
            let stats = &mut caller.data_mut().stats;
            stats.reads += 1;
            stats.read_bytes += u64::from(len);
            stats.largest_read = stats.largest_read.max(u64::from(len));
            0
        },
    )?;
    linker.func_wrap(
        MODULE,
        "children",
        |mut caller: Caller<'_, HostState>, slot: u32, offset: u64, len: u64| -> i64 {
            let Some(source) = caller.data().sources.get(slot as usize).cloned() else {
                return i64::from(UNKNOWN_SOURCE);
            };
            let (Ok(offset), Ok(len)) = (usize::try_from(offset), usize::try_from(len)) else {
                return i64::from(OUT_OF_RANGE);
            };
            caller.data_mut().stats.children += 1;
            // The structure of the text is read from its skeleton, which has the large strings of
            // a rope left out; the answer is in positions of the text itself.
            let encoded = match source.rope() {
                None => {
                    let Some(text) = offset
                        .checked_add(len)
                        .and_then(|end| source.as_str().get(offset..end))
                    else {
                        return i64::from(OUT_OF_RANGE);
                    };
                    children(source.as_str(), text, &|at| at as u64)
                }
                Some(rope) => {
                    let (Some(from), Some(to)) = (
                        rope.to_skeleton(offset),
                        offset.checked_add(len).and_then(|end| rope.to_skeleton(end)),
                    ) else {
                        return i64::from(OUT_OF_RANGE);
                    };
                    let Some(text) = rope.skeleton().get(from..to) else {
                        return i64::from(OUT_OF_RANGE);
                    };
                    children(rope.skeleton(), text, &|at| rope.to_rope(at) as u64)
                }
            };
            match encoded {
                Ok(encoded) => {
                    let size = encoded.len() as i64;
                    caller.data_mut().pending = encoded;
                    size
                }
                Err(_) => i64::from(NOT_A_CONTAINER),
            }
        },
    )?;
    linker.func_wrap(
        MODULE,
        "take",
        |mut caller: Caller<'_, HostState>, dst: u32, cap: u32| -> i32 {
            let pending = std::mem::take(&mut caller.data_mut().pending);
            if pending.len() != cap as usize {
                return OUT_OF_RANGE;
            }
            copy_into(&mut caller, dst, &pending)
        },
    )?;
    Ok(linker)
}

fn copy_into(caller: &mut Caller<'_, HostState>, dst: u32, bytes: &[u8]) -> i32 {
    let Some(memory) = caller.get_export("memory").and_then(|export| export.into_memory()) else {
        return MEMORY;
    };
    let start = dst as usize;
    match memory
        .data_mut(&mut *caller)
        .get_mut(start..start + bytes.len())
    {
        Some(target) => {
            target.copy_from_slice(bytes);
            0
        }
        None => MEMORY,
    }
}

/// The members of the JSON object, or the elements of the JSON array, that is `text`, a part of
/// `base`: `u32` count, then per child its `u64` offset, `u64` length, the first byte of its
/// value, a flag byte (1: a string written without an escape), `u32` key length (`u32::MAX` for an
/// array element) and the decoded key's bytes. Little endian. A child is the exact text of its
/// value, found by the standard parser, which skips its content. Positions in `base` are given
/// as `position` turns them, so a text that is read through a skeleton answers in its own.
fn children(
    base: &str,
    text: &str,
    position: &dyn Fn(usize) -> u64,
) -> Result<Vec<u8>, serde_json::Error> {
    struct Children<'s> {
        base: &'s str,
        position: &'s dyn Fn(usize) -> u64,
    }

    impl Children<'_> {
        /// Where the value begins and how long it is, in the text's own positions.
        fn span(&self, raw: &RawValue) -> (u64, u64) {
            let at = raw.get().as_ptr() as usize - self.base.as_ptr() as usize;
            let start = (self.position)(at);
            (start, (self.position)(at + raw.get().len()) - start)
        }

        fn push(out: &mut Vec<u8>, span: (u64, u64), raw: &str, key: Option<&str>) {
            out.extend_from_slice(&span.0.to_le_bytes());
            out.extend_from_slice(&span.1.to_le_bytes());
            // The first byte tells the kind of value. A string written without an escape is,
            // between its quotes, the very text the standard encoder writes back for it.
            out.push(raw.as_bytes()[0]);
            out.push(u8::from(raw.starts_with('"') && !raw.contains('\\')));
            match key {
                Some(key) => {
                    out.extend_from_slice(&(key.len() as u32).to_le_bytes());
                    out.extend_from_slice(key.as_bytes());
                }
                None => out.extend_from_slice(&u32::MAX.to_le_bytes()),
            }
        }
    }

    impl<'de> Visitor<'de> for Children<'_> {
        type Value = Vec<u8>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a JSON object or array")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Vec<u8>, A::Error> {
            let mut out = vec![0; 4];
            let mut count = 0u32;
            while let Some(key) = map.next_key::<Cow<'de, str>>()? {
                let raw: &'de RawValue = map.next_value()?;
                Self::push(&mut out, self.span(raw), raw.get(), Some(&key));
                count += 1;
            }
            out[..4].copy_from_slice(&count.to_le_bytes());
            Ok(out)
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<u8>, A::Error> {
            let mut out = vec![0; 4];
            let mut count = 0u32;
            while let Some(raw) = seq.next_element::<&'de RawValue>()? {
                Self::push(&mut out, self.span(raw), raw.get(), None);
                count += 1;
            }
            out[..4].copy_from_slice(&count.to_le_bytes());
            Ok(out)
        }
    }

    serde_json::Deserializer::from_str(text).deserialize_any(Children { base, position })
}
