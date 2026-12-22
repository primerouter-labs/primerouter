use super::*;

pub(super) fn openai_responses_ws_prewarm_suppressed(
    state: &mut OpenAiResponsesWsPrewarmState,
    now: Instant,
) -> bool {
    if state.failures == 0 {
        return false;
    }
    let Some(failed_at) = state.failed_at else {
        state.failures = 0;
        return false;
    };
    let runtime_policy = crate::domain::worker_runtime_policy::current()
        .expect("Worker runtime policy must remain available");
    if now.duration_since(failed_at)
        > Duration::from_millis(
            runtime_policy
                .document
                .codex_responses_websocket
                .prewarm_failure_window_ms,
        )
    {
        state.failures = 0;
        state.failed_at = None;
        return false;
    }
    state.failures
        >= runtime_policy
            .document
            .codex_responses_websocket
            .prewarm_failure_suppress
}

pub(super) fn next_openai_responses_ws_conn_id_locked(
    inner: &mut OpenAiResponsesWsPoolInner,
) -> String {
    inner.next_id = inner.next_id.saturating_add(1);
    format!("owsp_{}", inner.next_id)
}

pub(super) fn cleanup_openai_responses_ws_pool_locked(
    inner: &mut OpenAiResponsesWsPoolInner,
    now: Instant,
) {
    let runtime_policy = crate::domain::worker_runtime_policy::current()
        .expect("Worker runtime policy must remain available");
    let max_age = Duration::from_millis(
        runtime_policy
            .document
            .codex_responses_websocket
            .connection_max_age_ms,
    );
    let prewarm_failure_window = Duration::from_millis(
        runtime_policy
            .document
            .codex_responses_websocket
            .prewarm_failure_window_ms,
    );
    let mut expired = Vec::new();
    inner.idle.retain(|key, conns| {
        conns.retain(|conn| {
            let keep = now.duration_since(conn.created_at) <= max_age;
            if !keep {
                expired.push((key.clone(), conn.id.clone()));
            }
            keep
        });
        !conns.is_empty()
    });
    for (_, conn_id) in expired {
        evict_openai_responses_ws_conn_bindings_locked(inner, &conn_id);
    }
    inner
        .response_bindings
        .retain(|_, binding| binding.expires_at > now);
    inner
        .session_bindings
        .retain(|_, binding| binding.expires_at > now);
    inner.prewarm_states.retain(|_, state| {
        state.active
            || state.until.is_some_and(|until| now < until)
            || state
                .failed_at
                .is_some_and(|failed_at| now.duration_since(failed_at) <= prewarm_failure_window)
    });
}

pub(super) fn openai_responses_ws_idle_count(
    inner: &OpenAiResponsesWsPoolInner,
    key: &str,
) -> usize {
    inner.idle.get(key).map(Vec::len).unwrap_or(0)
}

pub(super) fn increment_openai_responses_ws_count(counts: &mut HashMap<String, usize>, key: &str) {
    let entry = counts.entry(key.to_string()).or_insert(0);
    *entry = entry.saturating_add(1);
}

pub(super) fn decrement_openai_responses_ws_count(counts: &mut HashMap<String, usize>, key: &str) {
    let Some(count) = counts.get_mut(key) else {
        return;
    };
    *count = count.saturating_sub(1);
    if *count == 0 {
        counts.remove(key);
    }
}

pub(super) fn evict_openai_responses_ws_conn_bindings_locked(
    inner: &mut OpenAiResponsesWsPoolInner,
    conn_id: &str,
) {
    inner
        .response_bindings
        .retain(|_, binding| binding.conn_id != conn_id);
    inner
        .session_bindings
        .retain(|_, binding| binding.conn_id != conn_id);
}

pub(super) fn evict_excess_openai_responses_ws_idle_locked(
    conns: &mut Vec<OpenAiResponsesWsConnection>,
    max_idle_per_pool: usize,
) -> Vec<String> {
    let mut evicted_conn_ids = Vec::new();
    while conns.len() > max_idle_per_pool {
        let Some(index) = oldest_openai_responses_ws_idle_index(conns, |conn| conn.last_used_at)
        else {
            return evicted_conn_ids;
        };
        let evicted = conns.swap_remove(index);
        evicted_conn_ids.push(evicted.id);
    }
    evicted_conn_ids
}

pub(super) fn oldest_openai_responses_ws_idle_index<T>(
    items: &[T],
    last_used_at: impl Fn(&T) -> Instant,
) -> Option<usize> {
    items
        .iter()
        .enumerate()
        .min_by_key(|(_, item)| last_used_at(item))
        .map(|(index, _)| index)
}
