pub(crate) fn credential_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "authorization"
            | "proxy-authorization"
            | "x-api-key"
            | "x-goog-api-key"
            | "api-key"
            | "apikey"
            | "cookie"
            | "set-cookie"
            | "x-auth-token"
            | "authentication"
    )
}
