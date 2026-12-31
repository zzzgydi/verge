use std::collections::VecDeque;

use crate::{
    domain::{
        CoreNetworkSettings, MAX_AI_UNDO_SNAPSHOTS, McpUndoSnapshotSummary, NetworkSceneRule,
        Profile, ProfileId, SystemProxySettings, TailRemoteTarget, TailscaleSettings,
        ThemePreference,
    },
    optimization::FailoverPolicy,
};

pub const MAX_UNDO_SNAPSHOT_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug)]
pub enum McpUndoPayload {
    ProfileYaml {
        profile_id: ProfileId,
        profile_name: String,
        previous_yaml: String,
    },
    CreateLocalProfile {
        profile_id: ProfileId,
        profile_name: String,
        previous_selected: Option<ProfileId>,
    },
    ProfileScript {
        scope: Option<ProfileId>,
        target_name: String,
        previous_published: Option<String>,
        previous_draft: Option<String>,
        previous_enabled: bool,
        previous_enabled_override: Option<bool>,
    },
    ProfileMeta {
        previous_profile: Profile,
    },
    MergeConfig {
        previous_merge_yaml: String,
        previous_merge_enabled_override: Option<bool>,
    },
    ProfileMergeConfig {
        profile_id: ProfileId,
        previous_merge_yaml: String,
        previous_merge_enabled_override: Option<bool>,
    },
    NetworkSettings {
        previous_core: CoreNetworkSettings,
        previous_system_proxy_enabled: bool,
        previous_tun_enabled: bool,
    },
    SystemProxy {
        previous_settings: SystemProxySettings,
        previous_enabled: bool,
    },
    Automation {
        previous_observe: bool,
        previous_active_probes: bool,
        previous_failover_policy: FailoverPolicy,
        previous_network_scenes: Vec<NetworkSceneRule>,
    },
    TailscaleSettings {
        previous_tailscale: TailscaleSettings,
    },
    AppSettings {
        previous_theme: ThemePreference,
        previous_accent_color: Option<crate::domain::AccentColor>,
        previous_language: String,
        previous_log_limit: u16,
        previous_update_channel: crate::application::signed_update::Channel,
        previous_auto_update_checks: crate::domain::AutomaticChecks,
        previous_global_hotkey: Option<String>,
        previous_tailremote_targets: Vec<TailRemoteTarget>,
    },
    TapCaptureConfig {
        previous_config: crate::tap::TapCaptureConfig,
    },
    TapRuleset {
        previous_ruleset: crate::tap::TapRuleset,
    },
    NodePool {
        previous_nodes: Vec<crate::config::ManualNodeRecord>,
        previous_hidden_refs: Vec<String>,
    },
    RuleSets {
        previous_custom_rulesets: Vec<crate::domain::RuleSet>,
    },
    NetworkTestConfig {
        previous_sites: Vec<crate::domain::NetworkTestSite>,
        previous_ip_provider: crate::domain::IpProviderSettings,
    },
}

impl McpUndoPayload {
    pub fn approx_bytes(&self) -> usize {
        match self {
            Self::ProfileYaml {
                profile_id,
                profile_name,
                previous_yaml,
            } => profile_id.as_str().len() + profile_name.len() + previous_yaml.len(),
            Self::CreateLocalProfile {
                profile_id,
                profile_name,
                previous_selected,
            } => {
                profile_id.as_str().len()
                    + profile_name.len()
                    + previous_selected.as_ref().map_or(0, |id| id.as_str().len())
            }
            Self::ProfileScript {
                scope,
                target_name,
                previous_published,
                previous_draft,
                ..
            } => {
                scope.as_ref().map_or(0, |id| id.as_str().len())
                    + target_name.len()
                    + previous_published.as_ref().map_or(0, String::len)
                    + previous_draft.as_ref().map_or(0, String::len)
            }
            Self::ProfileMeta { previous_profile } => {
                previous_profile.id.as_str().len() + previous_profile.name.len() + 256
            }
            Self::MergeConfig {
                previous_merge_yaml,
                ..
            } => previous_merge_yaml.len(),
            Self::ProfileMergeConfig {
                profile_id,
                previous_merge_yaml,
                ..
            } => profile_id.as_str().len() + previous_merge_yaml.len(),
            Self::NetworkSettings { previous_core, .. } => previous_core.dns_yaml.len() + 512,
            Self::SystemProxy {
                previous_settings, ..
            } => {
                previous_settings.host.len()
                    + previous_settings.pac_script.len()
                    + previous_settings
                        .bypass
                        .iter()
                        .map(String::len)
                        .sum::<usize>()
                    + 128
            }
            Self::Automation {
                previous_failover_policy,
                previous_network_scenes,
                ..
            } => {
                previous_failover_policy
                    .target_groups
                    .iter()
                    .map(String::len)
                    .sum::<usize>()
                    + previous_network_scenes.len() * 256
                    + 128
            }
            Self::TailscaleSettings { previous_tailscale } => {
                previous_tailscale.hostname.len() + previous_tailscale.subnets.len() * 48 + 128
            }
            Self::AppSettings {
                previous_language,
                previous_global_hotkey,
                previous_tailremote_targets,
                ..
            } => {
                previous_language.len()
                    + previous_global_hotkey.as_ref().map_or(0, String::len)
                    + previous_tailremote_targets.len() * 192
                    + 128
            }
            Self::TapCaptureConfig { previous_config } => {
                previous_config
                    .domains
                    .iter()
                    .map(String::len)
                    .sum::<usize>()
                    + previous_config
                        .processes
                        .iter()
                        .map(String::len)
                        .sum::<usize>()
                    + previous_config
                        .bypass_hosts
                        .iter()
                        .map(String::len)
                        .sum::<usize>()
                    + 128
            }
            Self::TapRuleset { previous_ruleset } => {
                previous_ruleset
                    .groups
                    .iter()
                    .map(|group| group.id.len() + group.name.len() + group.source.len() + 32)
                    .sum::<usize>()
                    + previous_ruleset
                        .values
                        .iter()
                        .map(|(key, val)| key.len() + val.len() + 16)
                        .sum::<usize>()
                    + previous_ruleset
                        .breakpoints
                        .iter()
                        .map(|bp| bp.id.len() + bp.pattern.len() + bp.stage.len() + 24)
                        .sum::<usize>()
                    + 128
            }
            Self::NodePool {
                previous_nodes,
                previous_hidden_refs,
            } => {
                let nodes_bytes: usize = previous_nodes
                    .iter()
                    .map(|n| {
                        n.node_id.len()
                            + n.display_name.as_ref().map_or(0, String::len)
                            + n.content_fp.len()
                            + n.tags.iter().map(String::len).sum::<usize>()
                            + serde_json::to_vec(&n.proxy).map_or(256, |b| b.len())
                            + 64
                    })
                    .sum();
                let refs_bytes: usize = previous_hidden_refs.iter().map(String::len).sum();
                nodes_bytes + refs_bytes + 128
            }
            Self::RuleSets {
                previous_custom_rulesets,
            } => {
                let bytes: usize = previous_custom_rulesets
                    .iter()
                    .map(|r| {
                        r.id.len()
                            + r.name.len()
                            + r.category.len()
                            + r.source.len()
                            + r.behavior.len()
                            + r.format.len()
                            + r.url.as_ref().map_or(0, String::len)
                            + r.path.as_ref().map_or(0, String::len)
                            + r.payload.iter().map(String::len).sum::<usize>()
                            + 64
                    })
                    .sum();
                bytes + 128
            }
            Self::NetworkTestConfig {
                previous_sites,
                previous_ip_provider,
            } => {
                let sites_bytes: usize = previous_sites
                    .iter()
                    .map(|s| s.id.len() + s.name.len() + s.url.len() + 32)
                    .sum();
                let custom = &previous_ip_provider.custom;
                let provider_bytes = custom.name.len()
                    + custom.ipv4_url.len()
                    + custom.ipv6_url.len()
                    + custom.mapping.ip_path.len()
                    + custom.mapping.country_path.len()
                    + custom.mapping.region_path.len()
                    + custom.mapping.city_path.len()
                    + custom.mapping.org_path.len()
                    + custom.mapping.asn_path.len()
                    + custom.mapping.ip_type_path.as_ref().map_or(0, String::len);
                sites_bytes + provider_bytes + 128
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct McpUndoEntry {
    pub id: String,
    pub created_at: i64,
    pub change_kind: String,
    pub target: String,
    pub summary: String,
    pub after_fingerprint: String,
    pub payload: McpUndoPayload,
}

#[derive(Default)]
pub struct McpUndoBuffer {
    entries: VecDeque<McpUndoEntry>,
    next_seq: u64,
}

impl McpUndoBuffer {
    pub fn push(
        &mut self,
        created_at: i64,
        change_kind: impl Into<String>,
        target: impl Into<String>,
        summary: impl Into<String>,
        after_fingerprint: impl Into<String>,
        payload: McpUndoPayload,
    ) -> Option<String> {
        if payload.approx_bytes() > MAX_UNDO_SNAPSHOT_BYTES {
            return None;
        }
        while self.entries.len() >= MAX_AI_UNDO_SNAPSHOTS {
            self.entries.pop_front();
        }
        self.next_seq = self.next_seq.saturating_add(1);
        let id = format!("undo_{}", self.next_seq);
        self.entries.push_back(McpUndoEntry {
            id: id.clone(),
            created_at,
            change_kind: change_kind.into(),
            target: target.into(),
            summary: summary.into(),
            after_fingerprint: after_fingerprint.into(),
            payload,
        });
        Some(id)
    }

    pub fn get(&self, snapshot_id: Option<&str>) -> Option<McpUndoEntry> {
        match snapshot_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(target_id) => self
                .entries
                .iter()
                .rev()
                .find(|entry| entry.id == target_id)
                .cloned(),
            None => self.entries.back().cloned(),
        }
    }

    pub fn remove(&mut self, snapshot_id: &str) -> bool {
        if let Some(pos) = self
            .entries
            .iter()
            .position(|entry| entry.id == snapshot_id)
        {
            self.entries.remove(pos);
            true
        } else {
            false
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn summaries(&self) -> Vec<McpUndoSnapshotSummary> {
        self.entries
            .iter()
            .rev()
            .map(|entry| McpUndoSnapshotSummary {
                snapshot_id: entry.id.clone(),
                change_kind: entry.change_kind.clone(),
                target: entry.target.clone(),
                summary: entry.summary.clone(),
                created_at: entry.created_at,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fifo_evicts_oldest_beyond_five_and_rejects_oversized_payloads() {
        let mut buffer = McpUndoBuffer::default();
        for idx in 1..=7 {
            let id = buffer
                .push(
                    idx,
                    "merge_config",
                    "global",
                    format!("change {idx}"),
                    format!("fp_{idx}"),
                    McpUndoPayload::MergeConfig {
                        previous_merge_yaml: format!("rules: [] # {idx}\n"),
                        previous_merge_enabled_override: None,
                    },
                )
                .expect("small payload must fit");
            assert_eq!(id, format!("undo_{idx}"));
        }
        assert_eq!(buffer.len(), MAX_AI_UNDO_SNAPSHOTS);
        assert!(buffer.get(Some("undo_1")).is_none());
        assert!(buffer.get(Some("undo_2")).is_none());
        assert!(buffer.get(Some("undo_3")).is_some());
        assert_eq!(buffer.get(None).unwrap().id, "undo_7");

        let oversized = buffer.push(
            8,
            "merge_config",
            "global",
            "too big",
            "fp_oversized",
            McpUndoPayload::MergeConfig {
                previous_merge_yaml: "x".repeat(MAX_UNDO_SNAPSHOT_BYTES + 1),
                previous_merge_enabled_override: None,
            },
        );
        assert!(oversized.is_none());
        assert_eq!(buffer.len(), MAX_AI_UNDO_SNAPSHOTS);
    }
}
