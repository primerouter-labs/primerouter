//! Immutable host text that one call reads on demand instead of receiving inside its invocation.
//!
//! A payload field of type `SourceText` is written as the text itself. Inside `Sourced` it is
//! instead registered with the call as one of its sources and written as that source's slot, four
//! big-endian bytes. The module reads a slot's text through the `source` imports, so nothing of the
//! text is copied into the module until it asks for those bytes.
//!
//! A reply writes a `SourceText` field as its own text, or as a plan: an array whose elements are
//! new text or `[slot, offset, length]`, a byte range of a source the call carried. The host
//! decodes a plan inside `resolve`, which holds the call's sources. A plan that is exactly one
//! whole source is that source, with no copy; any other plan is joined once.
use crate::rope::{Part, Rope};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de, ser::SerializeSeq};
use std::{
    borrow::{Borrow, Cow},
    cell::{Cell, RefCell},
    fmt,
    sync::Arc,
};

thread_local! {
    static COLLECTING: RefCell<Option<Vec<SourceText>>> = const { RefCell::new(None) };
    static SOURCED: Cell<bool> = const { Cell::new(false) };
    static RESOLVING: RefCell<Option<Vec<SourceText>>> = const { RefCell::new(None) };
}

/// Encode a call's payload and return the sources it registered, in slot order.
pub fn collect<R>(encode: impl FnOnce() -> R) -> (R, Vec<SourceText>) {
    struct Restore(Option<Vec<SourceText>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            COLLECTING.with(|current| *current.borrow_mut() = self.0.take());
        }
    }
    let previous = COLLECTING.with(|current| current.borrow_mut().replace(Vec::new()));
    let restore = Restore(previous);
    let result = encode();
    let sources = COLLECTING
        .with(|current| current.borrow_mut().take())
        .unwrap_or_default();
    drop(restore);
    (result, sources)
}

/// Decode a reply whose plans refer to `sources`, the sources its call carried.
pub fn resolve<R>(sources: &[SourceText], decode: impl FnOnce() -> R) -> R {
    struct Restore(Option<Vec<SourceText>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            RESOLVING.with(|current| *current.borrow_mut() = self.0.take());
        }
    }
    let previous = RESOLVING.with(|current| current.borrow_mut().replace(sources.to_vec()));
    let _restore = Restore(previous);
    decode()
}

/// A payload whose `SourceText` fields are carried as sources of the call.
pub struct Sourced<T>(pub T);

/// A JSON document retained as text. The guest walks its source as JSON rather
/// than treating it as a logical string or receiving an eagerly decoded DOM.
#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct SourceJson(pub SourceText);

impl From<SourceText> for SourceJson {
    fn from(text: SourceText) -> Self {
        Self(text)
    }
}

impl From<String> for SourceJson {
    fn from(text: String) -> Self {
        Self(SourceText::from(text))
    }
}

impl From<&str> for SourceJson {
    fn from(text: &str) -> Self {
        Self(SourceText::from(text))
    }
}

impl Serialize for SourceJson {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if !collecting() {
            return serializer.serialize_str(self.0.as_str());
        }
        let slot = register(&self.0)
            .ok_or_else(|| serde::ser::Error::custom("JSON source cannot be registered"))?;
        let mut reference = [b'J'; 5];
        reference[1..].copy_from_slice(&slot.to_be_bytes());
        serializer.serialize_bytes(&reference)
    }
}

impl<T> Borrow<T> for Sourced<T> {
    fn borrow(&self) -> &T {
        &self.0
    }
}

impl<T: Serialize> Serialize for Sourced<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        struct Restore(bool);
        impl Drop for Restore {
            fn drop(&mut self) {
                SOURCED.with(|sourced| sourced.set(self.0));
            }
        }
        let _restore = Restore(SOURCED.with(|sourced| sourced.replace(true)));
        self.0.serialize(serializer)
    }
}

/// A range of a text the call shares, owning what it points into, for a consumer that keeps the
/// bytes after the text is gone (a request body being sent).
#[derive(Clone, Debug)]
pub struct SharedPart {
    owner: SharedPartOwner,
    start: usize,
    len: usize,
}

#[derive(Clone, Debug)]
enum SharedPartOwner {
    Text(Arc<String>),
    Rope { rope: Arc<Rope>, part: usize },
}

/// The transport view of a source: immutable text bytes or a range in a binary
/// source's base64 representation. Neither variant joins or encodes the body.
pub enum SourcePiece {
    Text(SharedPart),
    Base64 {
        bytes: bytes::Bytes,
        start: usize,
        len: usize,
    },
}

pub(crate) fn collecting() -> bool {
    SOURCED.with(Cell::get) && COLLECTING.with(|current| current.borrow().is_some())
}

pub(crate) fn register(source: &SourceText) -> Option<u32> {
    COLLECTING.with(|current| {
        let mut current = current.borrow_mut();
        let sources = current.as_mut()?;
        let slot = match sources.iter().position(|existing| existing.same(source)) {
            Some(slot) => slot,
            None => {
                sources.push(source.clone());
                sources.len() - 1
            }
        };
        u32::try_from(slot).ok()
    })
}

impl AsRef<[u8]> for SharedPart {
    fn as_ref(&self) -> &[u8] {
        let text = match &self.owner {
            SharedPartOwner::Text(text) => text.as_str(),
            SharedPartOwner::Rope { rope, part } => rope.parts()[*part].as_str(),
        };
        &text.as_bytes()[self.start..self.start + self.len]
    }
}

/// Text the host owns once and shares with everything that refers to it: one string, or a rope of
/// ranges of other strings and new text that is joined only for a consumer that needs one string.
#[derive(Clone)]
pub struct SourceText(Repr);

#[derive(Clone)]
enum Repr {
    Whole(Arc<String>),
    Slice {
        text: Arc<String>,
        start: usize,
        len: usize,
    },
    Rope(Arc<Rope>),
}

impl Default for SourceText {
    fn default() -> Self {
        Self(Repr::Whole(Arc::default()))
    }
}

impl SourceText {
    /// A binary source retained once and read as base64 only where consumed.
    pub fn base64(bytes: bytes::Bytes) -> Self {
        let text = Arc::new(crate::rope::Base64Text::new(bytes));
        let len = text.len();
        Self::from_parts(vec![Part::Base64 {
            text,
            start: 0,
            len,
        }])
    }

    /// The text made of `parts`: new text alone is that text, one range that is all of its text is
    /// that text, and anything else is a rope.
    pub fn from_parts(mut parts: Vec<Part>) -> Self {
        parts.retain(|part| !part.is_empty());
        if parts.len() == 1 {
            match parts.pop().expect("one part") {
                Part::Owned(text) => return text.into(),
                Part::Shared {
                    text,
                    start: 0,
                    len,
                } if len == text.len() => {
                    return Self(Repr::Whole(text));
                }
                Part::Shared { text, start, len } => return Self(Repr::Slice { text, start, len }),
                part => parts.push(part),
            }
        }
        match parts.len() {
            0 => Self::default(),
            _ => Self(Repr::Rope(Arc::new(Rope::new(parts)))),
        }
    }

    pub fn len(&self) -> usize {
        match &self.0 {
            Repr::Whole(text) => text.len(),
            Repr::Slice { len, .. } => *len,
            Repr::Rope(rope) => rope.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The text as one string. A rope is joined here, once, and keeps the result.
    pub fn as_str(&self) -> &str {
        match &self.0 {
            Repr::Whole(text) => text,
            Repr::Slice { text, start, len } => &text[*start..*start + *len],
            Repr::Rope(rope) => rope.joined(),
        }
    }

    /// The text as one shared string; a rope is joined here, once.
    pub fn into_arc(self) -> Arc<String> {
        match self.0 {
            Repr::Whole(text) => text,
            Repr::Slice { text, start, len } => Arc::new(text[start..start + len].to_string()),
            Repr::Rope(rope) => Arc::clone(rope.joined()),
        }
    }

    /// The text as it is made of: its strings in order, without joining them.
    pub fn parts(&self) -> Vec<&str> {
        match &self.0 {
            Repr::Whole(text) => vec![text.as_str()],
            Repr::Slice { text, start, len } => vec![&text[*start..*start + *len]],
            Repr::Rope(rope) => rope.parts().iter().map(Part::as_str).collect(),
        }
    }

    /// The pieces of the text as handles that own what they point into: ranges of the strings the
    /// text is made of, shared and not copied. Generated pieces retain their rope owner.
    pub fn shared_parts(&self) -> Vec<SourcePiece> {
        match &self.0 {
            Repr::Whole(text) => vec![SourcePiece::Text(SharedPart {
                owner: SharedPartOwner::Text(Arc::clone(text)),
                start: 0,
                len: text.len(),
            })],
            Repr::Slice { text, start, len } => vec![SourcePiece::Text(SharedPart {
                owner: SharedPartOwner::Text(Arc::clone(text)),
                start: *start,
                len: *len,
            })],
            Repr::Rope(rope) => rope
                .parts()
                .iter()
                .enumerate()
                .map(|(index, part)| match part {
                    Part::Shared { text, start, len } => SourcePiece::Text(SharedPart {
                        owner: SharedPartOwner::Text(Arc::clone(text)),
                        start: *start,
                        len: *len,
                    }),
                    Part::Owned(text) => SourcePiece::Text(SharedPart {
                        len: text.len(),
                        owner: SharedPartOwner::Rope {
                            rope: Arc::clone(rope),
                            part: index,
                        },
                        start: 0,
                    }),
                    Part::Base64 { text, start, len } => SourcePiece::Base64 {
                        bytes: text.bytes().clone(),
                        start: *start,
                        len: *len,
                    },
                })
                .collect(),
        }
    }

    /// The text with the large strings in it left out: the same JSON document, those strings
    /// empty. A text that is not a rope has none left out.
    pub fn skeleton(&self) -> &str {
        match &self.0 {
            Repr::Whole(text) => text,
            Repr::Slice { text, start, len } => &text[*start..*start + *len],
            Repr::Rope(rope) => rope.skeleton(),
        }
    }

    /// Whether both are the very same text, not only equal.
    pub fn same(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Repr::Whole(left), Repr::Whole(right)) => Arc::ptr_eq(left, right),
            (
                Repr::Slice {
                    text: a,
                    start: sa,
                    len: la,
                },
                Repr::Slice {
                    text: b,
                    start: sb,
                    len: lb,
                },
            ) => Arc::ptr_eq(a, b) && sa == sb && la == lb,
            (Repr::Rope(left), Repr::Rope(right)) => {
                Arc::ptr_eq(left, right) || {
                    left.parts().len() == right.parts().len()
                        && left
                            .parts()
                            .iter()
                            .zip(right.parts())
                            .all(|(a, b)| match (a, b) {
                                (
                                    Part::Shared {
                                        text: a,
                                        start: sa,
                                        len: la,
                                    },
                                    Part::Shared {
                                        text: b,
                                        start: sb,
                                        len: lb,
                                    },
                                ) => Arc::ptr_eq(a, b) && sa == sb && la == lb,
                                (
                                    Part::Base64 {
                                        text: a,
                                        start: sa,
                                        len: la,
                                    },
                                    Part::Base64 {
                                        text: b,
                                        start: sb,
                                        len: lb,
                                    },
                                ) => Arc::ptr_eq(a, b) && sa == sb && la == lb,
                                (Part::Owned(a), Part::Owned(b)) => a == b,
                                _ => false,
                            })
                }
            }
            _ => false,
        }
    }

    /// Stream the exact text to a standard writer with bounded scratch space.
    pub fn write_to(&self, writer: &mut impl std::io::Write) -> std::io::Result<()> {
        let mut buffer = [0u8; 8192];
        let mut at = 0;
        while at < self.len() {
            let take = (self.len() - at).min(buffer.len());
            assert!(self.read(at, &mut buffer[..take]));
            writer.write_all(&buffer[..take])?;
            at += take;
        }
        Ok(())
    }

    /// Copy `dst.len()` bytes from `start` into `dst`; false when they are not all in the text.
    pub fn read(&self, start: usize, dst: &mut [u8]) -> bool {
        match &self.0 {
            Repr::Whole(text) => match start
                .checked_add(dst.len())
                .and_then(|end| text.as_bytes().get(start..end))
            {
                Some(bytes) => {
                    dst.copy_from_slice(bytes);
                    true
                }
                None => false,
            },
            Repr::Slice {
                text,
                start: base,
                len,
            } => {
                if start.checked_add(dst.len()).is_none_or(|end| end > *len) {
                    return false;
                }
                dst.copy_from_slice(&text.as_bytes()[base + start..base + start + dst.len()]);
                true
            }
            Repr::Rope(rope) => rope.read(start, dst),
        }
    }

    /// The parts that are `len` bytes from `start`, for a text made of ranges of this one.
    pub fn slice_parts(&self, start: usize, len: usize) -> Option<Vec<Part>> {
        match &self.0 {
            Repr::Whole(text) => {
                text.get(start..start.checked_add(len)?)?;
                Some(vec![Part::Shared {
                    text: Arc::clone(text),
                    start,
                    len,
                }])
            }
            Repr::Slice {
                text,
                start: base,
                len: total,
            } => {
                if start.checked_add(len)? > *total {
                    return None;
                }
                text.get(base + start..base + start + len)?;
                Some(vec![Part::Shared {
                    text: Arc::clone(text),
                    start: base + start,
                    len,
                }])
            }
            Repr::Rope(rope) => rope.slice(start, len),
        }
    }

    /// The rope this text is, when it is one.
    pub fn rope(&self) -> Option<&Arc<Rope>> {
        match &self.0 {
            Repr::Whole(_) | Repr::Slice { .. } => None,
            Repr::Rope(rope) => Some(rope),
        }
    }
}

impl PartialEq for SourceText {
    fn eq(&self, other: &Self) -> bool {
        if self.same(other) {
            return true;
        }
        if self.len() != other.len() {
            return false;
        }
        let mut left = [0u8; 8192];
        let mut right = [0u8; 8192];
        let mut at = 0;
        while at < self.len() {
            let take = (self.len() - at).min(left.len());
            if !self.read(at, &mut left[..take])
                || !other.read(at, &mut right[..take])
                || left[..take] != right[..take]
            {
                return false;
            }
            at += take;
        }
        true
    }
}

impl Eq for SourceText {}

impl std::hash::Hash for SourceText {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        // Hashing is an explicit contiguous-text consumer; source registration and sending use
        // source handles instead.
        self.as_str().hash(state);
    }
}

impl From<Arc<String>> for SourceText {
    fn from(text: Arc<String>) -> Self {
        Self(Repr::Whole(text))
    }
}

impl From<String> for SourceText {
    fn from(text: String) -> Self {
        Self(Repr::Whole(Arc::new(text)))
    }
}

impl From<&str> for SourceText {
    fn from(text: &str) -> Self {
        Self(Repr::Whole(Arc::new(text.to_string())))
    }
}

impl fmt::Debug for SourceText {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Repr::Whole(text) => fmt::Debug::fmt(text, formatter),
            Repr::Slice { len, .. } => formatter
                .debug_struct("SourceSlice")
                .field("len", len)
                .finish(),
            Repr::Rope(rope) => fmt::Debug::fmt(rope, formatter),
        }
    }
}

impl Serialize for SourceText {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if !SOURCED.with(Cell::get) {
            return serializer.serialize_str(self.as_str());
        }
        let slot = register(self)
            .ok_or_else(|| serde::ser::Error::custom("source text outside a call's encoding"))?;
        serializer.serialize_bytes(&slot.to_be_bytes())
    }
}

impl<'de> Deserialize<'de> for SourceText {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> de::Visitor<'de> for Visitor {
            type Value = SourceText;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a string or a plan of source ranges and text")
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<SourceText, E> {
                Ok(text.into())
            }

            fn visit_string<E: de::Error>(self, text: String) -> Result<SourceText, E> {
                Ok(text.into())
            }

            fn visit_seq<A: de::SeqAccess<'de>>(
                self,
                mut parts: A,
            ) -> Result<SourceText, A::Error> {
                let sources = RESOLVING
                    .with(|current| current.borrow().clone())
                    .ok_or_else(|| de::Error::custom("body plan without the call's sources"))?;
                let mut collected = Vec::new();
                while let Some(part) = parts.next_element::<OwnedPart>()? {
                    collected.push(part);
                }
                // One whole source is that source, with no copy.
                if let [OwnedPart::Source { slot, start, len }] = collected.as_slice() {
                    let source = source_of::<A::Error>(&sources, *slot)?;
                    if *start == 0 && *len == source.len() as u64 {
                        return Ok(source.clone());
                    }
                }
                let mut plan = Vec::with_capacity(collected.len());
                for part in collected {
                    match part {
                        OwnedPart::Text(text) => plan.push(Part::Owned(text)),
                        OwnedPart::Source { slot, start, len } => {
                            let source = source_of::<A::Error>(&sources, slot)?;
                            let pieces = usize::try_from(start)
                                .ok()
                                .zip(usize::try_from(len).ok())
                                .and_then(|(start, len)| source.slice_parts(start, len))
                                .ok_or_else(|| {
                                    de::Error::custom(
                                        "body plan part is outside its source or splits a character",
                                    )
                                })?;
                            plan.extend(pieces);
                        }
                    }
                }
                Ok(SourceText::from_parts(plan))
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

fn source_of<'a, E: de::Error>(sources: &'a [SourceText], slot: u32) -> Result<&'a SourceText, E> {
    sources
        .get(slot as usize)
        .ok_or_else(|| E::custom("body plan names a source the call did not carry"))
}

enum OwnedPart {
    Text(String),
    Source { slot: u32, start: u64, len: u64 },
}

impl<'de> Deserialize<'de> for OwnedPart {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> de::Visitor<'de> for Visitor {
            type Value = OwnedPart;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("text or [slot, offset, length]")
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<OwnedPart, E> {
                Ok(OwnedPart::Text(text.to_string()))
            }

            fn visit_string<E: de::Error>(self, text: String) -> Result<OwnedPart, E> {
                Ok(OwnedPart::Text(text))
            }

            fn visit_seq<A: de::SeqAccess<'de>>(self, mut items: A) -> Result<OwnedPart, A::Error> {
                let slot = items
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(0, &self))?;
                let start = items
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(1, &self))?;
                let len = items
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(2, &self))?;
                Ok(OwnedPart::Source { slot, start, len })
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

/// What a module reads of a `SourceText` or `SourceJson` field: the text itself, or the slot of a source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BodyRef<'a> {
    Text(Cow<'a, str>),
    Source(u32),
}

impl<'a> BodyRef<'a> {
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text.as_ref()),
            Self::Source(_) => None,
        }
    }

    pub fn slot(&self) -> Option<u32> {
        match self {
            Self::Text(_) => None,
            Self::Source(slot) => Some(*slot),
        }
    }
}

impl<'de: 'a, 'a> Deserialize<'de> for BodyRef<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> de::Visitor<'de> for Visitor {
            type Value = BodyRef<'de>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("text or a source slot")
            }

            fn visit_borrowed_str<E: de::Error>(self, text: &'de str) -> Result<BodyRef<'de>, E> {
                Ok(BodyRef::Text(Cow::Borrowed(text)))
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<BodyRef<'de>, E> {
                Ok(BodyRef::Text(Cow::Owned(text.to_owned())))
            }

            fn visit_string<E: de::Error>(self, text: String) -> Result<BodyRef<'de>, E> {
                Ok(BodyRef::Text(Cow::Owned(text)))
            }

            fn visit_bytes<E: de::Error>(self, slot: &[u8]) -> Result<BodyRef<'de>, E> {
                match slot {
                    [a, b, c, d] => Ok(BodyRef::Source(u32::from_be_bytes([*a, *b, *c, *d]))),
                    [b'J', a, b, c, d] => {
                        Ok(BodyRef::Source(u32::from_be_bytes([*a, *b, *c, *d])))
                    }
                    _ => Err(E::invalid_length(
                        slot.len(),
                        &"a four-byte source slot or five-byte JSON source slot",
                    )),
                }
            }

            fn visit_borrowed_bytes<E: de::Error>(
                self,
                slot: &'de [u8],
            ) -> Result<BodyRef<'de>, E> {
                self.visit_bytes(slot)
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

/// One part of a body a module returns: new text, or a byte range of a source of its call.
#[derive(Debug)]
pub enum PlanPart<'a> {
    Text(Cow<'a, str>),
    Source { slot: u32, start: u64, len: u64 },
}

/// The reply form of a `SourceText` field.
#[derive(Debug)]
pub enum BodyOut<'a> {
    Text(Cow<'a, str>),
    Plan(Vec<PlanPart<'a>>),
}

impl<'a> From<Cow<'a, str>> for BodyOut<'a> {
    fn from(text: Cow<'a, str>) -> Self {
        Self::Text(text)
    }
}

impl<'a> From<&'a str> for BodyOut<'a> {
    fn from(text: &'a str) -> Self {
        Self::Text(Cow::Borrowed(text))
    }
}

impl From<String> for BodyOut<'_> {
    fn from(text: String) -> Self {
        Self::Text(Cow::Owned(text))
    }
}

impl Serialize for BodyOut<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Text(text) => serializer.serialize_str(text),
            Self::Plan(parts) => {
                let mut out = serializer.serialize_seq(Some(parts.len()))?;
                for part in parts {
                    match part {
                        PlanPart::Text(text) => out.serialize_element(text.as_ref())?,
                        PlanPart::Source { slot, start, len } => {
                            out.serialize_element(&(*slot, *start, *len))?
                        }
                    }
                }
                out.end()
            }
        }
    }
}
