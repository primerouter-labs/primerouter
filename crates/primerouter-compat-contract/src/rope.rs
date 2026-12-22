//! A text kept as the ranges of other texts it is made of and the new text between them.
//!
//! A module that changes a request returns a plan: ranges of the request it was given and the text
//! it wrote. Joining that into one string would copy every large string in it again, once per
//! change, although none of them changed. A `Rope` keeps the plan instead. It shares the texts its
//! ranges are part of, so the strings nobody changed exist once however many versions of the
//! request were made, and it is joined only for a consumer that needs one contiguous string.
//!
//! JSON indexing asks for a lazily constructed skeleton. Only large value-string contents
//! are omitted; keys, containers and the first original escape remain in their exact positions.
//! Logical text sources never request a skeleton, so constructing a base64/data-URL rope does
//! not encode it or allocate a second complete text.
use base64::Engine as _;
use std::sync::{Arc, OnceLock};

/// An immutable binary source viewed as base64. Windowed readers and transports
/// retain the bytes; only an explicit contiguous-text consumer fills `joined`.
#[derive(Debug)]
pub struct Base64Text {
    bytes: bytes::Bytes,
    joined: OnceLock<String>,
}

impl Base64Text {
    pub fn new(bytes: bytes::Bytes) -> Self {
        Self {
            bytes,
            joined: OnceLock::new(),
        }
    }

    pub fn bytes(&self) -> &bytes::Bytes {
        &self.bytes
    }

    pub fn len(&self) -> usize {
        self.bytes.len().div_ceil(3) * 4
    }

    pub fn as_str(&self) -> &str {
        self.joined
            .get_or_init(|| base64::engine::general_purpose::STANDARD.encode(&self.bytes))
    }

    /// Read an arbitrary range in the encoded view without encoding the whole source.
    pub fn read(&self, start: usize, dst: &mut [u8]) -> bool {
        if start
            .checked_add(dst.len())
            .is_none_or(|end| end > self.len())
        {
            return false;
        }
        let mut copied = 0;
        let mut buffer = [0u8; 4096];
        while copied < dst.len() {
            let at = start + copied;
            let from = at / 4 * 3;
            let end = (from + 3072).min(self.bytes.len());
            let written = base64::engine::general_purpose::STANDARD
                .encode_slice(&self.bytes[from..end], &mut buffer)
                .expect("base64 window fits");
            let skip = at % 4;
            let take = (written - skip).min(dst.len() - copied);
            dst[copied..copied + take].copy_from_slice(&buffer[skip..skip + take]);
            copied += take;
        }
        true
    }
}

/// Value-string content at least this large is left out of the JSON skeleton.
const ELIDED_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug)]
pub enum Part {
    /// `len` bytes of `text` from `start`; both ends are at character boundaries.
    Shared {
        text: Arc<String>,
        start: usize,
        len: usize,
    },
    Owned(String),
    Base64 {
        text: Arc<Base64Text>,
        start: usize,
        len: usize,
    },
}

impl Part {
    pub fn len(&self) -> usize {
        match self {
            Self::Shared { len, .. } | Self::Base64 { len, .. } => *len,
            Self::Owned(text) => text.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Shared { text, start, len } => &text[*start..*start + *len],
            Self::Owned(text) => text,
            Self::Base64 { text, start, len } => &text.as_str()[*start..*start + *len],
        }
    }

    fn read(&self, start: usize, dst: &mut [u8]) -> bool {
        match self {
            Self::Base64 {
                text, start: base, ..
            } => text.read(base + start, dst),
            _ => match self.as_str().as_bytes().get(start..start + dst.len()) {
                Some(bytes) => {
                    dst.copy_from_slice(bytes);
                    true
                }
                None => false,
            },
        }
    }
}

struct Elision {
    /// Where in the skeleton the left-out range would be.
    skeleton_at: usize,
    /// Where in the rope the left-out range begins.
    rope_at: usize,
    len: usize,
}

struct Skeleton {
    text: String,
    elisions: Vec<Elision>,
}

pub struct Rope {
    parts: Vec<Part>,
    /// Where each part begins.
    starts: Vec<usize>,
    len: usize,
    skeleton: OnceLock<Skeleton>,
    joined: OnceLock<Arc<String>>,
}

impl std::fmt::Debug for Rope {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Rope")
            .field("parts", &self.parts.len())
            .field("len", &self.len)
            .finish()
    }
}

impl Rope {
    /// The rope of `parts`, in order. Neighbouring new texts, and neighbouring ranges that are
    /// neighbours in the text they are part of, become one part.
    pub fn new(parts: Vec<Part>) -> Self {
        let mut merged: Vec<Part> = Vec::with_capacity(parts.len());
        for part in parts {
            if part.is_empty() {
                continue;
            }
            match (merged.last_mut(), part) {
                (Some(Part::Owned(last)), Part::Owned(next)) => last.push_str(&next),
                (
                    Some(Part::Shared { text, start, len }),
                    Part::Shared {
                        text: next_text,
                        start: next_start,
                        len: next_len,
                    },
                ) if Arc::ptr_eq(text, &next_text) && *start + *len == next_start => {
                    *len += next_len;
                }
                (_, part) => merged.push(part),
            }
        }
        // A generated segment becomes immutable shared storage before any later plan slices it.
        // Moving the String into the Arc retains its allocation; slice() then shares that owner.
        let parts = merged
            .into_iter()
            .map(|part| match part {
                Part::Owned(text) => {
                    let len = text.len();
                    Part::Shared {
                        text: Arc::new(text),
                        start: 0,
                        len,
                    }
                }
                part => part,
            })
            .collect::<Vec<_>>();
        let mut starts = Vec::with_capacity(parts.len());
        let mut len = 0;
        for part in &parts {
            starts.push(len);
            len += part.len();
        }
        Self {
            parts,
            starts,
            len,
            skeleton: OnceLock::new(),
            joined: OnceLock::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// The JSON structure with large value-string contents omitted. Escaped strings retain their
    /// first original escape, so an index never mistakes them for unescaped source strings.
    pub fn skeleton(&self) -> &str {
        &self.json_skeleton().text
    }

    fn json_skeleton(&self) -> &Skeleton {
        self.skeleton.get_or_init(|| {
            let mut cursor = Cursor::new(self);
            let mut elisions = Vec::new();
            while let Some(byte) = cursor.next() {
                if byte != b'"' {
                    continue;
                }
                let content_start = cursor.at;
                let Some((content_end, escape)) = cursor.string() else {
                    break;
                };
                while cursor
                    .peek()
                    .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
                {
                    cursor.next();
                }
                // A following colon identifies an object key. This is a span scan, not a JSON
                // parser: the existing standard Serde parser still reads the resulting structure.
                if cursor.peek() == Some(b':') || content_end - content_start < ELIDED_BYTES {
                    continue;
                }
                let mut omit = |start: usize, end: usize| {
                    if start < end {
                        elisions.push(Elision {
                            skeleton_at: 0,
                            rope_at: start,
                            len: end - start,
                        });
                    }
                };
                match escape {
                    None => omit(content_start, content_end),
                    Some((start, end, _)) => {
                        omit(content_start, start);
                        omit(end, content_end);
                    }
                }
            }
            let omitted: usize = elisions.iter().map(|span| span.len).sum();
            let mut text = Vec::with_capacity(self.len - omitted);
            let mut from = 0;
            for span in &mut elisions {
                self.append_bytes(from, span.rope_at, &mut text);
                span.skeleton_at = text.len();
                from = span.rope_at + span.len;
            }
            self.append_bytes(from, self.len, &mut text);
            Skeleton {
                text: String::from_utf8(text).expect("JSON string spans end at UTF-8 boundaries"),
                elisions,
            }
        })
    }

    fn append_bytes(&self, mut start: usize, end: usize, output: &mut Vec<u8>) {
        let mut buffer = [0u8; 8192];
        while start < end {
            let take = (end - start).min(buffer.len());
            assert!(self.read(start, &mut buffer[..take]));
            output.extend_from_slice(&buffer[..take]);
            start += take;
        }
    }

    /// The whole text as one string, made once and kept.
    pub fn joined(&self) -> &Arc<String> {
        self.joined.get_or_init(|| {
            let mut text = String::with_capacity(self.len);
            for part in &self.parts {
                if matches!(part, Part::Base64 { .. }) {
                    let mut buffer = [0u8; 4096];
                    let mut at = 0;
                    while at < part.len() {
                        let take = (part.len() - at).min(buffer.len());
                        assert!(part.read(at, &mut buffer[..take]));
                        text.push_str(
                            std::str::from_utf8(&buffer[..take]).expect("base64 is ASCII"),
                        );
                        at += take;
                    }
                } else {
                    text.push_str(part.as_str());
                }
            }
            Arc::new(text)
        })
    }

    /// Copy the bytes of `start..start + dst.len()` into `dst`; false when they are not all there.
    pub fn read(&self, start: usize, dst: &mut [u8]) -> bool {
        let Some(end) = start.checked_add(dst.len()).filter(|end| *end <= self.len) else {
            return false;
        };
        let mut at = start;
        let mut part = self
            .starts
            .partition_point(|begin| *begin <= at)
            .saturating_sub(1);
        while at < end {
            let from = at - self.starts[part];
            let take = (self.parts[part].len() - from).min(end - at);
            if !self.parts[part].read(from, &mut dst[at - start..at - start + take]) {
                return false;
            }
            at += take;
            part += 1;
        }
        true
    }

    /// The parts that are `len` bytes from `start`, or `None` when that is outside the rope or
    /// begins or ends inside a character.
    pub fn slice(&self, start: usize, len: usize) -> Option<Vec<Part>> {
        let end = start.checked_add(len).filter(|end| *end <= self.len)?;
        let mut out = Vec::new();
        let mut at = start;
        let mut part = self
            .starts
            .partition_point(|begin| *begin <= at)
            .saturating_sub(1);
        while at < end {
            let begin = self.starts[part];
            let take = (self.parts[part].len() - (at - begin)).min(end - at);
            match &self.parts[part] {
                Part::Shared { text, start, .. } => {
                    let from = start + (at - begin);
                    text.get(from..from + take)?;
                    out.push(Part::Shared {
                        text: Arc::clone(text),
                        start: from,
                        len: take,
                    });
                }
                Part::Owned(_) => {
                    unreachable!("Rope::new moves generated text into shared storage")
                }
                Part::Base64 { text, start, .. } => out.push(Part::Base64 {
                    text: Arc::clone(text),
                    start: start + at - begin,
                    len: take,
                }),
            }
            at += take;
            part += 1;
        }
        Some(out)
    }

    /// Where `rope_at` is in the skeleton; `None` inside a range the skeleton leaves out.
    pub fn to_skeleton(&self, rope_at: usize) -> Option<usize> {
        let mut left_out = 0;
        for elision in &self.json_skeleton().elisions {
            if elision.rope_at + elision.len <= rope_at {
                left_out += elision.len;
            } else if elision.rope_at < rope_at {
                return None;
            } else {
                break;
            }
        }
        Some(rope_at - left_out)
    }

    /// Where `skeleton_at` is in the rope.
    pub fn to_rope(&self, skeleton_at: usize) -> usize {
        let left_out: usize = self
            .json_skeleton()
            .elisions
            .iter()
            .take_while(|elision| elision.skeleton_at <= skeleton_at)
            .map(|elision| elision.len)
            .sum();
        skeleton_at + left_out
    }
}

/// Buffered byte access for quote/escape spans. It reads logical sources through the same
/// windowed path as a sender, including base64 ranges, without materializing their strings.
struct Cursor<'a> {
    rope: &'a Rope,
    at: usize,
    window_start: usize,
    window_len: usize,
    window: [u8; 8192],
}

impl<'a> Cursor<'a> {
    fn new(rope: &'a Rope) -> Self {
        Self {
            rope,
            at: 0,
            window_start: 0,
            window_len: 0,
            window: [0; 8192],
        }
    }

    fn peek(&mut self) -> Option<u8> {
        if self.at == self.rope.len {
            return None;
        }
        if self.at >= self.window_start + self.window_len {
            self.window_start = self.at;
            self.window_len = (self.rope.len - self.at).min(self.window.len());
            assert!(self.rope.read(self.at, &mut self.window[..self.window_len]));
        }
        Some(self.window[self.at - self.window_start])
    }

    fn next(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.at += 1;
        Some(byte)
    }

    /// Scan the bytes after an opening quote. Unicode escapes stay complete; when the retained
    /// escape is a high surrogate, its adjacent low-surrogate escape is retained with it.
    fn string(&mut self) -> Option<(usize, Option<(usize, usize, bool)>)> {
        let mut first_escape = None;
        loop {
            match self.next()? {
                b'"' => return Some((self.at - 1, first_escape)),
                b'\\' => {
                    let start = self.at - 1;
                    let mut unicode = None;
                    if self.next()? == b'u' {
                        let mut digits = [0; 4];
                        for digit in &mut digits {
                            *digit = self.next()?;
                        }
                        unicode = std::str::from_utf8(&digits)
                            .ok()
                            .and_then(|digits| u16::from_str_radix(digits, 16).ok());
                    }
                    match &mut first_escape {
                        None => {
                            first_escape = Some((
                                start,
                                self.at,
                                unicode.is_some_and(|value| (0xd800..=0xdbff).contains(&value)),
                            ))
                        }
                        Some((_, end, high))
                            if *high
                                && *end == start
                                && unicode
                                    .is_some_and(|value| (0xdc00..=0xdfff).contains(&value)) =>
                        {
                            *end = self.at;
                            *high = false;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
}
