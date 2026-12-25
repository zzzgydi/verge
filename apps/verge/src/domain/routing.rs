use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use super::{AppError, Connection, ErrorCode};

pub const BUILTIN_RULE_TARGETS: [&str; 4] = ["DIRECT", "REJECT", "REJECT-DROP", "PASS"];

const MAX_PATTERN_LEN: usize = 253;
const MAX_TARGET_LEN: usize = 128;

const TWO_LEVEL_SUFFIXES: &[&str] = &[
    "co.uk",
    "org.uk",
    "gov.uk",
    "ac.uk",
    "com.cn",
    "net.cn",
    "org.cn",
    "gov.cn",
    "edu.cn",
    "com.hk",
    "org.hk",
    "edu.hk",
    "gov.hk",
    "com.tw",
    "org.tw",
    "net.tw",
    "edu.tw",
    "gov.tw",
    "com.sg",
    "com.au",
    "org.au",
    "net.au",
    "co.nz",
    "org.nz",
    "net.nz",
    "co.jp",
    "or.jp",
    "ne.jp",
    "ac.jp",
    "go.jp",
    "co.kr",
    "com.br",
    "co.za",
    "co.in",
    "co.il",
    "com.mx",
    "com.ar",
    "com.tr",
    "com.my",
    "com.vn",
    "com.ph",
    "com.ua",
    "com.pl",
    "com.ru",
    "co.id",
    "or.id",
    "github.io",
    "gitlab.io",
    "pages.dev",
    "workers.dev",
    "vercel.app",
    "netlify.app",
    "herokuapp.com",
    "appspot.com",
    "cloudfront.net",
    "amazonaws.com",
    "azurewebsites.net",
    "firebaseapp.com",
    "web.app",
    "blogspot.com",
    "wordpress.com",
    "r2.dev",
    "fly.dev",
    "railway.app",
    "onrender.com",
    "ngrok.io",
    "trycloudflare.com",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinMatchKind {
    Domain,
    DomainSuffix,
    IpCidr,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PinRuleRequest {
    pub match_kind: PinMatchKind,
    pub pattern: String,
    pub target: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ConnectionPinCandidates {
    pub domain: Option<String>,
    pub domain_suffix: Option<String>,
    pub ip_cidr: Option<String>,
}

impl ConnectionPinCandidates {
    pub fn from_connection(connection: &Connection) -> Self {
        let mut domain = None;
        let mut domain_suffix = None;
        let mut ip_cidr = None;

        let raw_host = strip_host_port(&connection.host);
        if !raw_host.is_empty() {
            if let Ok(ip) = raw_host.parse::<IpAddr>() {
                ip_cidr = Some(ip_to_host_cidr(ip));
            } else if let Ok(valid_domain) = normalize_domain(&raw_host, false) {
                domain_suffix = suggest_domain_suffix(&valid_domain);
                domain = Some(valid_domain);
            }
        }

        if domain.is_none() && ip_cidr.is_none() {
            let dest_host = strip_host_port(&connection.destination);
            if let Ok(ip) = dest_host.parse::<IpAddr>() {
                ip_cidr = Some(ip_to_host_cidr(ip));
            }
        }

        Self {
            domain,
            domain_suffix,
            ip_cidr,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.domain.is_none() && self.domain_suffix.is_none() && self.ip_cidr.is_none()
    }

    pub fn default_kind(&self) -> Option<PinMatchKind> {
        if self.domain.is_some() {
            Some(PinMatchKind::Domain)
        } else if self.domain_suffix.is_some() {
            Some(PinMatchKind::DomainSuffix)
        } else if self.ip_cidr.is_some() {
            Some(PinMatchKind::IpCidr)
        } else {
            None
        }
    }

    pub fn pattern_for(&self, kind: PinMatchKind) -> Option<&str> {
        match kind {
            PinMatchKind::Domain => self.domain.as_deref(),
            PinMatchKind::DomainSuffix => self.domain_suffix.as_deref(),
            PinMatchKind::IpCidr => self.ip_cidr.as_deref(),
        }
    }
}

impl PinRuleRequest {
    pub fn is_global_scope(&self) -> bool {
        is_builtin_rule_target(&self.target)
    }

    pub fn build_rule(&self) -> Result<String, AppError> {
        let target = validate_rule_target(&self.target)?;
        match self.match_kind {
            PinMatchKind::Domain => {
                let host = normalize_domain(&self.pattern, false)?;
                Ok(format!("DOMAIN,{host},{target}"))
            }
            PinMatchKind::DomainSuffix => {
                let suffix = normalize_domain(&self.pattern, true)?;
                Ok(format!("DOMAIN-SUFFIX,{suffix},{target}"))
            }
            PinMatchKind::IpCidr => {
                let (cidr, is_v6) = normalize_ip_cidr(&self.pattern)?;
                let rule_type = if is_v6 { "IP-CIDR6" } else { "IP-CIDR" };
                Ok(format!("{rule_type},{cidr},{target},no-resolve"))
            }
        }
    }
}

pub fn validate_rule_target(target: &str) -> Result<String, AppError> {
    let trimmed = target.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_TARGET_LEN
        || trimmed.contains(',')
        || trimmed.chars().any(|ch| ch.is_control())
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "rule target must be a non-empty proxy group or built-in policy without commas",
        ));
    }
    Ok(trimmed.to_owned())
}

pub fn is_builtin_rule_target(target: &str) -> bool {
    let trimmed = target.trim();
    BUILTIN_RULE_TARGETS
        .iter()
        .any(|builtin| builtin.eq_ignore_ascii_case(trimmed))
}

/// Return a canonical `(RULE_TYPE, normalized_pattern)` key for deduplicating pinned rules.
pub fn rule_identity_key(rule_line: &str) -> Option<(String, String)> {
    let mut parts = rule_line.split(',');
    let kind = parts.next()?.trim();
    let pattern = parts.next()?.trim();
    if kind.is_empty() || pattern.is_empty() {
        return None;
    }
    Some((kind.to_ascii_uppercase(), pattern.to_ascii_lowercase()))
}

pub fn suggest_domain_suffix(domain: &str) -> Option<String> {
    let normalized = normalize_domain(domain, false).ok()?;
    let labels: Vec<&str> = normalized.split('.').collect();
    if labels.len() < 2 {
        return None;
    }
    if labels.len() == 2 {
        if TWO_LEVEL_SUFFIXES.contains(&normalized.as_str()) {
            return None;
        }
        return Some(normalized);
    }
    let last_two = format!("{}.{}", labels[labels.len() - 2], labels[labels.len() - 1]);
    if TWO_LEVEL_SUFFIXES.contains(&last_two.as_str()) {
        Some(format!("{}.{last_two}", labels[labels.len() - 3]))
    } else {
        Some(last_two)
    }
}

fn strip_host_port(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(rest) = trimmed.strip_prefix('[')
        && let Some((ip, _)) = rest.split_once(']')
    {
        return ip.trim().to_owned();
    }
    if trimmed.parse::<IpAddr>().is_ok() {
        return trimmed.to_owned();
    }
    if let Some((host, port)) = trimmed.rsplit_once(':')
        && !host.is_empty()
        && !host.contains(':')
        && !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
    {
        return host.trim().to_owned();
    }
    trimmed.to_owned()
}

fn ip_to_host_cidr(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => format!("{v4}/32"),
        IpAddr::V6(v6) => format!("{v6}/128"),
    }
}

fn normalize_domain(raw: &str, require_dot: bool) -> Result<String, AppError> {
    let trimmed = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    if trimmed.is_empty()
        || trimmed.len() > MAX_PATTERN_LEN
        || trimmed.starts_with('.')
        || trimmed.contains("..")
        || trimmed.parse::<IpAddr>().is_ok()
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "invalid domain pattern",
        ));
    }
    if require_dot && !trimmed.contains('.') {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "domain suffix must include at least one dot",
        ));
    }
    for label in trimmed.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "invalid domain label",
            ));
        }
    }
    Ok(trimmed)
}

fn normalize_ip_cidr(raw: &str) -> Result<(String, bool), AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_PATTERN_LEN {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "invalid IP or CIDR pattern",
        ));
    }
    let (ip_part, prefix_part) = match trimmed.split_once('/') {
        Some((ip, prefix)) => (ip.trim(), Some(prefix.trim())),
        None => (trimmed, None),
    };
    let ip: IpAddr = ip_part
        .parse()
        .map_err(|_| AppError::new(ErrorCode::InvalidInput, "invalid IP address"))?;
    let (max_prefix, is_v6) = match ip {
        IpAddr::V4(_) => (32u8, false),
        IpAddr::V6(_) => (128u8, true),
    };
    let prefix = match prefix_part {
        Some(value) => {
            let parsed: u8 = value
                .parse()
                .map_err(|_| AppError::new(ErrorCode::InvalidInput, "invalid CIDR prefix"))?;
            if parsed > max_prefix {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "CIDR prefix out of range",
                ));
            }
            parsed
        }
        None => max_prefix,
    };
    Ok((format!("{ip}/{prefix}"), is_v6))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_connection(host: &str, destination: &str) -> Connection {
        Connection {
            id: "c1".into(),
            host: host.into(),
            destination: destination.into(),
            source: "127.0.0.1:50000".into(),
            network: "tcp".into(),
            process: "curl".into(),
            rule: "MATCH".into(),
            rule_payload: String::new(),
            chains: vec!["PROXY".into()],
            upload: 0,
            download: 0,
            start: String::new(),
        }
    }

    #[test]
    fn builds_valid_domain_suffix_and_ip_cidr_rules() {
        let domain = PinRuleRequest {
            match_kind: PinMatchKind::Domain,
            pattern: "API.GitHub.com.".into(),
            target: "DIRECT".into(),
        };
        assert_eq!(domain.build_rule().unwrap(), "DOMAIN,api.github.com,DIRECT");

        let suffix = PinRuleRequest {
            match_kind: PinMatchKind::DomainSuffix,
            pattern: "github.com".into(),
            target: "PROXY".into(),
        };
        assert_eq!(
            suffix.build_rule().unwrap(),
            "DOMAIN-SUFFIX,github.com,PROXY"
        );

        let ipv4 = PinRuleRequest {
            match_kind: PinMatchKind::IpCidr,
            pattern: "1.1.1.1".into(),
            target: "REJECT".into(),
        };
        assert_eq!(
            ipv4.build_rule().unwrap(),
            "IP-CIDR,1.1.1.1/32,REJECT,no-resolve"
        );

        let ipv6 = PinRuleRequest {
            match_kind: PinMatchKind::IpCidr,
            pattern: "2001:db8::1/64".into(),
            target: "DIRECT".into(),
        };
        assert_eq!(
            ipv6.build_rule().unwrap(),
            "IP-CIDR6,2001:db8::1/64,DIRECT,no-resolve"
        );
    }

    #[test]
    fn rejects_invalid_hosts_cidrs_and_targets() {
        for bad in [
            PinRuleRequest {
                match_kind: PinMatchKind::Domain,
                pattern: "1.2.3.4".into(),
                target: "DIRECT".into(),
            },
            PinRuleRequest {
                match_kind: PinMatchKind::Domain,
                pattern: "bad host.com".into(),
                target: "DIRECT".into(),
            },
            PinRuleRequest {
                match_kind: PinMatchKind::DomainSuffix,
                pattern: "localhost".into(),
                target: "DIRECT".into(),
            },
            PinRuleRequest {
                match_kind: PinMatchKind::IpCidr,
                pattern: "1.2.3.4/33".into(),
                target: "DIRECT".into(),
            },
            PinRuleRequest {
                match_kind: PinMatchKind::IpCidr,
                pattern: "not-an-ip".into(),
                target: "DIRECT".into(),
            },
            PinRuleRequest {
                match_kind: PinMatchKind::Domain,
                pattern: "example.com".into(),
                target: "PROXY,DIRECT".into(),
            },
            PinRuleRequest {
                match_kind: PinMatchKind::Domain,
                pattern: "example.com".into(),
                target: "   ".into(),
            },
        ] {
            assert_eq!(
                bad.build_rule().unwrap_err().code,
                ErrorCode::InvalidInput,
                "expected invalid input for {bad:?}"
            );
        }
    }

    #[test]
    fn suggests_registrable_domain_suffix_and_extracts_connection_candidates() {
        assert_eq!(
            suggest_domain_suffix("api.v2.github.com").as_deref(),
            Some("github.com")
        );
        assert_eq!(
            suggest_domain_suffix("static.bbc.co.uk").as_deref(),
            Some("bbc.co.uk")
        );
        assert_eq!(
            suggest_domain_suffix("alice.github.io").as_deref(),
            Some("alice.github.io")
        );
        assert_eq!(
            suggest_domain_suffix("api.example.co.nz").as_deref(),
            Some("example.co.nz")
        );
        assert_eq!(suggest_domain_suffix("github.io"), None);
        assert_eq!(
            suggest_domain_suffix("github.com").as_deref(),
            Some("github.com")
        );
        assert_eq!(suggest_domain_suffix("localhost"), None);

        let conn = sample_connection("api.github.com", "140.82.113.6:443");
        let candidates = ConnectionPinCandidates::from_connection(&conn);
        assert_eq!(candidates.domain.as_deref(), Some("api.github.com"));
        assert_eq!(candidates.domain_suffix.as_deref(), Some("github.com"));
        assert!(candidates.ip_cidr.is_none());
        assert_eq!(candidates.default_kind(), Some(PinMatchKind::Domain));

        let ip_only = sample_connection("", "[2001:db8::9]:443");
        let ip_candidates = ConnectionPinCandidates::from_connection(&ip_only);
        assert!(ip_candidates.domain.is_none());
        assert!(ip_candidates.domain_suffix.is_none());
        assert_eq!(ip_candidates.ip_cidr.as_deref(), Some("2001:db8::9/128"));
        assert_eq!(ip_candidates.default_kind(), Some(PinMatchKind::IpCidr));
    }

    #[test]
    fn classifies_builtin_targets_as_global_and_proxy_groups_as_profile_scoped() {
        for builtin in ["DIRECT", "direct", " Reject ", "REJECT-DROP", "pass"] {
            assert!(is_builtin_rule_target(builtin));
            let req = PinRuleRequest {
                match_kind: PinMatchKind::IpCidr,
                pattern: "220.197.30.67/32".into(),
                target: builtin.into(),
            };
            assert!(req.is_global_scope());
        }

        for group in ["PROXY", "狗狗加速.com", "内网处理", "🔥ChatGPT"] {
            assert!(!is_builtin_rule_target(group));
            let req = PinRuleRequest {
                match_kind: PinMatchKind::IpCidr,
                pattern: "220.197.30.67/32".into(),
                target: group.into(),
            };
            assert!(!req.is_global_scope());
            assert_eq!(
                req.build_rule().unwrap(),
                format!("IP-CIDR,220.197.30.67/32,{group},no-resolve")
            );
        }
    }
}
