use primerouter_compat_contract::request::InputTokenProjection;
use std::sync::OnceLock;

const TOKENIZER_INITIALIZATION_STACK_SIZE: usize = 32 * 1024 * 1024;
const FALLBACK_BYTES_PER_TOKEN: usize = 3;

static O200K_BASE: OnceLock<Option<&'static tiktoken_rs::CoreBPE>> = OnceLock::new();

#[derive(Debug, Clone)]
pub(crate) struct TokenizedText {
    pub(crate) token_byte_boundaries: std::sync::Arc<Vec<usize>>,
}

impl TokenizedText {
    pub(crate) fn token_count(&self) -> usize {
        self.token_byte_boundaries.len().saturating_sub(1)
    }
}

pub(crate) fn tokenize_text(text: &str) -> TokenizedText {
    o200k_base()
        .and_then(|bpe| tokenize_with_bpe(bpe, text))
        .unwrap_or_else(|| tokenize_conservatively(text))
}

pub(crate) fn estimate_text_tokens(text: &str) -> usize {
    o200k_base()
        .map(|bpe| bpe.count_with_special_tokens(text))
        .unwrap_or_else(|| tokenize_conservatively(text).token_count())
}

/// Private protocol interpretation supplies plain text and numeric reserves only.
/// These values are estimates for host input limits, never observed provider usage.
pub(crate) fn estimate_projected_input_tokens(projection: &InputTokenProjection) -> usize {
    projection
        .parts
        .iter()
        .fold(0_usize, |total, part| {
            let additional = usize::try_from(part.additional_tokens).unwrap_or(usize::MAX);
            let minimum = usize::try_from(part.minimum_tokens).unwrap_or(usize::MAX);
            total.saturating_add(
                estimate_text_tokens(&part.text)
                    .saturating_add(additional)
                    .max(minimum),
            )
        })
        .max(1)
}

fn o200k_base() -> Option<&'static tiktoken_rs::CoreBPE> {
    O200K_BASE
        .get_or_init(|| {
            let handle = std::thread::Builder::new()
                .name("primerouter-o200k-initializer".to_string())
                .stack_size(TOKENIZER_INITIALIZATION_STACK_SIZE)
                .spawn(tiktoken_rs::o200k_base_singleton)
                .ok()?;
            handle.join().ok()
        })
        .as_ref()
        .copied()
}

fn tokenize_with_bpe(bpe: &tiktoken_rs::CoreBPE, text: &str) -> Option<TokenizedText> {
    let tokens = bpe.encode_with_special_tokens(text);
    let mut reconstructed = Vec::with_capacity(text.len());
    let mut token_byte_boundaries = Vec::with_capacity(tokens.len() + 1);
    token_byte_boundaries.push(0);
    for bytes in bpe._decode_native_and_split(tokens) {
        reconstructed.extend_from_slice(&bytes);
        token_byte_boundaries.push(reconstructed.len());
    }
    (reconstructed == text.as_bytes()).then_some(TokenizedText {
        token_byte_boundaries: token_byte_boundaries.into(),
    })
}

fn tokenize_conservatively(text: &str) -> TokenizedText {
    let mut token_byte_boundaries = vec![0];
    let mut pending_bytes = 0;
    for (byte_index, character) in text.char_indices() {
        pending_bytes += character.len_utf8();
        if pending_bytes >= FALLBACK_BYTES_PER_TOKEN {
            token_byte_boundaries.push(byte_index + character.len_utf8());
            pending_bytes = 0;
        }
    }
    if token_byte_boundaries.last().copied() != Some(text.len()) {
        token_byte_boundaries.push(text.len());
    }
    TokenizedText {
        token_byte_boundaries: token_byte_boundaries.into(),
    }
}
