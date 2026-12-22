//! References into content already held by the consumer. There is no history cache here.
//! A submitted request resolves against a fresh borrowed snapshot and executes immediately.
//! Only expired references require definitions. Availability travels with the prior response.
use primerouter_compat_contract::source::SourceText;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    io::{self, Read},
};

const MAGIC: &[u8] = b"PRNCNT01";
// The FastCDC author's 4/16/64 KiB example parameters. These select chunk boundaries
// and the streaming scanner's working buffer, not a request or retention limit.
const MIN_CHUNK: usize = 4 * 1024;
const AVG_CHUNK: usize = 16 * 1024;
const MAX_CHUNK: usize = 64 * 1024;

#[derive(Debug)]
pub enum Error {
    State(&'static str),
    Io(io::Error),
    Json(serde_json::Error),
    Encode(rmp_serde::encode::Error),
    Decode(rmp_serde::decode::Error),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::State(message) => f.write_str(message),
            Self::Io(e) => write!(f, "read retained content: {e}"),
            Self::Json(e) => write!(f, "decode complete request content: {e}"),
            Self::Encode(e) => write!(f, "encode content exchange: {e}"),
            Self::Decode(e) => write!(f, "decode content exchange: {e}"),
        }
    }
}
impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::State(_) => None,
            Self::Io(e) => Some(e),
            Self::Json(e) => Some(e),
            Self::Encode(e) => Some(e),
            Self::Decode(e) => Some(e),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Part {
    Literal(#[serde(with = "serde_bytes")] Vec<u8>),
    Reference(String),
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Frame {
    Submit {
        id: String,
        parts: Vec<Part>,
        offers: Vec<String>,
    },
    Need {
        id: String,
        hashes: Vec<String>,
    },
    Define {
        id: String,
        parts: Vec<Part>,
    },
}

pub fn encode(frame: &Frame) -> Result<Vec<u8>, Error> {
    let mut bytes = MAGIC.to_vec();
    rmp_serde::encode::write(&mut bytes, frame).map_err(Error::Encode)?;
    Ok(bytes)
}
pub fn decode(bytes: &[u8]) -> Result<Option<Frame>, Error> {
    if !bytes.starts_with(MAGIC) {
        return Ok(None);
    }
    rmp_serde::from_slice(&bytes[MAGIC.len()..])
        .map(Some)
        .map_err(Error::Decode)
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Only the current send owns its serialized content. Nothing remains in the session.
pub struct Outgoing {
    bytes: Vec<u8>,
    chunks: Vec<(String, std::ops::Range<usize>)>,
}
impl Outgoing {
    pub fn new(value: &impl Serialize) -> Result<Self, Error> {
        let bytes = serde_json::to_vec(value).map_err(Error::Json)?;
        let chunks = fastcdc::v2020::FastCDC::new(&bytes, MIN_CHUNK, AVG_CHUNK, MAX_CHUNK)
            .map(|chunk| {
                let range = chunk.offset..chunk.offset + chunk.length;
                (hash(&bytes[range.clone()]), range)
            })
            .collect();
        Ok(Self { bytes, chunks })
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn offers(&self) -> Vec<String> {
        self.chunks
            .iter()
            .map(|(id, _)| id.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
    pub fn reference_bytes(&self, available: &[String]) -> usize {
        let available: BTreeSet<_> = available.iter().collect();
        self.chunks
            .iter()
            .filter(|(id, _)| available.contains(id))
            .map(|(_, range)| range.len())
            .sum()
    }
    pub fn plan(&self, available: &[String]) -> Vec<Part> {
        let available: BTreeSet<_> = available.iter().collect();
        self.chunks
            .iter()
            .map(|(id, range)| {
                if available.contains(id) {
                    Part::Reference(id.clone())
                } else {
                    Part::Literal(self.bytes[range.clone()].to_vec())
                }
            })
            .collect()
    }
    pub fn definitions(&self, requested: &[String]) -> Result<Vec<Part>, Error> {
        requested
            .iter()
            .map(|id| {
                let (_, range) = self
                    .chunks
                    .iter()
                    .find(|(key, _)| key == id)
                    .ok_or(Error::State("peer requested content outside this request"))?;
                Ok(Part::Literal(self.bytes[range.clone()].to_vec()))
            })
            .collect()
    }
}

struct SourceReader<'a> {
    source: &'a SourceText,
    offset: usize,
}
impl Read for SourceReader<'_> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let count = output.len().min(self.source.len() - self.offset);
        if !self.source.read(self.offset, &mut output[..count]) {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "retained source read failed",
            ));
        }
        self.offset += count;
        Ok(count)
    }
}

/// The index borrows the supplied snapshot; it cannot keep sources alive after the call.
struct Index<'a> {
    sources: &'a [SourceText],
    blocks: BTreeMap<String, (usize, usize, usize)>,
}
impl<'a> Index<'a> {
    fn new(sources: &'a [SourceText], wanted: BTreeSet<String>) -> Result<Self, Error> {
        let mut index = Self {
            sources,
            blocks: BTreeMap::new(),
        };
        let mut wanted = wanted;
        for (slot, source) in sources.iter().enumerate() {
            if wanted.is_empty() {
                break;
            }
            let reader = SourceReader { source, offset: 0 };
            for chunk in fastcdc::v2020::StreamCDC::new(reader, MIN_CHUNK, AVG_CHUNK, MAX_CHUNK) {
                let chunk = chunk.map_err(|e| Error::Io(io::Error::other(e)))?;
                let id = hash(&chunk.data);
                if wanted.remove(&id) {
                    let offset = usize::try_from(chunk.offset)
                        .map_err(|_| Error::State("content offset exceeds address space"))?;
                    index.blocks.insert(id, (slot, offset, chunk.length));
                }
            }
        }
        Ok(index)
    }
}

pub fn available(sources: &[SourceText], offered: Vec<String>) -> Result<Vec<String>, Error> {
    Ok(Index::new(sources, offered.into_iter().collect())?
        .blocks
        .into_keys()
        .collect())
}

struct PlanReader<'a> {
    parts: &'a [Part],
    index: Index<'a>,
    part: usize,
    offset: usize,
}
impl Read for PlanReader<'_> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        while let Some(part) = self.parts.get(self.part) {
            let count = match part {
                Part::Literal(bytes) => {
                    let count = output.len().min(bytes.len() - self.offset);
                    output[..count].copy_from_slice(&bytes[self.offset..self.offset + count]);
                    count
                }
                Part::Reference(id) => {
                    let (slot, start, len) = self.index.blocks[id];
                    let count = output.len().min(len - self.offset);
                    if !self.index.sources[slot].read(start + self.offset, &mut output[..count]) {
                        return Err(io::Error::new(
                            io::ErrorKind::UnexpectedEof,
                            "resolved source read failed",
                        ));
                    }
                    count
                }
            };
            if count == 0 {
                self.part += 1;
                self.offset = 0;
            } else {
                self.offset += count;
                return Ok(count);
            }
        }
        Ok(0)
    }
}

/// Only incomplete current input is retained. Completed input leaves this receiver immediately.
pub struct Receiver<T> {
    pending: Option<(String, Vec<Part>, Vec<String>)>,
    value: std::marker::PhantomData<T>,
}

pub enum Received<T> {
    Complete {
        id: String,
        value: T,
        offers: Vec<String>,
    },
    Need(Frame),
}
impl<T> Default for Receiver<T> {
    fn default() -> Self {
        Self {
            pending: None,
            value: std::marker::PhantomData,
        }
    }
}
impl<T: DeserializeOwned> Receiver<T> {
    pub fn receive(&mut self, frame: Frame, sources: &[SourceText]) -> Result<Received<T>, Error> {
        match frame {
            Frame::Submit { id, parts, offers } => {
                if self.pending.is_some() {
                    return Err(Error::State(
                        "previous request is awaiting content definitions",
                    ));
                }
                self.pending = Some((id, parts, offers));
                self.finish(sources)
            }
            Frame::Define {
                id,
                parts: definitions,
            } => {
                let (pending_id, parts, _) = self.pending.as_mut().ok_or(Error::State(
                    "content definition without an incomplete request",
                ))?;
                if *pending_id != id {
                    return Err(Error::State("content definition request mismatch"));
                }
                for definition in definitions {
                    let Part::Literal(bytes) = definition else {
                        return Err(Error::State(
                            "content definition must contain literal bytes",
                        ));
                    };
                    let id = hash(&bytes);
                    let mut used = false;
                    for part in parts.iter_mut() {
                        if matches!(part, Part::Reference(key) if *key == id) {
                            *part = Part::Literal(bytes.clone());
                            used = true;
                        }
                    }
                    if !used {
                        return Err(Error::State(
                            "content definition does not match a requested reference",
                        ));
                    }
                }
                self.finish(sources)
            }
            Frame::Need { .. } => Err(Error::State(
                "unexpected content response on request channel",
            )),
        }
    }
    fn finish(&mut self, sources: &[SourceText]) -> Result<Received<T>, Error> {
        let (id, parts, offers) = self
            .pending
            .take()
            .ok_or(Error::State("no incomplete content"))?;
        let wanted: BTreeSet<_> = parts
            .iter()
            .filter_map(|part| match part {
                Part::Reference(id) => Some(id.clone()),
                _ => None,
            })
            .collect();
        let index = Index::new(sources, wanted.clone())?;
        let missing = wanted
            .into_iter()
            .filter(|id| !index.blocks.contains_key(id))
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            self.pending = Some((id.clone(), parts, offers));
            return Ok(Received::Need(Frame::Need {
                id,
                hashes: missing,
            }));
        }
        let reader = PlanReader {
            parts: &parts,
            index,
            part: 0,
            offset: 0,
        };
        let value = serde_json::from_reader(io::BufReader::new(reader)).map_err(Error::Json)?;
        Ok(Received::Complete { id, value, offers })
    }
}
