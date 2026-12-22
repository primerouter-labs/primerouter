use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Public multi-tenant hosting suffixes excluded from root-domain wildcard matching.
///
/// Explicit BYOK exact-host entries are not blocked by this list.
pub const PUBLIC_MULTITENANT_SUFFIXES: &[&str] = &[
    "run.app",
    "cloudfunctions.net",
    "appspot.com",
    "web.app",
    "firebaseapp.com",
    "storage.googleapis.com",
    "firebasestorage.googleapis.com",
    "sites.google.com",
    "drive.google.com",
    "docs.google.com",
    "googleusercontent.com",
    "s3.amazonaws.com",
    "s3-accelerate.amazonaws.com",
    "execute-api.amazonaws.com",
    "compute.amazonaws.com",
    "compute-1.amazonaws.com",
    "elb.amazonaws.com",
    "apprunner.amazonaws.com",
    "rds.amazonaws.com",
    "vpce.amazonaws.com",
    "es.amazonaws.com",
    "aoss.amazonaws.com",
    "opensearch.amazonaws.com",
    "eks.amazonaws.com",
    "mq.amazonaws.com",
    "iot.amazonaws.com",
    "elasticbeanstalk.com",
    "on.aws",
    "cloudfront.net",
    "amplifyapp.com",
    "awsapprunner.com",
    "blob.core.windows.net",
    "azurewebsites.net",
    "pages.dev",
    "workers.dev",
    "herokuapp.com",
    "vercel.app",
    "netlify.app",
    "github.io",
];

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum DomainAllowlistError {
    EmptyAllowlist,
    InvalidUrl(String),
    InvalidHost(String),
    InvalidRule(String),
    PublicMultiTenantHost(String),
    HostNotAllowed { host: String },
}

impl fmt::Display for DomainAllowlistError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyAllowlist => {
                formatter.write_str("allowed upstream domain list is empty")
            }
            Self::InvalidUrl(detail) => {
                write!(formatter, "upstream URL is invalid: {detail}")
            }
            Self::InvalidHost(detail) => {
                write!(formatter, "upstream host is invalid: {detail}")
            }
            Self::InvalidRule(detail) => {
                write!(formatter, "allowed upstream domain rule is invalid: {detail}")
            }
            Self::PublicMultiTenantHost(host) => {
                write!(
                    formatter,
                    "upstream host '{host}' is blocked by the public multi-tenant suffix policy"
                )
            }
            Self::HostNotAllowed { host } => {
                write!(
                    formatter,
                    "upstream host '{host}' is not permitted by the sealed allowed domains"
                )
            }
        }
    }
}

impl std::error::Error for DomainAllowlistError {}

pub fn is_public_multitenant_host(host: &str) -> bool {
    let Ok(normalized) = normalize_dns_hostname(host) else {
        return false;
    };
    is_public_multitenant_normalized(&normalized)
}

fn is_public_multitenant_normalized(normalized_host: &str) -> bool {
    if PUBLIC_MULTITENANT_SUFFIXES.iter().any(|suffix| {
        normalized_host == *suffix
            || normalized_host
                .strip_suffix(suffix)
                .is_some_and(|prefix| prefix.ends_with('.'))
    }) {
        return true;
    }
    is_aws_multitenant_host(normalized_host)
}

fn is_aws_multitenant_service_label(label: &str) -> bool {
    matches!(
        label,
        "execute-api"
            | "s3"
            | "s3-website"
            | "s3-control"
            | "s3-accesspoint"
            | "s3-object-lambda"
            | "s3-outposts"
            | "s3-accelerate"
            | "s3-fips"
            | "s3-accesspoint-fips"
            | "s3-control-fips"
            | "compute"
            | "compute-1"
            | "elb"
            | "apprunner"
            | "rds"
            | "vpce"
            | "es"
            | "aoss"
            | "opensearch"
            | "eks"
            | "mq"
            | "iot"
    ) || label.starts_with("s3-")
        || label.starts_with("s3express-")
}

fn is_aws_multitenant_host(normalized_host: &str) -> bool {
    let Some(prefix) = normalized_host
        .strip_suffix(".amazonaws.com")
        .or_else(|| normalized_host.strip_suffix(".amazonaws.com.cn"))
    else {
        return false;
    };
    let labels: Vec<&str> = prefix.split('.').collect();
    let Some(&last) = labels.last() else {
        return false;
    };
    if is_aws_multitenant_service_label(last) {
        return true;
    }
    if last == "dualstack"
        && labels.len() >= 2
        && is_aws_multitenant_service_label(labels[labels.len() - 2])
    {
        return true;
    }
    if labels.len() >= 2 {
        let second_last = labels[labels.len() - 2];
        if is_aws_multitenant_service_label(second_last) {
            return true;
        }
        if second_last == "dualstack"
            && labels.len() >= 3
            && is_aws_multitenant_service_label(labels[labels.len() - 3])
        {
            return true;
        }
    }
    false
}

fn has_forbidden_host_syntax(raw: &str) -> bool {
    raw.is_empty()
        || !raw.is_ascii()
        || raw.contains("://")
        || raw.bytes().any(|byte| {
            byte.is_ascii_whitespace()
                || byte.is_ascii_control()
                || matches!(byte, b'*' | b'/' | b'\\' | b'?' | b'#' | b'@')
        })
}

fn normalize_dns_hostname(raw: &str) -> Result<String, DomainAllowlistError> {
    if has_forbidden_host_syntax(raw) || raw.contains(':') || raw.contains('[') || raw.contains(']')
    {
        return Err(DomainAllowlistError::InvalidHost(raw.to_string()));
    }
    let lowered = raw.to_ascii_lowercase();
    let stripped = lowered.strip_suffix('.').unwrap_or(&lowered);
    if stripped.is_empty() || stripped.len() > 253 {
        return Err(DomainAllowlistError::InvalidHost(raw.to_string()));
    }
    if stripped.parse::<Ipv4Addr>().is_ok() || stripped.parse::<IpAddr>().is_ok() {
        return Err(DomainAllowlistError::InvalidHost(raw.to_string()));
    }
    let mut last_label = "";
    for label in stripped.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return Err(DomainAllowlistError::InvalidHost(raw.to_string()));
        }
        last_label = label;
    }
    // Reject numeric-only final labels (e.g. shorthand/decimal IPv4 literals).
    if last_label.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(DomainAllowlistError::InvalidHost(raw.to_string()));
    }
    Ok(stripped.to_string())
}

fn parse_port(raw: &str, original: &str) -> Result<u16, DomainAllowlistError> {
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(DomainAllowlistError::InvalidHost(original.to_string()));
    }
    let port = raw
        .parse::<u16>()
        .map_err(|_| DomainAllowlistError::InvalidHost(original.to_string()))?;
    if port == 0 {
        return Err(DomainAllowlistError::InvalidHost(original.to_string()));
    }
    Ok(port)
}

fn parse_exact_host_and_port(raw: &str) -> Result<(String, Option<u16>), DomainAllowlistError> {
    if has_forbidden_host_syntax(raw) {
        return Err(DomainAllowlistError::InvalidHost(raw.to_string()));
    }
    if let Some(rest) = raw.strip_prefix('[') {
        let Some(end_bracket) = rest.find(']') else {
            return Err(DomainAllowlistError::InvalidHost(raw.to_string()));
        };
        let addr_str = &rest[..end_bracket];
        let ipv6 = addr_str
            .parse::<Ipv6Addr>()
            .map_err(|_| DomainAllowlistError::InvalidHost(raw.to_string()))?;
        let remainder = &rest[end_bracket + 1..];
        let port = if remainder.is_empty() {
            None
        } else if let Some(port_str) = remainder.strip_prefix(':') {
            Some(parse_port(port_str, raw)?)
        } else {
            return Err(DomainAllowlistError::InvalidHost(raw.to_string()));
        };
        return Ok((ipv6.to_string(), port));
    }

    // Bare IPv6 address without brackets (contains multiple colons).
    if raw.matches(':').count() > 1 {
        let ipv6 = raw
            .parse::<Ipv6Addr>()
            .map_err(|_| DomainAllowlistError::InvalidHost(raw.to_string()))?;
        return Ok((ipv6.to_string(), None));
    }

    let (host_part, port) = match raw.split_once(':') {
        Some((host_part, port_part)) => (host_part, Some(parse_port(port_part, raw)?)),
        None => (raw, None),
    };
    if host_part.contains('[') || host_part.contains(']') {
        return Err(DomainAllowlistError::InvalidHost(raw.to_string()));
    }
    if let Ok(ipv4) = host_part.parse::<Ipv4Addr>() {
        return Ok((ipv4.to_string(), port));
    }
    let normalized = normalize_dns_hostname(host_part)?;
    Ok((normalized, port))
}

fn format_exact_host_and_port(host: &str, port: Option<u16>) -> String {
    match port {
        Some(port) if host.contains(':') => format!("[{host}]:{port}"),
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    }
}

/// Normalize and validate a root-domain rule (must have >= 2 labels, cannot be an IP literal,
/// cannot carry a port, and cannot itself be a denylisted public multi-tenant suffix).
pub fn normalize_root_domain(raw: &str) -> Result<String, DomainAllowlistError> {
    let normalized = normalize_dns_hostname(raw).map_err(|_| {
        DomainAllowlistError::InvalidRule(format!("invalid root domain '{raw}'"))
    })?;
    if !normalized.contains('.') {
        return Err(DomainAllowlistError::InvalidRule(format!(
            "root domain '{raw}' must contain at least two labels"
        )));
    }
    if is_public_multitenant_normalized(&normalized) {
        return Err(DomainAllowlistError::InvalidRule(format!(
            "root domain '{raw}' is a denylisted public multi-tenant suffix"
        )));
    }
    Ok(normalized)
}

/// Normalize and validate an exact-host rule (used for BYOK / explicit endpoints).
pub fn normalize_exact_host(raw: &str) -> Result<String, DomainAllowlistError> {
    let (host, port) = parse_exact_host_and_port(raw).map_err(|_| {
        DomainAllowlistError::InvalidRule(format!("invalid exact host '{raw}'"))
    })?;
    Ok(format_exact_host_and_port(&host, port))
}

/// Normalize, validate, and deduplicate an allowlist while preserving order.
pub fn normalize_allowed_domains(
    domains: &[String],
    exact_hosts: bool,
) -> Result<Vec<String>, DomainAllowlistError> {
    if domains.is_empty() {
        return Err(DomainAllowlistError::EmptyAllowlist);
    }
    let mut normalized = Vec::with_capacity(domains.len());
    for entry in domains {
        let canonical = if exact_hosts {
            normalize_exact_host(entry)?
        } else {
            normalize_root_domain(entry)?
        };
        if !normalized.contains(&canonical) {
            normalized.push(canonical);
        }
    }
    Ok(normalized)
}

struct ParsedUrlAuthority {
    host: String,
    effective_port: u16,
}

fn parse_url_authority(url: &str) -> Result<ParsedUrlAuthority, DomainAllowlistError> {
    if url.is_empty()
        || !url.is_ascii()
        || url
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
    {
        return Err(DomainAllowlistError::InvalidUrl(
            "URL contains whitespace, control, or non-ASCII characters".to_string(),
        ));
    }
    let Some((scheme_raw, after_scheme)) = url.split_once("://") else {
        return Err(DomainAllowlistError::InvalidUrl(
            "URL is missing scheme".to_string(),
        ));
    };
    let scheme = scheme_raw.to_ascii_lowercase();
    let default_port = match scheme.as_str() {
        "https" | "wss" => 443u16,
        "http" | "ws" => 80u16,
        _ => {
            return Err(DomainAllowlistError::InvalidUrl(format!(
                "unsupported URL scheme '{scheme_raw}'"
            )));
        }
    };
    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    if authority.is_empty() {
        return Err(DomainAllowlistError::InvalidUrl(
            "URL is missing host authority".to_string(),
        ));
    }
    if authority.contains('@') || authority.contains('\\') {
        return Err(DomainAllowlistError::InvalidUrl(
            "URL authority must not contain userinfo or backslashes".to_string(),
        ));
    }
    let (host, explicit_port) = parse_exact_host_and_port(authority)
        .map_err(|_| DomainAllowlistError::InvalidUrl(format!("invalid host '{authority}'")))?;
    let effective_port = explicit_port.unwrap_or(default_port);
    Ok(ParsedUrlAuthority {
        host,
        effective_port,
    })
}

/// Extract the canonical lowercase host (without port) from an upstream URL.
pub fn extract_url_host(url: &str) -> Result<String, DomainAllowlistError> {
    Ok(parse_url_authority(url)?.host)
}

/// Extract the canonical exact host entry (`host` for HTTPS/WSS default port 443,
/// or `host:port` for any other port including HTTP/WS port 80) from an upstream URL.
pub fn extract_url_exact_host(url: &str) -> Result<String, DomainAllowlistError> {
    let authority = parse_url_authority(url)?;
    let port = (authority.effective_port != 443).then_some(authority.effective_port);
    Ok(format_exact_host_and_port(&authority.host, port))
}

fn root_domain_matches(host: &str, rule: &str) -> bool {
    host == rule
        || host
            .strip_suffix(rule)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

fn allows_host_inner(
    host: &str,
    port_override: Option<u16>,
    allowed_domains: &[String],
    exact_hosts: bool,
) -> Result<String, DomainAllowlistError> {
    if allowed_domains.is_empty() {
        return Err(DomainAllowlistError::EmptyAllowlist);
    }

    if exact_hosts {
        let (candidate_host, parsed_port) = parse_exact_host_and_port(host)?;
        let candidate_port = port_override.or(parsed_port);
        let mut parsed_rules = Vec::with_capacity(allowed_domains.len());
        for rule in allowed_domains {
            parsed_rules.push(parse_exact_host_and_port(rule).map_err(|_| {
                DomainAllowlistError::InvalidRule(format!("invalid exact host '{rule}'"))
            })?);
        }
        let matched = parsed_rules.iter().any(|(rule_host, rule_port)| {
            candidate_host == *rule_host
                && match rule_port {
                    Some(expected_port) => candidate_port == Some(*expected_port),
                    None => candidate_port.is_none() || candidate_port == Some(443),
                }
        });
        if matched {
            Ok(candidate_host)
        } else {
            Err(DomainAllowlistError::HostNotAllowed {
                host: format_exact_host_and_port(&candidate_host, candidate_port),
            })
        }
    } else {
        let candidate_host = normalize_dns_hostname(host)?;
        if let Some(port) = port_override
            && port != 443
        {
            return Err(DomainAllowlistError::HostNotAllowed {
                host: format_exact_host_and_port(&candidate_host, Some(port)),
            });
        }
        let mut normalized_rules = Vec::with_capacity(allowed_domains.len());
        for rule in allowed_domains {
            normalized_rules.push(normalize_root_domain(rule)?);
        }
        if is_public_multitenant_normalized(&candidate_host) {
            return Err(DomainAllowlistError::PublicMultiTenantHost(candidate_host));
        }
        if normalized_rules
            .iter()
            .any(|rule| root_domain_matches(&candidate_host, rule))
        {
            Ok(candidate_host)
        } else {
            Err(DomainAllowlistError::HostNotAllowed {
                host: candidate_host,
            })
        }
    }
}

pub fn allows_host(
    host: &str,
    allowed_domains: &[String],
    exact_hosts: bool,
) -> Result<(), DomainAllowlistError> {
    allows_host_inner(host, None, allowed_domains, exact_hosts).map(|_| ())
}

pub fn allows_host_port(
    host: &str,
    port: u16,
    allowed_domains: &[String],
    exact_hosts: bool,
) -> Result<(), DomainAllowlistError> {
    if port == 0 {
        return Err(DomainAllowlistError::InvalidHost(format!("{host}:{port}")));
    }
    allows_host_inner(host, Some(port), allowed_domains, exact_hosts).map(|_| ())
}

pub fn allows_url(
    url: &str,
    allowed_domains: &[String],
    exact_hosts: bool,
) -> Result<String, DomainAllowlistError> {
    let authority = parse_url_authority(url)?;
    if exact_hosts {
        allows_host_inner(
            &authority.host,
            Some(authority.effective_port),
            allowed_domains,
            true,
        )
    } else {
        allows_host_inner(&authority.host, None, allowed_domains, false)
    }
}

/// Returns true iff every host permitted by `(supplier_domains, supplier_exact)` is also
/// permitted by the buyer's root-domain allowlist `buyer_domains`.
pub fn is_subset_of(
    supplier_domains: &[String],
    supplier_exact: bool,
    buyer_domains: &[String],
) -> bool {
    if supplier_domains.is_empty() || buyer_domains.is_empty() {
        return false;
    }
    let Ok(normalized_buyer) = normalize_allowed_domains(buyer_domains, false) else {
        return false;
    };
    if supplier_exact {
        supplier_domains.iter().all(|supplier_entry| {
            let Ok((supplier_host, _port)) = parse_exact_host_and_port(supplier_entry) else {
                return false;
            };
            allows_host(&supplier_host, &normalized_buyer, false).is_ok()
        })
    } else {
        supplier_domains.iter().all(|supplier_entry| {
            let Ok(supplier_root) = normalize_root_domain(supplier_entry) else {
                return false;
            };
            normalized_buyer
                .iter()
                .any(|buyer_root| root_domain_matches(&supplier_root, buyer_root))
        })
    }
}
