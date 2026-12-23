use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use serde::{Deserialize, Serialize};

use super::{AppError, ErrorCode, PinMatchKind, PinRuleRequest, RuleEntry};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplainTargetKind {
    Domain,
    IpV4,
    IpV6,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RuleExplanation {
    pub input: String,
    pub normalized_target: String,
    pub target_kind: ExplainTargetKind,
    pub matched: bool,
    pub rule_index: Option<usize>,
    pub rule_kind: Option<String>,
    pub rule_payload: Option<String>,
    pub proxy: Option<String>,
    pub skipped_dynamic_before_match: usize,
    pub skipped_kinds: Vec<String>,
    pub note: Option<String>,
}

/// Normalize a domain, URL, or IP (with optional port) for deterministic rule matching.
pub fn parse_explain_target(raw: &str) -> Result<(String, ExplainTargetKind), AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "explain-rule target must be a non-empty domain, URL, or IP address",
        ));
    }

    let without_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let authority = without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .trim();
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, host)| host)
        .unwrap_or(authority);
    if host_port.is_empty() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "explain-rule target is missing a host",
        ));
    }

    if let Some(rest) = host_port.strip_prefix('[') {
        let Some((ipv6_str, tail)) = rest.split_once(']') else {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "invalid bracketed IPv6 target",
            ));
        };
        if !tail.is_empty() {
            let Some(port_str) = tail.strip_prefix(':') else {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "invalid port suffix on IPv6 target",
                ));
            };
            if port_str.parse::<u16>().is_err() {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "invalid port number on IPv6 target",
                ));
            }
        }
        let ip = ipv6_str.parse::<Ipv6Addr>().map_err(|_| {
            AppError::new(ErrorCode::InvalidInput, "invalid IPv6 address in target")
        })?;
        return Ok((ip.to_string(), ExplainTargetKind::IpV6));
    }

    if let Ok(ip) = host_port.parse::<Ipv6Addr>() {
        return Ok((ip.to_string(), ExplainTargetKind::IpV6));
    }

    let host = match host_port.rsplit_once(':') {
        Some((prefix, port_str)) if !prefix.is_empty() && !prefix.contains(':') => {
            if port_str.parse::<u16>().is_err() {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "invalid port number in target",
                ));
            }
            prefix
        }
        _ => host_port,
    };

    if let Ok(ip) = host.parse::<Ipv4Addr>() {
        return Ok((ip.to_string(), ExplainTargetKind::IpV4));
    }

    let domain = host.trim_end_matches('.').to_ascii_lowercase();
    if domain.is_empty()
        || domain.len() > 253
        || domain.contains(',')
        || domain.contains(':')
        || domain.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("invalid domain or IP target: '{trimmed}'"),
        ));
    }

    Ok((domain, ExplainTargetKind::Domain))
}

/// Evaluate active Mihomo rules in order against `target` using deterministic local matchers.
/// Dynamic/runtime rules (e.g. GEOIP, GEOSITE, RULE-SET, PROCESS-NAME, DST-PORT) are counted
/// and reported transparently rather than guessed.
pub fn explain_rule(rules: &[RuleEntry], target: &str) -> Result<RuleExplanation, AppError> {
    let (normalized_target, target_kind) = parse_explain_target(target)?;
    let parsed_ip = match target_kind {
        ExplainTargetKind::IpV4 | ExplainTargetKind::IpV6 => {
            normalized_target.parse::<IpAddr>().ok()
        }
        ExplainTargetKind::Domain => None,
    };

    let mut skipped_dynamic = 0usize;
    let mut skipped_kinds: Vec<String> = Vec::new();

    for (index, entry) in rules.iter().enumerate() {
        let kind = normalize_rule_kind(&entry.kind);
        let payload = entry.payload.trim();
        let matched = match kind.as_str() {
            "DOMAIN" => {
                target_kind == ExplainTargetKind::Domain
                    && normalized_target == payload.trim_end_matches('.').to_ascii_lowercase()
            }
            "DOMAIN-SUFFIX" => {
                if target_kind != ExplainTargetKind::Domain {
                    false
                } else {
                    let suffix = payload
                        .trim_start_matches('.')
                        .trim_end_matches('.')
                        .to_ascii_lowercase();
                    !suffix.is_empty() && domain_matches_suffix(&normalized_target, &suffix)
                }
            }
            "DOMAIN-KEYWORD" => {
                target_kind == ExplainTargetKind::Domain
                    && !payload.is_empty()
                    && normalized_target.contains(&payload.to_ascii_lowercase())
            }
            "IP-CIDR" => match parsed_ip {
                Some(IpAddr::V4(ip)) => cidr_v4_contains(payload, ip),
                _ => false,
            },
            "IP-CIDR6" => match parsed_ip {
                Some(IpAddr::V6(ip)) => cidr_v6_contains(payload, ip),
                _ => false,
            },
            "MATCH" => true,
            _ => {
                skipped_dynamic += 1;
                if !kind.is_empty() && !skipped_kinds.iter().any(|existing| existing == &kind) {
                    skipped_kinds.push(kind.clone());
                }
                false
            }
        };

        if matched {
            let note = (skipped_dynamic > 0).then(|| {
                format!(
                    "{skipped_dynamic} dynamic/unsupported rule(s) ({}) appeared before this match and were not evaluated locally",
                    skipped_kinds.join(", ")
                )
            });
            return Ok(RuleExplanation {
                input: target.to_owned(),
                normalized_target,
                target_kind,
                matched: true,
                rule_index: Some(index),
                rule_kind: Some(kind),
                rule_payload: Some(payload.to_owned()),
                proxy: Some(entry.proxy.clone()),
                skipped_dynamic_before_match: skipped_dynamic,
                skipped_kinds,
                note,
            });
        }
    }

    let note = if skipped_dynamic > 0 {
        Some(format!(
            "no static rule matched; {skipped_dynamic} dynamic/unsupported rule(s) ({}) were skipped locally",
            skipped_kinds.join(", ")
        ))
    } else {
        Some("no rule matched in the active rule list".into())
    };
    Ok(RuleExplanation {
        input: target.to_owned(),
        normalized_target,
        target_kind,
        matched: false,
        rule_index: None,
        rule_kind: None,
        rule_payload: None,
        proxy: None,
        skipped_dynamic_before_match: skipped_dynamic,
        skipped_kinds,
        note,
    })
}

/// Parse a Mihomo rule string (`DOMAIN,host,TARGET`, `DOMAIN-SUFFIX,suffix,TARGET`,
/// `IP-CIDR,cidr,TARGET[,no-resolve]`, `IP-CIDR6,cidr,TARGET[,no-resolve]`) into a validated
/// [`PinRuleRequest`].
pub fn parse_pin_rule_spec(spec: &str) -> Result<PinRuleRequest, AppError> {
    let trimmed = spec.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "rule must be in the form TYPE,PATTERN,TARGET[,no-resolve]",
        ));
    }
    let parts: Vec<&str> = trimmed.split(',').map(str::trim).collect();
    if parts.len() < 3 || parts.len() > 4 {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "rule must have 3 fields (TYPE,PATTERN,TARGET) or 4 fields for IP-CIDR with no-resolve",
        ));
    }
    let kind_upper = parts[0].to_ascii_uppercase();
    let match_kind = match kind_upper.as_str() {
        "DOMAIN" => PinMatchKind::Domain,
        "DOMAIN-SUFFIX" => PinMatchKind::DomainSuffix,
        "IP-CIDR" | "IP-CIDR6" => PinMatchKind::IpCidr,
        other => {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "unsupported rule type '{other}'; allowed types are DOMAIN, DOMAIN-SUFFIX, IP-CIDR, IP-CIDR6"
                ),
            ));
        }
    };
    if parts.len() == 4
        && (match_kind != PinMatchKind::IpCidr || !parts[3].eq_ignore_ascii_case("no-resolve"))
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "only IP-CIDR/IP-CIDR6 rules may include a 4th 'no-resolve' option",
        ));
    }
    let request = PinRuleRequest {
        match_kind,
        pattern: parts[1].to_owned(),
        target: parts[2].to_owned(),
    };
    let built = request.build_rule()?;
    if kind_upper == "IP-CIDR" && built.starts_with("IP-CIDR6,") {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "IP-CIDR requires an IPv4 CIDR; use IP-CIDR6 for IPv6",
        ));
    }
    if kind_upper == "IP-CIDR6" && built.starts_with("IP-CIDR,") {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "IP-CIDR6 requires an IPv6 CIDR; use IP-CIDR for IPv4",
        ));
    }
    Ok(request)
}

fn domain_matches_suffix(domain: &str, suffix: &str) -> bool {
    if domain == suffix {
        return true;
    }
    domain.len() > suffix.len()
        && domain.ends_with(suffix)
        && domain.as_bytes()[domain.len() - suffix.len() - 1] == b'.'
}

fn normalize_rule_kind(raw: &str) -> String {
    let trimmed = raw.trim();
    let compact: String = trimmed
        .bytes()
        .filter(|byte| !matches!(byte, b'-' | b'_' | b' '))
        .map(|byte| byte.to_ascii_uppercase() as char)
        .collect();
    match compact.as_str() {
        "DOMAIN" => "DOMAIN".into(),
        "DOMAINSUFFIX" => "DOMAIN-SUFFIX".into(),
        "DOMAINKEYWORD" => "DOMAIN-KEYWORD".into(),
        "IPCIDR" => "IP-CIDR".into(),
        "IPCIDR6" => "IP-CIDR6".into(),
        "MATCH" | "FINAL" => "MATCH".into(),
        _ => trimmed.to_ascii_uppercase(),
    }
}

fn cidr_v4_contains(payload: &str, ip: Ipv4Addr) -> bool {
    let cidr = payload.split(',').next().unwrap_or("").trim();
    let Some((net_str, prefix_str)) = cidr.split_once('/') else {
        return false;
    };
    let Ok(network) = net_str.trim().parse::<Ipv4Addr>() else {
        return false;
    };
    let Ok(prefix) = prefix_str.trim().parse::<u32>() else {
        return false;
    };
    if prefix > 32 {
        return false;
    }
    let mask = if prefix == 0 {
        0u32
    } else {
        u32::MAX << (32 - prefix)
    };
    (u32::from(ip) & mask) == (u32::from(network) & mask)
}

fn cidr_v6_contains(payload: &str, ip: Ipv6Addr) -> bool {
    let cidr = payload.split(',').next().unwrap_or("").trim();
    let Some((net_str, prefix_str)) = cidr.split_once('/') else {
        return false;
    };
    let Ok(network) = net_str.trim().parse::<Ipv6Addr>() else {
        return false;
    };
    let Ok(prefix) = prefix_str.trim().parse::<u32>() else {
        return false;
    };
    if prefix > 128 {
        return false;
    }
    let mask = if prefix == 0 {
        0u128
    } else {
        u128::MAX << (128 - prefix)
    };
    (u128::from(ip) & mask) == (u128::from(network) & mask)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(kind: &str, payload: &str, proxy: &str) -> RuleEntry {
        RuleEntry {
            kind: kind.into(),
            payload: payload.into(),
            proxy: proxy.into(),
            size: -1,
        }
    }

    #[test]
    fn explains_domain_suffix_keyword_cidr_and_match_in_order() {
        let rules = vec![
            rule("DOMAIN", "api.github.com", "DIRECT"),
            rule("DOMAIN-SUFFIX", "github.com", "PROXY"),
            rule("DOMAIN-KEYWORD", "openai", "AI"),
            rule("IP-CIDR", "10.0.0.0/8", "DIRECT"),
            rule("IP-CIDR6", "2001:db8::/32", "DIRECT"),
            rule("MATCH", "", "FALLBACK"),
        ];

        let exact = explain_rule(&rules, "https://API.GitHub.com:443/repos?a=1").unwrap();
        assert!(exact.matched);
        assert_eq!(exact.normalized_target, "api.github.com");
        assert_eq!(exact.rule_index, Some(0));
        assert_eq!(exact.rule_kind.as_deref(), Some("DOMAIN"));
        assert_eq!(exact.proxy.as_deref(), Some("DIRECT"));

        let suffix = explain_rule(&rules, "gist.github.com.").unwrap();
        assert_eq!(suffix.rule_index, Some(1));
        assert_eq!(suffix.proxy.as_deref(), Some("PROXY"));

        let non_boundary = explain_rule(&rules, "notgithub.com").unwrap();
        assert_eq!(non_boundary.rule_index, Some(5));
        assert_eq!(non_boundary.rule_kind.as_deref(), Some("MATCH"));
        assert_eq!(non_boundary.proxy.as_deref(), Some("FALLBACK"));

        let keyword = explain_rule(&rules, "chat.openai.com").unwrap();
        assert_eq!(keyword.rule_index, Some(2));
        assert_eq!(keyword.proxy.as_deref(), Some("AI"));

        let ipv4 = explain_rule(&rules, "10.20.30.40:8080").unwrap();
        assert_eq!(ipv4.target_kind, ExplainTargetKind::IpV4);
        assert_eq!(ipv4.rule_index, Some(3));
        assert_eq!(ipv4.proxy.as_deref(), Some("DIRECT"));

        let ipv6 = explain_rule(&rules, "[2001:db8::42]:443").unwrap();
        assert_eq!(ipv6.target_kind, ExplainTargetKind::IpV6);
        assert_eq!(ipv6.rule_index, Some(4));
        assert_eq!(ipv6.proxy.as_deref(), Some("DIRECT"));
    }

    #[test]
    fn reports_skipped_dynamic_rules_before_match() {
        let rules = vec![
            rule("PROCESS-NAME", "curl", "DIRECT"),
            rule("RULE-SET", "cn-domains", "DIRECT"),
            rule("GEOIP", "CN", "DIRECT"),
            rule("DOMAIN-SUFFIX", "example.com", "PROXY"),
        ];

        let explanation = explain_rule(&rules, "sub.example.com").unwrap();
        assert!(explanation.matched);
        assert_eq!(explanation.rule_index, Some(3));
        assert_eq!(explanation.skipped_dynamic_before_match, 3);
        assert_eq!(
            explanation.skipped_kinds,
            vec!["PROCESS-NAME", "RULE-SET", "GEOIP"]
        );
        assert!(explanation.note.as_deref().unwrap().contains("3 dynamic"));
    }

    #[test]
    fn recognizes_mihomo_controller_camel_case_rule_types() {
        let rules = vec![
            rule("RuleSet", "private", "DIRECT"),
            rule("Domain", "api.github.com", "DIRECT"),
            rule("DomainSuffix", "github.com", "PROXY"),
            rule("DomainKeyword", "openai", "AI"),
            rule("IPCIDR", "10.0.0.0/8", "DIRECT"),
            rule("IPCIDR6", "2001:db8::/32", "DIRECT"),
            rule("Match", "", "FALLBACK"),
        ];

        let exact = explain_rule(&rules, "api.github.com").unwrap();
        assert_eq!(exact.rule_index, Some(1));
        assert_eq!(exact.rule_kind.as_deref(), Some("DOMAIN"));
        assert_eq!(exact.proxy.as_deref(), Some("DIRECT"));
        assert_eq!(exact.skipped_dynamic_before_match, 1);

        let suffix = explain_rule(&rules, "gist.github.com").unwrap();
        assert_eq!(suffix.rule_index, Some(2));
        assert_eq!(suffix.rule_kind.as_deref(), Some("DOMAIN-SUFFIX"));
        assert_eq!(suffix.proxy.as_deref(), Some("PROXY"));

        let keyword = explain_rule(&rules, "chat.openai.com").unwrap();
        assert_eq!(keyword.rule_index, Some(3));
        assert_eq!(keyword.rule_kind.as_deref(), Some("DOMAIN-KEYWORD"));
        assert_eq!(keyword.proxy.as_deref(), Some("AI"));

        let ipv4 = explain_rule(&rules, "10.1.2.3").unwrap();
        assert_eq!(ipv4.rule_index, Some(4));
        assert_eq!(ipv4.rule_kind.as_deref(), Some("IP-CIDR"));

        let ipv6 = explain_rule(&rules, "2001:db8::1").unwrap();
        assert_eq!(ipv6.rule_index, Some(5));
        assert_eq!(ipv6.rule_kind.as_deref(), Some("IP-CIDR6"));

        let fallback = explain_rule(&rules, "unmatched.example.org").unwrap();
        assert_eq!(fallback.rule_index, Some(6));
        assert_eq!(fallback.rule_kind.as_deref(), Some("MATCH"));
        assert_eq!(fallback.proxy.as_deref(), Some("FALLBACK"));
    }

    #[test]
    fn rejects_invalid_targets_and_parses_pin_rule_specs() {
        assert!(explain_rule(&[], "").is_err());
        assert!(explain_rule(&[], "bad host").is_err());
        assert!(explain_rule(&[], "example.com:99999").is_err());

        let domain = parse_pin_rule_spec("DOMAIN,api.github.com,DIRECT").unwrap();
        assert_eq!(domain.build_rule().unwrap(), "DOMAIN,api.github.com,DIRECT");

        let cidr = parse_pin_rule_spec("IP-CIDR,1.1.1.1/32,DIRECT,no-resolve").unwrap();
        assert_eq!(
            cidr.build_rule().unwrap(),
            "IP-CIDR,1.1.1.1/32,DIRECT,no-resolve"
        );

        assert!(parse_pin_rule_spec("GEOIP,CN,DIRECT").is_err());
        assert!(parse_pin_rule_spec("DOMAIN,example.com,DIRECT,no-resolve").is_err());
        assert!(parse_pin_rule_spec("IP-CIDR,2001:db8::/32,DIRECT").is_err());
    }
}
