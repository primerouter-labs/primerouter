use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::token_count::{TokenCountEstimate, input_projection};
use crate::ports::token_count::ClientTokenCounter;

const MAX_ENCODER_CHUNK_BYTES: usize = 1024;

pub(crate) struct LocalTokenCounter {
    modern: &'static tiktoken_rs::CoreBPE,
    legacy: &'static tiktoken_rs::CoreBPE,
}

impl LocalTokenCounter {
    pub(crate) fn new() -> UserClientResult<Self> {
        let unavailable = || {
            UserClientError::new(
                UserClientApiStatus::TokenCounterUnavailable,
                "Local tokenizer initialization failed",
            )
        };
        let (modern, legacy) = std::thread::Builder::new()
            .name("primerouter-client-tokenizer".into())
            .stack_size(32 * 1024 * 1024)
            .spawn(|| {
                (
                    tiktoken_rs::o200k_base_singleton(),
                    tiktoken_rs::cl100k_base_singleton(),
                )
            })
            .map_err(|_| unavailable())?
            .join()
            .map_err(|_| unavailable())?;
        Ok(Self { modern, legacy })
    }
}

impl ClientTokenCounter for LocalTokenCounter {
    fn estimate(
        &self,
        model: &str,
        body: &serde_json::Value,
    ) -> UserClientResult<TokenCountEstimate> {
        let encoder = match tiktoken_rs::tokenizer::get_tokenizer(model) {
            Some(tiktoken_rs::tokenizer::Tokenizer::Cl100kBase) => self.legacy,
            _ => self.modern,
        };
        let (text, media) = input_projection(body);
        let mut remaining = text.as_str();
        let mut tokens = media;
        // Bound BPE work on long unbroken text; this endpoint reports an estimate.
        while !remaining.is_empty() {
            let mut end = remaining.len().min(MAX_ENCODER_CHUNK_BYTES);
            while !remaining.is_char_boundary(end) {
                end -= 1;
            }
            tokens = tokens.saturating_add(encoder.encode_ordinary(&remaining[..end]).len());
            remaining = &remaining[end..];
        }
        Ok(TokenCountEstimate {
            object: None,
            input_tokens: tokens.max(1),
        })
    }
}
