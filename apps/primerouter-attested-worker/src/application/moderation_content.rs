use crate::domain::completion_request::CompletionRequest;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::token_estimator::{TokenizedText, tokenize_text};
use base64::engine::general_purpose::STANDARD;
use primerouter_compat_contract::{
    auxiliary::{AuxObserve, ModerationProjectionMode, ObserveOpInput, ObserveOpOutput},
    rope::Part,
    source::SourceText,
};
use primerouter_error_contract::ErrorCause;
use sha2::{Digest, Sha256};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum ModerationStage {
    Input,
}

impl ModerationStage {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Input => "INPUT",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ModerationImage {
    pub(crate) source: ImageSource,
    pub(crate) media_type: String,
    // Remote URLs identify the submitted reference; only embedded media binds content bytes.
    pub(crate) sha256: String,
}

/// Where an image of a review is.
#[derive(Debug, Clone)]
pub(crate) enum ImageSource {
    /// A data URL, remote URL or base64 text: a slice of the request body when the request carried
    /// it verbatim, so the image is not held a second time.
    Text(SourceText),
    /// The bytes of an image that came as bytes: a slice of the request body. Its data URL is
    /// written when the image is sent to the moderation model, not held for the whole review.
    Bytes(bytes::Bytes),
}

pub(crate) fn source_starts_with(source: &SourceText, prefix: &str) -> bool {
    let prefix = prefix.as_bytes();
    if source.len() < prefix.len() {
        return false;
    }
    let mut buf = [0u8; 32];
    if prefix.len() <= buf.len() {
        source.read(0, &mut buf[..prefix.len()]) && &buf[..prefix.len()] == prefix
    } else {
        let mut heap = vec![0u8; prefix.len()];
        source.read(0, &mut heap) && heap.as_slice() == prefix
    }
}

pub(crate) fn source_find_byte(source: &SourceText, needle: u8) -> Option<usize> {
    let mut buf = [0u8; 4096];
    let mut at = 0;
    while at < source.len() {
        let take = (source.len() - at).min(buf.len());
        if !source.read(at, &mut buf[..take]) {
            return None;
        }
        if let Some(pos) = buf[..take].iter().position(|&byte| byte == needle) {
            return Some(at + pos);
        }
        at += take;
    }
    None
}

pub(crate) fn source_slice(source: &SourceText, start: usize, len: usize) -> Option<SourceText> {
    source.slice_parts(start, len).map(SourceText::from_parts)
}

impl ModerationImage {
    pub(crate) fn is_remote(&self) -> bool {
        match &self.source {
            ImageSource::Text(source) => {
                source_starts_with(source, "http://") || source_starts_with(source, "https://")
            }
            ImageSource::Bytes(_) => false,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ModerationDocument {
    pub(crate) stage: ModerationStage,
    pub(crate) text: Arc<String>,
    pub(crate) text_parts: Arc<Vec<ModerationTextPart>>,
    pub(crate) images: Arc<Vec<ModerationImage>>,
    pub(crate) tokenized_text: TokenizedText,
}

#[derive(Debug, Clone)]
pub(crate) struct ModerationTextPart {
    pub(crate) source_path: String,
    pub(crate) claimed_role: String,
    pub(crate) text: Arc<String>,
    pub(crate) start_char: usize,
    pub(crate) end_char: usize,
}

pub(crate) async fn input_document(
    request: &CompletionRequest,
) -> AttestedWorkerResult<ModerationDocument> {
    input_document_with_public_request(request, false).await
}

pub(crate) async fn input_document_with_public_request(
    request: &CompletionRequest,
    _use_public_request: bool,
) -> AttestedWorkerResult<ModerationDocument> {
    let mut text = Vec::new();
    let mut images = Vec::new();
    let body = request
        .admitted_public_request
        .as_ref()
        .map(|public_request| public_request.raw_body())
        .or(request.wire.body_json.as_ref())
        // Whether there is any text is the same for the skeleton, which does not join the body.
        .filter(|body| !body.skeleton().trim().is_empty());
    if let Some(body) = body {
        apply_body_extraction(request, body.clone(), &mut text, &mut images)?;
    }
    if let Some(body) = request.wire.body_bytes.as_ref() {
        // The body is read where it is: a file in it is a slice of it, not a copy.
        let content_type = request
            .wire
            .body_content_type
            .as_deref()
            .unwrap_or_default();
        if content_type.to_ascii_lowercase().starts_with("image/") {
            push_image_bytes(&mut images, body.clone(), content_type)?;
        } else if content_type
            .to_ascii_lowercase()
            .starts_with("multipart/form-data")
        {
            extract_multipart(body, content_type, &mut text, &mut images)?;
        }
    }
    document_from_parts(ModerationStage::Input, text, images.into()).await
}

fn apply_body_extraction(
    request: &CompletionRequest,
    body: SourceText,
    text: &mut Vec<ModerationTextPart>,
    images: &mut Vec<ModerationImage>,
) -> AttestedWorkerResult<()> {
    let reply = crate::infrastructure::compatibility::invoke_typed_owned::<AuxObserve>(
        request,
        ObserveOpInput::ModerationProject {
            mode: ModerationProjectionMode::Body,
            body: Some(body),
            value: None,
            source_path: String::new(),
            role: String::new(),
        },
    )?;
    match reply {
        ObserveOpOutput::ModerationProjected {
            text: projected_text,
            images: projected_images,
        } => {
            text.extend(projected_text.into_iter().map(|part| ModerationTextPart {
                source_path: part.source_path,
                claimed_role: part.claimed_role,
                text: part.text.into(),
                start_char: part.start_char,
                end_char: part.end_char,
            }));
            for image in projected_images {
                push_image_source(images, image.source, image.media_type.as_deref())?;
            }
            Ok(())
        }
        _ => Err(moderation_error(
            "project moderation input",
            ErrorCause::message("unexpected compatibility reply for moderation projection"),
        )),
    }
}

fn push_text_part(
    parts: &mut Vec<ModerationTextPart>,
    source_path: &str,
    claimed_role: &str,
    value: &str,
) {
    let value = value.trim();
    if value.is_empty() {
        return;
    }
    parts.push(ModerationTextPart {
        source_path: source_path.to_string(),
        claimed_role: claimed_role.to_string(),
        text: value.to_string().into(),
        start_char: 0,
        end_char: 0,
    });
}

fn extract_multipart(
    body: &bytes::Bytes,
    content_type: &str,
    text: &mut Vec<ModerationTextPart>,
    images: &mut Vec<ModerationImage>,
) -> AttestedWorkerResult<()> {
    // The parts are slices of the body: no file is copied out of it to be looked at.
    for part in crate::infrastructure::provider::openai::service::parse_multipart_form_data(
        body,
        content_type,
    )? {
        let image_content_type = part
            .content_type
            .as_deref()
            .map(|value| value.split(';').next().unwrap_or(value).trim())
            .filter(|value| value.to_ascii_lowercase().starts_with("image/"));
        let is_image = image_content_type.is_some()
            || part.name == "image"
            || part.name.starts_with("image[")
            || part.name == "mask";
        if is_image {
            let media_type = image_content_type
                .map(str::to_string)
                .unwrap_or_else(|| detect_image_media_type(part.body).to_string());
            push_image_bytes(images, body.slice_ref(part.body), &media_type)?;
        } else if matches!(part.name.as_str(), "prompt" | "input" | "text") {
            let value = std::str::from_utf8(part.body).map_err(|error| {
                moderation_error(
                    "decode multipart text for moderation",
                    ErrorCause::source(error),
                )
            })?;
            if !value.trim().is_empty() {
                push_text_part(text, &format!("multipart.{}", part.name), "user", value);
            }
        }
    }
    Ok(())
}

fn push_image_source(
    images: &mut Vec<ModerationImage>,
    source: SourceText,
    media_type: Option<&str>,
) -> AttestedWorkerResult<()> {
    if images
        .iter()
        .any(|image| matches!(&image.source, ImageSource::Text(held) if *held == source))
    {
        return Ok(());
    }
    let settings = crate::domain::moderation_config::current()
        .expect("Moderation config must remain available");
    if images.len() >= settings.settings.max_review_images {
        return Err(moderation_error(
            "collect moderation images",
            ErrorCause::message("too many images in one request"),
        ));
    }
    let (source, media_type, digest) =
        if source_starts_with(&source, "http://") || source_starts_with(&source, "https://") {
            let (_, _, digest) = inspect_image_source(source.clone(), false)?;
            (source, media_type.unwrap_or("image/*").to_string(), digest)
        } else if source_starts_with(&source, "data:") {
            let comma = source_find_byte(&source, b',').ok_or_else(|| {
                moderation_error(
                    "collect moderation images",
                    ErrorCause::message("invalid image data URL"),
                )
            })?;
            let header = source_slice(&source, 0, comma).expect("data URL header range");
            let media = header
                .as_str()
                .strip_prefix("data:")
                .and_then(|value| value.split(';').next())
                .unwrap_or("image/png")
                .to_string();
            let payload = source_slice(&source, comma + 1, source.len() - comma - 1)
                .expect("data URL payload range");
            let (len, _, digest) = inspect_image_source(payload, true)?;
            ensure_image_length(len)?;
            (source, media, digest)
        } else {
            let (len, head, digest) = inspect_image_source(source.clone(), true)?;
            ensure_image_length(len)?;
            let media = media_type
                .unwrap_or_else(|| detect_image_media_type(&head))
                .to_string();
            let mut parts = vec![Part::Owned(format!("data:{media};base64,"))];
            parts.extend(
                source
                    .slice_parts(0, source.len())
                    .expect("whole media source"),
            );
            let source = SourceText::from_parts(parts);
            (source, media, digest)
        };
    if images.iter().any(|image| image.sha256 == digest) {
        return Ok(());
    }
    images.push(ModerationImage {
        source: ImageSource::Text(source),
        media_type,
        sha256: digest,
    });
    Ok(())
}

/// An image that came as bytes: it is held as the slice of the request body it is, its digest is
/// the digest of the bytes, and its data URL is written when the image is sent for review.
fn push_image_bytes(
    images: &mut Vec<ModerationImage>,
    bytes: bytes::Bytes,
    media_type: &str,
) -> AttestedWorkerResult<()> {
    ensure_image_size(&bytes)?;
    let digest = sha256(&bytes);
    if images.iter().any(|image| image.sha256 == digest) {
        return Ok(());
    }
    let settings = crate::domain::moderation_config::current()
        .expect("Moderation config must remain available");
    if images.len() >= settings.settings.max_review_images {
        return Err(moderation_error(
            "collect moderation images",
            ErrorCause::message("too many images in one request"),
        ));
    }
    images.push(ModerationImage {
        source: ImageSource::Bytes(bytes),
        media_type: media_type.to_string(),
        sha256: digest,
    });
    Ok(())
}

/// Validate and hash the actual decoded image with the standard streaming decoder.
/// The small prefix is retained solely for existing media-type recognition.
fn inspect_image_source(
    source: SourceText,
    decode: bool,
) -> AttestedWorkerResult<(usize, Vec<u8>, String)> {
    struct Reader {
        source: SourceText,
        at: usize,
    }
    impl std::io::Read for Reader {
        fn read(&mut self, dst: &mut [u8]) -> std::io::Result<usize> {
            let take = (self.source.len() - self.at).min(dst.len());
            if !self.source.read(self.at, &mut dst[..take]) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "image source range",
                ));
            }
            self.at += take;
            Ok(take)
        }
    }
    let reader = Reader { source, at: 0 };
    let mut reader: Box<dyn std::io::Read> = if decode {
        Box::new(base64::read::DecoderReader::new(reader, &STANDARD))
    } else {
        Box::new(reader)
    };
    let mut digest = Sha256::new();
    let mut total = 0;
    let mut head = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let take = reader.read(&mut buffer).map_err(|error| {
            moderation_error("decode moderation image", ErrorCause::source(error))
        })?;
        if take == 0 {
            break;
        }
        total += take;
        if head.len() < 12 {
            head.extend_from_slice(&buffer[..take.min(12 - head.len())]);
        }
        digest.update(&buffer[..take]);
    }
    let digest = digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok((total, head, digest))
}

fn ensure_image_size(bytes: &[u8]) -> AttestedWorkerResult<()> {
    ensure_image_length(bytes.len())
}

fn ensure_image_length(len: usize) -> AttestedWorkerResult<()> {
    let max_bytes = crate::domain::moderation_config::current()
        .expect("Moderation config must remain available")
        .settings
        .max_review_image_bytes;
    if len == 0 || len > max_bytes {
        return Err(moderation_error(
            "collect moderation images",
            ErrorCause::message(format!(
                "image is empty or exceeds the configured {max_bytes} byte moderation limit"
            )),
        ));
    }
    Ok(())
}

fn detect_image_media_type(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "image/png"
    }
}

pub(crate) async fn document_from_parts(
    stage: ModerationStage,
    mut text_parts: Vec<ModerationTextPart>,
    images: Arc<Vec<ModerationImage>>,
) -> AttestedWorkerResult<ModerationDocument> {
    let mut text = String::new();
    let mut chars = 0;
    for part in &mut text_parts {
        if !text.is_empty() {
            text.push_str("\n\n");
            chars += 2;
        }
        part.start_char = chars;
        text.push_str(&part.text);
        chars += part.text.chars().count();
        part.end_char = chars;
    }
    let (text, tokenized_text) = tokio::task::spawn_blocking(move || {
        let tokenized_text = tokenize_text(&text);
        (text, tokenized_text)
    })
    .await
    .map_err(|error| {
        moderation_error(
            "estimate moderation input tokens",
            ErrorCause::source(error),
        )
    })?;
    Ok(ModerationDocument {
        stage,
        text: text.into(),
        text_parts: text_parts.into(),
        images,
        tokenized_text,
    })
}

fn sha256(value: &[u8]) -> String {
    Sha256::digest(value)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn moderation_error(operation: &'static str, reason: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(
        AttestedWorkerRuntimeStatus::ModerationExecutionUnavailable,
        operation,
        reason,
    )
}
