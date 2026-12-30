use crate::application::moderation_content::{
    ModerationDocument, ModerationTextPart, document_from_parts,
};
use crate::domain::error::AttestedWorkerResult;
use crate::domain::relay_protocol::ModerationExecutionMode;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum ModerationReviewScope {
    Full,
    Incremental,
    Replay,
    Fallback,
}

impl ModerationReviewScope {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Full => "FULL",
            Self::Incremental => "INCREMENTAL",
            Self::Replay => "REPLAY",
            Self::Fallback => "FALLBACK",
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum ModerationFallbackReason {
    RemoteImageContentUnverified,
    SessionStateMiss,
    PolicyVersionChanged,
    ThresholdSchemeChanged,
    ExecutionModeChanged,
    ImageSetChanged,
    HistoryShortened,
    HistoryPrefixChanged,
}

impl ModerationFallbackReason {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::RemoteImageContentUnverified => "REMOTE_IMAGE_CONTENT_UNVERIFIED",
            Self::SessionStateMiss => "SESSION_STATE_MISS",
            Self::PolicyVersionChanged => "POLICY_VERSION_CHANGED",
            Self::ThresholdSchemeChanged => "THRESHOLD_SCHEME_CHANGED",
            Self::ExecutionModeChanged => "EXECUTION_MODE_CHANGED",
            Self::ImageSetChanged => "IMAGE_SET_CHANGED",
            Self::HistoryShortened => "HISTORY_SHORTENED",
            Self::HistoryPrefixChanged => "HISTORY_PREFIX_CHANGED",
        }
    }
}

pub(crate) struct ModerationReviewPlan {
    pub(crate) target_document: ModerationDocument,
    pub(crate) context_text: String,
    pub(crate) context_sha256: String,
    pub(crate) review_scope: ModerationReviewScope,
    pub(crate) fallback_reason: Option<ModerationFallbackReason>,
    pub(crate) reused_part_count: usize,
    pub(crate) full_input_token_count: usize,
    pub(crate) full_input_char_count: usize,
    pub(crate) target_token_count: usize,
    pub(crate) context_token_count: usize,
    pub(crate) evidence_char_offset: usize,
    pub(crate) session_candidate: Option<ModerationSessionCandidate>,
}

pub(crate) struct ModerationSessionCandidate {
    session_key: String,
    predecessor_digest: Option<String>,
    state: ModerationSessionState,
}

#[derive(Clone)]
struct ModerationSessionState {
    policy_version: u64,
    threshold_scheme_id: String,
    execution_mode: ModerationExecutionMode,
    part_hashes: Vec<String>,
    image_hashes: Vec<String>,
    transcript_digest: String,
    last_target_start: usize,
    stored_at: Instant,
}

static MODERATION_SESSIONS: OnceLock<Mutex<HashMap<String, ModerationSessionState>>> =
    OnceLock::new();

pub(crate) async fn build_review_plan(
    document: ModerationDocument,
    moderation_session_key: Option<&str>,
    policy_version: u64,
    threshold_scheme_id: &str,
    execution_mode: ModerationExecutionMode,
    context_window_tokens: usize,
) -> AttestedWorkerResult<ModerationReviewPlan> {
    let part_hashes = document
        .text_parts
        .iter()
        .map(part_hash)
        .collect::<Vec<_>>();
    let image_hashes = document
        .images
        .iter()
        .map(|image| image.sha256.clone())
        .collect::<Vec<_>>();
    let has_remote_images = document.images.iter().any(|image| image.is_remote());
    let full_input_token_count = document.tokenized_text.token_count();
    let full_input_char_count = document.text.chars().count();
    let transcript_digest = transcript_digest(
        policy_version,
        threshold_scheme_id,
        execution_mode,
        &part_hashes,
        &image_hashes,
    );
    let session_key = moderation_session_key
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let previous = session_key.and_then(load_session);

    let (review_scope, fallback_reason, target_start, predecessor_digest) = match previous.as_ref()
    {
        _ if has_remote_images => (
            ModerationReviewScope::Fallback,
            Some(ModerationFallbackReason::RemoteImageContentUnverified),
            0,
            previous
                .as_ref()
                .map(|state| state.transcript_digest.clone()),
        ),
        None => (
            ModerationReviewScope::Full,
            session_key.map(|_| ModerationFallbackReason::SessionStateMiss),
            0,
            None,
        ),
        Some(previous) if previous.policy_version != policy_version => (
            ModerationReviewScope::Fallback,
            Some(ModerationFallbackReason::PolicyVersionChanged),
            0,
            Some(previous.transcript_digest.clone()),
        ),
        Some(previous) if previous.threshold_scheme_id != threshold_scheme_id => (
            ModerationReviewScope::Fallback,
            Some(ModerationFallbackReason::ThresholdSchemeChanged),
            0,
            Some(previous.transcript_digest.clone()),
        ),
        Some(previous) if previous.execution_mode != execution_mode => (
            ModerationReviewScope::Fallback,
            Some(ModerationFallbackReason::ExecutionModeChanged),
            0,
            Some(previous.transcript_digest.clone()),
        ),
        Some(previous) if previous.image_hashes != image_hashes => (
            ModerationReviewScope::Fallback,
            Some(ModerationFallbackReason::ImageSetChanged),
            0,
            Some(previous.transcript_digest.clone()),
        ),
        Some(previous) if previous.part_hashes == part_hashes => (
            ModerationReviewScope::Replay,
            None,
            previous.last_target_start.min(part_hashes.len()),
            Some(previous.transcript_digest.clone()),
        ),
        Some(previous) if part_hashes.len() < previous.part_hashes.len() => (
            ModerationReviewScope::Fallback,
            Some(ModerationFallbackReason::HistoryShortened),
            0,
            Some(previous.transcript_digest.clone()),
        ),
        Some(previous) => {
            let common = common_prefix_len(&previous.part_hashes, &part_hashes);
            if common == 0 {
                (
                    ModerationReviewScope::Fallback,
                    Some(ModerationFallbackReason::HistoryPrefixChanged),
                    0,
                    Some(previous.transcript_digest.clone()),
                )
            } else {
                (
                    ModerationReviewScope::Incremental,
                    None,
                    common,
                    Some(previous.transcript_digest.clone()),
                )
            }
        }
    };

    let target_start = if target_start == part_hashes.len() && !part_hashes.is_empty() {
        part_hashes.len() - 1
    } else {
        target_start
    };
    let evidence_char_offset = document
        .text_parts
        .get(target_start)
        .map(|part| part.start_char)
        .unwrap_or_default();
    let context_end_char = target_start
        .checked_sub(1)
        .and_then(|index| document.text_parts.get(index))
        .map(|part| part.end_char)
        .unwrap_or_default();
    let (context_text, context_token_count) =
        context_tail(&document, context_end_char, context_window_tokens);
    let target_parts = document.text_parts[target_start..]
        .iter()
        .cloned()
        .map(reset_offsets)
        .collect::<Vec<_>>();
    let target_document =
        document_from_parts(document.stage, target_parts, document.images.clone()).await?;
    let target_token_count = target_document.tokenized_text.token_count();
    let context_sha256 = hex_sha256(context_text.as_bytes());
    let session_candidate = session_key
        .filter(|_| !has_remote_images)
        .map(|session_key| ModerationSessionCandidate {
            session_key: session_key.to_string(),
            predecessor_digest,
            state: ModerationSessionState {
                policy_version,
                threshold_scheme_id: threshold_scheme_id.to_string(),
                execution_mode,
                part_hashes,
                image_hashes,
                transcript_digest,
                last_target_start: target_start,
                stored_at: Instant::now(),
            },
        });

    Ok(ModerationReviewPlan {
        target_document,
        context_text,
        context_sha256,
        review_scope,
        fallback_reason,
        reused_part_count: target_start,
        full_input_token_count,
        full_input_char_count,
        target_token_count,
        context_token_count,
        evidence_char_offset,
        session_candidate,
    })
}

pub(crate) fn commit_reviewed_session(candidate: ModerationSessionCandidate) {
    let mut sessions = sessions();
    retain_fresh_sessions(&mut sessions);
    let should_replace = match sessions.get(&candidate.session_key) {
        None => candidate.predecessor_digest.is_none(),
        Some(current)
            if candidate
                .predecessor_digest
                .as_deref()
                .is_some_and(|digest| digest == current.transcript_digest) =>
        {
            true
        }
        Some(current) => {
            current.policy_version == candidate.state.policy_version
                && current.threshold_scheme_id == candidate.state.threshold_scheme_id
                && current.execution_mode == candidate.state.execution_mode
                && is_prefix(&current.part_hashes, &candidate.state.part_hashes)
        }
    };
    if should_replace {
        let runtime_policy = crate::domain::worker_runtime_policy::current()
            .expect("Worker runtime policy must be installed before moderation sessions");
        if sessions.len() >= runtime_policy.document.cache.moderation_session_max_entries
            && let Some(oldest) = sessions
                .iter()
                .min_by_key(|(_, state)| state.stored_at)
                .map(|(key, _)| key.clone())
        {
            sessions.remove(&oldest);
        }
        sessions.insert(candidate.session_key, candidate.state);
    }
}

fn load_session(session_key: &str) -> Option<ModerationSessionState> {
    let mut sessions = sessions();
    retain_fresh_sessions(&mut sessions);
    sessions.get(session_key).cloned()
}

fn sessions() -> std::sync::MutexGuard<'static, HashMap<String, ModerationSessionState>> {
    MODERATION_SESSIONS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn retain_fresh_sessions(sessions: &mut HashMap<String, ModerationSessionState>) {
    let ttl = crate::domain::worker_runtime_policy::current()
        .expect("Worker runtime policy must be installed before moderation sessions")
        .document
        .cache
        .moderation_session_ttl_ms;
    sessions.retain(|_, state| state.stored_at.elapsed() <= Duration::from_millis(ttl));
}

fn common_prefix_len(left: &[String], right: &[String]) -> usize {
    left.iter()
        .zip(right)
        .take_while(|(left, right)| left == right)
        .count()
}

fn is_prefix(prefix: &[String], value: &[String]) -> bool {
    prefix.len() <= value.len() && prefix.iter().zip(value).all(|(left, right)| left == right)
}

fn reset_offsets(mut part: ModerationTextPart) -> ModerationTextPart {
    part.start_char = 0;
    part.end_char = 0;
    part
}

fn context_tail(
    document: &ModerationDocument,
    context_end_char: usize,
    max_tokens: usize,
) -> (String, usize) {
    if context_end_char == 0 || max_tokens == 0 {
        return (String::new(), 0);
    }
    let mut context_end_byte = byte_offset_for_char(&document.text, context_end_char)
        .min(document.text.len());
    while context_end_byte > 0 && !document.text.is_char_boundary(context_end_byte) {
        context_end_byte -= 1;
    }
    let boundaries = &document.tokenized_text.token_byte_boundaries;
    let end_token = boundaries
        .partition_point(|boundary| *boundary <= context_end_byte)
        .saturating_sub(1);
    let mut start_token = end_token.saturating_sub(max_tokens);
    while start_token < boundaries.len()
        && boundaries[start_token] <= context_end_byte
        && !document.text.is_char_boundary(boundaries[start_token])
    {
        start_token += 1;
    }
    let mut start_byte = boundaries
        .get(start_token)
        .copied()
        .unwrap_or(context_end_byte)
        .min(context_end_byte);
    while start_byte < context_end_byte && !document.text.is_char_boundary(start_byte) {
        start_byte += 1;
    }
    (
        document.text[start_byte..context_end_byte].to_string(),
        end_token.saturating_sub(start_token),
    )
}

fn byte_offset_for_char(value: &str, char_offset: usize) -> usize {
    value
        .char_indices()
        .nth(char_offset)
        .map(|(offset, _)| offset)
        .unwrap_or(value.len())
}

fn part_hash(part: &ModerationTextPart) -> String {
    let mut digest = Sha256::new();
    digest.update(part.source_path.as_bytes());
    digest.update([0]);
    digest.update(part.claimed_role.as_bytes());
    digest.update([0]);
    digest.update(part.text.as_bytes());
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn transcript_digest(
    version: u64,
    threshold_scheme_id: &str,
    execution_mode: ModerationExecutionMode,
    part_hashes: &[String],
    image_hashes: &[String],
) -> String {
    let mut digest = Sha256::new();
    digest.update(version.to_be_bytes());
    digest.update(threshold_scheme_id.as_bytes());
    digest.update([0]);
    digest.update([match execution_mode {
        ModerationExecutionMode::Disabled => 0,
        ModerationExecutionMode::SyncModel => 1,
        ModerationExecutionMode::AsyncModel => 2,
    }]);
    for part_hash in part_hashes {
        digest.update([0]);
        digest.update(part_hash.as_bytes());
    }
    for image_hash in image_hashes {
        digest.update([1]);
        digest.update(image_hash.as_bytes());
    }
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn hex_sha256(value: &[u8]) -> String {
    Sha256::digest(value)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
