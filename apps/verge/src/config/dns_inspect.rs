use std::collections::HashMap;

use serde_yaml::{Mapping, Value};

use super::transfer::{sanitize_dns_string_scalar, sanitize_dns_yaml_value};
use super::*;
use crate::domain::{
    AppError, DnsPolicyEntry, DnsSourceLayer, DnsSourcedEntry, EffectiveDnsSnapshot,
    FakeIpFilterMode, ProfileId,
};

#[derive(Default)]
struct DnsProvenanceTracker {
    current_dns: Option<Mapping>,
    effective_source: DnsSourceLayer,
    scalar_sources: HashMap<&'static str, DnsSourceLayer>,
    list_sources: HashMap<&'static str, Vec<(String, DnsSourceLayer)>>,
    policy_sources: HashMap<String, (Vec<String>, DnsSourceLayer)>,
}

const TRACKED_SCALAR_KEYS: [&str; 4] = [
    "enable",
    "enhanced-mode",
    "fake-ip-range",
    "fake-ip-filter-mode",
];

const TRACKED_LIST_KEYS: [&str; 6] = [
    "default-nameserver",
    "nameserver",
    "fallback",
    "proxy-server-nameserver",
    "direct-nameserver",
    "fake-ip-filter",
];

impl DnsProvenanceTracker {
    fn record_replace(&mut self, layer: DnsSourceLayer, dns: Option<&Mapping>) {
        self.scalar_sources.clear();
        self.list_sources.clear();
        self.policy_sources.clear();
        self.current_dns = dns.cloned();
        let Some(dns) = dns else {
            self.effective_source = DnsSourceLayer::Default;
            return;
        };
        self.effective_source = layer;
        for key in TRACKED_SCALAR_KEYS {
            if dns.get(key).is_some_and(|v| !v.is_null()) {
                self.scalar_sources.insert(key, layer);
            }
        }
        for key in TRACKED_LIST_KEYS {
            let entries = extract_string_list(dns.get(key))
                .into_iter()
                .map(|value| (value, layer))
                .collect();
            self.list_sources.insert(key, entries);
        }
        for (pattern, servers) in extract_policy_map(dns.get("nameserver-policy")) {
            self.policy_sources.insert(pattern, (servers, layer));
        }
    }

    fn record_diff(&mut self, layer: DnsSourceLayer, next_dns: Option<&Mapping>) {
        if self.current_dns.as_ref() == next_dns {
            return;
        }
        let prev_dns = self.current_dns.clone();
        self.current_dns = next_dns.cloned();
        let Some(next) = next_dns else {
            self.scalar_sources.clear();
            self.list_sources.clear();
            self.policy_sources.clear();
            self.effective_source = layer;
            return;
        };
        self.effective_source = layer;

        for key in TRACKED_SCALAR_KEYS {
            let prev_val = prev_dns.as_ref().and_then(|m| m.get(key));
            let next_val = next.get(key);
            if next_val.is_none_or(Value::is_null) {
                self.scalar_sources.remove(key);
            } else if prev_val != next_val {
                self.scalar_sources.insert(key, layer);
            }
        }

        for key in TRACKED_LIST_KEYS {
            let next_items = extract_string_list(next.get(key));
            let mut prev_pool: HashMap<String, Vec<DnsSourceLayer>> = HashMap::new();
            if let Some(prev_entries) = self.list_sources.get(key) {
                for (value, src) in prev_entries {
                    prev_pool.entry(value.clone()).or_default().push(*src);
                }
            }
            for sources in prev_pool.values_mut() {
                sources.reverse();
            }
            let updated = next_items
                .into_iter()
                .map(|value| {
                    let src = prev_pool
                        .get_mut(&value)
                        .and_then(Vec::pop)
                        .unwrap_or(layer);
                    (value, src)
                })
                .collect();
            self.list_sources.insert(key, updated);
        }

        let next_policies = extract_policy_map(next.get("nameserver-policy"));
        let mut updated_policies = HashMap::with_capacity(next_policies.len());
        for (pattern, servers) in next_policies {
            let src = match self.policy_sources.get(&pattern) {
                Some((prev_servers, prev_src)) if *prev_servers == servers => *prev_src,
                _ => layer,
            };
            updated_policies.insert(pattern, (servers, src));
        }
        self.policy_sources = updated_policies;
    }

    fn into_snapshot(
        self,
        profile_id: Option<ProfileId>,
        profile_name: Option<String>,
        dns_override_active: bool,
    ) -> Result<EffectiveDnsSnapshot, AppError> {
        let Some(dns) = self.current_dns else {
            return Ok(EffectiveDnsSnapshot {
                profile_id,
                profile_name,
                dns_override_active,
                ..Default::default()
            });
        };

        let mut credentials_redacted = false;
        let mut sanitize_entry = |raw: String| -> String {
            if let Some(clean) = sanitize_dns_string_scalar(&raw) {
                credentials_redacted = true;
                clean
            } else {
                raw
            }
        };

        let dns_enabled = dns.get("enable").and_then(Value::as_bool).unwrap_or(false);
        let dns_enabled_source = self
            .scalar_sources
            .get("enable")
            .copied()
            .unwrap_or(DnsSourceLayer::Default);

        let enhanced_mode = dns
            .get("enhanced-mode")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let enhanced_mode_source = if enhanced_mode.is_some() {
            self.scalar_sources
                .get("enhanced-mode")
                .copied()
                .unwrap_or(DnsSourceLayer::Default)
        } else {
            DnsSourceLayer::Default
        };

        let fake_ip_range = dns
            .get("fake-ip-range")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let fake_ip_range_source = if fake_ip_range.is_some() {
            self.scalar_sources
                .get("fake-ip-range")
                .copied()
                .unwrap_or(DnsSourceLayer::Default)
        } else {
            DnsSourceLayer::Default
        };

        let fake_ip_filter_mode_raw = dns
            .get("fake-ip-filter-mode")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let fake_ip_filter_mode = fake_ip_filter_mode_raw
            .map(FakeIpFilterMode::parse)
            .unwrap_or_default();
        let fake_ip_filter_mode_source = if fake_ip_filter_mode_raw.is_some() {
            self.scalar_sources
                .get("fake-ip-filter-mode")
                .copied()
                .unwrap_or(DnsSourceLayer::Default)
        } else {
            DnsSourceLayer::Default
        };

        let listen = dns
            .get("listen")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let ipv6 = dns.get("ipv6").and_then(Value::as_bool);
        let respect_rules = dns.get("respect-rules").and_then(Value::as_bool);

        let mut build_list = |key: &str, redact_urls: bool| -> Vec<DnsSourcedEntry> {
            self.list_sources
                .get(key)
                .into_iter()
                .flatten()
                .map(|(value, source)| DnsSourcedEntry {
                    value: if redact_urls {
                        sanitize_entry(value.clone())
                    } else {
                        value.clone()
                    },
                    source: *source,
                })
                .collect()
        };

        let default_nameserver = build_list("default-nameserver", true);
        let nameserver = build_list("nameserver", true);
        let fallback = build_list("fallback", true);
        let proxy_server_nameserver = build_list("proxy-server-nameserver", true);
        let direct_nameserver = build_list("direct-nameserver", true);
        let fake_ip_filter = build_list("fake-ip-filter", false);

        // Preserve insertion order from the final DNS mapping for `nameserver-policy`.
        let mut nameserver_policy = Vec::new();
        for (pattern, servers) in extract_policy_map(dns.get("nameserver-policy")) {
            let source = self
                .policy_sources
                .get(&pattern)
                .map_or(self.effective_source, |(_, src)| *src);
            let sanitized_servers = servers.into_iter().map(&mut sanitize_entry).collect();
            nameserver_policy.push(DnsPolicyEntry {
                pattern,
                servers: sanitized_servers,
                source,
            });
        }

        let mut yaml_value = Value::Mapping(dns);
        if sanitize_dns_yaml_value(&mut yaml_value) {
            credentials_redacted = true;
        }
        let effective_yaml = serde_yaml::to_string(&yaml_value).map_err(storage_error)?;

        Ok(EffectiveDnsSnapshot {
            profile_id,
            profile_name,
            dns_override_active,
            dns_enabled,
            dns_enabled_source,
            effective_source: self.effective_source,
            enhanced_mode,
            enhanced_mode_source,
            fake_ip_range,
            fake_ip_range_source,
            fake_ip_filter_mode,
            fake_ip_filter_mode_source,
            listen,
            ipv6,
            respect_rules,
            default_nameserver,
            nameserver,
            fallback,
            proxy_server_nameserver,
            direct_nameserver,
            nameserver_policy,
            fake_ip_filter,
            effective_yaml,
            credentials_redacted,
        })
    }
}

fn dns_mapping(root: &Value) -> Option<&Mapping> {
    root.get("dns").and_then(Value::as_mapping)
}

fn extract_string_list(value: Option<&Value>) -> Vec<String> {
    let Some(value) = value else {
        return Vec::new();
    };
    match value {
        Value::Sequence(items) => items
            .iter()
            .filter_map(yaml_scalar_to_string)
            .filter(|s| !s.is_empty())
            .collect(),
        _ => yaml_scalar_to_string(value)
            .filter(|s| !s.is_empty())
            .into_iter()
            .collect(),
    }
}

fn extract_policy_map(value: Option<&Value>) -> Vec<(String, Vec<String>)> {
    let Some(mapping) = value.and_then(Value::as_mapping) else {
        return Vec::new();
    };
    let mut entries = Vec::with_capacity(mapping.len());
    for (key, val) in mapping {
        let Some(pattern) = yaml_scalar_to_string(key).filter(|s| !s.is_empty()) else {
            continue;
        };
        let servers = extract_string_list(Some(val));
        entries.push((pattern, servers));
    }
    entries
}

fn yaml_scalar_to_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Tagged(tagged) => yaml_scalar_to_string(&tagged.value),
        _ => None,
    }
}

impl FileProfileStore {
    /// Inspects the effective compiled `dns` section with per-field and per-entry
    /// source provenance across Profile → Global Pipeline → Profile Pipeline →
    /// Global Script → Profile Script → Global DNS Override → Tailscale MagicDNS.
    ///
    /// Strictly read-only and ephemeral: writes nothing to disk and redacts any
    /// credentials embedded in DoH/DoT/DoQ upstream URLs.
    pub fn inspect_effective_dns(
        &self,
        profile_id: Option<&ProfileId>,
    ) -> Result<EffectiveDnsSnapshot, AppError> {
        let target_id = profile_id.or_else(|| self.selected()).cloned();
        let mut tracker = DnsProvenanceTracker::default();
        let mut profile_name = None;
        let mut current = Value::Mapping(Mapping::new());

        if let Some(id) = &target_id {
            let profile = &self.manifest.profiles[self.profile_index(id)?];
            profile_name = Some(profile.name.clone());
            let source = self.yaml(id)?;
            current = serde_yaml::from_str(&source).map_err(storage_error)?;
            tracker.record_replace(DnsSourceLayer::Profile, dns_mapping(&current));

            let paths = self.paths();
            let global_root = paths.profiles_dir();
            let profile_root = paths.profile_dir(id.as_str());
            let profile_merge = self.profile_merge(id);
            let mut registry = pipeline::ManagedProxyRegistry::default();

            if self.merge.steps.iter().any(|step| step.enabled) {
                let (next, _, _) = self.apply_pipeline_with_boa(
                    id,
                    &profile.name,
                    &current,
                    &self.merge,
                    Some(&global_root),
                    false,
                    Some(&mut registry),
                )?;
                current = next;
                tracker.record_diff(DnsSourceLayer::GlobalPipeline, dns_mapping(&current));
            }

            if profile_merge.steps.iter().any(|step| step.enabled) {
                let (next, _, _) = self.apply_pipeline_with_boa(
                    id,
                    &profile.name,
                    &current,
                    &profile_merge,
                    Some(&profile_root),
                    false,
                    Some(&mut registry),
                )?;
                current = next;
                tracker.record_diff(DnsSourceLayer::ProfilePipeline, dns_mapping(&current));
            }

            if let Some(global_script) = self.effective_published_script(None)? {
                let result =
                    crate::script::transform(id, &profile.name, &current, vec![global_script])
                        .map_err(|error| {
                            AppError::new(
                                ErrorCode::ValidationFailed,
                                format!("Global script error: {}", error.message),
                            )
                        })?;
                current = serde_yaml::from_str(&result.yaml).map_err(storage_error)?;
                tracker.record_diff(DnsSourceLayer::GlobalScript, dns_mapping(&current));
            }

            if let Some(profile_script) = self.effective_published_script(Some(id))? {
                let result =
                    crate::script::transform(id, &profile.name, &current, vec![profile_script])
                        .map_err(|error| {
                            AppError::new(
                                ErrorCode::ValidationFailed,
                                format!("Profile script error: {}", error.message),
                            )
                        })?;
                current = serde_yaml::from_str(&result.yaml).map_err(storage_error)?;
                tracker.record_diff(DnsSourceLayer::ProfileScript, dns_mapping(&current));
            }
        }

        let mut dns_override_active = false;
        if let Some(settings) = &self.network
            && let Some(mapping) = current.as_mapping_mut()
        {
            if settings.dns_override {
                dns_override_active = true;
                let parsed_dns: Value =
                    serde_yaml::from_str(&settings.dns_yaml).map_err(storage_error)?;
                mapping.insert(Value::String("dns".into()), parsed_dns);
                tracker.record_replace(DnsSourceLayer::GlobalDnsOverride, dns_mapping(&current));
            }
            if settings.tailscale.enabled {
                super::tailscale::inject(
                    current
                        .as_mapping_mut()
                        .expect("root mapping checked above"),
                    &settings.tailscale,
                )?;
                tracker.record_diff(DnsSourceLayer::TailscaleMagicDns, dns_mapping(&current));
            }
        }

        tracker.into_snapshot(target_id, profile_name, dns_override_active)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::tests::{TestDir, profile};
    use crate::domain::CoreNetworkSettings;

    #[test]
    fn tracks_provenance_across_profile_pipelines_scripts_override_and_tailscale() {
        let dir = TestDir::new("dns-provenance");
        let mut store = FileProfileStore::open(&dir.0).unwrap();
        let id = ProfileId::parse("sub").unwrap();
        store
            .import(
                profile("sub", UpdatePolicy::Manual),
                r#"
mixed-port: 7897
dns:
  enable: true
  enhanced-mode: fake-ip
  fake-ip-range: 198.18.0.1/16
  nameserver:
    - 223.5.5.5
    - https://user:secret@dns.nextdns.io/a1b2c3/device?token=topsecret
  nameserver-policy:
    "+.cn": 223.5.5.5
  fake-ip-filter:
    - "*.lan"
rules:
  - MATCH,DIRECT
"#,
            )
            .unwrap();
        store.select(&id).unwrap();

        // Global pipeline appends a nameserver, policy, and fake-ip-filter entry via deep merge.
        store
            .set_merge_yaml(
                r#"
dns:
  nameserver:
    - 119.29.29.29
  nameserver-policy:
    "+.example.org": 1.1.1.1
  fake-ip-filter:
    - "+.stun.*.*"
"#,
            )
            .unwrap();

        // Profile script adds a policy and switches fake-ip-filter-mode.
        let mut script = store.script(Some(&id)).unwrap();
        script.active = Some(
            r#"function main(config) {
                config.dns['fake-ip-filter-mode'] = 'whitelist';
                config.dns['nameserver-policy']['api.example.org'] = ['8.8.8.8'];
                return config;
            }"#
            .into(),
        );
        store.set_script(Some(&id), &script).unwrap();

        let snap = store.inspect_effective_dns(None).unwrap();
        assert_eq!(snap.profile_id.as_ref(), Some(&id));
        assert!(!snap.dns_override_active);
        assert!(snap.dns_enabled);
        assert_eq!(snap.dns_enabled_source, DnsSourceLayer::Profile);
        assert_eq!(snap.enhanced_mode.as_deref(), Some("fake-ip"));
        assert_eq!(snap.fake_ip_filter_mode, FakeIpFilterMode::Whitelist);
        assert_eq!(
            snap.fake_ip_filter_mode_source,
            DnsSourceLayer::ProfileScript
        );
        assert!(snap.credentials_redacted);
        assert!(!snap.effective_yaml.contains("topsecret"));
        assert!(!snap.effective_yaml.contains("user:secret"));
        assert!(!snap.effective_yaml.contains("a1b2c3"));

        // Per-entry provenance for nameserver:
        assert_eq!(snap.nameserver.len(), 3);
        assert_eq!(snap.nameserver[0].value, "223.5.5.5");
        assert_eq!(snap.nameserver[0].source, DnsSourceLayer::Profile);
        assert_eq!(snap.nameserver[1].source, DnsSourceLayer::Profile);
        assert!(!snap.nameserver[1].value.contains("topsecret"));
        assert_eq!(snap.nameserver[2].value, "119.29.29.29");
        assert_eq!(snap.nameserver[2].source, DnsSourceLayer::GlobalPipeline);

        // Per-entry provenance for nameserver-policy:
        let cn = snap
            .nameserver_policy
            .iter()
            .find(|p| p.pattern == "+.cn")
            .unwrap();
        assert_eq!(cn.source, DnsSourceLayer::Profile);
        let example = snap
            .nameserver_policy
            .iter()
            .find(|p| p.pattern == "+.example.org")
            .unwrap();
        assert_eq!(example.source, DnsSourceLayer::GlobalPipeline);
        let api = snap
            .nameserver_policy
            .iter()
            .find(|p| p.pattern == "api.example.org")
            .unwrap();
        assert_eq!(api.source, DnsSourceLayer::ProfileScript);

        // Enabling Global DNS Override replaces the entire dns mapping, while Tailscale MagicDNS
        // still layers +.ts.net on top with its own provenance.
        let mut net = CoreNetworkSettings {
            dns_override: true,
            dns_yaml: r#"
enable: true
enhanced-mode: fake-ip
nameserver:
  - https://dns.alidns.com/dns-query
nameserver-policy:
  "+.company.internal": 10.0.0.53
fake-ip-filter:
  - "*.local"
"#
            .into(),
            ..Default::default()
        };
        net.tailscale.enabled = true;
        net.tailscale.magic_dns = true;
        store.set_network_override(Some(net)).unwrap();

        let overridden = store.inspect_effective_dns(None).unwrap();
        assert!(overridden.dns_override_active);
        assert_eq!(
            overridden.dns_enabled_source,
            DnsSourceLayer::GlobalDnsOverride
        );
        assert_eq!(
            overridden.nameserver[0].source,
            DnsSourceLayer::GlobalDnsOverride
        );
        let corp = overridden
            .nameserver_policy
            .iter()
            .find(|p| p.pattern == "+.company.internal")
            .unwrap();
        assert_eq!(corp.source, DnsSourceLayer::GlobalDnsOverride);
        let ts = overridden
            .nameserver_policy
            .iter()
            .find(|p| p.pattern == "+.ts.net")
            .unwrap();
        assert_eq!(ts.source, DnsSourceLayer::TailscaleMagicDns);
        assert_eq!(ts.servers, vec!["tailscale://Verge-Tailscale"]);
    }

    #[test]
    fn inspects_global_dns_override_even_when_no_profile_is_selected() {
        let dir = TestDir::new("dns-no-profile");
        let mut store = FileProfileStore::open(&dir.0).unwrap();

        let empty = store.inspect_effective_dns(None).unwrap();
        assert!(empty.profile_id.is_none());
        assert!(!empty.dns_enabled);
        assert_eq!(empty.effective_source, DnsSourceLayer::Default);

        let net = CoreNetworkSettings {
            dns_override: true,
            dns_yaml: "enable: true\nenhanced-mode: fake-ip\nnameserver:\n  - 1.1.1.1\n".into(),
            ..Default::default()
        };
        store.set_network_override(Some(net)).unwrap();

        let snap = store.inspect_effective_dns(None).unwrap();
        assert!(snap.dns_override_active);
        assert!(snap.dns_enabled);
        assert_eq!(snap.effective_source, DnsSourceLayer::GlobalDnsOverride);
        assert_eq!(snap.nameserver[0].value, "1.1.1.1");
    }
}
