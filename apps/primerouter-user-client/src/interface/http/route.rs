pub(crate) fn route_provider_override(route: &str) -> Option<&str> {
    let route = route
        .split('?')
        .next()
        .unwrap_or(route)
        .trim_end_matches('/');
    if let Some((provider, suffix)) = route
        .strip_prefix("/providers/")
        .and_then(|value| value.split_once('/'))
        && !provider.is_empty()
        && (suffix == "v1" || suffix.starts_with("v1/"))
    {
        return Some(provider);
    }
    if route == "/openai/v1"
        || route == "/v1beta/openai/models"
        || route.starts_with("/v1beta/openai/models/")
        || route.starts_with("/openai/v1/")
        || route == "/backend-api/codex/responses"
        || route.starts_with("/backend-api/codex/responses/")
    {
        return Some("openai");
    }
    if route == "/anthropic/v1"
        || route.starts_with("/anthropic/v1/")
        || route == "/claude/v1"
        || route.starts_with("/claude/v1/")
    {
        return Some("anthropic");
    }
    if route == "/antigravity/v1"
        || route.starts_with("/antigravity/v1/")
        || route == "/antigravity/models"
    {
        return Some("antigravity");
    }
    None
}

pub(crate) fn normalize_route_path(route: &str) -> String {
    if let Some((provider, suffix)) = route
        .strip_prefix("/providers/")
        .and_then(|value| value.split_once('/'))
        && !provider.is_empty()
        && (suffix == "v1" || suffix.starts_with("v1/"))
    {
        return format!("/{suffix}");
    }
    route
        .strip_prefix("/openai/v1/")
        .map(|suffix| format!("/v1/{suffix}"))
        .or_else(|| (route == "/openai/v1").then(|| "/v1".to_string()))
        .or_else(|| {
            route
                .strip_prefix("/anthropic/v1/")
                .map(|suffix| format!("/v1/{suffix}"))
        })
        .or_else(|| (route == "/anthropic/v1").then(|| "/v1".to_string()))
        .or_else(|| {
            route
                .strip_prefix("/claude/v1/")
                .map(|suffix| format!("/v1/{suffix}"))
        })
        .or_else(|| (route == "/claude/v1").then(|| "/v1".to_string()))
        .or_else(|| {
            route
                .strip_prefix("/antigravity/v1/")
                .map(|suffix| format!("/v1/{suffix}"))
        })
        .or_else(|| (route == "/antigravity/v1").then(|| "/v1".to_string()))
        .or_else(|| (route == "/antigravity/models").then(|| "/v1/models".to_string()))
        .or_else(|| {
            route
                .strip_prefix("/backend-api/codex/responses/")
                .map(|suffix| format!("/v1/responses/{suffix}"))
        })
        .or_else(|| (route == "/backend-api/codex/responses").then(|| "/v1/responses".to_string()))
        .or_else(|| {
            route
                .strip_prefix("/responses/")
                .map(|suffix| format!("/v1/responses/{suffix}"))
        })
        .or_else(|| (route == "/responses").then(|| "/v1/responses".to_string()))
        .or_else(|| (route == "/chat/completions").then(|| "/v1/chat/completions".to_string()))
        .or_else(|| (route == "/completions").then(|| "/v1/completions".to_string()))
        .or_else(|| (route == "/messages").then(|| "/v1/messages".to_string()))
        .or_else(|| {
            (route == "/messages/count_tokens").then(|| "/v1/messages/count_tokens".to_string())
        })
        .or_else(|| (route == "/models").then(|| "/v1/models".to_string()))
        .or_else(|| {
            route
                .strip_prefix("/models/")
                .map(|suffix| format!("/v1/models/{suffix}"))
        })
        .or_else(|| (route == "/images/generations").then(|| "/v1/images/generations".to_string()))
        .or_else(|| (route == "/images/edits").then(|| "/v1/images/edits".to_string()))
        .unwrap_or_else(|| route.to_string())
}

pub(super) fn is_provider_route(method: &str, route: &str) -> bool {
    match method {
        "GET" => {
            matches!(
                route,
                "/v1/models" | "/v1beta/openai/models" | "/v1/responses"
            ) || route.starts_with("/v1/models/")
                || route.starts_with("/v1beta/openai/models/")
        }
        "POST" => {
            matches!(
                route,
                "/v1/messages"
                    | "/v1/messages/count_tokens"
                    | "/v1/chat/completions"
                    | "/v1/completions"
                    | "/v1/alpha/search"
                    | "/alpha/search"
                    | "/v1/responses"
                    | "/v1/images/generations"
                    | "/v1/images/edits"
            ) || route.starts_with("/v1/responses/")
        }
        _ => false,
    }
}
