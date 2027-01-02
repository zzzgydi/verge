use serde::{Deserialize, Serialize};

use super::{AppError, ExplainTargetKind, ProfileId, parse_explain_target};

/// Configuration stage that introduced or last modified an effective DNS setting.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DnsSourceLayer {
    /// Active profile's `source.yaml`.
    Profile,
    /// Enabled global pipeline (`profiles/global-pipeline.yaml`).
    GlobalPipeline,
    /// Enabled per-profile pipeline (`profiles/<id>/pipeline.yaml`).
    ProfilePipeline,
    /// Enabled global JavaScript transform (`profiles/global-script.js`).
    GlobalScript,
    /// Enabled per-profile JavaScript transform (`profiles/<id>/script.js`).
    ProfileScript,
    /// Global DNS override from Settings → Network → DNS (`dns_override: true`).
    GlobalDnsOverride,
    /// Verge built-in Tailscale MagicDNS injection (`+.ts.net -> tailscale://Verge-Tailscale`).
    TailscaleMagicDns,
    /// Mihomo implicit default when omitted by all layers.
    #[default]
    Default,
}

/// An effective DNS list item paired with the configuration layer that supplied it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DnsSourcedEntry {
    pub value: String,
    pub source: DnsSourceLayer,
}

/// An effective `dns.nameserver-policy` entry paired with its provenance layer.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DnsPolicyEntry {
    pub pattern: String,
    pub servers: Vec<String>,
    pub source: DnsSourceLayer,
}

/// Effective `dns.fake-ip-filter-mode` setting.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FakeIpFilterMode {
    /// Entries in `fake-ip-filter` bypass Fake-IP and return real IPs (Mihomo default).
    #[default]
    Blacklist,
    /// Only entries matching `fake-ip-filter` receive Fake-IPs; all others return real IPs.
    Whitelist,
    /// Mihomo rule-engine evaluation mode (`fake-ip-filter-mode: rule`).
    Rule,
}

impl FakeIpFilterMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "whitelist" => Self::Whitelist,
            "rule" => Self::Rule,
            _ => Self::Blacklist,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Blacklist => "blacklist",
            Self::Whitelist => "whitelist",
            Self::Rule => "rule",
        }
    }
}

/// Complete, credential-redacted view of the compiled `dns` section with per-field
/// and per-entry source provenance across Verge's configuration pipeline.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct EffectiveDnsSnapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<ProfileId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_name: Option<String>,
    #[serde(default)]
    pub dns_override_active: bool,
    #[serde(default)]
    pub dns_enabled: bool,
    #[serde(default)]
    pub dns_enabled_source: DnsSourceLayer,
    #[serde(default)]
    pub effective_source: DnsSourceLayer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enhanced_mode: Option<String>,
    #[serde(default)]
    pub enhanced_mode_source: DnsSourceLayer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fake_ip_range: Option<String>,
    #[serde(default)]
    pub fake_ip_range_source: DnsSourceLayer,
    #[serde(default)]
    pub fake_ip_filter_mode: FakeIpFilterMode,
    #[serde(default)]
    pub fake_ip_filter_mode_source: DnsSourceLayer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv6: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub respect_rules: Option<bool>,
    #[serde(default)]
    pub default_nameserver: Vec<DnsSourcedEntry>,
    #[serde(default)]
    pub nameserver: Vec<DnsSourcedEntry>,
    #[serde(default)]
    pub fallback: Vec<DnsSourcedEntry>,
    #[serde(default)]
    pub proxy_server_nameserver: Vec<DnsSourcedEntry>,
    #[serde(default)]
    pub direct_nameserver: Vec<DnsSourcedEntry>,
    #[serde(default)]
    pub nameserver_policy: Vec<DnsPolicyEntry>,
    #[serde(default)]
    pub fake_ip_filter: Vec<DnsSourcedEntry>,
    #[serde(default)]
    pub effective_yaml: String,
    #[serde(default)]
    pub credentials_redacted: bool,
}

/// Matched `nameserver-policy` entry for a queried domain.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DnsPolicyMatch {
    pub pattern: String,
    pub matched_clause: String,
    pub servers: Vec<String>,
    pub source: DnsSourceLayer,
}

/// Matched `fake-ip-filter` entry for a queried domain.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct FakeIpFilterMatch {
    pub pattern: String,
    pub source: DnsSourceLayer,
}

/// Deterministic Fake-IP verdict for a queried target.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FakeIpVerdict {
    /// Mihomo DNS is disabled in the effective configuration.
    DnsDisabled,
    /// Effective `enhanced-mode` is not `fake-ip` (e.g. `redir-host` or omitted).
    NotFakeIpMode,
    /// Input is an IP literal rather than a domain name.
    RawIpNoDns,
    /// Domain receives a Fake-IP address.
    FakeIp,
    /// Domain bypasses Fake-IP and receives a real IP address.
    RealIp,
    /// No static filter matched; Fake-IP applies unless a dynamic filter (`geosite:`/`rule-set:`) matches at runtime.
    FakeIpUnlessDynamicFilter,
    /// No static whitelist filter matched; real IP applies unless a dynamic filter matches at runtime.
    RealIpUnlessDynamicFilter,
    /// `fake-ip-filter-mode: rule` requires runtime rule evaluation in Mihomo.
    RuleModeDynamic,
}

/// Complete domain-level DNS resolution preview derived from [`EffectiveDnsSnapshot`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DomainDnsExplanation {
    pub input: String,
    pub normalized_target: String,
    pub target_kind: ExplainTargetKind,
    pub dns_enabled: bool,
    pub enhanced_mode: Option<String>,
    pub fake_ip_filter_mode: FakeIpFilterMode,
    pub fake_ip_verdict: FakeIpVerdict,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_fake_ip_filter: Option<FakeIpFilterMatch>,
    #[serde(default)]
    pub skipped_dynamic_filters: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_policy: Option<DnsPolicyMatch>,
    #[serde(default)]
    pub skipped_dynamic_policies: Vec<String>,
    #[serde(default)]
    pub upstream_servers: Vec<DnsSourcedEntry>,
    #[serde(default)]
    pub fallback_servers: Vec<DnsSourcedEntry>,
}

/// Evaluates which upstream DNS servers and Fake-IP behavior apply to `target`
/// under `snapshot`, reporting dynamic `geosite:` / `rule-set:` / `regexp:` entries
/// transparently rather than guessing.
pub fn explain_dns_for_domain(
    snapshot: &EffectiveDnsSnapshot,
    target: &str,
) -> Result<DomainDnsExplanation, AppError> {
    let (normalized_target, target_kind) = parse_explain_target(target)?;

    if target_kind != ExplainTargetKind::Domain {
        return Ok(DomainDnsExplanation {
            input: target.to_owned(),
            normalized_target,
            target_kind,
            dns_enabled: snapshot.dns_enabled,
            enhanced_mode: snapshot.enhanced_mode.clone(),
            fake_ip_filter_mode: snapshot.fake_ip_filter_mode,
            fake_ip_verdict: if snapshot.dns_enabled {
                FakeIpVerdict::RawIpNoDns
            } else {
                FakeIpVerdict::DnsDisabled
            },
            matched_fake_ip_filter: None,
            skipped_dynamic_filters: Vec::new(),
            matched_policy: None,
            skipped_dynamic_policies: Vec::new(),
            upstream_servers: Vec::new(),
            fallback_servers: Vec::new(),
        });
    }

    if !snapshot.dns_enabled {
        return Ok(DomainDnsExplanation {
            input: target.to_owned(),
            normalized_target,
            target_kind,
            dns_enabled: false,
            enhanced_mode: snapshot.enhanced_mode.clone(),
            fake_ip_filter_mode: snapshot.fake_ip_filter_mode,
            fake_ip_verdict: FakeIpVerdict::DnsDisabled,
            matched_fake_ip_filter: None,
            skipped_dynamic_filters: Vec::new(),
            matched_policy: None,
            skipped_dynamic_policies: Vec::new(),
            upstream_servers: Vec::new(),
            fallback_servers: Vec::new(),
        });
    }

    let mut best_policy: Option<(PolicyRank, DnsPolicyMatch)> = None;
    let mut skipped_dynamic_policies = Vec::new();
    for entry in &snapshot.nameserver_policy {
        for raw_clause in entry.pattern.split(',') {
            let clause = raw_clause.trim();
            if clause.is_empty() {
                continue;
            }
            match match_dns_pattern(&normalized_target, clause) {
                PatternMatch::Matched(rank) => {
                    let candidate = DnsPolicyMatch {
                        pattern: entry.pattern.clone(),
                        matched_clause: clause.to_owned(),
                        servers: entry.servers.clone(),
                        source: entry.source,
                    };
                    if best_policy
                        .as_ref()
                        .is_none_or(|(best_rank, _)| rank > *best_rank)
                    {
                        best_policy = Some((rank, candidate));
                    }
                }
                PatternMatch::Dynamic => {
                    if !skipped_dynamic_policies.iter().any(|item| item == clause) {
                        skipped_dynamic_policies.push(clause.to_owned());
                    }
                }
                PatternMatch::NoMatch => {}
            }
        }
    }

    let matched_policy = best_policy.map(|(_, matched)| matched);
    let (upstream_servers, fallback_servers) = if let Some(policy) = &matched_policy {
        (
            policy
                .servers
                .iter()
                .map(|server| DnsSourcedEntry {
                    value: server.clone(),
                    source: policy.source,
                })
                .collect(),
            Vec::new(),
        )
    } else {
        (snapshot.nameserver.clone(), snapshot.fallback.clone())
    };

    let is_fake_ip_mode = snapshot
        .enhanced_mode
        .as_deref()
        .is_some_and(|mode| mode.eq_ignore_ascii_case("fake-ip"));

    let mut matched_fake_ip_filter = None;
    let mut skipped_dynamic_filters = Vec::new();
    let fake_ip_verdict = if !is_fake_ip_mode {
        FakeIpVerdict::NotFakeIpMode
    } else if snapshot.fake_ip_filter_mode == FakeIpFilterMode::Rule {
        FakeIpVerdict::RuleModeDynamic
    } else {
        for entry in &snapshot.fake_ip_filter {
            let clause = entry.value.trim();
            if clause.is_empty() {
                continue;
            }
            match match_dns_pattern(&normalized_target, clause) {
                PatternMatch::Matched(_) => {
                    if matched_fake_ip_filter.is_none() {
                        matched_fake_ip_filter = Some(FakeIpFilterMatch {
                            pattern: entry.value.clone(),
                            source: entry.source,
                        });
                    }
                }
                PatternMatch::Dynamic => {
                    if !skipped_dynamic_filters.iter().any(|item| item == clause) {
                        skipped_dynamic_filters.push(clause.to_owned());
                    }
                }
                PatternMatch::NoMatch => {}
            }
        }
        match (
            snapshot.fake_ip_filter_mode,
            matched_fake_ip_filter.is_some(),
            !skipped_dynamic_filters.is_empty(),
        ) {
            (FakeIpFilterMode::Blacklist, true, _) => FakeIpVerdict::RealIp,
            (FakeIpFilterMode::Blacklist, false, true) => FakeIpVerdict::FakeIpUnlessDynamicFilter,
            (FakeIpFilterMode::Blacklist, false, false) => FakeIpVerdict::FakeIp,
            (FakeIpFilterMode::Whitelist, true, _) => FakeIpVerdict::FakeIp,
            (FakeIpFilterMode::Whitelist, false, true) => FakeIpVerdict::RealIpUnlessDynamicFilter,
            (FakeIpFilterMode::Whitelist, false, false) => FakeIpVerdict::RealIp,
            (FakeIpFilterMode::Rule, _, _) => FakeIpVerdict::RuleModeDynamic,
        }
    };

    Ok(DomainDnsExplanation {
        input: target.to_owned(),
        normalized_target,
        target_kind,
        dns_enabled: true,
        enhanced_mode: snapshot.enhanced_mode.clone(),
        fake_ip_filter_mode: snapshot.fake_ip_filter_mode,
        fake_ip_verdict,
        matched_fake_ip_filter,
        skipped_dynamic_filters,
        matched_policy,
        skipped_dynamic_policies,
        upstream_servers,
        fallback_servers,
    })
}

/// Specificity ordering approximating Mihomo's domain trie precedence:
/// exact match > fixed-depth wildcard > multi-level suffix wildcard > keyword.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct PolicyRank {
    tier: u8,
    literal_labels: usize,
    total_labels: usize,
    literal_chars: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PatternMatch {
    Matched(PolicyRank),
    NoMatch,
    Dynamic,
}

fn match_dns_pattern(domain: &str, raw_pattern: &str) -> PatternMatch {
    let trimmed = raw_pattern.trim();
    if trimmed.is_empty() {
        return PatternMatch::NoMatch;
    }

    let lower = trimmed.to_ascii_lowercase();
    if let Some((prefix, rest)) = lower.split_once(':') {
        let rest = rest.trim().trim_end_matches('.');
        match prefix.trim() {
            "geosite" | "rule-set" | "regexp" | "regex" => return PatternMatch::Dynamic,
            "full" => {
                if !rest.is_empty() && domain == rest {
                    return PatternMatch::Matched(PolicyRank {
                        tier: 4,
                        literal_labels: rest.split('.').count(),
                        total_labels: rest.split('.').count(),
                        literal_chars: rest.len(),
                    });
                }
                return PatternMatch::NoMatch;
            }
            "domain" | "suffix" => {
                let suffix = rest.trim_start_matches('.');
                if !suffix.is_empty() && domain_matches_suffix(domain, suffix) {
                    let labels = suffix.split('.').count();
                    return PatternMatch::Matched(PolicyRank {
                        tier: 2,
                        literal_labels: labels,
                        total_labels: labels,
                        literal_chars: suffix.len(),
                    });
                }
                return PatternMatch::NoMatch;
            }
            "keyword" => {
                if !rest.is_empty() && domain.contains(rest) {
                    return PatternMatch::Matched(PolicyRank {
                        tier: 1,
                        literal_labels: 0,
                        total_labels: 0,
                        literal_chars: rest.len(),
                    });
                }
                return PatternMatch::NoMatch;
            }
            _ => {}
        }
    }

    let pattern = lower.trim_end_matches('.');
    if pattern.is_empty() {
        return PatternMatch::NoMatch;
    }

    // `+.example.com` matches `example.com` and any subdomain (`a.example.com`, `a.b.example.com`).
    if let Some(rest) = pattern.strip_prefix("+.") {
        if rest.is_empty() {
            return PatternMatch::NoMatch;
        }
        return match_multi_level_pattern(domain, rest, true);
    }

    // `.example.com` matches any subdomain (`a.example.com`, `a.b.example.com`) but not `example.com`.
    if let Some(rest) = pattern.strip_prefix('.') {
        if rest.is_empty() {
            return PatternMatch::NoMatch;
        }
        return match_multi_level_pattern(domain, rest, false);
    }

    // `**.example.com` matches one or more subdomain labels before `example.com`; `**` matches all.
    if pattern == "**" || pattern == "+" {
        return PatternMatch::Matched(PolicyRank {
            tier: 1,
            literal_labels: 0,
            total_labels: 0,
            literal_chars: 0,
        });
    }
    if let Some(rest) = pattern.strip_prefix("**.") {
        if rest.is_empty() {
            return PatternMatch::NoMatch;
        }
        return match_multi_level_pattern(domain, rest, false);
    }

    let domain_labels: Vec<&str> = domain.split('.').collect();
    let pattern_labels: Vec<&str> = pattern.split('.').collect();
    if domain_labels.len() != pattern_labels.len() {
        return PatternMatch::NoMatch;
    }

    let mut has_wildcard = false;
    let mut literal_labels = 0_usize;
    let mut literal_chars = 0_usize;
    for (d_label, p_label) in domain_labels.iter().zip(pattern_labels.iter()) {
        if p_label.contains('*') {
            has_wildcard = true;
            if !label_matches_glob(d_label, p_label) {
                return PatternMatch::NoMatch;
            }
            literal_chars += p_label.bytes().filter(|&b| b != b'*').count();
        } else if d_label == p_label {
            literal_labels += 1;
            literal_chars += p_label.len();
        } else {
            return PatternMatch::NoMatch;
        }
    }

    PatternMatch::Matched(PolicyRank {
        tier: if has_wildcard { 3 } else { 4 },
        literal_labels,
        total_labels: pattern_labels.len(),
        literal_chars,
    })
}

fn match_multi_level_pattern(domain: &str, suffix: &str, include_apex: bool) -> PatternMatch {
    let domain_labels: Vec<&str> = domain.split('.').collect();
    let suffix_labels: Vec<&str> = suffix.split('.').collect();
    let min_len = if include_apex {
        suffix_labels.len()
    } else {
        suffix_labels.len() + 1
    };
    if domain_labels.len() < min_len {
        return PatternMatch::NoMatch;
    }
    let tail = &domain_labels[domain_labels.len() - suffix_labels.len()..];
    let mut literal_labels = 0_usize;
    let mut literal_chars = 0_usize;
    for (d_label, p_label) in tail.iter().zip(suffix_labels.iter()) {
        if p_label.contains('*') {
            if !label_matches_glob(d_label, p_label) {
                return PatternMatch::NoMatch;
            }
            literal_chars += p_label.bytes().filter(|&b| b != b'*').count();
        } else if d_label == p_label {
            literal_labels += 1;
            literal_chars += p_label.len();
        } else {
            return PatternMatch::NoMatch;
        }
    }
    PatternMatch::Matched(PolicyRank {
        tier: 2,
        literal_labels,
        total_labels: suffix_labels.len(),
        literal_chars,
    })
}

fn domain_matches_suffix(domain: &str, suffix: &str) -> bool {
    domain == suffix
        || domain
            .strip_suffix(suffix)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

fn label_matches_glob(label: &str, pattern: &str) -> bool {
    if pattern == "*" {
        return !label.is_empty();
    }
    let label_bytes = label.as_bytes();
    let pattern_bytes = pattern.as_bytes();
    let (mut li, mut pi) = (0_usize, 0_usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0_usize;
    while li < label_bytes.len() {
        if pi < pattern_bytes.len() && pattern_bytes[pi] == label_bytes[li] {
            li += 1;
            pi += 1;
        } else if pi < pattern_bytes.len() && pattern_bytes[pi] == b'*' {
            star_idx = Some(pi);
            match_idx = li;
            pi += 1;
        } else if let Some(star) = star_idx {
            pi = star + 1;
            match_idx += 1;
            li = match_idx;
        } else {
            return false;
        }
    }
    while pi < pattern_bytes.len() && pattern_bytes[pi] == b'*' {
        pi += 1;
    }
    pi == pattern_bytes.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_snapshot() -> EffectiveDnsSnapshot {
        EffectiveDnsSnapshot {
            profile_id: Some(ProfileId::parse("daily").unwrap()),
            profile_name: Some("Daily".into()),
            dns_override_active: true,
            dns_enabled: true,
            dns_enabled_source: DnsSourceLayer::GlobalDnsOverride,
            effective_source: DnsSourceLayer::GlobalDnsOverride,
            enhanced_mode: Some("fake-ip".into()),
            enhanced_mode_source: DnsSourceLayer::GlobalDnsOverride,
            fake_ip_range: Some("198.18.0.1/16".into()),
            fake_ip_range_source: DnsSourceLayer::GlobalDnsOverride,
            fake_ip_filter_mode: FakeIpFilterMode::Blacklist,
            fake_ip_filter_mode_source: DnsSourceLayer::Default,
            nameserver: vec![DnsSourcedEntry {
                value: "https://dns.cloudflare.com/dns-query".into(),
                source: DnsSourceLayer::GlobalDnsOverride,
            }],
            fallback: vec![DnsSourcedEntry {
                value: "tls://8.8.8.8:853".into(),
                source: DnsSourceLayer::GlobalDnsOverride,
            }],
            nameserver_policy: vec![
                DnsPolicyEntry {
                    pattern: "+.cn,+.baidu.com".into(),
                    servers: vec!["223.5.5.5".into()],
                    source: DnsSourceLayer::GlobalDnsOverride,
                },
                DnsPolicyEntry {
                    pattern: "*.api.baidu.com".into(),
                    servers: vec!["119.29.29.29".into()],
                    source: DnsSourceLayer::ProfilePipeline,
                },
                DnsPolicyEntry {
                    pattern: "v1.api.baidu.com".into(),
                    servers: vec!["1.1.1.1".into()],
                    source: DnsSourceLayer::ProfileScript,
                },
                DnsPolicyEntry {
                    pattern: "+.ts.net".into(),
                    servers: vec!["tailscale://Verge-Tailscale".into()],
                    source: DnsSourceLayer::TailscaleMagicDns,
                },
                DnsPolicyEntry {
                    pattern: "geosite:private".into(),
                    servers: vec!["system".into()],
                    source: DnsSourceLayer::Profile,
                },
            ],
            fake_ip_filter: vec![
                DnsSourcedEntry {
                    value: "*.lan".into(),
                    source: DnsSourceLayer::GlobalDnsOverride,
                },
                DnsSourcedEntry {
                    value: "+.stun.*.*".into(),
                    source: DnsSourceLayer::GlobalDnsOverride,
                },
                DnsSourcedEntry {
                    value: "time*.apple.com".into(),
                    source: DnsSourceLayer::Profile,
                },
                DnsSourcedEntry {
                    value: ".internal.corp".into(),
                    source: DnsSourceLayer::ProfilePipeline,
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn policy_specificity_prefers_exact_then_single_wildcard_then_plus_suffix() {
        let snapshot = sample_snapshot();

        let exact = explain_dns_for_domain(&snapshot, "https://V1.API.BAIDU.COM/test").unwrap();
        assert_eq!(exact.normalized_target, "v1.api.baidu.com");
        assert_eq!(
            exact.matched_policy.as_ref().unwrap().servers,
            vec!["1.1.1.1"]
        );
        assert_eq!(
            exact.matched_policy.as_ref().unwrap().source,
            DnsSourceLayer::ProfileScript
        );
        assert!(exact.fallback_servers.is_empty());

        let single_wild = explain_dns_for_domain(&snapshot, "v2.api.baidu.com").unwrap();
        assert_eq!(
            single_wild.matched_policy.as_ref().unwrap().servers,
            vec!["119.29.29.29"]
        );
        assert_eq!(
            single_wild.matched_policy.as_ref().unwrap().source,
            DnsSourceLayer::ProfilePipeline
        );

        let multi_level = explain_dns_for_domain(&snapshot, "deep.v2.api.baidu.com").unwrap();
        assert_eq!(
            multi_level.matched_policy.as_ref().unwrap().matched_clause,
            "+.baidu.com"
        );
        assert_eq!(
            multi_level.matched_policy.as_ref().unwrap().servers,
            vec!["223.5.5.5"]
        );

        let apex = explain_dns_for_domain(&snapshot, "baidu.com").unwrap();
        assert_eq!(
            apex.matched_policy.as_ref().unwrap().matched_clause,
            "+.baidu.com"
        );

        let tailnet = explain_dns_for_domain(&snapshot, "nas.tailnet.ts.net").unwrap();
        assert_eq!(
            tailnet.matched_policy.as_ref().unwrap().source,
            DnsSourceLayer::TailscaleMagicDns
        );
        assert_eq!(
            tailnet.upstream_servers[0].value,
            "tailscale://Verge-Tailscale"
        );

        let default_route = explain_dns_for_domain(&snapshot, "www.gstatic.com").unwrap();
        assert!(default_route.matched_policy.is_none());
        assert_eq!(
            default_route.upstream_servers[0].value,
            "https://dns.cloudflare.com/dns-query"
        );
        assert_eq!(default_route.fallback_servers[0].value, "tls://8.8.8.8:853");
        assert_eq!(
            default_route.skipped_dynamic_policies,
            vec!["geosite:private"]
        );
    }

    #[test]
    fn fake_ip_filter_evaluates_wildcards_dot_prefix_globs_and_modes() {
        let mut snapshot = sample_snapshot();

        // Single-level *.lan matches printer.lan, not a.b.lan or lan.
        let lan = explain_dns_for_domain(&snapshot, "printer.lan").unwrap();
        assert_eq!(lan.fake_ip_verdict, FakeIpVerdict::RealIp);
        assert_eq!(lan.matched_fake_ip_filter.unwrap().pattern, "*.lan");

        let deep_lan = explain_dns_for_domain(&snapshot, "a.b.lan").unwrap();
        assert_eq!(deep_lan.fake_ip_verdict, FakeIpVerdict::FakeIp);

        // Intra-label glob time*.apple.com matches time1.apple.com.
        let ntp = explain_dns_for_domain(&snapshot, "time1.apple.com").unwrap();
        assert_eq!(ntp.fake_ip_verdict, FakeIpVerdict::RealIp);
        assert_eq!(
            ntp.matched_fake_ip_filter.unwrap().source,
            DnsSourceLayer::Profile
        );

        // Leading dot .internal.corp matches subdomains but not apex internal.corp.
        let sub_corp = explain_dns_for_domain(&snapshot, "git.dev.internal.corp").unwrap();
        assert_eq!(sub_corp.fake_ip_verdict, FakeIpVerdict::RealIp);
        let apex_corp = explain_dns_for_domain(&snapshot, "internal.corp").unwrap();
        assert_eq!(apex_corp.fake_ip_verdict, FakeIpVerdict::FakeIp);

        // Dynamic geosite filter produces transparent caveat when no static entry matches.
        snapshot.fake_ip_filter.push(DnsSourcedEntry {
            value: "geosite:cn".into(),
            source: DnsSourceLayer::GlobalDnsOverride,
        });
        let dynamic = explain_dns_for_domain(&snapshot, "www.gstatic.com").unwrap();
        assert_eq!(
            dynamic.fake_ip_verdict,
            FakeIpVerdict::FakeIpUnlessDynamicFilter
        );
        assert_eq!(dynamic.skipped_dynamic_filters, vec!["geosite:cn"]);

        // Whitelist mode inverts the verdict.
        snapshot.fake_ip_filter_mode = FakeIpFilterMode::Whitelist;
        let wl_hit = explain_dns_for_domain(&snapshot, "printer.lan").unwrap();
        assert_eq!(wl_hit.fake_ip_verdict, FakeIpVerdict::FakeIp);
        let wl_miss = explain_dns_for_domain(&snapshot, "www.gstatic.com").unwrap();
        assert_eq!(
            wl_miss.fake_ip_verdict,
            FakeIpVerdict::RealIpUnlessDynamicFilter
        );
    }

    #[test]
    fn handles_disabled_dns_redir_host_and_raw_ip_targets() {
        let mut snapshot = sample_snapshot();
        let ip = explain_dns_for_domain(&snapshot, "1.1.1.1:443").unwrap();
        assert_eq!(ip.fake_ip_verdict, FakeIpVerdict::RawIpNoDns);
        assert!(ip.upstream_servers.is_empty());

        snapshot.enhanced_mode = Some("redir-host".into());
        let redir = explain_dns_for_domain(&snapshot, "www.gstatic.com").unwrap();
        assert_eq!(redir.fake_ip_verdict, FakeIpVerdict::NotFakeIpMode);

        snapshot.dns_enabled = false;
        let off = explain_dns_for_domain(&snapshot, "www.gstatic.com").unwrap();
        assert_eq!(off.fake_ip_verdict, FakeIpVerdict::DnsDisabled);
        assert!(off.upstream_servers.is_empty());
    }
}
