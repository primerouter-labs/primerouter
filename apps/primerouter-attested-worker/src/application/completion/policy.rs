use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};

pub(crate) fn require_input_within_selected_limit(
    estimated_input_tokens: usize,
    selected_max_input_tokens: Option<u64>,
    operation: AttestedWorkerProviderEndpoint,
) -> AttestedWorkerResult<()> {
    if is_standalone_image_operation(operation) {
        return Ok(());
    }
    let Some(selected_max_input_tokens) = selected_max_input_tokens else {
        // No catalog/source capacity is known. Upstream remains authoritative;
        // authorization, subscription rights and budget checks are unchanged.
        return Ok(());
    };
    let estimated_input_tokens = u64::try_from(estimated_input_tokens).unwrap_or(u64::MAX);
    if estimated_input_tokens > selected_max_input_tokens {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionInputTokenLimitExceeded,
            "validate completion input token limit",
            format!(
                "estimated visible input token count {estimated_input_tokens} exceeds the configured channel-model limit {selected_max_input_tokens}; opaque history is not locally measurable"
            ),
        ));
    }
    Ok(())
}

pub(super) fn is_standalone_image_operation(operation: AttestedWorkerProviderEndpoint) -> bool {
    matches!(
        operation,
        AttestedWorkerProviderEndpoint::OpenAiImagesGenerations
            | AttestedWorkerProviderEndpoint::OpenAiImagesEdits
            | AttestedWorkerProviderEndpoint::OpenAiAudioSpeech
            | AttestedWorkerProviderEndpoint::OpenAiAudioTranscriptions
            | AttestedWorkerProviderEndpoint::OpenAiAudioTranslations
            | AttestedWorkerProviderEndpoint::OpenAiFiles
            | AttestedWorkerProviderEndpoint::OpenAiModels
            | AttestedWorkerProviderEndpoint::ClaudeModels
            | AttestedWorkerProviderEndpoint::GoogleModels
    )
}
