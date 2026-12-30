use super::{DirectoryMapping, ProseStreamState, event_tags};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
struct PendingDelta {
    group: String,
    template: Value,
    pointer: String,
    text: String,
    whole: bool,
    encoded_json: bool,
    prose_basename: bool,
    tool_key: Option<String>,
    left_context: String,
    prose_state: ProseStreamState,
}

#[derive(Debug, Clone)]
pub struct DirectoryResponseMapper {
    mapping: DirectoryMapping,
    sse: bool,
    has_event_name: bool,
    next_sequence_number: Option<u64>,
    bytes: Vec<u8>,
    pending: BTreeMap<String, PendingDelta>,
    // Names can arrive after the first argument fragment.
    tool_names: BTreeMap<String, String>,
    response_items: BTreeMap<u64, String>,
}

impl DirectoryResponseMapper {
    pub fn new(mapping: DirectoryMapping, sse: bool) -> Self {
        Self {
            mapping,
            sse,
            has_event_name: false,
            next_sequence_number: None,
            bytes: Vec::new(),
            pending: BTreeMap::new(),
            tool_names: BTreeMap::new(),
            response_items: BTreeMap::new(),
        }
    }

    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<u8>, &'static str> {
        self.bytes.extend_from_slice(bytes);
        if !self.sse {
            return Ok(Vec::new());
        }
        let mut output = Vec::new();
        while let Some(end) = event_end(&self.bytes) {
            let frame: Vec<u8> = self.bytes.drain(..end).collect();
            output.extend(self.frame(&frame)?);
        }
        Ok(output)
    }

    pub fn flush_events(&mut self) -> Vec<Value> {
        let mut output = self.flush(None);
        for event in &mut output {
            self.assign_sequence_number(event);
        }
        self.tool_names.clear();
        self.response_items.clear();
        self.next_sequence_number = None;
        output
    }

    pub fn finish(&mut self) -> Result<Vec<u8>, &'static str> {
        let bytes = std::mem::take(&mut self.bytes);
        if self.sse {
            let mut output = if bytes.is_empty() {
                Vec::new()
            } else {
                self.frame(&bytes)?
            };
            let include_event_name = self.has_event_name;
            for event in self.flush_events() {
                output.extend(encode_sse_event(&event, include_event_name, ""));
            }
            return Ok(output);
        }
        if let Ok(mut value) = serde_json::from_slice::<Value>(&bytes) {
            self.mapping.to_real(&mut value);
            serde_json::to_vec(&value).map_err(|_| "mapped response JSON could not be encoded")
        } else if let Ok(text) = std::str::from_utf8(&bytes) {
            if looks_like_sse(text) {
                let mut remaining = bytes;
                let mut output = Vec::new();
                while let Some(end) = event_end(&remaining) {
                    let frame: Vec<u8> = remaining.drain(..end).collect();
                    output.extend(self.frame(&frame)?);
                }
                if !remaining.is_empty() {
                    output.extend(self.frame(&remaining)?);
                }
                let include_event_name = self.has_event_name;
                for event in self.flush_events() {
                    output.extend(encode_sse_event(&event, include_event_name, ""));
                }
                Ok(output)
            } else {
                Ok(self.mapping.map_text(text, true).into_bytes())
            }
        } else {
            Ok(bytes)
        }
    }

    fn frame(&mut self, bytes: &[u8]) -> Result<Vec<u8>, &'static str> {
        let text = std::str::from_utf8(bytes).map_err(|_| "mapped SSE event is not UTF-8")?;
        let data = text
            .lines()
            .filter_map(|line| {
                line.strip_prefix("data:")
                    .map(|v| v.strip_prefix(' ').unwrap_or(v))
            })
            .collect::<Vec<_>>()
            .join("\n");
        if data.is_empty() {
            return Ok(bytes.to_vec());
        }
        if data.trim() == "[DONE]" {
            let mut output = Vec::new();
            let include_event_name = self.has_event_name;
            for event in self.flush_events() {
                output.extend(encode_sse_event(&event, include_event_name, ""));
            }
            output.extend_from_slice(bytes);
            return Ok(output);
        }
        let Ok(value) = serde_json::from_str::<Value>(&data) else {
            return Ok(bytes.to_vec());
        };
        let has_event_name = text.lines().any(|line| line.starts_with("event:"));
        self.has_event_name |= has_event_name;
        let prefix = text
            .lines()
            .filter(|line| {
                !line.starts_with("data:") && !line.starts_with("event:") && !line.is_empty()
            })
            .collect::<Vec<_>>()
            .join("\n");
        let events = self.map_event(value)?;
        let last_index = events.len().saturating_sub(1);
        let include_event_name = has_event_name || self.has_event_name;
        let mut output = Vec::new();
        for (index, event) in events.into_iter().enumerate() {
            let event_prefix = if index == last_index {
                prefix.as_str()
            } else {
                ""
            };
            output.extend(encode_sse_event(&event, include_event_name, event_prefix));
        }
        Ok(output)
    }

    pub fn map_event(&mut self, event: Value) -> Result<Vec<Value>, &'static str> {
        let (mut output, reset_sequence) = self.map_event_inner(event)?;
        for item in &mut output {
            self.assign_sequence_number(item);
        }
        if reset_sequence {
            self.next_sequence_number = None;
        }
        Ok(output)
    }

    fn assign_sequence_number(&mut self, event: &mut Value) {
        if let Some(object) = event.as_object_mut()
            && let Some(seq) = object.get("sequence_number").and_then(Value::as_u64)
        {
            let next = self.next_sequence_number.unwrap_or(seq);
            object.insert("sequence_number".to_string(), Value::from(next));
            self.next_sequence_number = Some(next.saturating_add(1));
        }
    }

    fn map_event_inner(&mut self, mut event: Value) -> Result<(Vec<Value>, bool), &'static str> {
        if event.get("object").and_then(Value::as_str) == Some(event_tags::CHAT_COMPLETION_CHUNK) {
            return self.map_chat_event(event).map(|events| (events, false));
        }
        if gemini_candidates_pointer(&event).is_some() {
            return self.map_gemini_event(event).map(|events| (events, false));
        }
        let kind = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if kind.contains("reasoning")
            || matches!(
                event.pointer("/delta/type").and_then(Value::as_str),
                Some(event_tags::THINKING_DELTA | event_tags::SIGNATURE_DELTA)
            )
        {
            return Ok((vec![event], false));
        }
        if matches!(
            kind.as_str(),
            event_tags::RESPONSE_OUTPUT_ITEM_ADDED | event_tags::RESPONSE_OUTPUT_ITEM_DONE
        ) && let Some(index) = event.get("output_index").and_then(Value::as_u64)
            && let Some(id) = event.pointer("/item/id").and_then(Value::as_str)
        {
            self.register_response_item(index, id);
        }
        let group = self.event_group(&event);
        let name = match kind.as_str() {
            event_tags::RESPONSE_OUTPUT_ITEM_ADDED | event_tags::RESPONSE_OUTPUT_ITEM_DONE => {
                event.get("item").and_then(qualified_tool_name)
            }
            event_tags::CONTENT_BLOCK_START => {
                event.get("content_block").and_then(qualified_tool_name)
            }
            _ => qualified_tool_name(&event),
        };
        if let Some(name) = name {
            self.tool_names.insert(group.clone(), name);
        }
        let complete = matches!(
            kind.as_str(),
            event_tags::MESSAGE_STOP
                | event_tags::RESPONSE_COMPLETED
                | event_tags::RESPONSE_FAILED
                | event_tags::RESPONSE_INCOMPLETE
                | event_tags::RESPONSE_CANCELLED
                | event_tags::RESPONSE_CANCELED
                | event_tags::RESPONSE_DONE
                | event_tags::ERROR
        ) || (kind.is_empty()
            && (event.get("error").is_some_and(|v| !v.is_null())
                || event.pointer("/response/error").is_some_and(|v| !v.is_null())));
        let stop = kind == event_tags::CONTENT_BLOCK_STOP || kind.ends_with(".done");
        let mut output = if complete {
            self.flush(None)
        } else if stop {
            self.flush(Some(&group))
        } else {
            Vec::new()
        };
        let delta = if kind == event_tags::CONTENT_BLOCK_DELTA {
            match event.pointer("/delta/type").and_then(Value::as_str) {
                Some(event_tags::INPUT_JSON_DELTA) => Some(("/delta/partial_json", true, true, false)),
                Some(event_tags::TEXT_DELTA) => Some(("/delta/text", false, false, true)),
                _ => None,
            }
        } else if kind.ends_with(".delta") && event.get("delta").is_some_and(Value::is_string) {
            let whole = kind.contains("arguments") || kind.contains("custom_tool_call");
            let encoded_json = kind.contains("arguments");
            let prose_basename = matches!(
                kind.as_str(),
                event_tags::RESPONSE_OUTPUT_TEXT_DELTA
                    | event_tags::RESPONSE_REFUSAL_DELTA
                    | event_tags::RESPONSE_AUDIO_TRANSCRIPT_DELTA
            );
            Some(("/delta", whole, encoded_json, prose_basename))
        } else {
            None
        };
        if let Some((pointer, whole, encoded_json, prose_basename)) = delta {
            let current = event
                .pointer(pointer)
                .and_then(Value::as_str)
                .unwrap_or_default();
            let emitted = self.queue_delta(
                format!("{group}:{kind}:{pointer}"),
                PendingDelta {
                    group: group.clone(),
                    template: event.clone(),
                    pointer: pointer.to_string(),
                    text: current.to_string(),
                    whole,
                    encoded_json,
                    prose_basename,
                    tool_key: whole.then_some(group),
                    left_context: String::new(),
                    prose_state: ProseStreamState::default(),
                },
            );
            if emitted.is_empty() {
                return Ok((output, complete));
            }
            self.mapping.to_real(&mut event);
            *event
                .pointer_mut(pointer)
                .ok_or("stream delta pointer is missing")? = Value::String(emitted);
            output.push(event);
            return Ok((output, complete));
        }
        let arguments = if kind.starts_with("response.") && kind.ends_with(".done") {
            if kind.contains("arguments") {
                Some(("/arguments", true))
            } else if kind.contains("custom_tool_call") {
                Some(("/input", false))
            } else {
                None
            }
        } else {
            None
        }
        .and_then(|(pointer, encoded_json)| {
            let text = event.pointer(pointer)?.as_str()?;
            Some((
                pointer,
                self.restore_arguments_text(text, encoded_json, &group),
            ))
        });
        self.mapping.to_real(&mut event);
        if let Some((pointer, text)) = arguments
            && let Some(value) = event.pointer_mut(pointer)
        {
            *value = Value::String(text);
        }
        output.push(event);
        if complete {
            self.tool_names.clear();
            self.response_items.clear();
        }
        Ok((output, complete))
    }

    fn queue_delta(&mut self, key: String, mut next: PendingDelta) -> String {
        let (mut text, left_context, mut prose_state) = self
            .pending
            .remove(&key)
            .map(|p| (p.text, p.left_context, p.prose_state))
            .unwrap_or_default();
        text.push_str(&next.text);
        let (emitted, remaining, left_context) = if next.whole {
            (String::new(), text, left_context)
        } else {
            self.mapping.restore_prefix(
                &text,
                false,
                &left_context,
                next.prose_basename,
                &mut prose_state,
            )
        };
        next.text = remaining;
        next.left_context = left_context;
        next.prose_state = prose_state;
        self.pending.insert(key, next);
        emitted
    }

    fn queue_and_finish_delta(&mut self, key: &str, text: &str) -> String {
        let (mut combined, left_context, mut prose_state) = self
            .pending
            .remove(key)
            .map(|p| (p.text, p.left_context, p.prose_state))
            .unwrap_or_default();
        combined.push_str(text);
        if combined.is_empty() {
            return String::new();
        }
        self.mapping
            .restore_prefix(&combined, true, &left_context, true, &mut prose_state)
            .0
    }

    fn map_gemini_event(&mut self, mut event: Value) -> Result<Vec<Value>, &'static str> {
        let wrapped = event
            .pointer("/response/candidates")
            .is_some_and(Value::is_array);
        let base_prefix = if wrapped { "/response" } else { "" };
        let candidates_pointer = format!("{base_prefix}/candidates");
        let Some(candidates) = event
            .pointer(&candidates_pointer)
            .and_then(Value::as_array)
            .cloned()
        else {
            self.mapping.to_real(&mut event);
            return Ok(vec![event]);
        };

        let mut pre_flushed = Vec::new();
        let mut streamed_text_pointers: Vec<(String, String)> = Vec::new();
        let mut candidates_to_prune_parts: Vec<(usize, Vec<usize>)> = Vec::new();

        for (cand_pos, candidate) in candidates.iter().enumerate() {
            let cand_index = candidate
                .get("index")
                .and_then(Value::as_u64)
                .unwrap_or(cand_pos as u64);
            let group = format!("gemini:candidate:{cand_index}");
            let text_key = format!("{group}:text");
            let has_finish_reason = candidate
                .get("finishReason")
                .is_some_and(|v| !v.is_null() && v.as_str().is_none_or(|s| !s.is_empty()));
            let role = candidate
                .pointer("/content/role")
                .and_then(Value::as_str)
                .unwrap_or("model");

            let parts = candidate
                .pointer("/content/parts")
                .and_then(Value::as_array);
            let last_text_part_pos = parts.and_then(|parts| {
                parts.iter().enumerate().rev().find_map(|(pos, part)| {
                    let is_thought = part.get("thought").and_then(Value::as_bool) == Some(true);
                    let has_text = part.get("text").and_then(Value::as_str).is_some();
                    (!is_thought && has_text).then_some(pos)
                })
            });

            let mut removed_parts = Vec::new();
            let mut flushed_via_text = false;

            if let Some(parts) = parts {
                for (part_pos, part) in parts.iter().enumerate() {
                    let is_thought = part.get("thought").and_then(Value::as_bool) == Some(true);
                    if is_thought {
                        continue;
                    }
                    if let Some(text) = part.get("text").and_then(Value::as_str) {
                        let has_other_fields = part
                            .as_object()
                            .is_some_and(|obj| obj.keys().any(|k| k != "text"));
                        let followed_by_non_text = parts[part_pos + 1..].iter().any(|next_part| {
                            next_part.get("thought").and_then(Value::as_bool) != Some(true)
                                && next_part.get("text").is_none()
                        });
                        let finalize_here = (has_finish_reason
                            && last_text_part_pos == Some(part_pos))
                            || followed_by_non_text;
                        let pointer = format!(
                            "{candidates_pointer}/{cand_pos}/content/parts/{part_pos}/text"
                        );
                        let emitted = if finalize_here {
                            if has_finish_reason && last_text_part_pos == Some(part_pos) {
                                flushed_via_text = true;
                            }
                            self.queue_and_finish_delta(&text_key, text)
                        } else if text.is_empty() && has_other_fields {
                            String::new()
                        } else {
                            self.queue_delta(
                                text_key.clone(),
                                PendingDelta {
                                    group: group.clone(),
                                    template: gemini_text_template(
                                        &event,
                                        wrapped,
                                        cand_index,
                                        role,
                                    ),
                                    pointer: format!(
                                        "{base_prefix}/candidates/0/content/parts/0/text"
                                    ),
                                    text: text.to_string(),
                                    whole: false,
                                    encoded_json: false,
                                    prose_basename: true,
                                    tool_key: None,
                                    left_context: String::new(),
                                    prose_state: ProseStreamState::default(),
                                },
                            )
                        };
                        if emitted.is_empty() && !text.is_empty() && !has_other_fields {
                            removed_parts.push(part_pos);
                        } else {
                            if let Some(slot) = event.pointer_mut(&pointer) {
                                *slot = Value::String(emitted.clone());
                            }
                            streamed_text_pointers.push((pointer, emitted));
                        }
                    } else if part.get("functionCall").is_some()
                        || part.get("inlineData").is_some()
                        || part.get("inline_data").is_some()
                    {
                        pre_flushed.extend(self.flush(Some(&group)));
                    }
                }
            }

            if has_finish_reason && !flushed_via_text {
                pre_flushed.extend(self.flush(Some(&group)));
            }

            if !removed_parts.is_empty() {
                candidates_to_prune_parts.push((cand_pos, removed_parts));
            }
        }

        self.mapping.to_real(&mut event);
        for (pointer, text) in streamed_text_pointers {
            if let Some(slot) = event.pointer_mut(&pointer) {
                *slot = Value::String(text);
            }
        }

        for (cand_pos, removed_parts) in candidates_to_prune_parts {
            let parts_pointer = format!("{candidates_pointer}/{cand_pos}/content/parts");
            if let Some(parts) = event
                .pointer_mut(&parts_pointer)
                .and_then(Value::as_array_mut)
            {
                for part_pos in removed_parts.into_iter().rev() {
                    if part_pos < parts.len() {
                        parts.remove(part_pos);
                    }
                }
            }
        }

        let had_candidates = !candidates.is_empty();
        if let Some(cands) = event
            .pointer_mut(&candidates_pointer)
            .and_then(Value::as_array_mut)
        {
            cands.retain(|cand| {
                let empty_parts = cand
                    .pointer("/content/parts")
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty);
                if !empty_parts {
                    return true;
                }
                cand.as_object().is_some_and(|obj| {
                    obj.iter()
                        .any(|(k, v)| k != "content" && k != "index" && !v.is_null())
                })
            });
        }

        let inner = if wrapped {
            event.get("response").unwrap_or(&event)
        } else {
            &event
        };
        let suppressed = had_candidates
            && inner
                .get("candidates")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
            && inner.get("usageMetadata").is_none_or(Value::is_null)
            && inner.get("promptFeedback").is_none_or(Value::is_null)
            && inner.get("error").is_none_or(Value::is_null)
            && event.get("error").is_none_or(Value::is_null);

        let mut output = pre_flushed;
        if !suppressed {
            output.push(event);
        }
        Ok(output)
    }

    fn map_chat_event(&mut self, mut event: Value) -> Result<Vec<Value>, &'static str> {
        let Some(choices) = event.get("choices").and_then(Value::as_array).cloned() else {
            self.mapping.to_real(&mut event);
            return Ok(vec![event]);
        };
        let mut finished = Vec::new();
        for (position, choice) in choices.iter().enumerate() {
            let Some(index) = choice.get("index").and_then(Value::as_u64) else {
                continue;
            };
            let group = format!("chat:choice:{index}");
            let base = format!("/choices/{position}/delta");
            if let Some(text) = choice.pointer("/delta/content").and_then(Value::as_str) {
                let pointer = format!("{base}/content");
                let emitted = self.queue_delta(
                    format!("{group}:content"),
                    PendingDelta {
                        group: group.clone(),
                        template: chat_delta_template(
                            &event,
                            index,
                            serde_json::json!({"content":""}),
                        ),
                        pointer: "/choices/0/delta/content".to_string(),
                        text: text.to_string(),
                        whole: false,
                        encoded_json: false,
                        prose_basename: true,
                        tool_key: None,
                        left_context: String::new(),
                        prose_state: ProseStreamState::default(),
                    },
                );
                *event
                    .pointer_mut(&pointer)
                    .ok_or("chat content delta is missing")? = Value::String(emitted);
                if event.pointer(&pointer).and_then(Value::as_str) == Some("")
                    && !text.is_empty()
                    && let Some(delta) = event.pointer_mut(&base).and_then(Value::as_object_mut)
                {
                    delta.remove("content");
                }
            }
            if let Some(calls) = choice
                .pointer("/delta/tool_calls")
                .and_then(Value::as_array)
            {
                for (tool_position, call) in calls.iter().enumerate() {
                    let Some(tool_index) = call.get("index").and_then(Value::as_u64) else {
                        continue;
                    };
                    let key = format!("{group}:tool:{tool_index}");
                    if let Some(name) = call.pointer("/function/name").and_then(Value::as_str) {
                        self.tool_names
                            .entry(key.clone())
                            .or_default()
                            .push_str(name);
                    }
                    let Some(text) = call.pointer("/function/arguments").and_then(Value::as_str)
                    else {
                        continue;
                    };
                    self.queue_delta(key.clone(), PendingDelta {
                        group: group.clone(),
                        template: chat_delta_template(&event, index, serde_json::json!({"tool_calls":[{"index":tool_index,"function":{"arguments":""}}]})),
                        pointer: "/choices/0/delta/tool_calls/0/function/arguments".to_string(),
                        text: text.to_string(), whole: true, encoded_json: true,
                        prose_basename: false,
                        tool_key: Some(key),
                        left_context: String::new(),
                        prose_state: ProseStreamState::default(),
                    });
                    if let Some(function) = event
                        .pointer_mut(&format!("{base}/tool_calls/{tool_position}/function"))
                        .and_then(Value::as_object_mut)
                    {
                        function.remove("arguments");
                    }
                }
                // Emit IDs/names immediately, but retain argument fragments until the choice ends.
                if let Some(calls) = event
                    .pointer_mut(&format!("{base}/tool_calls"))
                    .and_then(Value::as_array_mut)
                {
                    for call in calls.iter_mut() {
                        if call
                            .get("function")
                            .and_then(Value::as_object)
                            .is_some_and(|v| v.is_empty())
                            && let Some(call) = call.as_object_mut()
                        {
                            call.remove("function");
                        }
                    }
                    calls.retain(|call| {
                        call.as_object()
                            .is_none_or(|v| v.keys().any(|key| key != "index"))
                    });
                    if calls.is_empty()
                        && let Some(delta) = event.pointer_mut(&base).and_then(Value::as_object_mut)
                    {
                        delta.remove("tool_calls");
                    }
                }
            }
            let function_key = format!("{group}:function");
            if let Some(name) = choice
                .pointer("/delta/function_call/name")
                .and_then(Value::as_str)
            {
                self.tool_names
                    .entry(function_key.clone())
                    .or_default()
                    .push_str(name);
            }
            if let Some(text) = choice
                .pointer("/delta/function_call/arguments")
                .and_then(Value::as_str)
            {
                self.queue_delta(
                    function_key.clone(),
                    PendingDelta {
                        group: group.clone(),
                        template: chat_delta_template(
                            &event,
                            index,
                            serde_json::json!({"function_call":{"arguments":""}}),
                        ),
                        pointer: "/choices/0/delta/function_call/arguments".to_string(),
                        text: text.to_string(),
                        whole: true,
                        encoded_json: true,
                        prose_basename: false,
                        tool_key: Some(function_key),
                        left_context: String::new(),
                        prose_state: ProseStreamState::default(),
                    },
                );
                if let Some(function) = event
                    .pointer_mut(&format!("{base}/function_call"))
                    .and_then(Value::as_object_mut)
                {
                    function.remove("arguments");
                    if function.is_empty()
                        && let Some(delta) = event.pointer_mut(&base).and_then(Value::as_object_mut)
                    {
                        delta.remove("function_call");
                    }
                }
            }
            if choice
                .get("finish_reason")
                .is_some_and(|value| !value.is_null())
            {
                finished.push(group);
            }
        }
        let mut output = Vec::new();
        // A terminal chunk can also carry the last text/name delta. Emit that data before
        // flushing any held suffix; the finish marker and usage still follow exactly once.
        let terminal = if event
            .get("choices")
            .and_then(Value::as_array)
            .is_some_and(|choices| {
                choices.iter().any(|choice| {
                    choice.get("finish_reason").is_some_and(|v| !v.is_null())
                        && choice
                            .get("delta")
                            .and_then(Value::as_object)
                            .is_some_and(|delta| {
                                delta.iter().any(|(key, value)| {
                                    key != "content"
                                        || value.as_str().is_some_and(|v| !v.is_empty())
                                })
                            })
                })
            }) {
            let mut terminal = event.clone();
            if let Some(choices) = terminal.get_mut("choices").and_then(Value::as_array_mut) {
                choices.retain(|choice| choice.get("finish_reason").is_some_and(|v| !v.is_null()));
                for choice in choices {
                    if let Some(choice) = choice.as_object_mut() {
                        choice.insert("delta".to_string(), serde_json::json!({}));
                        choice.remove("logprobs");
                    }
                }
            }
            if let Some(object) = event.as_object_mut() {
                object.remove("usage");
            }
            if let Some(choices) = event.get_mut("choices").and_then(Value::as_array_mut) {
                for choice in choices {
                    if let Some(choice) = choice.as_object_mut() {
                        choice.insert("finish_reason".to_string(), Value::Null);
                    }
                }
            }
            Some(terminal)
        } else {
            for group in &finished {
                output.extend(self.flush(Some(group)));
            }
            None
        };
        if let Some(current) = event.get_mut("choices").and_then(Value::as_array_mut) {
            current.retain(|choice| {
                !choice
                    .get("delta")
                    .and_then(Value::as_object)
                    .is_some_and(|v| v.is_empty())
                    || choice.get("finish_reason").is_some_and(|v| !v.is_null())
                    || choice.get("logprobs").is_some_and(|v| !v.is_null())
            });
        }
        let suppressed = event
            .get("choices")
            .and_then(Value::as_array)
            .is_some_and(|v| v.is_empty())
            && !choices.is_empty()
            && event.get("usage").is_none_or(|v| v.is_null());
        if !suppressed {
            self.restore_chat_metadata(&mut event);
            output.push(event);
        }
        if let Some(mut terminal) = terminal {
            for group in &finished {
                output.extend(self.flush(Some(group)));
            }
            self.mapping.to_real(&mut terminal);
            output.push(terminal);
        }
        for group in finished {
            let prefix = format!("{group}:");
            self.tool_names.retain(|key, _| !key.starts_with(&prefix));
        }
        Ok(output)
    }

    fn restore_chat_metadata(&self, event: &mut Value) {
        let mut protected: Vec<(String, Value)> = Vec::new();
        for (position, choice) in event
            .get("choices")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            if choice.get("index").and_then(Value::as_u64).is_none() {
                continue;
            }
            if let Some(text) = choice.pointer("/delta/content").and_then(Value::as_str) {
                protected.push((
                    format!("/choices/{position}/delta/content"),
                    Value::String(text.to_string()),
                ));
            }
            for field in ["reasoning_content", "reasoning"] {
                let pointer = format!("/delta/{field}");
                if let Some(value) = choice.pointer(&pointer) {
                    protected.push((format!("/choices/{position}{pointer}"), value.clone()));
                }
            }
        }
        self.mapping.to_real(event);
        // Streamed content was already mapped with its preceding context, and reasoning
        // deltas must remain unmutated (matching Anthropic thinking_delta / Responses reasoning).
        for (pointer, value) in protected {
            if let Some(slot) = event.pointer_mut(&pointer) {
                *slot = value;
            }
        }
    }

    fn flush(&mut self, group: Option<&str>) -> Vec<Value> {
        let keys: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, value)| {
                group.is_none_or(|group| {
                    group == value.group || value.group.starts_with(&format!("{group}:content:"))
                })
            })
            .map(|(key, _)| key.clone())
            .collect();
        let mut output = Vec::new();
        for key in keys {
            let Some(mut pending) = self.pending.remove(&key) else {
                continue;
            };
            if pending.text.is_empty() {
                continue;
            }
            let text = if let Some(tool_key) = &pending.tool_key {
                self.restore_arguments_text(&pending.text, pending.encoded_json, tool_key)
            } else {
                self.mapping
                    .restore_prefix(
                        &pending.text,
                        true,
                        &pending.left_context,
                        pending.prose_basename,
                        &mut pending.prose_state,
                    )
                    .0
            };
            if let Some(value) = pending.template.pointer_mut(&pending.pointer) {
                *value = Value::String(text);
            }
            output.push(pending.template);
        }
        output
    }

    fn restore_arguments_text(&self, text: &str, encoded_json: bool, tool_key: &str) -> String {
        let name = self.tool_names.get(tool_key).map(String::as_str);
        if !encoded_json {
            return self.mapping.restore_tool_input(name, text);
        }
        let parsed = serde_json::from_str::<Value>(text).ok();
        let is_json = parsed.is_some();
        let mut arguments = parsed.unwrap_or_else(|| Value::String(text.to_string()));
        self.mapping.restore_tool_arguments(name, &mut arguments);
        if is_json {
            serde_json::to_string(&arguments).unwrap_or_else(|_| text.to_string())
        } else {
            arguments.as_str().unwrap_or(text).to_string()
        }
    }

    fn event_group(&self, event: &Value) -> String {
        let id = event
            .get("item_id")
            .or_else(|| event.pointer("/item/id"))
            .and_then(Value::as_str)
            .or_else(|| {
                let index = event.get("output_index")?.as_u64()?;
                self.response_items.get(&index).map(String::as_str)
            });
        if let Some(id) = id {
            return match event.get("content_index").and_then(Value::as_u64) {
                Some(index) => format!("item:{id}:content:{index}"),
                None => format!("item:{id}"),
            };
        }
        event_group(event)
    }

    fn register_response_item(&mut self, index: u64, id: &str) {
        self.response_items.insert(index, id.to_string());
        let old_group = format!("output:{index}");
        let new_group = format!("item:{id}");
        let belongs =
            |group: &str| group == old_group || group.starts_with(&format!("{old_group}:content:"));
        let keys: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, pending)| belongs(&pending.group))
            .map(|(key, _)| key.clone())
            .collect();
        for key in keys {
            if let Some(mut pending) = self.pending.remove(&key) {
                pending.group = pending.group.replacen(&old_group, &new_group, 1);
                if let Some(tool_key) = &mut pending.tool_key {
                    *tool_key = tool_key.replacen(&old_group, &new_group, 1);
                }
                self.pending
                    .insert(key.replacen(&old_group, &new_group, 1), pending);
            }
        }
        let keys: Vec<_> = self
            .tool_names
            .keys()
            .filter(|key| belongs(key))
            .cloned()
            .collect();
        for key in keys {
            if let Some(name) = self.tool_names.remove(&key) {
                self.tool_names
                    .insert(key.replacen(&old_group, &new_group, 1), name);
            }
        }
    }
}

fn qualified_tool_name(value: &Value) -> Option<String> {
    let name = value.get("name")?.as_str()?;
    Some(match value.get("namespace").and_then(Value::as_str) {
        Some(namespace) => format!("{namespace}.{name}"),
        None => name.to_string(),
    })
}

fn chat_delta_template(event: &Value, index: u64, delta: Value) -> Value {
    let mut template = event.clone();
    if let Some(object) = template.as_object_mut() {
        object.remove("usage");
        object.insert(
            "choices".to_string(),
            serde_json::json!([{"index":index,"delta":delta,"finish_reason":null}]),
        );
    }
    template
}

fn event_group(event: &Value) -> String {
    if let Some(index) = event.get("index").and_then(Value::as_u64) {
        return format!("claude:{index}");
    }
    if let Some(id) = event
        .get("item_id")
        .or_else(|| event.pointer("/item/id"))
        .and_then(Value::as_str)
    {
        return match event.get("content_index").and_then(Value::as_u64) {
            Some(index) => format!("item:{id}:content:{index}"),
            None => format!("item:{id}"),
        };
    }
    let index = event
        .get("output_index")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    match event.get("content_index").and_then(Value::as_u64) {
        Some(content) => format!("output:{index}:content:{content}"),
        None => format!("output:{index}"),
    }
}

fn event_end(bytes: &[u8]) -> Option<usize> {
    let lf = bytes.windows(2).position(|w| w == b"\n\n").map(|p| p + 2);
    let crlf = bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|p| p + 4);
    match (lf, crlf) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

fn gemini_candidates_pointer(event: &Value) -> Option<&'static str> {
    if event
        .pointer("/response/candidates")
        .is_some_and(Value::is_array)
    {
        Some("/response/candidates")
    } else if event.get("candidates").is_some_and(Value::is_array) {
        Some("/candidates")
    } else {
        None
    }
}

fn gemini_text_template(event: &Value, wrapped: bool, index: u64, role: &str) -> Value {
    let candidate = serde_json::json!({
        "index": index,
        "content": {
            "role": role,
            "parts": [{"text": ""}]
        }
    });
    let mut template = event.clone();
    if wrapped {
        if let Some(response) = template.get_mut("response").and_then(Value::as_object_mut) {
            response.remove("usageMetadata");
            response.remove("promptFeedback");
            response.insert("candidates".to_string(), Value::Array(vec![candidate]));
        }
    } else if let Some(object) = template.as_object_mut() {
        object.remove("usageMetadata");
        object.remove("promptFeedback");
        object.insert("candidates".to_string(), Value::Array(vec![candidate]));
    }
    template
}

fn looks_like_sse(text: &str) -> bool {
    let trimmed = text.trim_start();
    trimmed.starts_with("data:") || trimmed.starts_with("event:")
}

fn encode_sse_event(value: &Value, include_event_name: bool, prefix: &str) -> Vec<u8> {
    let mut output = Vec::new();
    if !prefix.is_empty() {
        output.extend_from_slice(prefix.as_bytes());
        output.push(b'\n');
    }
    if include_event_name && let Some(kind) = value.get("type").and_then(Value::as_str) {
        output.extend_from_slice(format!("event: {kind}\n").as_bytes());
    }
    output.extend(encode_event(value));
    output
}

fn encode_event(value: &Value) -> Vec<u8> {
    let mut bytes = b"data: ".to_vec();
    bytes.extend(serde_json::to_vec(value).unwrap_or_default());
    bytes.extend_from_slice(b"\n\n");
    bytes
}
