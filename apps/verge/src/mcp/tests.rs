use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use reqwest::blocking::Client;
use serde_json::{Value, json};
use url::Url;

use crate::{
    config::FileMcpStore,
    domain::{
        AppError, ErrorCode, MCP_SCOPE_READ, MCP_SCOPE_WRITE, McpAccessMode, McpAuditEntry,
        McpSettings, RunMode,
    },
};

use super::{
    McpServerHandle,
    backend::{
        BoxFutureResult, McpActiveProfileSummary, McpAddRuleOutput, McpAppSettingsOutput,
        McpAppUpdateStatusOutput, McpAutoProxyStatus, McpAutomaticChecks, McpAutomationOutput,
        McpBackend,
        McpCloseConnectionsOutput, McpComposeProfileOutput, McpCompositionOutput,
        McpConnectionEntry,
        McpConnectionsOutput, McpCreateLocalProfileOutput, McpCustomIpFieldMapping,
        McpCustomIpProviderSummary, McpDelayTestOutput,
        McpDeleteProfileOutput, McpDiagnosticsReportOutput, McpDoctorFinding, McpDoctorOutput,
        McpExplainRuleOutput, McpExternalControllerSummary, McpFailoverPolicy,
        McpGlobalLayersOutput, McpGroupDelayItem, McpGroupDelayOutput, McpHelperStatus,
        McpIpProviderSettingsSummary, McpLogItem,
        McpLogsOutput, McpMergeApplyOutput, McpMergeKeyChange, McpMergePreviewOutput,
        McpMergedProfilePreviewOutput, McpNetworkSceneStatus, McpNetworkSettingsSummary,
        McpNetworkTestConfigOutput, McpNodeCompareRoutesInput, McpNodeCompareRoutesOutput,
        McpNodeDelayTestInput, McpNodeDelayTestOutput, McpNodeDeleteOutput, McpNodeProbeIpInput,
        McpNodeProbeIpOutput, McpNodeSetHiddenOutput,
        McpNodeUpsertInput, McpNodeUpsertOutput, McpNodesListOutput, McpPipelineGetOutput,
        McpPipelineMutationOutput, McpPipelinePreviewOutput, McpPreviewScriptOutput,
        McpProfileDetailOutput, McpProfileSummary, McpProfilesOutput, McpProxiesOutput,
        McpProxyGroupSummary, McpProxyNodeSummary, McpProxyProtocolStatus, McpRevertChangeOutput,
        McpRevertFailoverOutput, McpRuleCountBucket, McpRuleItem, McpRuleSetDeleteOutput,
        McpRuleSetItem, McpRuleSetUpsertInput, McpRuleSetUpsertOutput, McpRuleSetsListOutput,
        McpRulesOutput, McpRulesSummaryOutput, McpScriptDiffSummary, McpSelectFastestProxyOutput,
        McpSelectProxyOutput, McpSetModeOutput, McpSetScriptOutput, McpStatusOutput,
        McpSwitchProfileOutput, McpSystemProxyOutput, McpSystemProxyServiceStatus,
        McpSystemProxySettingsSummary, McpSystemProxyStateSummary, McpTailscaleSettingsSummary,
        McpTailscaleStatusOutput, McpTapComposeInput, McpTapComposeOutput, McpTapConfigOutput,
        McpTapControlOutput, McpTapFlowSummary, McpTapFlowsOutput, McpTapInspectFlowOutput,
        McpTapOverriddenRule, McpTapRuleGroup, McpTapRulesetOutput, McpTapSanitizedBody,
        McpTapStatusOutput, McpTapUpdateRulesInput, McpTapUpdateRulesOutput,
        McpTapUpdateScopeInput, McpTapUpdateScopeOutput, McpUpdateAppSettingsInput,
        McpUpdateAppSettingsOutput, McpUpdateAutomationInput, McpUpdateAutomationOutput,
        McpUpdateGeoDataOutput, McpUpdateNetworkSettingsInput, McpUpdateNetworkSettingsOutput,
        McpUpdateNetworkTestConfigInput, McpUpdateNetworkTestConfigOutput,
        McpUpdateProfileMetaOutput, McpUpdateProfileOutput, McpUpdateProfileYamlOutput,
        McpUpdateSystemProxyInput, McpUpdateSystemProxyOutput, McpUpdateTailscaleSettingsInput,
        McpUpdateTailscaleSettingsOutput,
    },
    security::{
        CimdClientMetadata, pkce_s256_challenge, validate_cimd_client_id_url,
        validate_cimd_document, validate_redirect_uri,
    },
    state::{AuthContext, McpSharedState},
};

fn temp_data_dir(tag: &str) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("verge-mcp-test-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn http_client() -> Client {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
}

struct MockState {
    mode: String,
    selected_proxy: String,
    active_profile_id: String,
    closed_connections: Vec<String>,
    pinned_rules: Vec<String>,
    merged_yamls: Vec<String>,
    profile_refreshes: usize,
    tap_running: bool,
    tap_core_version: Option<String>,
    tap_diagnostics_capability: crate::tap::TapDiagnosticsCapability,
}

struct MockBackend {
    inner: Mutex<MockState>,
}

impl MockBackend {
    fn new() -> Self {
        Self {
            inner: Mutex::new(MockState {
                mode: "rule".into(),
                selected_proxy: "HK-01".into(),
                active_profile_id: "sub_main".into(),
                closed_connections: Vec::new(),
                pinned_rules: Vec::new(),
                merged_yamls: Vec::new(),
                profile_refreshes: 0,
                tap_running: true,
                tap_core_version: Some("0.1.0".into()),
                tap_diagnostics_capability: crate::tap::TapDiagnosticsCapability::Supported,
            }),
        }
    }
}

impl McpBackend for MockBackend {
    fn status(&self) -> BoxFutureResult<McpStatusOutput> {
        let st = self.inner.lock().unwrap();
        let out = McpStatusOutput {
            core_running: true,
            core_version: Some("1.19.1".into()),
            core_error: None,
            mode: Some(st.mode.clone()),
            mixed_port: Some(7897),
            allow_lan: Some(false),
            system_proxy_enabled: Some(true),
            tun_enabled: false,
            active_profile: Some(McpActiveProfileSummary {
                id: st.active_profile_id.clone(),
                name: "Primary Subscription".into(),
            }),
            profile_count: 2,
            app_version: Some("0.2.0".into()),
            data_directory: "/tmp/verge-mock".into(),
            helper_status: McpHelperStatus::NotInstalled,
            external_controller: McpExternalControllerSummary {
                enabled: false,
                address: "127.0.0.1:9097".into(),
                has_secret: false,
            },
            tun_failure_alert: None,
            startup_config_quarantine: None,
            desktop_capabilities: None,
            global_hotkey_status: None,
        };
        Box::pin(async move { Ok(out) })
    }

    fn proxies(&self) -> BoxFutureResult<McpProxiesOutput> {
        let selected = self.inner.lock().unwrap().selected_proxy.clone();
        let out = McpProxiesOutput {
            groups: vec![McpProxyGroupSummary {
                name: "PROXY".into(),
                kind: "Selector".into(),
                selected: Some(selected),
                member_count: 2,
                members: vec![
                    McpProxyNodeSummary {
                        name: "HK-01".into(),
                        kind: "Trojan".into(),
                        delay_ms: Some(45),
                    },
                    McpProxyNodeSummary {
                        name: "SG-01".into(),
                        kind: "VLESS".into(),
                        delay_ms: Some(28),
                    },
                ],
            }],
        };
        Box::pin(async move { Ok(out) })
    }

    fn connections(
        &self,
        host: Option<String>,
        chain: Option<String>,
        limit: usize,
        include_closed: bool,
    ) -> BoxFutureResult<McpConnectionsOutput> {
        let mut items = vec![
            McpConnectionEntry {
                id: "conn-1".into(),
                network: "tcp".into(),
                host: "api.github.com".into(),
                destination: "140.82.121.6:443".into(),
                upload: 512,
                download: 2048,
                start: "2026-12-24T00:00:00Z".into(),
                rule: "DOMAIN-SUFFIX".into(),
                rule_payload: "github.com".into(),
                chains: vec!["PROXY".into(), "HK-01".into()],
                closed: false,
            },
            McpConnectionEntry {
                id: "conn-2".into(),
                network: "tcp".into(),
                host: "example.org".into(),
                destination: "93.184.216.34:443".into(),
                upload: 128,
                download: 256,
                start: "2026-12-24T00:00:01Z".into(),
                rule: "MATCH".into(),
                rule_payload: String::new(),
                chains: vec!["DIRECT".into()],
                closed: false,
            },
        ];
        let host_q = host.map(|v| v.to_ascii_lowercase());
        let chain_q = chain.map(|v| v.to_ascii_lowercase());
        let matches = |item: &McpConnectionEntry| {
            if let Some(ref q) = host_q
                && !item.host.to_ascii_lowercase().contains(q)
                && !item.destination.to_ascii_lowercase().contains(q)
            {
                return false;
            }
            if let Some(ref c) = chain_q
                && !item
                    .chains
                    .iter()
                    .any(|entry| entry.to_ascii_lowercase().contains(c))
            {
                return false;
            }
            true
        };
        items.retain(&matches);
        let active_matched = items.len();
        items.truncate(limit);
        let remaining_limit = limit.saturating_sub(items.len());
        let (closed_connections, closed_matched) = if include_closed {
            let mut closed = vec![
                McpConnectionEntry {
                    id: "closed-1".into(),
                    network: "tcp".into(),
                    host: "failed.github.com".into(),
                    destination: "140.82.121.9:443".into(),
                    upload: 64,
                    download: 0,
                    start: "2026-12-23T23:59:58Z".into(),
                    rule: "DOMAIN-SUFFIX".into(),
                    rule_payload: "github.com".into(),
                    chains: vec!["PROXY".into(), "JP-02".into()],
                    closed: true,
                },
                McpConnectionEntry {
                    id: "closed-2".into(),
                    network: "udp".into(),
                    host: "dns.google".into(),
                    destination: "8.8.8.8:443".into(),
                    upload: 32,
                    download: 64,
                    start: "2026-12-23T23:59:59Z".into(),
                    rule: "MATCH".into(),
                    rule_payload: String::new(),
                    chains: vec!["DIRECT".into()],
                    closed: true,
                },
            ];
            closed.retain(&matches);
            let count = closed.len();
            closed.truncate(remaining_limit);
            (Some(closed), count)
        } else {
            (None, 0)
        };
        let matched = active_matched + closed_matched;
        Box::pin(async move {
            Ok(McpConnectionsOutput {
                upload_total: 640,
                download_total: 2304,
                total_connections: 2,
                matched_connections: matched,
                connections: items,
                closed_connections,
            })
        })
    }

    fn rules(&self, query: Option<String>, limit: usize) -> BoxFutureResult<McpRulesOutput> {
        let mut rules = vec![
            McpRuleItem {
                kind: "DOMAIN-SUFFIX".into(),
                payload: "github.com".into(),
                proxy: "PROXY".into(),
            },
            McpRuleItem {
                kind: "MATCH".into(),
                payload: String::new(),
                proxy: "DIRECT".into(),
            },
        ];
        if let Some(q) = query {
            let q = q.to_ascii_lowercase();
            rules.retain(|r| {
                r.kind.to_ascii_lowercase().contains(&q)
                    || r.payload.to_ascii_lowercase().contains(&q)
                    || r.proxy.to_ascii_lowercase().contains(&q)
            });
        }
        let matched = rules.len();
        rules.truncate(limit);
        Box::pin(async move {
            Ok(McpRulesOutput {
                total_rules: 2,
                matched_rules: matched,
                rules,
            })
        })
    }

    fn rules_summary(&self) -> BoxFutureResult<McpRulesSummaryOutput> {
        Box::pin(async move {
            Ok(McpRulesSummaryOutput {
                total_rules: 2,
                by_type: vec![McpRuleCountBucket {
                    name: "DOMAIN-SUFFIX".into(),
                    count: 1,
                }],
                by_target: vec![McpRuleCountBucket {
                    name: "PROXY".into(),
                    count: 1,
                }],
                top_rules: vec![McpRuleItem {
                    kind: "DOMAIN-SUFFIX".into(),
                    payload: "github.com".into(),
                    proxy: "PROXY".into(),
                }],
            })
        })
    }

    fn logs(
        &self,
        source: Option<crate::domain::LogSource>,
        _level: Option<String>,
        limit: usize,
    ) -> BoxFutureResult<McpLogsOutput> {
        let mut logs = vec![McpLogItem {
            source: source.unwrap_or_default(),
            level: "info".into(),
            payload: "Mihomo ready (token=[REDACTED])".into(),
        }];
        logs.truncate(limit);
        Box::pin(async move {
            Ok(McpLogsOutput {
                count: logs.len(),
                logs,
            })
        })
    }

    fn doctor(&self) -> BoxFutureResult<McpDoctorOutput> {
        Box::pin(async move {
            Ok(McpDoctorOutput {
                core_running: true,
                core_version: Some("1.19.1".into()),
                mode: Some("rule".into()),
                system_proxy_enabled: Some(true),
                tun_enabled: false,
                active_profile: Some(McpActiveProfileSummary {
                    id: "sub_main".into(),
                    name: "Primary Subscription".into(),
                }),
                observe_enabled: true,
                active_probes_enabled: true,
                failover_enabled: false,
                recent_failover_events: Vec::new(),
                latest_report: Some(McpDiagnosticsReportOutput {
                    report_id: 7,
                    captured_at: 1_700_000_000,
                    completed_at: 1_700_000_002,
                    partial: false,
                    all_local_passed: true,
                    findings: vec![McpDoctorFinding {
                        code: "core".into(),
                        severity: "pass".into(),
                        detail: "reachable".into(),
                    }],
                    measurements: Vec::new(),
                    suggestions: vec!["本地代理内核、配置与探测状态正常。".into()],
                }),
                static_config_audit: None,
                last_error: None,
                tun_failure_alert: None,
                startup_config_quarantine: None,
            })
        })
    }

    fn tailscale_status(&self) -> BoxFutureResult<McpTailscaleStatusOutput> {
        Box::pin(async move {
            Ok(McpTailscaleStatusOutput {
                enabled: true,
                state: "authorized".into(),
                hostname: Some("verge-mac".into()),
                exit_node: None,
                subnets: vec!["10.10.0.0/16".into()],
                settings: McpTailscaleSettingsSummary {
                    enabled: true,
                    hostname: "verge-mac".into(),
                    route_ips: true,
                    magic_dns: true,
                    subnets: vec!["10.10.0.0/16".into()],
                    exit_node: None,
                },
                has_login_url: false,
                detail: Some("tailnet_ipv4=100.64.0.12".into()),
            })
        })
    }

    fn profiles(&self) -> BoxFutureResult<McpProfilesOutput> {
        let active = self.inner.lock().unwrap().active_profile_id.clone();
        Box::pin(async move {
            Ok(McpProfilesOutput {
                selected_profile_id: Some(active.clone()),
                profiles: vec![
                    McpProfileSummary {
                        id: "sub_main".into(),
                        name: "Primary Subscription".into(),
                        source_kind: "remote".into(),
                        is_active: active == "sub_main",
                        updated_at: 1_700_000_100,
                        rule_count: 120,
                        proxy_group_count: 4,
                        consecutive_failures: 0,
                    },
                    McpProfileSummary {
                        id: "local_dev".into(),
                        name: "Local Dev".into(),
                        source_kind: "local".into(),
                        is_active: active == "local_dev",
                        updated_at: 1_700_000_200,
                        rule_count: 12,
                        proxy_group_count: 2,
                        consecutive_failures: 0,
                    },
                ],
            })
        })
    }

    fn delay_test(
        &self,
        proxy: String,
        url: Option<String>,
        timeout_ms: Option<u32>,
    ) -> BoxFutureResult<McpDelayTestOutput> {
        Box::pin(async move {
            Ok(McpDelayTestOutput {
                proxy,
                url: url.unwrap_or_else(|| "https://www.gstatic.com/generate_204".into()),
                timeout_ms: timeout_ms.unwrap_or(5000),
                delay_ms: 33,
            })
        })
    }

    fn test_group_delay(
        &self,
        group: String,
        url: Option<String>,
        timeout_ms: Option<u32>,
    ) -> BoxFutureResult<McpGroupDelayOutput> {
        Box::pin(async move {
            Ok(McpGroupDelayOutput {
                group,
                url: url.unwrap_or_else(|| "https://www.gstatic.com/generate_204".into()),
                timeout_ms: timeout_ms.unwrap_or(5000),
                tested_count: 2,
                reachable_count: 2,
                results: vec![
                    McpGroupDelayItem {
                        proxy: "SG-01".into(),
                        delay_ms: Some(28),
                        reachable: true,
                        error: None,
                    },
                    McpGroupDelayItem {
                        proxy: "HK-01".into(),
                        delay_ms: Some(45),
                        reachable: true,
                        error: None,
                    },
                ],
            })
        })
    }

    fn explain_rule(&self, target: String) -> BoxFutureResult<McpExplainRuleOutput> {
        Box::pin(async move {
            Ok(McpExplainRuleOutput {
                target,
                normalized_host: "api.github.com".into(),
                target_kind: "domain".into(),
                matched: true,
                rule_index: Some(0),
                rule_type: Some("DOMAIN-SUFFIX".into()),
                payload: Some("github.com".into()),
                proxy: Some("PROXY".into()),
                note: "matched first rule".into(),
            })
        })
    }

    fn merge_preview(&self, _yaml: String) -> BoxFutureResult<McpMergePreviewOutput> {
        Box::pin(async move {
            Ok(McpMergePreviewOutput {
                profile_id: "sub_main".into(),
                changed_keys: vec!["tcp-concurrent".into()],
                changes: vec![McpMergeKeyChange {
                    key: "tcp-concurrent".into(),
                    change_kind: "modified".into(),
                    before: Some("false".into()),
                    after: Some("true".into()),
                }],
                note: "Redacted diff preview".into(),
            })
        })
    }

    fn run_diagnostics(&self) -> BoxFutureResult<McpDiagnosticsReportOutput> {
        Box::pin(async move {
            Ok(McpDiagnosticsReportOutput {
                report_id: 99,
                captured_at: 1_700_000_500,
                completed_at: 1_700_000_501,
                partial: false,
                all_local_passed: true,
                findings: vec![McpDoctorFinding {
                    code: "core".into(),
                    severity: "pass".into(),
                    detail: "healthy".into(),
                }],
                measurements: Vec::new(),
                suggestions: vec!["本地代理内核、配置与探测状态正常。".into()],
            })
        })
    }

    fn set_mode(&self, _auth: AuthContext, mode: RunMode) -> BoxFutureResult<McpSetModeOutput> {
        let mode_str = match mode {
            RunMode::Rule => "rule",
            RunMode::Global => "global",
            RunMode::Direct => "direct",
        }
        .to_owned();
        self.inner.lock().unwrap().mode = mode_str.clone();
        Box::pin(async move {
            Ok(McpSetModeOutput {
                mode: mode_str,
                summary: "Mode updated".into(),
            })
        })
    }

    fn select_proxy(
        &self,
        _auth: AuthContext,
        group: String,
        proxy: String,
    ) -> BoxFutureResult<McpSelectProxyOutput> {
        self.inner.lock().unwrap().selected_proxy = proxy.clone();
        Box::pin(async move {
            Ok(McpSelectProxyOutput {
                group,
                proxy,
                summary: "Proxy switched".into(),
            })
        })
    }

    fn select_fastest_proxy(
        &self,
        _auth: AuthContext,
        group: String,
        retest: bool,
    ) -> BoxFutureResult<McpSelectFastestProxyOutput> {
        self.inner.lock().unwrap().selected_proxy = "SG-01".into();
        Box::pin(async move {
            Ok(McpSelectFastestProxyOutput {
                group,
                selected_proxy: "SG-01".into(),
                delay_ms: 28,
                retested: retest,
                candidates_considered: 2,
                summary: "Switched to fastest node SG-01".into(),
            })
        })
    }

    fn close_connections(
        &self,
        _auth: AuthContext,
        id: Option<String>,
        host: Option<String>,
    ) -> BoxFutureResult<McpCloseConnectionsOutput> {
        let closed = if let Some(id) = id {
            vec![id]
        } else if host.is_some() {
            vec!["conn-1".into()]
        } else {
            return Box::pin(async {
                Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "requires id or host",
                ))
            });
        };
        self.inner
            .lock()
            .unwrap()
            .closed_connections
            .extend(closed.clone());
        let count = closed.len();
        Box::pin(async move {
            Ok(McpCloseConnectionsOutput {
                closed_count: count,
                closed_ids: closed,
                summary: format!("Closed {count} connection(s)"),
            })
        })
    }

    fn switch_profile(
        &self,
        _auth: AuthContext,
        profile_id: Option<String>,
        name: Option<String>,
    ) -> BoxFutureResult<McpSwitchProfileOutput> {
        let target_id = if let Some(id) = profile_id {
            id
        } else if name.as_deref() == Some("Local Dev") {
            "local_dev".into()
        } else {
            return Box::pin(async {
                Err(AppError::new(ErrorCode::NotFound, "Profile not found"))
            });
        };
        self.inner.lock().unwrap().active_profile_id = target_id.clone();
        Box::pin(async move {
            Ok(McpSwitchProfileOutput {
                profile_id: target_id,
                profile_name: "Local Dev".into(),
                summary: "Switched active profile".into(),
            })
        })
    }

    fn update_profile(
        &self,
        _auth: AuthContext,
        profile_id: Option<String>,
    ) -> BoxFutureResult<McpUpdateProfileOutput> {
        self.inner.lock().unwrap().profile_refreshes += 1;
        let id = profile_id.unwrap_or_else(|| "sub_main".into());
        Box::pin(async move {
            Ok(McpUpdateProfileOutput {
                profile_id: id,
                profile_name: "Primary Subscription".into(),
                updated_at: 1_700_000_999,
                summary: "Subscription refreshed".into(),
            })
        })
    }

    fn add_rule(
        &self,
        _auth: AuthContext,
        rule: String,
        dry_run: bool,
    ) -> BoxFutureResult<McpAddRuleOutput> {
        if !dry_run {
            self.inner.lock().unwrap().pinned_rules.push(rule.clone());
        }
        Box::pin(async move {
            Ok(McpAddRuleOutput {
                rule,
                dry_run,
                summary: if dry_run {
                    "Previewed pinned rule".into()
                } else {
                    "Pinned rule applied".into()
                },
                pipeline_disabled: false,
                preview_profile_id: dry_run.then(|| "sub_main".into()),
                preview_diff: dry_run.then(|| McpMergePreviewOutput {
                    profile_id: "sub_main".into(),
                    changed_keys: vec!["rules".into()],
                    changes: vec![McpMergeKeyChange {
                        key: "rules".into(),
                        change_kind: "modified".into(),
                        before: None,
                        after: Some("- DOMAIN-SUFFIX,example.com,PROXY".into()),
                    }],
                    note: "Redacted diff".into(),
                }),
            })
        })
    }

    fn merge_apply(
        &self,
        _auth: AuthContext,
        yaml: String,
    ) -> BoxFutureResult<McpMergeApplyOutput> {
        self.inner.lock().unwrap().merged_yamls.push(yaml);
        Box::pin(async move {
            Ok(McpMergeApplyOutput {
                applied: true,
                summary: "Merge config applied".into(),
            })
        })
    }

    fn pipeline_get(
        &self,
        scope: String,
        profile_id: Option<String>,
    ) -> BoxFutureResult<McpPipelineGetOutput> {
        Box::pin(async move {
            Ok(McpPipelineGetOutput {
                scope: scope.clone(),
                profile_id: if scope == "profile" {
                    Some(profile_id.unwrap_or_else(|| "sub_main".into()))
                } else {
                    None
                },
                profile_name: (scope == "profile").then(|| "Main Subscription".into()),
                revision: "rev_mock_1".into(),
                enabled: true,
                enabled_override: None,
                step_count: 0,
                pipeline: serde_json::json!({ "version": 1, "steps": [] }),
                pipeline_yaml: "version: 1\nsteps: []\n".into(),
                warnings: Vec::new(),
            })
        })
    }

    fn pipeline_set_enabled(
        &self,
        _auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        enabled: bool,
        _expected_revision: Option<String>,
    ) -> BoxFutureResult<McpPipelineMutationOutput> {
        Box::pin(async move {
            Ok(McpPipelineMutationOutput {
                scope,
                profile_id,
                applied: true,
                action: if enabled { "enabled" } else { "disabled" }.into(),
                step_id: None,
                revision: "rev_mock_5".into(),
                enabled,
                step_count: 0,
                pipeline: serde_json::json!({ "version": 1, "steps": [] }),
                undo_snapshot_id: Some("undo_mock_4".into()),
                summary: "Pipeline enabled state updated".into(),
            })
        })
    }

    fn pipeline_upsert_step(
        &self,
        _auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        step: serde_json::Value,
        _position: Option<usize>,
        _expected_revision: Option<String>,
    ) -> BoxFutureResult<McpPipelineMutationOutput> {
        let step_id = step
            .get("id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        Box::pin(async move {
            Ok(McpPipelineMutationOutput {
                scope,
                profile_id,
                applied: true,
                action: "inserted".into(),
                step_id,
                revision: "rev_mock_2".into(),
                enabled: true,
                step_count: 1,
                pipeline: serde_json::json!({ "version": 1, "steps": [step] }),
                undo_snapshot_id: Some("undo_mock_1".into()),
                summary: "Pipeline step upserted".into(),
            })
        })
    }

    fn pipeline_remove_step(
        &self,
        _auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        step_id: String,
        _expected_revision: Option<String>,
    ) -> BoxFutureResult<McpPipelineMutationOutput> {
        Box::pin(async move {
            Ok(McpPipelineMutationOutput {
                scope,
                profile_id,
                applied: true,
                action: "removed".into(),
                step_id: Some(step_id),
                revision: "rev_mock_3".into(),
                enabled: true,
                step_count: 0,
                pipeline: serde_json::json!({ "version": 1, "steps": [] }),
                undo_snapshot_id: Some("undo_mock_2".into()),
                summary: "Pipeline step removed".into(),
            })
        })
    }

    fn pipeline_reorder(
        &self,
        _auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        _step_ids: Vec<String>,
        _expected_revision: Option<String>,
    ) -> BoxFutureResult<McpPipelineMutationOutput> {
        Box::pin(async move {
            Ok(McpPipelineMutationOutput {
                scope,
                profile_id,
                applied: true,
                action: "reordered".into(),
                step_id: None,
                revision: "rev_mock_4".into(),
                enabled: true,
                step_count: 0,
                pipeline: serde_json::json!({ "version": 1, "steps": [] }),
                undo_snapshot_id: Some("undo_mock_3".into()),
                summary: "Pipeline reordered".into(),
            })
        })
    }

    fn pipeline_preview(
        &self,
        scope: String,
        profile_id: Option<String>,
        _pipeline_yaml: Option<String>,
        _steps: Option<Vec<serde_json::Value>>,
    ) -> BoxFutureResult<McpPipelinePreviewOutput> {
        Box::pin(async move {
            Ok(McpPipelinePreviewOutput {
                scope,
                profile_id: profile_id.unwrap_or_else(|| "sub_main".into()),
                profile_name: "Main Subscription".into(),
                revision: "rev_mock_1".into(),
                mihomo_valid: true,
                mihomo_validation_error: None,
                changed_keys: vec!["rules".into()],
                changes: vec![],
                warnings: vec![],
                pipeline: serde_json::json!({ "version": 1, "steps": [] }),
                note: "Redacted preview".into(),
            })
        })
    }

    fn nodes_list(
        &self,
        source: String,
        _profile_id: Option<String>,
        include_hidden: bool,
    ) -> BoxFutureResult<McpNodesListOutput> {
        Box::pin(async move {
            Ok(McpNodesListOutput {
                revision: 1,
                source,
                include_hidden,
                total_count: 0,
                hidden_filtered_count: 0,
                nodes: Vec::new(),
                warnings: Vec::new(),
            })
        })
    }

    fn node_upsert(
        &self,
        _auth: AuthContext,
        input: McpNodeUpsertInput,
    ) -> BoxFutureResult<McpNodeUpsertOutput> {
        Box::pin(async move {
            let created = input.node_id.is_none();
            let node_id = input.node_id.unwrap_or_else(|| "nd_mock0001".into());
            let node = serde_json::json!({ "node_id": node_id });
            Ok(McpNodeUpsertOutput {
                node_id: node_id.clone(),
                node_ids: vec![node_id],
                revision: 2,
                created,
                reloaded_core: false,
                count: 1,
                node: node.clone(),
                nodes: vec![node],
                undo_snapshot_id: Some("undo_mock_node_1".into()),
                summary: "Manual node upserted".into(),
            })
        })
    }

    fn node_set_hidden(
        &self,
        _auth: AuthContext,
        node_id: Option<String>,
        node_ref: Option<String>,
        hidden: bool,
        _expected_revision: Option<u64>,
    ) -> BoxFutureResult<McpNodeSetHiddenOutput> {
        Box::pin(async move {
            let target = node_id
                .map(|id| format!("manual:{id}"))
                .or(node_ref)
                .unwrap_or_default();
            Ok(McpNodeSetHiddenOutput {
                target,
                hidden,
                changed: true,
                revision: 3,
                undo_snapshot_id: Some("undo_mock_node_2".into()),
                summary: "Node hidden updated".into(),
            })
        })
    }

    fn node_delete(
        &self,
        _auth: AuthContext,
        node_id: String,
        _expected_revision: Option<u64>,
        confirmed: bool,
    ) -> BoxFutureResult<McpNodeDeleteOutput> {
        Box::pin(async move {
            Ok(McpNodeDeleteOutput {
                deleted: confirmed,
                blocked_by_references: false,
                needs_confirmation: !confirmed,
                node_id,
                effective_name: "Mock Node".into(),
                revision: 4,
                references: Vec::new(),
                affected_composed_profiles: Vec::new(),
                suggested_action: None,
                impact_warning: (!confirmed).then(|| "confirm delete".into()),
                undo_snapshot_id: confirmed.then(|| "undo_mock_node_3".into()),
                summary: "Mock delete".into(),
            })
        })
    }

    fn node_probe_ip(
        &self,
        _auth: AuthContext,
        input: McpNodeProbeIpInput,
    ) -> BoxFutureResult<McpNodeProbeIpOutput> {
        Box::pin(async move {
            let timeout_secs = input.timeout_secs.unwrap_or(15).clamp(5, 30);
            Ok(McpNodeProbeIpOutput {
                probed_count: 0,
                succeeded_count: 0,
                timeout_secs,
                provider: "auto".into(),
                results: Vec::new(),
                summary: "Mock node probe".into(),
            })
        })
    }

    fn node_delay_test(
        &self,
        _auth: AuthContext,
        input: McpNodeDelayTestInput,
    ) -> BoxFutureResult<McpNodeDelayTestOutput> {
        Box::pin(async move {
            Ok(McpNodeDelayTestOutput {
                url: input
                    .url
                    .unwrap_or_else(|| "https://www.gstatic.com/generate_204".into()),
                timeout_ms: input.timeout_ms.unwrap_or(5000),
                tested_count: 0,
                reachable_count: 0,
                results: Vec::new(),
                summary: "Mock node delay test".into(),
            })
        })
    }

    fn node_compare_routes(
        &self,
        _auth: AuthContext,
        input: McpNodeCompareRoutesInput,
    ) -> BoxFutureResult<McpNodeCompareRoutesOutput> {
        Box::pin(async move {
            Ok(McpNodeCompareRoutesOutput {
                node_id: input.node_id,
                provider: "auto".into(),
                route_count: 0,
                succeeded_count: 0,
                routes: Vec::new(),
                summary: "Mock route compare".into(),
            })
        })
    }

    fn get_network_test_config(&self) -> BoxFutureResult<McpNetworkTestConfigOutput> {
        Box::pin(async move {
            Ok(McpNetworkTestConfigOutput {
                custom_sites: Vec::new(),
                ip_provider: McpIpProviderSettingsSummary {
                    active: "auto".into(),
                    custom: McpCustomIpProviderSummary {
                        name: String::new(),
                        ipv4_url: String::new(),
                        ipv6_url: String::new(),
                        format: "plain_text".into(),
                        mapping: McpCustomIpFieldMapping::default(),
                    },
                },
                presets: Vec::new(),
            })
        })
    }

    fn update_network_test_config(
        &self,
        _auth: AuthContext,
        input: McpUpdateNetworkTestConfigInput,
    ) -> BoxFutureResult<McpUpdateNetworkTestConfigOutput> {
        let high_risk = input.custom_ip_provider.is_some()
            || input
                .ip_provider_active
                .as_deref()
                .is_some_and(|v| v.eq_ignore_ascii_case("custom"));
        let confirmed = input.confirmed.unwrap_or(false);
        let needs_confirmation = high_risk && !confirmed;
        let current_fut = self.get_network_test_config();
        Box::pin(async move {
            let current = current_fut.await?;
            Ok(McpUpdateNetworkTestConfigOutput {
                applied: !needs_confirmation,
                needs_confirmation,
                risk: if high_risk { "high" } else { "low" }.into(),
                impact_warning: high_risk.then(|| "Custom IP provider warning".into()),
                changes_summary: vec!["network test config updated".into()],
                current,
                snapshot_id: (!needs_confirmation).then(|| "undo_nt".into()),
                summary: if needs_confirmation {
                    "Confirmation required".into()
                } else {
                    "Network test config updated".into()
                },
            })
        })
    }

    fn compose_profile(
        &self,
        _auth: AuthContext,
        profile_id: Option<String>,
        name: String,
        recipe: crate::domain::ComposedRecipe,
        dry_run: bool,
    ) -> BoxFutureResult<McpComposeProfileOutput> {
        Box::pin(async move {
            let saved = !dry_run;
            Ok(McpComposeProfileOutput {
                profile_id: if saved {
                    Some(profile_id.unwrap_or_else(|| "composed-mock0001".into()))
                } else {
                    None
                },
                name,
                dry_run,
                saved,
                yaml: "mode: rule\nproxies: []\nproxy-groups: []\nrules:\n  - MATCH,DIRECT\n"
                    .into(),
                node_count: recipe.nodes.len(),
                missing_node_ids: Vec::new(),
                warnings: Vec::new(),
                revision: if saved { 2 } else { 0 },
                summary: "Mock compose profile".into(),
            })
        })
    }

    fn get_composition(
        &self,
        profile_id: Option<String>,
        _name: Option<String>,
    ) -> BoxFutureResult<McpCompositionOutput> {
        Box::pin(async move {
            Ok(McpCompositionOutput {
                profile_id: profile_id.unwrap_or_else(|| "composed_mock".into()),
                profile_name: "Composed Mock".into(),
                recipe: serde_json::json!({
                    "version": 1,
                    "verge-nodes": [],
                    "verge-groups": [],
                    "verge-routing": { "rules": [], "fallback": "DIRECT" }
                }),
                has_previous_snapshot: false,
                missing_node_ids: Vec::new(),
            })
        })
    }

    fn regenerate_composed_profile(
        &self,
        _auth: AuthContext,
        profile_id: String,
        dry_run: bool,
    ) -> BoxFutureResult<McpComposeProfileOutput> {
        Box::pin(async move {
            let saved = !dry_run;
            Ok(McpComposeProfileOutput {
                profile_id: Some(profile_id),
                name: "Composed Mock".into(),
                dry_run,
                saved,
                yaml: "mode: rule\nproxies: []\nproxy-groups: []\nrules:\n  - MATCH,DIRECT\n"
                    .into(),
                node_count: 1,
                missing_node_ids: Vec::new(),
                warnings: Vec::new(),
                revision: if saved { 3 } else { 2 },
                summary: "Mock regenerate composed profile".into(),
            })
        })
    }

    fn rulesets_list(&self) -> BoxFutureResult<McpRuleSetsListOutput> {
        Box::pin(async move {
            Ok(McpRuleSetsListOutput {
                rulesets: vec![McpRuleSetItem {
                    id: "private".into(),
                    name: "Private".into(),
                    category: "core".into(),
                    source: "inline".into(),
                    behavior: "classical".into(),
                    format: "yaml".into(),
                    url: None,
                    has_managed_file: false,
                    payload: vec!["IP-CIDR,127.0.0.0/8".into()],
                    interval: None,
                    builtin: true,
                }],
                references: std::collections::BTreeMap::new(),
                unreadable: Vec::new(),
                templates: Vec::new(),
            })
        })
    }

    fn ruleset_upsert(
        &self,
        _auth: AuthContext,
        input: McpRuleSetUpsertInput,
    ) -> BoxFutureResult<McpRuleSetUpsertOutput> {
        Box::pin(async move {
            let item = McpRuleSetItem {
                id: input.id,
                name: input.name,
                category: input.category.unwrap_or_else(|| "custom".into()),
                source: input.source,
                behavior: input.behavior,
                format: input.format,
                url: input.url,
                has_managed_file: false,
                payload: input.payload.unwrap_or_default(),
                interval: input.interval,
                builtin: false,
            };
            Ok(McpRuleSetUpsertOutput {
                created: true,
                ruleset: item,
                undo_snapshot_id: Some("undo_mock_rs_1".into()),
                summary: "Mock ruleset upserted".into(),
            })
        })
    }

    fn ruleset_delete(
        &self,
        _auth: AuthContext,
        id: String,
        confirmed: bool,
    ) -> BoxFutureResult<McpRuleSetDeleteOutput> {
        Box::pin(async move {
            Ok(McpRuleSetDeleteOutput {
                deleted: confirmed,
                needs_confirmation: !confirmed,
                blocked_by_references: false,
                id,
                name: "Mock Ruleset".into(),
                references: Vec::new(),
                impact_warning: (!confirmed).then(|| "confirm delete".into()),
                undo_snapshot_id: confirmed.then(|| "undo_mock_rs_2".into()),
                summary: "Mock ruleset delete".into(),
            })
        })
    }

    fn get_profile_detail(
        &self,
        profile_id: Option<String>,
        _name: Option<String>,
        _section: Option<String>,
        _max_chars: Option<usize>,
    ) -> BoxFutureResult<McpProfileDetailOutput> {
        let id = profile_id.unwrap_or_else(|| "local_dev".into());
        let is_remote = id == "sub_main";
        Box::pin(async move {
            Ok(McpProfileDetailOutput {
                id: id.clone(),
                name: if is_remote {
                    "Primary Subscription".into()
                } else {
                    "Local Dev".into()
                },
                source_kind: if is_remote { "remote" } else { "local" }.into(),
                is_active: is_remote,
                auto_update_enabled: is_remote,
                update_interval_minutes: is_remote.then_some(60),
                updated_at: 1_700_000_000,
                proxy_count: 2,
                proxy_group_count: 1,
                rule_count: 2,
                top_level_keys: vec!["proxies".into(), "proxy-groups".into(), "rules".into()],
                yaml: "proxies:\n- name: HK-01\n  password: '[REDACTED]'\nrules:\n- MATCH,DIRECT\n"
                    .into(),
                yaml_truncated: false,
                total_yaml_chars: 64,
                script_enabled: false,
                script_active: None,
                script_has_published: false,
                script_draft: String::new(),
                script_has_draft: false,
                script_revision: "script_rev_mock_1".into(),
            })
        })
    }

    fn get_global_layers(&self) -> BoxFutureResult<McpGlobalLayersOutput> {
        Box::pin(async move {
            let dns_yaml = "enable: true\nenhanced-mode: fake-ip\n".to_owned();
            Ok(McpGlobalLayersOutput {
                merge_yaml: "rules: []\n".into(),
                global_merge_enabled: false,
                merge_rule_count: 0,
                global_script_enabled: false,
                global_script_active: None,
                global_script_has_published: false,
                global_script_draft: String::new(),
                global_script_has_draft: false,
                global_script_revision: "global_script_rev_mock_1".into(),
                dns_yaml: dns_yaml.clone(),
                network_settings: McpNetworkSettingsSummary {
                    mixed_port: 7897,
                    allow_lan: false,
                    ipv6: false,
                    unified_delay: true,
                    log_level: "info".into(),
                    dns_override_enabled: false,
                    dns_yaml,
                    system_proxy_enabled: true,
                    tun_enabled: false,
                },
                undo_history_count: 0,
            })
        })
    }

    fn preview_profile_merged(
        &self,
        profile_id: Option<String>,
        _name: Option<String>,
        _section: Option<String>,
        _max_chars: Option<usize>,
    ) -> BoxFutureResult<McpMergedProfilePreviewOutput> {
        let id = profile_id.unwrap_or_else(|| "local_dev".into());
        Box::pin(async move {
            Ok(McpMergedProfilePreviewOutput {
                profile_id: id,
                profile_name: "Local Dev".into(),
                source_kind: "local".into(),
                is_active: false,
                proxy_count: 2,
                proxy_group_count: 1,
                rule_count: 2,
                top_level_keys: vec!["proxies".into(), "proxy-groups".into(), "rules".into()],
                mihomo_valid: true,
                mihomo_validation_error: None,
                merged_yaml: "mode: rule\nrules:\n- MATCH,DIRECT\n".into(),
                yaml_truncated: false,
                total_yaml_chars: 32,
            })
        })
    }

    fn preview_script(
        &self,
        scope: String,
        profile_id: Option<String>,
        _script: String,
        enabled: bool,
    ) -> BoxFutureResult<McpPreviewScriptOutput> {
        Box::pin(async move {
            Ok(McpPreviewScriptOutput {
                scope,
                profile_id: profile_id.unwrap_or_else(|| "sub_main".into()),
                profile_name: "Primary Subscription".into(),
                enabled,
                mihomo_valid: true,
                mihomo_validation_error: None,
                console_logs: vec!["preview ok".into()],
                warnings: Vec::new(),
                diff: McpScriptDiffSummary {
                    proxy_count_before: 2,
                    proxy_count_after: 3,
                    proxies_added: vec!["Custom-1".into()],
                    proxies_removed: Vec::new(),
                    proxies_modified: Vec::new(),
                    proxy_group_count_before: 1,
                    proxy_group_count_after: 1,
                    proxy_groups_added: Vec::new(),
                    proxy_groups_removed: Vec::new(),
                    proxy_groups_modified: vec!["PROXY".into()],
                    rule_count_before: 2,
                    rule_count_after: 3,
                    rules_added_sample: vec!["DOMAIN-SUFFIX,example.com,PROXY".into()],
                    rules_removed_sample: Vec::new(),
                    changed_top_level_keys: vec!["proxies".into(), "rules".into()],
                    diff_preview: "proxies: 2 -> 3 (+1 / -0 / ~0)".into(),
                },
            })
        })
    }

    fn create_local_profile(
        &self,
        _auth: AuthContext,
        name: String,
        _yaml: String,
        activate: bool,
    ) -> BoxFutureResult<McpCreateLocalProfileOutput> {
        Box::pin(async move {
            Ok(McpCreateLocalProfileOutput {
                profile_id: "new-local".into(),
                name,
                activated: activate,
                proxy_count: 1,
                proxy_group_count: 1,
                rule_count: 1,
                snapshot_id: Some("undo_1".into()),
                summary: "Created local profile".into(),
            })
        })
    }

    fn update_profile_yaml(
        &self,
        _auth: AuthContext,
        profile_id: String,
        _yaml: String,
        allow_remote_overwrite: bool,
    ) -> BoxFutureResult<McpUpdateProfileYamlOutput> {
        let is_remote = profile_id == "sub_main";
        Box::pin(async move {
            if is_remote && !allow_remote_overwrite {
                return Ok(McpUpdateProfileYamlOutput {
                    applied: false,
                    needs_confirmation: true,
                    recommended_tool: Some("verge_set_profile_script".into()),
                    impact_warning: Some("Remote profile soft guidance".into()),
                    profile_id,
                    profile_name: "Primary Subscription".into(),
                    source_kind: "remote".into(),
                    reloaded: false,
                    snapshot_id: None,
                    summary: "Remote guidance".into(),
                });
            }
            Ok(McpUpdateProfileYamlOutput {
                applied: true,
                needs_confirmation: false,
                recommended_tool: None,
                impact_warning: None,
                profile_id,
                profile_name: "Local Dev".into(),
                source_kind: if is_remote { "remote" } else { "local" }.into(),
                reloaded: false,
                snapshot_id: Some("undo_2".into()),
                summary: "Updated profile YAML".into(),
            })
        })
    }

    fn set_profile_script(
        &self,
        _auth: AuthContext,
        profile_id: String,
        _script: String,
        enabled: bool,
    ) -> BoxFutureResult<McpSetScriptOutput> {
        Box::pin(async move {
            Ok(McpSetScriptOutput {
                scope: "profile".into(),
                profile_id: Some(profile_id),
                profile_name: Some("Primary Subscription".into()),
                enabled,
                has_draft: false,
                revision: "script_rev_mock_2".into(),
                reloaded: true,
                snapshot_id: Some("undo_3".into()),
                diff: None,
                summary: "Profile script updated".into(),
            })
        })
    }

    fn set_global_script(
        &self,
        _auth: AuthContext,
        _script: String,
        enabled: bool,
    ) -> BoxFutureResult<McpSetScriptOutput> {
        Box::pin(async move {
            Ok(McpSetScriptOutput {
                scope: "global".into(),
                profile_id: None,
                profile_name: None,
                enabled,
                has_draft: false,
                revision: "global_script_rev_mock_2".into(),
                reloaded: true,
                snapshot_id: Some("undo_4".into()),
                diff: None,
                summary: "Global script updated".into(),
            })
        })
    }

    fn set_script_enabled(
        &self,
        _auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        enabled: bool,
    ) -> BoxFutureResult<McpSetScriptOutput> {
        Box::pin(async move {
            Ok(McpSetScriptOutput {
                scope: scope.clone(),
                profile_id: (scope == "profile").then(|| profile_id.unwrap_or_else(|| "sub_main".into())),
                profile_name: (scope == "profile").then(|| "Primary Subscription".into()),
                enabled,
                has_draft: false,
                revision: "script_rev_mock_3".into(),
                reloaded: true,
                snapshot_id: Some("undo_script_toggle".into()),
                diff: None,
                summary: "Script enabled state updated".into(),
            })
        })
    }

    fn save_script_draft(
        &self,
        _auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        _script: String,
    ) -> BoxFutureResult<McpSetScriptOutput> {
        Box::pin(async move {
            Ok(McpSetScriptOutput {
                scope: scope.clone(),
                profile_id: (scope == "profile").then(|| profile_id.unwrap_or_else(|| "sub_main".into())),
                profile_name: (scope == "profile").then(|| "Primary Subscription".into()),
                enabled: false,
                has_draft: true,
                revision: "script_rev_mock_4".into(),
                reloaded: false,
                snapshot_id: Some("undo_script_draft".into()),
                diff: None,
                summary: "Script draft saved".into(),
            })
        })
    }

    fn publish_script_draft(
        &self,
        _auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        _script: Option<String>,
        _expected_revision: String,
    ) -> BoxFutureResult<McpSetScriptOutput> {
        Box::pin(async move {
            Ok(McpSetScriptOutput {
                scope: scope.clone(),
                profile_id: (scope == "profile").then(|| profile_id.unwrap_or_else(|| "sub_main".into())),
                profile_name: (scope == "profile").then(|| "Primary Subscription".into()),
                enabled: false,
                has_draft: false,
                revision: "script_rev_mock_5".into(),
                reloaded: false,
                snapshot_id: Some("undo_script_publish".into()),
                diff: None,
                summary: "Script draft published".into(),
            })
        })
    }

    fn update_profile_meta(
        &self,
        _auth: AuthContext,
        profile_id: String,
        name: Option<String>,
        auto_update_enabled: Option<bool>,
        update_interval_minutes: Option<u64>,
    ) -> BoxFutureResult<McpUpdateProfileMetaOutput> {
        Box::pin(async move {
            Ok(McpUpdateProfileMetaOutput {
                profile_id,
                name: name.unwrap_or_else(|| "Renamed".into()),
                source_kind: "remote".into(),
                auto_update_enabled: auto_update_enabled.unwrap_or(true),
                update_interval_minutes,
                snapshot_id: Some("undo_5".into()),
                summary: "Profile metadata updated".into(),
            })
        })
    }

    fn delete_profile(
        &self,
        _auth: AuthContext,
        profile_id: String,
        confirmed: bool,
    ) -> BoxFutureResult<McpDeleteProfileOutput> {
        Box::pin(async move {
            Ok(McpDeleteProfileOutput {
                deleted: confirmed,
                needs_confirmation: !confirmed,
                risk: "destructive".into(),
                profile_id,
                profile_name: "Local Dev".into(),
                source_kind: "local".into(),
                impact_warning: (!confirmed).then(|| "Permanent deletion warning".into()),
                changes_summary: vec!["Delete profile".into()],
                summary: if confirmed {
                    "Deleted profile".into()
                } else {
                    "Confirmation required".into()
                },
            })
        })
    }

    fn update_network_settings(
        &self,
        _auth: AuthContext,
        input: McpUpdateNetworkSettingsInput,
    ) -> BoxFutureResult<McpUpdateNetworkSettingsOutput> {
        let high_risk = input.mixed_port.is_some()
            || input.system_proxy_enabled.is_some()
            || input.tun_enabled.is_some()
            || input.dns_override_enabled.is_some();
        let confirmed = input.confirmed.unwrap_or(false);
        Box::pin(async move {
            let needs_confirmation = high_risk && !confirmed;
            Ok(McpUpdateNetworkSettingsOutput {
                applied: !needs_confirmation,
                needs_confirmation,
                risk: if high_risk { "high" } else { "low" }.into(),
                impact_warning: high_risk.then(|| "May interrupt connection".into()),
                changes_summary: vec!["network change".into()],
                current_settings: McpNetworkSettingsSummary {
                    mixed_port: input.mixed_port.unwrap_or(7897),
                    allow_lan: input.allow_lan.unwrap_or(false),
                    ipv6: input.ipv6.unwrap_or(false),
                    unified_delay: input.unified_delay.unwrap_or(true),
                    log_level: input.log_level.unwrap_or_else(|| "info".into()),
                    dns_override_enabled: input.dns_override_enabled.unwrap_or(false),
                    dns_yaml: input
                        .dns_yaml
                        .unwrap_or_else(|| "enable: true\nenhanced-mode: fake-ip\n".into()),
                    system_proxy_enabled: input.system_proxy_enabled.unwrap_or(true),
                    tun_enabled: input.tun_enabled.unwrap_or(false),
                },
                snapshot_id: (!needs_confirmation).then(|| "undo_6".into()),
                summary: if needs_confirmation {
                    "Confirmation required".into()
                } else {
                    "Network settings updated".into()
                },
            })
        })
    }

    fn revert_last_change(
        &self,
        _auth: AuthContext,
        snapshot_id: Option<String>,
    ) -> BoxFutureResult<McpRevertChangeOutput> {
        Box::pin(async move {
            Ok(McpRevertChangeOutput {
                reverted: true,
                snapshot_id: snapshot_id.unwrap_or_else(|| "undo_6".into()),
                change_kind: "network_settings".into(),
                target: "network".into(),
                remaining_snapshots: 4,
                summary: "Reverted last change".into(),
            })
        })
    }

    fn get_system_proxy(&self) -> BoxFutureResult<McpSystemProxyOutput> {
        Box::pin(async move {
            Ok(McpSystemProxyOutput {
                settings: McpSystemProxySettingsSummary {
                    host: "127.0.0.1".into(),
                    bypass: vec!["corp.local".into()],
                    effective_bypass: vec![
                        "localhost".into(),
                        "127.0.0.1".into(),
                        "corp.local".into(),
                    ],
                    use_default_bypass: true,
                    validate_bypass: true,
                    pac_mode: false,
                    pac_script: "function FindProxyForURL(u,h){return 'DIRECT';}".into(),
                    guard_enabled: false,
                    guard_interval_secs: 30,
                },
                state: McpSystemProxyStateSummary {
                    enabled: true,
                    recovery_pending: false,
                    services: vec![McpSystemProxyServiceStatus {
                        service: "Wi-Fi".into(),
                        http: McpProxyProtocolStatus {
                            enabled: true,
                            host: "127.0.0.1".into(),
                            port: 7897,
                        },
                        https: McpProxyProtocolStatus {
                            enabled: true,
                            host: "127.0.0.1".into(),
                            port: 7897,
                        },
                        socks: McpProxyProtocolStatus {
                            enabled: true,
                            host: "127.0.0.1".into(),
                            port: 7897,
                        },
                        auto_proxy: McpAutoProxyStatus {
                            enabled: false,
                            url: None,
                        },
                        bypass: vec!["localhost".into(), "corp.local".into()],
                        partial_enabled: false,
                    }],
                },
            })
        })
    }

    fn update_system_proxy(
        &self,
        _auth: AuthContext,
        input: McpUpdateSystemProxyInput,
    ) -> BoxFutureResult<McpUpdateSystemProxyOutput> {
        let high_risk = input.enabled.is_some()
            || input.host.is_some()
            || input.pac_mode.is_some()
            || input.pac_script.is_some()
            || input.use_default_bypass == Some(false)
            || input.bypass.as_ref().is_some_and(Vec::is_empty);
        let confirmed = input.confirmed.unwrap_or(false);
        let needs_confirmation = high_risk && !confirmed;
        let current_fut = self.get_system_proxy();
        Box::pin(async move {
            let current = current_fut.await?;
            Ok(McpUpdateSystemProxyOutput {
                applied: !needs_confirmation,
                needs_confirmation,
                risk: if high_risk { "high" } else { "low" }.into(),
                impact_warning: high_risk.then(|| "High-impact system proxy change".into()),
                changes_summary: vec!["system proxy updated".into()],
                current,
                snapshot_id: (!needs_confirmation).then(|| "undo_sp".into()),
                summary: if needs_confirmation {
                    "Confirmation required".into()
                } else {
                    "System proxy updated".into()
                },
            })
        })
    }

    fn get_automation(&self) -> BoxFutureResult<McpAutomationOutput> {
        Box::pin(async move {
            Ok(McpAutomationOutput {
                observe_enabled: true,
                active_probes_enabled: true,
                failover_policy: McpFailoverPolicy {
                    enabled: true,
                    target_groups: vec!["PROXY".into()],
                    failure_threshold: 3,
                    cooldown_secs: 300,
                },
                recent_failover_events: Vec::new(),
                network_scenes: Vec::new(),
                network_scene_status: McpNetworkSceneStatus {
                    primary_service: Some("Wi-Fi".into()),
                    primary_interface: Some("en0".into()),
                    wifi_ssid: Some("Office-5G".into()),
                    matched_scene_id: None,
                    matched_scene_name: None,
                    last_applied_at: None,
                    last_error: None,
                },
            })
        })
    }

    fn update_automation(
        &self,
        _auth: AuthContext,
        _input: McpUpdateAutomationInput,
    ) -> BoxFutureResult<McpUpdateAutomationOutput> {
        let current_fut = self.get_automation();
        Box::pin(async move {
            let current = current_fut.await?;
            Ok(McpUpdateAutomationOutput {
                applied: true,
                needs_confirmation: false,
                risk: "low".into(),
                impact_warning: None,
                changes_summary: vec!["automation updated".into()],
                current,
                snapshot_id: Some("undo_auto".into()),
                summary: "Automation updated".into(),
            })
        })
    }

    fn revert_failover(
        &self,
        _auth: AuthContext,
        event_id: String,
    ) -> BoxFutureResult<McpRevertFailoverOutput> {
        Box::pin(async move {
            Ok(McpRevertFailoverOutput {
                event_id,
                group: "PROXY".into(),
                restored_node: "HK-01".into(),
                summary: "Reverted failover event".into(),
            })
        })
    }

    fn update_tailscale_settings(
        &self,
        _auth: AuthContext,
        input: McpUpdateTailscaleSettingsInput,
    ) -> BoxFutureResult<McpUpdateTailscaleSettingsOutput> {
        let high_risk = input.enabled.is_some()
            || input.exit_node.is_some()
            || input.clear_exit_node == Some(true);
        let confirmed = input.confirmed.unwrap_or(false);
        let needs_confirmation = high_risk && !confirmed;
        Box::pin(async move {
            Ok(McpUpdateTailscaleSettingsOutput {
                applied: !needs_confirmation,
                needs_confirmation,
                risk: if high_risk { "high" } else { "low" }.into(),
                impact_warning: high_risk.then(|| "Tailscale high-impact change".into()),
                changes_summary: vec!["tailscale updated".into()],
                settings: McpTailscaleSettingsSummary {
                    enabled: input.enabled.unwrap_or(true),
                    hostname: input.hostname.unwrap_or_else(|| "verge-mac".into()),
                    route_ips: input.route_ips.unwrap_or(true),
                    magic_dns: input.magic_dns.unwrap_or(true),
                    subnets: input.subnets.unwrap_or_else(|| vec!["10.10.0.0/16".into()]),
                    exit_node: if input.clear_exit_node == Some(true) {
                        None
                    } else {
                        input.exit_node
                    },
                },
                snapshot_id: (!needs_confirmation).then(|| "undo_ts".into()),
                summary: if needs_confirmation {
                    "Confirmation required".into()
                } else {
                    "Tailscale settings updated".into()
                },
            })
        })
    }

    fn get_app_settings(&self) -> BoxFutureResult<McpAppSettingsOutput> {
        Box::pin(async move {
            Ok(McpAppSettingsOutput {
                theme: "system".into(),
                accent_color: None,
                language: "en".into(),
                log_limit: 500,
                update_channel: "stable".into(),
                auto_update_checks: McpAutomaticChecks {
                    app: true,
                    mihomo: false,
                    tap: false,
                },
                launch_at_login: false,
                global_hotkey: None,
                tailremote_targets: Vec::new(),
                app_version: Some("0.2.0".into()),
                data_directory: "/tmp/verge-mock".into(),
                helper_status: McpHelperStatus::NotInstalled,
                external_controller: McpExternalControllerSummary {
                    enabled: false,
                    address: "127.0.0.1:9097".into(),
                    has_secret: false,
                },
                desktop_capabilities: None,
                global_hotkey_status: None,
            })
        })
    }

    fn update_app_settings(
        &self,
        _auth: AuthContext,
        _input: McpUpdateAppSettingsInput,
    ) -> BoxFutureResult<McpUpdateAppSettingsOutput> {
        let current_fut = self.get_app_settings();
        Box::pin(async move {
            let current = current_fut.await?;
            Ok(McpUpdateAppSettingsOutput {
                applied: true,
                changes_summary: vec!["theme updated".into()],
                current,
                snapshot_id: Some("undo_app".into()),
                summary: "App settings updated".into(),
            })
        })
    }

    fn check_app_update(&self) -> BoxFutureResult<McpAppUpdateStatusOutput> {
        Box::pin(async move {
            Ok(McpAppUpdateStatusOutput {
                channel: "stable".into(),
                current_version: Some("0.2.0".into()),
                latest_version: "0.2.1".into(),
                update_available: true,
                asset_url: "https://github.com/zzzgydi/verge/releases/download/v0.2.1/Verge-macos-arm64.zip".into(),
                note: "Read-only version check".into(),
            })
        })
    }

    fn update_geodata(
        &self,
        _auth: AuthContext,
        kind: String,
        confirmed: bool,
    ) -> BoxFutureResult<McpUpdateGeoDataOutput> {
        Box::pin(async move {
            Ok(McpUpdateGeoDataOutput {
                updated: confirmed,
                needs_confirmation: !confirmed,
                risk: "high".into(),
                kind,
                impact_warning: (!confirmed).then(|| "Core reload warning".into()),
                changes_summary: vec!["Update GeoData".into()],
                summary: if confirmed {
                    "GeoData updated".into()
                } else {
                    "Confirmation required".into()
                },
            })
        })
    }

    fn tap_read_instance(
        &self,
        _auth: AuthContext,
        _expected: Option<String>,
    ) -> BoxFutureResult<String> {
        Box::pin(async { Ok("abcd".into()) })
    }
    fn tap_status(&self) -> BoxFutureResult<McpTapStatusOutput> {
        let st = self.inner.lock().unwrap();
        let running = st.tap_running;
        let core_version = st.tap_core_version.clone();
        let capability = st.tap_diagnostics_capability;
        Box::pin(async move {
            Ok(McpTapStatusOutput {
                instance_id: None,
                diagnosis: None,
                running,
                paused: false,
                proxy_addr: running.then(|| "127.0.0.1:8889".into()),
                ca_trusted: Some(true),
                core_version,
                diagnostics_capability: capability,
                compatibility_hint: super::backend::tap_diagnostics_compatibility_hint(capability),
                capture_count: i64::from(running),
                commit_seq: i64::from(running),
                scope_mode: "targeted".into(),
            })
        })
    }

    fn tap_list_flows(
        &self,
        _limit: usize,
        _cursor: Option<i64>,
        _host: Option<String>,
        _kind: Option<String>,
    ) -> BoxFutureResult<McpTapFlowsOutput> {
        Box::pin(async {
            Ok(McpTapFlowsOutput {
                flows: vec![McpTapFlowSummary {
                    upstream_protocol: None,
                    error: None,
                    diagnostics: Default::default(),
                    id: 1,
                    commit_seq: 1,
                    method: "GET".into(),
                    scheme: "https".into(),
                    host: "api.github.com".into(),
                    status: 200,
                    protocol: "HTTP/2".into(),
                    content_type: "application/json".into(),
                    req_size: 128,
                    res_size: 1024,
                    duration_ms: 42,
                    is_sse: false,
                    sse_event_count: 0,
                    is_websocket: false,
                    ws_frame_count: 0,
                    created_at: "2026-12-25T00:00:00Z".into(),
                }],
                next_cursor: None,
                commit_seq: 1,
            })
        })
    }

    fn tap_wait_events(
        &self,
        args: super::backend::TapWaitArgs,
    ) -> BoxFutureResult<super::backend::TapWaitOutput> {
        Box::pin(async move {
            Ok(super::backend::TapWaitOutput {
                events: vec![],
                flow_snapshot: None,
                next_after_seq: args.after_seq.unwrap_or(0),
                timed_out: true,
                reset_required: false,
                truncated: false,
            })
        })
    }
    fn tap_get_flow(&self, id: i64) -> BoxFutureResult<McpTapFlowSummary> {
        Box::pin(async move {
            Ok(McpTapFlowSummary {
                upstream_protocol: None,
                error: None,
                diagnostics: Default::default(),
                id,
                commit_seq: 1,
                method: "GET".into(),
                scheme: "https".into(),
                host: "api.github.com".into(),
                status: 200,
                protocol: "HTTP/2".into(),
                content_type: "application/json".into(),
                req_size: 128,
                res_size: 1024,
                duration_ms: 42,
                is_sse: false,
                sse_event_count: 0,
                is_websocket: false,
                ws_frame_count: 0,
                created_at: "2026-12-25T00:00:00Z".into(),
            })
        })
    }

    fn tap_search_flows(
        &self,
        host: String,
        limit: usize,
        cursor: Option<i64>,
    ) -> BoxFutureResult<McpTapFlowsOutput> {
        self.tap_list_flows(limit, cursor, Some(host), None)
    }

    fn tap_get_config(&self) -> BoxFutureResult<McpTapConfigOutput> {
        Box::pin(async {
            Ok(McpTapConfigOutput {
                running: true,
                paused: false,
                binary_available: true,
                proxy_addr: Some("127.0.0.1:8889".into()),
                return_port: Some(18788),
                ca_trusted: Some(true),
                scope_mode: "targeted".into(),
                upstream_mode: "mihomo_loopback".into(),
                domains: vec!["api.github.com".into()],
                processes: vec![],
                bypass_hosts: vec![],
                block_quic: true,
                storage_mb: 256,
                loop_guard: "(NOT,((IN-NAME,verge-tap-return)))".into(),
                run_mode: "rule".into(),
            })
        })
    }

    fn tap_update_scope(
        &self,
        _auth: AuthContext,
        input: McpTapUpdateScopeInput,
    ) -> BoxFutureResult<McpTapUpdateScopeOutput> {
        Box::pin(async move {
            let switching_all_http = input.scope_mode.as_deref() == Some("all_http");
            let confirmed = input.confirmed.unwrap_or(false);
            if switching_all_http && !confirmed {
                return Ok(McpTapUpdateScopeOutput {
                    applied: false,
                    needs_confirmation: true,
                    risk: "high".into(),
                    impact_warning: Some("Switching to all_http requires confirmation".into()),
                    changes_summary: vec!["scope_mode: targeted -> all_http".into()],
                    reloaded: false,
                    overridden_rules: vec![],
                    config: McpTapConfigOutput {
                        running: true,
                        paused: false,
                        binary_available: true,
                        proxy_addr: Some("127.0.0.1:8889".into()),
                        return_port: Some(18788),
                        ca_trusted: Some(true),
                        scope_mode: "targeted".into(),
                        upstream_mode: "mihomo_loopback".into(),
                        domains: vec!["api.github.com".into()],
                        processes: vec![],
                        bypass_hosts: vec![],
                        block_quic: true,
                        storage_mb: 256,
                        loop_guard: "(NOT,((IN-NAME,verge-tap-return)))".into(),
                        run_mode: "rule".into(),
                    },
                    snapshot_id: None,
                    summary: "Confirmation required before switching to all_http".into(),
                });
            }
            let mut domains = vec!["api.github.com".to_owned()];
            if let Some(add) = input.add_domains {
                domains.extend(add);
            }
            let upstream_mode = input
                .upstream_mode
                .unwrap_or_else(|| "mihomo_loopback".into());
            let return_port = Some(18788);
            let loop_guard = if upstream_mode == "direct" {
                crate::config::tap_loop_guard_clause(crate::tap::TapUpstreamMode::Direct)
            } else {
                crate::config::tap_loop_guard_clause(crate::tap::TapUpstreamMode::MihomoLoopback)
            };
            Ok(McpTapUpdateScopeOutput {
                applied: true,
                needs_confirmation: false,
                risk: if switching_all_http { "high" } else { "low" }.into(),
                impact_warning: None,
                changes_summary: vec!["domains updated".into()],
                reloaded: true,
                overridden_rules: vec![McpTapOverriddenRule {
                    target: "shop.example.com".into(),
                    rule_kind: "DOMAIN-SUFFIX".into(),
                    rule_payload: "example.com".into(),
                    rule_proxy: "内网处理".into(),
                    rule: "DOMAIN-SUFFIX,example.com,内网处理".into(),
                }],
                config: McpTapConfigOutput {
                    running: true,
                    paused: false,
                    binary_available: true,
                    proxy_addr: Some("127.0.0.1:8889".into()),
                    return_port,
                    ca_trusted: Some(true),
                    scope_mode: input.scope_mode.unwrap_or_else(|| "targeted".into()),
                    upstream_mode,
                    domains,
                    processes: vec![],
                    bypass_hosts: vec![],
                    block_quic: input.block_quic.unwrap_or(true),
                    storage_mb: input.storage_mb.unwrap_or(256),
                    loop_guard,
                    run_mode: "rule".into(),
                },
                snapshot_id: Some("undo_tap_scope_1".into()),
                summary: "Updated MitM capture scope (reloaded=true, changes=1)".into(),
            })
        })
    }

    fn tap_control(
        &self,
        _auth: AuthContext,
        args: super::backend::TapControlArgs,
    ) -> BoxFutureResult<McpTapControlOutput> {
        let action = args.action;
        let confirmed = args.confirmed.unwrap_or(false);
        Box::pin(async move {
            if matches!(action.as_str(), "start" | "stop") && !confirmed {
                return Ok(McpTapControlOutput {
                    instance_id: None,
                    diagnosis: None,
                    applied: false,
                    needs_confirmation: true,
                    risk: "high".into(),
                    action: action.clone(),
                    impact_warning: Some("Confirmation required".into()),
                    running: action != "start",
                    paused: false,
                    proxy_addr: Some("127.0.0.1:8889".into()),
                    return_port: Some(18788),
                    summary: format!("Confirmation required before MitM '{action}'"),
                });
            }
            Ok(McpTapControlOutput {
                instance_id: None,
                diagnosis: None,
                applied: true,
                needs_confirmation: false,
                risk: if matches!(action.as_str(), "start" | "stop") {
                    "high"
                } else {
                    "low"
                }
                .into(),
                running: action != "stop",
                paused: action == "pause",
                proxy_addr: (action != "stop").then(|| "127.0.0.1:8889".into()),
                return_port: (action != "stop").then_some(18788),
                impact_warning: None,
                summary: format!("Executed MitM action '{action}'"),
                action,
            })
        })
    }

    fn tap_inspect_flow(
        &self,
        args: super::backend::TapInspectFlowArgs,
    ) -> BoxFutureResult<McpTapInspectFlowOutput> {
        Box::pin(async move {
            Ok(McpTapInspectFlowOutput {
                request_trailers: Default::default(),
                response_trailers: Default::default(),
                available: None,
                sections: Default::default(),
                query: None,
                id: args.id,
                commit_seq: 1,
                method: "POST".into(),
                scheme: "https".into(),
                host: "api.github.com".into(),
                path: if args.include_path {
                    "/v1/items".into()
                } else {
                    String::new()
                },
                url: String::new(),
                status: 200,
                protocol: "HTTP/2".into(),
                content_type: "application/json".into(),
                req_size: 64,
                res_size: 128,
                duration_ms: 35,
                diagnostics: crate::tap::TapDiagnostics {
                    headers_ms: Some(12),
                    ..Default::default()
                },
                upstream_protocol: Some("HTTP/2".into()),
                error: None,
                created_at: "2026-12-25T00:00:00Z".into(),
                request_headers: if !args.include_request_headers {
                    Default::default()
                } else {
                    std::collections::BTreeMap::from([(
                        "Authorization".into(),
                        vec!["[REDACTED]".into()],
                    )])
                },
                response_headers: if !args.include_response_headers {
                    Default::default()
                } else {
                    std::collections::BTreeMap::from([(
                        "Content-Type".into(),
                        vec!["application/json".into()],
                    )])
                },
                request_body: args.include_request_body.then_some(McpTapSanitizedBody {
                    binary: false,
                    captured_size: 32,
                    truncated: false,
                    text: Some(r#"{"token":"[REDACTED]"}"#.into()),
                }),
                response_body: args.include_response_body.then_some(McpTapSanitizedBody {
                    binary: false,
                    captured_size: 32,
                    truncated: false,
                    text: Some(r#"{"ok":true}"#.into()),
                }),
                is_sse: false,
                sse_event_count: 0,
                sse_events: vec![],
                is_websocket: false,
                ws_frame_count: 0,
                ws_frames: vec![],
            })
        })
    }

    fn tap_get_rules(&self) -> BoxFutureResult<McpTapRulesetOutput> {
        Box::pin(async {
            Ok(McpTapRulesetOutput {
                groups: vec![McpTapRuleGroup {
                    id: "default".into(),
                    name: "Default".into(),
                    enabled: true,
                    source: "example.com resHeaders://x-debug=1".into(),
                }],
                values: std::collections::BTreeMap::new(),
                breakpoints: vec![],
            })
        })
    }

    fn tap_update_rules(
        &self,
        _auth: AuthContext,
        input: McpTapUpdateRulesInput,
    ) -> BoxFutureResult<McpTapUpdateRulesOutput> {
        Box::pin(async move {
            let ruleset = McpTapRulesetOutput {
                groups: input.groups,
                values: input.values.unwrap_or_default(),
                breakpoints: input.breakpoints.unwrap_or_default(),
            };
            let summary = format!(
                "Updated MitM rules ({} groups, {} breakpoints)",
                ruleset.groups.len(),
                ruleset.breakpoints.len()
            );
            Ok(McpTapUpdateRulesOutput {
                applied: true,
                ruleset,
                snapshot_id: Some("undo_tap_rules_1".into()),
                summary,
            })
        })
    }

    fn tap_compose(
        &self,
        _auth: AuthContext,
        input: McpTapComposeInput,
    ) -> BoxFutureResult<McpTapComposeOutput> {
        Box::pin(async move {
            if !input.confirmed.unwrap_or(false) {
                return Ok(McpTapComposeOutput {
                    sent: false,
                    needs_confirmation: true,
                    risk: "high".into(),
                    impact_warning: Some("Confirmation required before composing request".into()),
                    flow_id: None,
                    summary: "Confirmation required before composing HTTP request via MitM proxy"
                        .into(),
                });
            }
            Ok(McpTapComposeOutput {
                sent: true,
                needs_confirmation: false,
                risk: "high".into(),
                impact_warning: None,
                flow_id: Some(99),
                summary: "Composed HTTP request via MitM proxy (flow #99)".into(),
            })
        })
    }
}

fn post_mcp(client: &Client, port: u16, token: &str, body: Value) -> reqwest::blocking::Response {
    client
        .post(format!("http://127.0.0.1:{port}/mcp"))
        .header("Authorization", format!("Bearer {token}"))
        .header("Accept", "application/json, text/event-stream")
        .header("Content-Type", "application/json")
        .body(serde_json::to_vec(&body).unwrap())
        .send()
        .unwrap()
}

fn post_json(client: &Client, url: String, body: Value) -> reqwest::blocking::Response {
    client
        .post(url)
        .header("Content-Type", "application/json")
        .body(serde_json::to_vec(&body).unwrap())
        .send()
        .unwrap()
}

fn post_form(client: &Client, url: String, pairs: &[(&str, &str)]) -> reqwest::blocking::Response {
    let encoded: String = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs.iter().copied())
        .finish();
    client
        .post(url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(encoded)
        .send()
        .unwrap()
}

fn get_query(client: &Client, url: String, pairs: &[(&str, &str)]) -> reqwest::blocking::Response {
    let mut parsed = Url::parse(&url).unwrap();
    {
        let mut qp = parsed.query_pairs_mut();
        for (k, v) in pairs {
            qp.append_pair(k, v);
        }
    }
    client.get(parsed.as_str()).send().unwrap()
}

fn resp_json(resp: reqwest::blocking::Response) -> Value {
    let text = resp.text().unwrap();
    serde_json::from_str(&text).unwrap_or_else(|err| panic!("invalid JSON '{text}': {err}"))
}

fn extract_status_url(html: &str) -> String {
    let marker = r#"var statusUrl = ""#;
    let start = html.find(marker).expect("statusUrl must exist") + marker.len();
    let rest = &html[start..];
    let end = rest.find('"').expect("closing quote");
    rest[..end].to_owned()
}

fn extract_query_param(url_str: &str, key: &str) -> String {
    let parsed = Url::parse(&format!("http://127.0.0.1{url_str}")).unwrap();
    parsed
        .query_pairs()
        .find(|(k, _)| k == key)
        .expect("missing query param")
        .1
        .into_owned()
}

#[test]
fn streamable_http_mcp_tools_resources_prompts_and_audit_end_to_end() {
    let dir = temp_data_dir("mcp-e2e");
    let store = FileMcpStore::open(&dir).unwrap();
    let backend = Arc::new(MockBackend::new());
    let activities = Arc::new(Mutex::new(Vec::<McpAuditEntry>::new()));
    let activities_cb = activities.clone();
    let mut handle = McpServerHandle::new_for_test(
        store,
        Arc::new(|_, _| Err("not used".into())),
        backend,
        Some(Arc::new(move |entry| {
            activities_cb.lock().unwrap().push(entry);
        })),
        None,
        None,
    );
    let port = handle.start_on_port(0).unwrap();
    handle
        .shared_state()
        .update_settings(McpSettings {
            enabled: true,
            port,
            access_mode: McpAccessMode::ReadWrite,
            static_token_enabled: true,
        })
        .unwrap();
    let token = handle
        .shared_state()
        .ensure_static_token()
        .unwrap()
        .expect("static token");

    let client = http_client();

    // 1. Initialize (2025-11-25)
    let init_resp = post_mcp(
        &client,
        port,
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": { "name": "test-client", "version": "1.0.0" }
            }
        }),
    );
    assert_eq!(init_resp.status(), 200);
    let init_json = resp_json(init_resp);
    assert_eq!(init_json["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(init_json["result"]["serverInfo"]["name"], "verge");
    assert!(init_json["result"]["capabilities"]["tools"].is_object());
    assert!(init_json["result"]["capabilities"]["resources"].is_object());
    assert!(init_json["result"]["capabilities"]["prompts"].is_object());
    let instructions = init_json["result"]["instructions"]
        .as_str()
        .expect("initialize must include instructions");
    assert!(instructions.contains("verge_preview_script"));
    assert!(instructions.contains("verge_set_profile_script"));
    assert!(instructions.contains("verge_revert_last_change"));

    // 2. tools/list: all tools with inputSchema, outputSchema, and annotations
    let tools_resp = post_mcp(
        &client,
        port,
        &token,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    );
    assert_eq!(tools_resp.status(), 200);
    let tools_json = resp_json(tools_resp);
    let tools = tools_json["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 79);
    for tool in tools {
        for schema in ["inputSchema", "outputSchema"] {
            if let Some(properties) = tool[schema]["properties"].as_object() {
                for (field, value) in properties {
                    assert!(
                        value.is_object(),
                        "{} {schema}.{field} must be an object, got {value}",
                        tool["name"]
                    );
                }
            }
        }
    }
    for (name, field) in [
        ("verge_pipeline_get", "pipeline"),
        ("verge_node_upsert", "node"),
        ("verge_get_composition", "recipe"),
    ] {
        let tool = tools.iter().find(|t| t["name"] == name).unwrap();
        assert_eq!(tool["outputSchema"]["properties"][field], json!({}));
    }
    for name in ["verge_merge_preview", "verge_merge_apply"] {
        let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
        for description in [
            &tool["description"],
            &tool["inputSchema"]["properties"]["yaml"]["description"],
        ] {
            let text = description.as_str().unwrap();
            assert!(text.contains("pipeline.yaml") && text.contains("Clash/Mihomo"));
            assert!(!text.contains("rules: [{key, op"));
        }
    }
    for ro_pipeline_tool in [
        "verge_pipeline_get",
        "verge_pipeline_preview",
        "verge_nodes_list",
        "verge_get_composition",
        "verge_rulesets_list",
        "verge_get_network_test_config",
    ] {
        let found = tools
            .iter()
            .find(|tool| tool["name"] == ro_pipeline_tool)
            .unwrap_or_else(|| panic!("missing read-only pipeline tool {ro_pipeline_tool}"));
        assert_eq!(
            found["annotations"]["readOnlyHint"], true,
            "{ro_pipeline_tool} must carry readOnlyHint=true"
        );
    }
    for rw_pipeline_tool in [
        "verge_pipeline_upsert_step",
        "verge_pipeline_remove_step",
        "verge_pipeline_reorder",
        "verge_pipeline_set_enabled",
        "verge_set_script_enabled",
        "verge_save_script_draft",
        "verge_publish_script_draft",
        "verge_node_upsert",
        "verge_node_set_hidden",
        "verge_node_delete",
        "verge_node_probe_ip",
        "verge_node_delay_test",
        "verge_node_compare_routes",
        "verge_update_network_test_config",
        "verge_compose_profile",
        "verge_regenerate_composed_profile",
        "verge_ruleset_upsert",
        "verge_ruleset_delete",
    ] {
        let found = tools
            .iter()
            .find(|tool| tool["name"] == rw_pipeline_tool)
            .unwrap_or_else(|| panic!("missing write pipeline tool {rw_pipeline_tool}"));
        assert_eq!(
            found["annotations"]["readOnlyHint"], false,
            "{rw_pipeline_tool} must carry readOnlyHint=false"
        );
    }
    for tap_tool in [
        "tap_status",
        "tap_list_flows",
        "tap_get_flow",
        "tap_search_flows",
        "tap_get_config",
        "tap_wait_events",
        "tap_inspect_flow",
        "tap_get_rules",
    ] {
        let found = tools
            .iter()
            .find(|tool| tool["name"] == tap_tool)
            .unwrap_or_else(|| panic!("missing read-only MitM tool {tap_tool}"));
        if matches!(
            tap_tool,
            "tap_list_flows"
                | "tap_get_flow"
                | "tap_search_flows"
                | "tap_wait_events"
                | "tap_inspect_flow"
        ) {
            assert!(
                found["inputSchema"]["properties"]["instance_id"].is_object(),
                "missing instance_id for {tap_tool}"
            );
        }
        assert_eq!(
            found["annotations"]["readOnlyHint"], true,
            "{tap_tool} must carry readOnlyHint=true"
        );
    }
    for tap_write_tool in [
        "tap_update_scope",
        "tap_control",
        "tap_update_rules",
        "tap_compose",
    ] {
        let found = tools
            .iter()
            .find(|tool| tool["name"] == tap_write_tool)
            .unwrap_or_else(|| panic!("missing write MitM tool {tap_write_tool}"));
        assert_eq!(
            found["annotations"]["readOnlyHint"], false,
            "{tap_write_tool} must carry readOnlyHint=false"
        );
    }
    for tool in tools {
        assert!(
            tool["inputSchema"].is_object(),
            "missing inputSchema on {tool}"
        );
        assert!(
            tool["outputSchema"].is_object(),
            "missing outputSchema on {tool}"
        );
        assert!(tool["annotations"]["readOnlyHint"].is_boolean());
    }
    for destructive_name in [
        "verge_delete_profile",
        "verge_update_network_settings",
        "verge_update_system_proxy",
        "verge_update_tailscale_settings",
        "verge_update_geodata",
        "verge_ruleset_delete",
    ] {
        let found = tools
            .iter()
            .find(|tool| tool["name"] == destructive_name)
            .unwrap_or_else(|| panic!("missing tool {destructive_name}"));
        assert_eq!(
            found["annotations"]["destructiveHint"], true,
            "{destructive_name} must carry destructiveHint=true"
        );
    }
    for forbidden_name in [
        "verge_install_helper",
        "verge_uninstall_helper",
        "verge_quit_application",
        "verge_restart_application",
        "verge_update_mihomo",
        "verge_update_application",
        "verge_update_mcp_settings",
        "verge_rotate_mcp_token",
        "verge_reset_settings",
        "verge_export_diagnostics",
    ] {
        assert!(
            !tools.iter().any(|tool| tool["name"] == forbidden_name),
            "security redline tool {forbidden_name} must never be exposed"
        );
    }

    // 3. Call read-only tools including verge_profiles (redaction check) & verge_run_diagnostics
    let profiles_resp = post_mcp(
        &client,
        port,
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "verge_profiles", "arguments": {} }
        }),
    );
    assert_eq!(profiles_resp.status(), 200);
    let profiles_json = resp_json(profiles_resp);
    let serialized_profiles = profiles_json.to_string();
    assert!(!serialized_profiles.contains("https://"));
    assert!(!serialized_profiles.contains("http://"));
    assert!(!serialized_profiles.contains("user_agent"));
    assert_eq!(
        profiles_json["result"]["structuredContent"]["profiles"][0]["source_kind"],
        "remote"
    );

    for (id, name, args) in [
        (4, "verge_status", json!({})),
        (5, "verge_proxies", json!({})),
        (
            6,
            "verge_connections",
            json!({ "host": "github", "limit": 10 }),
        ),
        (7, "verge_rules", json!({ "query": "github", "limit": 10 })),
        (8, "verge_logs", json!({ "level": "info", "limit": 10 })),
        (9, "verge_doctor", json!({})),
        (10, "verge_tailscale_status", json!({})),
        (11, "verge_delay_test", json!({ "proxy": "HK-01" })),
        (12, "verge_test_group_delay", json!({ "group": "PROXY" })),
        (
            13,
            "verge_explain_rule",
            json!({ "target": "https://api.github.com" }),
        ),
        (
            14,
            "verge_merge_preview",
            json!({ "yaml": "rules:\n  - key: tcp-concurrent\n    op: override\n    value: true\n" }),
        ),
        (15, "verge_run_diagnostics", json!({})),
        (
            16,
            "verge_get_profile_detail",
            json!({ "profile_id": "local_dev" }),
        ),
        (17, "verge_get_global_layers", json!({})),
        (
            18,
            "verge_preview_profile_merged",
            json!({ "profile_id": "local_dev" }),
        ),
        (
            19,
            "verge_preview_script",
            json!({
                "scope": "profile",
                "profile_id": "sub_main",
                "script": "function main(c){return c;}"
            }),
        ),
        (100, "verge_get_system_proxy", json!({})),
        (101, "verge_get_automation", json!({})),
        (102, "verge_get_app_settings", json!({})),
        (103, "verge_check_app_update", json!({})),
        (104, "tap_status", json!({})),
        (105, "tap_list_flows", json!({ "limit": 10 })),
        (106, "tap_get_flow", json!({ "id": 1 })),
        (
            107,
            "tap_search_flows",
            json!({ "host": "github.com", "limit": 10 }),
        ),
        (108, "tap_get_config", json!({})),
        (109, "tap_inspect_flow", json!({ "id": 1 })),
        (110, "tap_get_rules", json!({})),
        (111, "tap_wait_events", json!({"flow_id":1,"timeout_ms":5})),
        (
            112,
            "verge_get_composition",
            json!({ "profile_id": "composed_mock" }),
        ),
        (113, "verge_rulesets_list", json!({})),
        (114, "verge_get_network_test_config", json!({})),
    ] {
        let resp = post_mcp(
            &client,
            port,
            &token,
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": name, "arguments": args }
            }),
        );
        assert_eq!(resp.status(), 200, "tool {name} failed HTTP status");
        let body = resp_json(resp);
        assert_eq!(
            body["result"]["isError"], false,
            "tool {name} returned error: {body}"
        );
        assert!(body["result"]["structuredContent"].is_object());
        let value = &body["result"]["structuredContent"];
        if name == "tap_inspect_flow" {
            for key in [
                "url",
                "path",
                "request_body",
                "response_body",
                "request_headers",
                "response_headers",
                "sse_events",
                "ws_frames",
            ] {
                assert!(value.get(key).is_none(), "{key}");
            }
        }
        if name == "tap_get_rules" {
            assert!(value["groups"][0].get("source").is_none());
        }
    }

    // 4. Call all 8 write tools & verify McpActivity broadcast
    for (id, name, args) in [
        (20, "verge_set_mode", json!({ "mode": "global" })),
        (
            21,
            "verge_select_proxy",
            json!({ "group": "PROXY", "proxy": "SG-01" }),
        ),
        (
            22,
            "verge_select_fastest_proxy",
            json!({ "group": "PROXY", "retest": true }),
        ),
        (23, "verge_close_connections", json!({ "host": "github" })),
        (24, "verge_switch_profile", json!({ "name": "Local Dev" })),
        (25, "verge_update_profile", json!({})),
        (
            26,
            "verge_add_rule",
            json!({ "rule": "DOMAIN-SUFFIX,openai.com,PROXY" }),
        ),
        (
            27,
            "verge_merge_apply",
            json!({ "yaml": "rules:\n  - key: tcp-concurrent\n    op: override\n    value: true\n" }),
        ),
        (
            120,
            "verge_create_local_profile",
            json!({ "name": "Temp Local", "yaml": "mode: rule\n" }),
        ),
        (
            121,
            "verge_update_profile_yaml",
            json!({ "profile_id": "local_dev", "yaml": "mode: rule\n" }),
        ),
        (
            122,
            "verge_set_profile_script",
            json!({
                "profile_id": "sub_main",
                "script": "function main(c){return c;}",
                "enabled": true
            }),
        ),
        (
            123,
            "verge_set_global_script",
            json!({
                "script": "function main(c){return c;}",
                "enabled": true
            }),
        ),
        (
            124,
            "verge_update_profile_meta",
            json!({ "profile_id": "sub_main", "name": "Renamed Sub", "update_interval_minutes": 120 }),
        ),
        (
            125,
            "verge_delete_profile",
            json!({ "profile_id": "local_dev", "confirmed": true }),
        ),
        (
            126,
            "verge_update_network_settings",
            json!({ "log_level": "debug" }),
        ),
        (127, "verge_revert_last_change", json!({})),
        (
            128,
            "verge_update_system_proxy",
            json!({ "add_bypass": ["internal.corp"] }),
        ),
        (
            129,
            "verge_update_automation",
            json!({ "observe_enabled": true }),
        ),
        (130, "verge_revert_failover", json!({ "event_id": "ev-1" })),
        (
            131,
            "verge_update_tailscale_settings",
            json!({ "hostname": "verge-work" }),
        ),
        (132, "verge_update_app_settings", json!({ "theme": "dark" })),
        (
            133,
            "verge_update_geodata",
            json!({ "kind": "geoip", "confirmed": true }),
        ),
        (
            134,
            "tap_update_scope",
            json!({ "add_domains": ["shop.example.com"] }),
        ),
        (135, "tap_control", json!({ "action": "pause" })),
        (
            136,
            "tap_update_rules",
            json!({
                "groups": [{
                    "id": "g1",
                    "name": "Debug",
                    "enabled": true,
                    "source": "shop.example.com resHeaders://x-secret=topsecret"
                }]
            }),
        ),
        (
            137,
            "tap_compose",
            json!({
                "url": "https://shop.example.com/api?token=supersecret",
                "method": "POST",
                "headers": { "Authorization": ["Bearer live-secret"] },
                "body": "{\"password\":\"p1\"}",
                "confirmed": true
            }),
        ),
        (
            138,
            "verge_pipeline_set_enabled",
            json!({ "scope": "global", "enabled": false }),
        ),
        (
            139,
            "verge_set_script_enabled",
            json!({ "scope": "profile", "profile_id": "sub_main", "enabled": false }),
        ),
        (
            140,
            "verge_save_script_draft",
            json!({
                "scope": "global",
                "script": "function main(c){return c;}"
            }),
        ),
        (
            141,
            "verge_publish_script_draft",
            json!({
                "scope": "global",
                "expected_revision": "script_rev_mock_4"
            }),
        ),
        (
            142,
            "verge_regenerate_composed_profile",
            json!({
                "profile_id": "composed_mock"
            }),
        ),
        (
            143,
            "verge_ruleset_upsert",
            json!({
                "id": "custom_ai",
                "name": "Custom AI",
                "source": "inline",
                "behavior": "domain",
                "format": "yaml",
                "payload": ["+.openai.com"]
            }),
        ),
        (
            144,
            "verge_ruleset_delete",
            json!({
                "id": "custom_ai",
                "confirmed": true
            }),
        ),
        (
            145,
            "verge_node_delay_test",
            json!({
                "node_refs": ["manual:a1b2c3d4"]
            }),
        ),
        (
            146,
            "verge_node_compare_routes",
            json!({
                "node_id": "a1b2c3d4",
                "relays": ["e5f6a7b8"]
            }),
        ),
        (
            147,
            "verge_update_network_test_config",
            json!({
                "ip_provider_active": "cloudflare"
            }),
        ),
    ] {
        let resp = post_mcp(
            &client,
            port,
            &token,
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": name, "arguments": args }
            }),
        );
        assert_eq!(resp.status(), 200, "write tool {name} failed");
        let body = resp_json(resp);
        assert_eq!(
            body["result"]["isError"], false,
            "write tool {name} error: {body}"
        );
    }
    // All read + write tool calls are broadcast in real time; 36 of them are successful writes.
    {
        let recorded = activities.lock().unwrap();
        assert_eq!(recorded.len(), 68);
        assert_eq!(
            recorded
                .iter()
                .filter(|entry| entry.write_action && entry.ok)
                .count(),
            36
        );
    }

    // Safety guard: verge_close_connections without id or host must fail
    let close_all_err = post_mcp(
        &client,
        port,
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 28,
            "method": "tools/call",
            "params": { "name": "verge_close_connections", "arguments": {} }
        }),
    );
    let close_all_json = resp_json(close_all_err);
    assert_eq!(close_all_json["result"]["isError"], true);

    // Safety guard: explicit empty expected_revision must be rejected (never silently bypass CAS).
    let empty_cas_err = post_mcp(
        &client,
        port,
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 29,
            "method": "tools/call",
            "params": {
                "name": "verge_pipeline_set_enabled",
                "arguments": { "scope": "global", "enabled": false, "expected_revision": "   " }
            }
        }),
    );
    let empty_cas_json = resp_json(empty_cas_err);
    assert_eq!(empty_cas_json["result"]["isError"], true);

    // 5. Resources list & read
    let res_list = resp_json(post_mcp(
        &client,
        port,
        &token,
        json!({ "jsonrpc": "2.0", "id": 30, "method": "resources/list" }),
    ));
    assert_eq!(res_list["result"]["resources"].as_array().unwrap().len(), 4);
    for (idx, uri) in [
        "verge://status",
        "verge://proxies",
        "verge://diagnostics/latest",
        "verge://rules/summary",
    ]
    .iter()
    .enumerate()
    {
        let read_json = resp_json(post_mcp(
            &client,
            port,
            &token,
            json!({
                "jsonrpc": "2.0",
                "id": 31 + idx,
                "method": "resources/read",
                "params": { "uri": uri }
            }),
        ));
        assert_eq!(read_json["result"]["contents"][0]["uri"], *uri);
        assert_eq!(
            read_json["result"]["contents"][0]["mimeType"],
            "application/json"
        );
    }

    // 6. Prompts list & get
    let prompts_list = resp_json(post_mcp(
        &client,
        port,
        &token,
        json!({ "jsonrpc": "2.0", "id": 40, "method": "prompts/list" }),
    ));
    assert_eq!(
        prompts_list["result"]["prompts"].as_array().unwrap().len(),
        6
    );
    for (id, name, args) in [
        (41, "diagnose_website", json!({ "target": "github.com" })),
        (42, "pick_best_node", json!({ "group": "PROXY" })),
        (
            43,
            "route_domain",
            json!({ "domain": "github.com", "action": "direct" }),
        ),
        (
            44,
            "edit_profile_script",
            json!({ "profile": "sub_main", "goal": "Add custom rule" }),
        ),
        (
            45,
            "add_custom_nodes",
            json!({ "profile": "sub_main", "nodes_description": "Add a VMess node" }),
        ),
        (
            46,
            "configure_network_safely",
            json!({ "goal": "Change mixed_port to 7899" }),
        ),
    ] {
        let prompt_json = resp_json(post_mcp(
            &client,
            port,
            &token,
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "prompts/get",
                "params": { "name": name, "arguments": args }
            }),
        ));
        assert!(
            !prompt_json["result"]["messages"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    // Audit log recorded calls, never logs raw tap host queries, and can be cleared
    let snap = handle.snapshot();
    assert!(!snap.recent_calls.is_empty());
    let tap_search_entry = snap
        .recent_calls
        .iter()
        .find(|entry| entry.target == "tap_search_flows")
        .expect("tap_search_flows must be audited");
    assert!(
        !tap_search_entry.summary.contains("github.com"),
        "tap_search_flows audit summary must not log raw user-supplied host query: {}",
        tap_search_entry.summary
    );
    let tap_get_entry = snap
        .recent_calls
        .iter()
        .find(|entry| entry.target == "tap_get_flow")
        .expect("tap_get_flow must be audited");
    assert!(
        !tap_get_entry.summary.contains("api.github.com"),
        "tap_get_flow audit summary must not log captured flow host: {}",
        tap_get_entry.summary
    );
    let tap_inspect_entry = snap
        .recent_calls
        .iter()
        .find(|entry| entry.target == "tap_inspect_flow")
        .expect("tap_inspect_flow must be audited");
    assert!(
        !tap_inspect_entry.summary.contains("api.github.com")
            && !tap_inspect_entry.summary.contains("token"),
        "tap_inspect_flow audit summary must not log raw URL/headers/body: {}",
        tap_inspect_entry.summary
    );
    let tap_compose_entry = snap
        .recent_calls
        .iter()
        .find(|entry| entry.target == "tap_compose")
        .expect("tap_compose must be audited");
    assert!(
        !tap_compose_entry.summary.contains("supersecret")
            && !tap_compose_entry.summary.contains("live-secret")
            && !tap_compose_entry.summary.contains("shop.example.com"),
        "tap_compose audit summary must not log raw URL, headers, or body: {}",
        tap_compose_entry.summary
    );
    let tap_rules_entry = snap
        .recent_calls
        .iter()
        .find(|entry| entry.target == "tap_update_rules")
        .expect("tap_update_rules must be audited");
    assert!(
        !tap_rules_entry.summary.contains("topsecret"),
        "tap_update_rules audit summary must not log raw rule source: {}",
        tap_rules_entry.summary
    );

    // Confirmation gates & input validation for new MitM tools
    let unconfirmed_all_http = resp_json(post_mcp(
        &client,
        port,
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 201,
            "method": "tools/call",
            "params": { "name": "tap_update_scope", "arguments": { "scope_mode": "all_http" } }
        }),
    ));
    assert_eq!(unconfirmed_all_http["result"]["isError"], false);
    assert_eq!(
        unconfirmed_all_http["result"]["structuredContent"]["needs_confirmation"],
        true
    );
    assert_eq!(
        unconfirmed_all_http["result"]["structuredContent"]["applied"],
        false
    );

    let unconfirmed_start = resp_json(post_mcp(
        &client,
        port,
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 202,
            "method": "tools/call",
            "params": { "name": "tap_control", "arguments": { "action": "start" } }
        }),
    ));
    assert_eq!(unconfirmed_start["result"]["isError"], false);
    assert_eq!(
        unconfirmed_start["result"]["structuredContent"]["needs_confirmation"],
        true
    );

    let unconfirmed_compose = resp_json(post_mcp(
        &client,
        port,
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 203,
            "method": "tools/call",
            "params": { "name": "tap_compose", "arguments": { "url": "https://example.com/health" } }
        }),
    ));
    assert_eq!(unconfirmed_compose["result"]["isError"], false);
    assert_eq!(
        unconfirmed_compose["result"]["structuredContent"]["needs_confirmation"],
        true
    );
    assert_eq!(
        unconfirmed_compose["result"]["structuredContent"]["sent"],
        false
    );

    let bad_compose_url = resp_json(post_mcp(
        &client,
        port,
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 204,
            "method": "tools/call",
            "params": { "name": "tap_compose", "arguments": { "url": "file:///etc/passwd", "confirmed": true } }
        }),
    ));
    assert_eq!(bad_compose_url["result"]["isError"], true);

    let bad_bp_stage = resp_json(post_mcp(
        &client,
        port,
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 205,
            "method": "tools/call",
            "params": {
                "name": "tap_update_rules",
                "arguments": {
                    "groups": [],
                    "breakpoints": [{ "id": "bp1", "pattern": "example.com", "stage": "invalid", "enabled": true }]
                }
            }
        }),
    ));
    assert_eq!(bad_bp_stage["result"]["isError"], true);

    // Reject embedded credentials in tap_compose URL and verify malformed serde args never leak secrets to audit log.
    let creds_compose_url = resp_json(post_mcp(
        &client,
        port,
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 206,
            "method": "tools/call",
            "params": { "name": "tap_compose", "arguments": { "url": "https://user:secretpw@example.com/api", "confirmed": true } }
        }),
    ));
    assert_eq!(creds_compose_url["result"]["isError"], true);

    let bad_serde_compose = resp_json(post_mcp(
        &client,
        port,
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 207,
            "method": "tools/call",
            "params": { "name": "tap_compose", "arguments": { "url": "https://example.com", "confirmed": "secret-serde-leak-999" } }
        }),
    ));
    assert_eq!(bad_serde_compose["result"]["isError"], true);
    let snap_after_err = handle.snapshot();
    for entry in &snap_after_err.recent_calls {
        assert!(
            !entry.summary.contains("secret-serde-leak-999") && !entry.summary.contains("secretpw"),
            "MCP audit summary leaked rejected argument value: {}",
            entry.summary
        );
    }
    // 68 tools + 2 failed writes + 4 resources + 6 prompts + 7 MitM guard calls = 87 McpActivity events.
    assert_eq!(activities.lock().unwrap().len(), 87);
    let cleared = handle.clear_audit_log();
    assert!(cleared.recent_calls.is_empty());

    handle.shutdown();
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn verge_logs_read_only_accepts_known_sources_and_rejects_unknown_ones() {
    let dir = temp_data_dir("mcp-log-source");
    let store = FileMcpStore::open(&dir).unwrap();
    let backend = Arc::new(MockBackend::new());
    let mut handle = McpServerHandle::new_for_test(
        store,
        Arc::new(|_, _| Err("not used".into())),
        backend,
        None,
        None,
        None,
    );
    let port = handle.start_on_port(0).unwrap();
    handle
        .shared_state()
        .update_settings(McpSettings {
            enabled: true,
            port,
            access_mode: McpAccessMode::ReadOnly,
            static_token_enabled: true,
        })
        .unwrap();
    let token = handle
        .shared_state()
        .ensure_static_token()
        .unwrap()
        .expect("static token");
    let client = http_client();

    let logs = |id: u32, args: Value| {
        resp_json(post_mcp(
            &client,
            port,
            &token,
            json!({
                "jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": { "name": "verge_logs", "arguments": args }
            }),
        ))
    };
    for (id, source) in [(1, "app"), (2, "mihomo"), (3, "tap")] {
        let result = logs(id, json!({ "source": source }));
        assert_eq!(result["result"]["isError"], false);
        assert_eq!(
            result["result"]["structuredContent"]["logs"][0]["source"],
            source
        );
    }
    let invalid = logs(4, json!({ "source": "unknown" }));
    assert_eq!(invalid["result"]["isError"], true);
    handle.shutdown();
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn verge_connections_include_closed_is_backward_compatible_and_supports_filters() {
    let dir = temp_data_dir("mcp-conn-closed");
    let store = FileMcpStore::open(&dir).unwrap();
    let backend = Arc::new(MockBackend::new());
    let mut handle = McpServerHandle::new_for_test(
        store,
        Arc::new(|_, _| Err("not used".into())),
        backend,
        None,
        None,
        None,
    );
    let port = handle.start_on_port(0).unwrap();
    handle
        .shared_state()
        .update_settings(McpSettings {
            enabled: true,
            port,
            access_mode: McpAccessMode::ReadOnly,
            static_token_enabled: true,
        })
        .unwrap();
    let token = handle
        .shared_state()
        .ensure_static_token()
        .unwrap()
        .expect("static token");
    let client = http_client();

    // Default call (no include_closed) omits closed_connections and keeps active connections clean.
    let default_resp = post_mcp(
        &client,
        port,
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "verge_connections", "arguments": { "host": "github", "limit": 10 } }
        }),
    );
    assert_eq!(default_resp.status(), 200);
    let default_json = resp_json(default_resp);
    let default_sc = &default_json["result"]["structuredContent"];
    assert!(default_sc.get("closed_connections").is_none());
    assert_eq!(default_sc["connections"].as_array().unwrap().len(), 1);
    assert!(default_sc["connections"][0].get("closed").is_none());

    // include_closed=true returns filtered closed_connections marked with closed=true.
    let closed_resp = post_mcp(
        &client,
        port,
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "verge_connections",
                "arguments": {
                    "host": "github",
                    "chain": "jp-02",
                    "limit": 5,
                    "include_closed": true
                }
            }
        }),
    );
    assert_eq!(closed_resp.status(), 200);
    let closed_json = resp_json(closed_resp);
    let closed_sc = &closed_json["result"]["structuredContent"];
    assert_eq!(closed_sc["connections"].as_array().unwrap().len(), 0);
    let closed_items = closed_sc["closed_connections"].as_array().unwrap();
    assert_eq!(closed_items.len(), 1);
    assert_eq!(closed_items[0]["id"], "closed-1");
    assert_eq!(closed_items[0]["host"], "failed.github.com");
    assert_eq!(closed_items[0]["closed"], true);

    handle.shutdown();
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn http_enforces_read_only_mode_on_v2_write_tools_and_soft_confirmation_skips_write_toast() {
    let dir = temp_data_dir("mcp-v2-http-guards");
    let store = FileMcpStore::open(&dir).unwrap();
    let backend = Arc::new(MockBackend::new());
    let activities = Arc::new(Mutex::new(Vec::<McpAuditEntry>::new()));
    let activities_cb = activities.clone();
    let mut handle = McpServerHandle::new_for_test(
        store,
        Arc::new(|_, _| Err("unused".into())),
        backend,
        Some(Arc::new(move |entry| {
            activities_cb.lock().unwrap().push(entry);
        })),
        None,
        None,
    );
    handle
        .update_settings(McpSettings {
            enabled: true,
            port: 31415,
            access_mode: McpAccessMode::ReadOnly,
            static_token_enabled: true,
        })
        .unwrap();
    handle.stop_server();
    let port = handle.start_on_port(0).unwrap();
    let token = handle.snapshot().static_token.unwrap();
    let client = http_client();

    // In ReadOnly mode, all 8 new write tools MUST be rejected at HTTP boundary with 403.
    for (id, name, args) in [
        (
            1,
            "verge_create_local_profile",
            json!({ "name": "Test", "yaml": "mode: rule\n" }),
        ),
        (
            2,
            "verge_update_profile_yaml",
            json!({ "profile_id": "local_dev", "yaml": "mode: rule\n" }),
        ),
        (
            3,
            "verge_set_profile_script",
            json!({ "profile_id": "sub_main", "script": "function main(c){return c;}", "enabled": true }),
        ),
        (
            4,
            "verge_set_global_script",
            json!({ "script": "function main(c){return c;}", "enabled": true }),
        ),
        (
            5,
            "verge_update_profile_meta",
            json!({ "profile_id": "sub_main", "name": "X" }),
        ),
        (
            6,
            "verge_delete_profile",
            json!({ "profile_id": "local_dev" }),
        ),
        (
            7,
            "verge_update_network_settings",
            json!({ "log_level": "debug" }),
        ),
        (8, "verge_revert_last_change", json!({})),
        (
            9,
            "verge_update_system_proxy",
            json!({ "add_bypass": ["a.local"] }),
        ),
        (
            10,
            "verge_update_automation",
            json!({ "observe_enabled": true }),
        ),
        (11, "verge_revert_failover", json!({ "event_id": "ev-1" })),
        (
            12,
            "verge_update_tailscale_settings",
            json!({ "hostname": "verge-ro" }),
        ),
        (13, "verge_update_app_settings", json!({ "theme": "dark" })),
        (14, "verge_update_geodata", json!({ "kind": "geoip" })),
        (
            15,
            "verge_compose_profile",
            json!({
                "name": "RO Blocked",
                "recipe": {
                    "version": 1,
                    "verge-nodes": [{ "node-id": "a1b2c3d4" }],
                    "verge-groups": [],
                    "verge-routing": { "rules": [], "fallback": "Proxy" }
                }
            }),
        ),
        (
            16,
            "verge_pipeline_set_enabled",
            json!({ "scope": "global", "enabled": false }),
        ),
        (
            17,
            "verge_set_script_enabled",
            json!({ "scope": "global", "enabled": false }),
        ),
        (
            18,
            "verge_save_script_draft",
            json!({ "scope": "global", "script": "function main(c){return c;}" }),
        ),
        (
            19,
            "verge_publish_script_draft",
            json!({ "scope": "global", "expected_revision": "rev1" }),
        ),
        (
            20,
            "verge_regenerate_composed_profile",
            json!({ "profile_id": "composed_mock" }),
        ),
        (
            21,
            "verge_ruleset_upsert",
            json!({
                "id": "ro_rs",
                "name": "RO RS",
                "source": "inline",
                "behavior": "domain",
                "format": "yaml",
                "payload": ["+.example.com"]
            }),
        ),
        (
            22,
            "verge_ruleset_delete",
            json!({ "id": "ro_rs", "confirmed": true }),
        ),
        (
            23,
            "verge_node_delay_test",
            json!({ "node_refs": ["manual:a1b2c3d4"] }),
        ),
        (
            24,
            "verge_node_compare_routes",
            json!({ "node_id": "a1b2c3d4", "relays": ["e5f6a7b8"] }),
        ),
        (
            25,
            "verge_update_network_test_config",
            json!({ "ip_provider_active": "cloudflare" }),
        ),
    ] {
        let resp = post_mcp(
            &client,
            port,
            &token,
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": name, "arguments": args }
            }),
        );
        assert_eq!(
            resp.status(),
            403,
            "ReadOnly mode must block write tool {name}"
        );
    }

    // In ReadOnly mode, verge_compose_profile(dry_run: true) is allowed and audited as read-only.
    let dry_compose_resp = post_mcp(
        &client,
        port,
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 16,
            "method": "tools/call",
            "params": {
                "name": "verge_compose_profile",
                "arguments": {
                    "name": "RO Dry Preview",
                    "dry_run": true,
                    "recipe": {
                        "version": 1,
                        "verge-nodes": [{ "node-id": "a1b2c3d4" }],
                        "verge-groups": [],
                        "verge-routing": { "rules": [], "fallback": "Proxy" }
                    }
                }
            }
        }),
    );
    assert_eq!(dry_compose_resp.status(), 200);
    let dry_compose_body = resp_json(dry_compose_resp);
    assert_eq!(dry_compose_body["result"]["isError"], false);
    let last_dry_audit = activities.lock().unwrap().last().cloned().unwrap();
    assert_eq!(last_dry_audit.target, "verge_compose_profile");
    assert!(!last_dry_audit.write_action);

    // In ReadOnly mode, verge_regenerate_composed_profile(dry_run: true) is also allowed and audited as read-only.
    let dry_regen_resp = post_mcp(
        &client,
        port,
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 21,
            "method": "tools/call",
            "params": {
                "name": "verge_regenerate_composed_profile",
                "arguments": {
                    "profile_id": "composed_mock",
                    "dry_run": true
                }
            }
        }),
    );
    assert_eq!(dry_regen_resp.status(), 200);
    let dry_regen_body = resp_json(dry_regen_resp);
    assert_eq!(dry_regen_body["result"]["isError"], false);
    let last_regen_audit = activities.lock().unwrap().last().cloned().unwrap();
    assert_eq!(last_regen_audit.target, "verge_regenerate_composed_profile");
    assert!(!last_regen_audit.write_action);

    // Switch to ReadWrite and verify soft-confirmation preview does NOT mark write_action=true.
    handle
        .state
        .update_settings(McpSettings {
            enabled: true,
            port,
            access_mode: McpAccessMode::ReadWrite,
            static_token_enabled: true,
        })
        .unwrap();
    activities.lock().unwrap().clear();
    let preview_resp = post_mcp(
        &client,
        port,
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": { "name": "verge_delete_profile", "arguments": { "profile_id": "local_dev" } }
        }),
    );
    assert_eq!(preview_resp.status(), 200);
    let preview_json = resp_json(preview_resp);
    assert_eq!(
        preview_json["result"]["structuredContent"]["needs_confirmation"],
        true
    );
    {
        let recorded = activities.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert!(
            !recorded[0].write_action,
            "soft-confirmation preview must not trigger write toast"
        );
    }

    // Soft-confirmation previews on system proxy, tailscale, and geodata also skip write toast.
    activities.lock().unwrap().clear();
    for (id, name, args) in [
        (
            100,
            "verge_update_system_proxy",
            json!({ "pac_mode": true }),
        ),
        (
            101,
            "verge_update_tailscale_settings",
            json!({ "exit_node": "100.64.1.1" }),
        ),
        (102, "verge_update_geodata", json!({ "kind": "geosite" })),
    ] {
        let resp = post_mcp(
            &client,
            port,
            &token,
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": name, "arguments": args }
            }),
        );
        assert_eq!(resp.status(), 200);
        let body = resp_json(resp);
        assert_eq!(
            body["result"]["structuredContent"]["needs_confirmation"],
            true
        );
    }
    {
        let recorded = activities.lock().unwrap();
        assert_eq!(recorded.len(), 3);
        assert!(recorded.iter().all(|entry| !entry.write_action));
    }

    // Unknown/forbidden fields on verge_update_app_settings MUST be rejected at schema boundary.
    for (id, forbidden_args) in [
        (110, json!({ "launch_at_login": true })),
        (111, json!({ "external_controller": { "enabled": true } })),
        (112, json!({ "mcp": { "enabled": false } })),
    ] {
        let resp = post_mcp(
            &client,
            port,
            &token,
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": "verge_update_app_settings", "arguments": forbidden_args }
            }),
        );
        assert_eq!(resp.status(), 200);
        let body = resp_json(resp);
        assert_eq!(
            body["result"]["isError"], true,
            "forbidden app settings field must be rejected: {body}"
        );
    }

    handle.shutdown();
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn oauth_2_1_full_flow_pkce_csrf_scopes_refresh_revocation_and_origin_guards() {
    let dir = temp_data_dir("oauth-e2e");
    let store = FileMcpStore::open(&dir).unwrap();
    let backend = Arc::new(MockBackend::new());
    let pending_events = Arc::new(Mutex::new(
        Vec::<crate::domain::PendingMcpAuthRequest>::new(),
    ));
    let pending_events_cb = pending_events.clone();
    let mut handle = McpServerHandle::new_for_test(
        store,
        Arc::new(|cid, redirect_uri| {
            if cid == "https://client.example.com/oauth/metadata.json"
                && redirect_uri.starts_with("http://127.0.0.1:")
            {
                Ok(CimdClientMetadata {
                    client_id: cid.to_owned(),
                    client_name: "CIMD Example Client".into(),
                    redirect_uris: vec!["http://127.0.0.1:9999/cb".into()],
                })
            } else {
                Err("unknown CIMD client".into())
            }
        }),
        backend,
        None,
        Some(Arc::new(move |req| {
            pending_events_cb.lock().unwrap().push(req);
        })),
        None,
    );
    let port = handle.start_on_port(0).unwrap();
    handle
        .shared_state()
        .update_settings(McpSettings {
            enabled: true,
            port,
            access_mode: McpAccessMode::ReadWrite,
            static_token_enabled: true,
        })
        .unwrap();

    let client = http_client();
    let base = format!("http://127.0.0.1:{port}");

    // 1. Discovery endpoints (RFC 9728 + RFC 8414)
    for path in [
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-protected-resource/mcp",
    ] {
        let resp = client.get(format!("{base}{path}")).send().unwrap();
        assert_eq!(resp.status(), 200);
        let meta = resp_json(resp);
        assert_eq!(meta["resource"], format!("{base}/mcp"));
        assert_eq!(meta["authorization_servers"], json!([base]));
        assert_eq!(
            meta["scopes_supported"],
            json!(["verge:read", "verge:write"])
        );
    }
    let as_meta = resp_json(
        client
            .get(format!("{base}/.well-known/oauth-authorization-server"))
            .send()
            .unwrap(),
    );
    assert_eq!(as_meta["issuer"], base);
    assert_eq!(as_meta["code_challenge_methods_supported"], json!(["S256"]));
    assert_eq!(as_meta["client_id_metadata_document_supported"], true);

    // 2. DNS Rebinding protection: illegal Origin & Host -> 403 Forbidden
    let bad_origin = client
        .get(format!("{base}/.well-known/oauth-protected-resource"))
        .header("Origin", "https://evil.example")
        .send()
        .unwrap();
    assert_eq!(bad_origin.status(), 403);

    let bad_host = client
        .get(format!("{base}/.well-known/oauth-protected-resource"))
        .header("Host", "evil.example:31415")
        .send()
        .unwrap();
    assert_eq!(bad_host.status(), 403);

    // 3. Unauthenticated /mcp -> 401 with WWW-Authenticate resource_metadata
    let unauth = client
        .post(format!("{base}/mcp"))
        .header("Accept", "application/json, text/event-stream")
        .header("Content-Type", "application/json")
        .body(
            serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
                .unwrap(),
        )
        .send()
        .unwrap();
    assert_eq!(unauth.status(), 401);
    let www_auth = unauth
        .headers()
        .get("www-authenticate")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(www_auth.contains(&format!(
        r#"resource_metadata="{base}/.well-known/oauth-protected-resource""#
    )));

    // 4. DCR: reject public http(s) and javascript/data redirect URIs
    for bad_uri in [
        "https://evil.example/callback",
        "http://evil.example/callback",
        "javascript:alert(1)",
        "data:text/html,hi",
    ] {
        let reg_err = post_json(
            &client,
            format!("{base}/oauth/register"),
            json!({
                "client_name": "Bad Client",
                "redirect_uris": [bad_uri]
            }),
        );
        assert_eq!(reg_err.status(), 400, "must reject redirect_uri {bad_uri}");
    }

    // DCR: accept loopback and custom app schemes
    let reg_ok = post_json(
        &client,
        format!("{base}/oauth/register"),
        json!({
            "client_name": "Cursor Local",
            "redirect_uris": ["http://127.0.0.1:41234/callback", "cursor://oauth/callback"]
        }),
    );
    assert_eq!(reg_ok.status(), 201);
    let reg_json = resp_json(reg_ok);
    let client_id = reg_json["client_id"].as_str().unwrap().to_owned();

    // 5. Authorize rejects plain PKCE
    let verifier = "a_very_secure_pkce_code_verifier_with_at_least_43_chars_12345";
    let challenge = pkce_s256_challenge(verifier);
    let plain_pkce = get_query(
        &client,
        format!("{base}/oauth/authorize"),
        &[
            ("response_type", "code"),
            ("client_id", client_id.as_str()),
            ("redirect_uri", "http://127.0.0.1:49999/callback"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "plain"),
            ("state", "st-plain"),
        ],
    );
    assert_eq!(plain_pkce.status(), 302);
    assert!(
        plain_pkce
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap()
            .contains("error=invalid_request")
    );

    // 5b. CORS preflight OPTIONS works on /mcp without Bearer auth for trusted loopback Origin,
    // and rejects untrusted Origin with 403.
    let preflight_ok = client
        .request(reqwest::Method::OPTIONS, format!("{base}/mcp"))
        .header("Origin", "http://localhost:6274")
        .header("Access-Control-Request-Method", "POST")
        .header(
            "Access-Control-Request-Headers",
            "authorization, content-type",
        )
        .send()
        .unwrap();
    assert_eq!(preflight_ok.status(), 204);
    assert_eq!(
        preflight_ok
            .headers()
            .get("access-control-allow-origin")
            .unwrap()
            .to_str()
            .unwrap(),
        "http://localhost:6274"
    );
    assert!(
        preflight_ok
            .headers()
            .get("access-control-expose-headers")
            .unwrap()
            .to_str()
            .unwrap()
            .contains("WWW-Authenticate")
    );
    let preflight_bad = client
        .request(reqwest::Method::OPTIONS, format!("{base}/mcp"))
        .header("Origin", "https://evil.example")
        .send()
        .unwrap();
    assert_eq!(preflight_bad.status(), 403);

    // Unauthenticated POST /mcp from trusted loopback origin also exposes CORS + WWW-Authenticate.
    let cors_unauth = client
        .post(format!("{base}/mcp"))
        .header("Origin", "http://localhost:6274")
        .send()
        .unwrap();
    assert_eq!(cors_unauth.status(), 401);
    assert_eq!(
        cors_unauth
            .headers()
            .get("access-control-allow-origin")
            .unwrap()
            .to_str()
            .unwrap(),
        "http://localhost:6274"
    );

    // 6. Authorize GET creates a pending GUI approval request (RFC 8252 dynamic loopback port);
    // HTTP POST /oauth/authorize is completely removed (405) so no loopback process can self-approve!
    let resource_uri = format!("{base}/mcp");
    let consent_resp = get_query(
        &client,
        format!("{base}/oauth/authorize"),
        &[
            ("response_type", "code"),
            ("client_id", client_id.as_str()),
            ("redirect_uri", "http://127.0.0.1:49999/callback"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("scope", "verge:read verge:write"),
            ("resource", resource_uri.as_str()),
            ("state", "st-1"),
        ],
    );
    assert_eq!(consent_resp.status(), 200);
    let consent_html = consent_resp.text().unwrap();
    assert!(consent_html.contains("Cursor Local"));
    assert!(!consent_html.contains("csrf_token"));
    let status_url = extract_status_url(&consent_html);
    let req_id = extract_query_param(&status_url, "id");
    let poll_token = extract_query_param(&status_url, "poll_token");
    assert_eq!(handle.snapshot().pending_auth_requests.len(), 1);
    assert_eq!(pending_events.lock().unwrap().len(), 1);

    // Any HTTP POST to /oauth/authorize MUST fail with 405 Method Not Allowed.
    let self_approve_post = post_form(
        &client,
        format!("{base}/oauth/authorize"),
        &[
            ("request_id", req_id.as_str()),
            ("decision", "approve"),
            ("scope_choice", "read_write"),
        ],
    );
    assert_eq!(self_approve_post.status(), 405);

    // Status polling with wrong poll_token -> 403; with right poll_token -> pending.
    let bad_poll = get_query(
        &client,
        format!("{base}/oauth/authorize/status"),
        &[("id", req_id.as_str()), ("poll_token", "wrong_token")],
    );
    assert_eq!(bad_poll.status(), 403);
    let pending_status = resp_json(client.get(format!("{base}{status_url}")).send().unwrap());
    assert_eq!(pending_status["status"], "pending");

    // Trusted Verge GUI approval with read_only scope
    let after_resolve = handle.resolve_auth_request(&req_id, true, false).unwrap();
    assert!(after_resolve.pending_auth_requests.is_empty());
    // Re-resolving the same request fails
    assert!(handle.resolve_auth_request(&req_id, true, false).is_err());

    let approved_status = resp_json(client.get(format!("{base}{status_url}")).send().unwrap());
    assert_eq!(approved_status["status"], "approved");
    let loc = Url::parse(approved_status["redirect_url"].as_str().unwrap()).unwrap();
    let ro_params: std::collections::HashMap<_, _> = loc.query_pairs().into_owned().collect();
    assert_eq!(ro_params.get("state").map(String::as_str), Some("st-1"));
    assert_eq!(
        ro_params.get("iss").map(String::as_str),
        Some(base.as_str())
    );
    let ro_code = ro_params.get("code").unwrap().clone();
    let _ = poll_token;

    // Verbatim redirect_uri check on /oauth/token (different loopback port MUST be rejected!)
    let wrong_port_exchange = post_form(
        &client,
        format!("{base}/oauth/token"),
        &[
            ("grant_type", "authorization_code"),
            ("code", ro_code.as_str()),
            ("code_verifier", verifier),
            ("client_id", client_id.as_str()),
            ("redirect_uri", "http://127.0.0.1:41234/callback"),
        ],
    );
    assert_eq!(wrong_port_exchange.status(), 400);

    // Replaying consumed code with exact redirect_uri & right verifier ALSO fails
    let replay_code = post_form(
        &client,
        format!("{base}/oauth/token"),
        &[
            ("grant_type", "authorization_code"),
            ("code", ro_code.as_str()),
            ("code_verifier", verifier),
            ("client_id", client_id.as_str()),
            ("redirect_uri", "http://127.0.0.1:49999/callback"),
        ],
    );
    assert_eq!(replay_code.status(), 400);

    // Denial flow via GUI
    let deny_html = get_query(
        &client,
        format!("{base}/oauth/authorize"),
        &[
            ("response_type", "code"),
            ("client_id", client_id.as_str()),
            ("redirect_uri", "http://127.0.0.1:49999/callback"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("scope", "verge:read"),
            ("state", "st-deny"),
        ],
    )
    .text()
    .unwrap();
    let deny_status_url = extract_status_url(&deny_html);
    let deny_req_id = extract_query_param(&deny_status_url, "id");
    handle
        .resolve_auth_request(&deny_req_id, false, false)
        .unwrap();
    let denied_status = resp_json(
        client
            .get(format!("{base}{deny_status_url}"))
            .send()
            .unwrap(),
    );
    assert_eq!(denied_status["status"], "denied");
    assert!(
        denied_status["redirect_url"]
            .as_str()
            .unwrap()
            .contains("error=access_denied")
    );

    // Wrong PKCE verifier fails AND consumes one-time code (anti-replay)
    let bad_pkce_html = get_query(
        &client,
        format!("{base}/oauth/authorize"),
        &[
            ("response_type", "code"),
            ("client_id", client_id.as_str()),
            ("redirect_uri", "http://127.0.0.1:49999/callback"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("scope", "verge:read"),
        ],
    )
    .text()
    .unwrap();
    let bad_pkce_status_url = extract_status_url(&bad_pkce_html);
    let bad_pkce_req_id = extract_query_param(&bad_pkce_status_url, "id");
    handle
        .resolve_auth_request(&bad_pkce_req_id, true, false)
        .unwrap();
    let bad_pkce_status = resp_json(
        client
            .get(format!("{base}{bad_pkce_status_url}"))
            .send()
            .unwrap(),
    );
    let bad_pkce_code = Url::parse(bad_pkce_status["redirect_url"].as_str().unwrap())
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .into_owned();
    let bad_pkce = post_form(
        &client,
        format!("{base}/oauth/token"),
        &[
            ("grant_type", "authorization_code"),
            ("code", bad_pkce_code.as_str()),
            (
                "code_verifier",
                "wrong_verifier_of_sufficient_length_123456789012345",
            ),
            ("client_id", client_id.as_str()),
            ("redirect_uri", "http://127.0.0.1:49999/callback"),
        ],
    );
    assert_eq!(bad_pkce.status(), 400);

    // Issue fresh read_only code and exchange successfully
    let ro_html = get_query(
        &client,
        format!("{base}/oauth/authorize"),
        &[
            ("response_type", "code"),
            ("client_id", client_id.as_str()),
            ("redirect_uri", "http://127.0.0.1:49999/callback"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("scope", "verge:read"),
            ("resource", resource_uri.as_str()),
        ],
    )
    .text()
    .unwrap();
    let ro_status_url2 = extract_status_url(&ro_html);
    let ro_req_id2 = extract_query_param(&ro_status_url2, "id");
    handle
        .resolve_auth_request(&ro_req_id2, true, false)
        .unwrap();
    let ro_approved2 = resp_json(
        client
            .get(format!("{base}{ro_status_url2}"))
            .send()
            .unwrap(),
    );
    let ro_loc2 = Url::parse(ro_approved2["redirect_url"].as_str().unwrap()).unwrap();
    let ro_code2 = ro_loc2
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .into_owned();
    let ro_tokens = resp_json(post_form(
        &client,
        format!("{base}/oauth/token"),
        &[
            ("grant_type", "authorization_code"),
            ("code", ro_code2.as_str()),
            ("code_verifier", verifier),
            ("client_id", client_id.as_str()),
            ("redirect_uri", "http://127.0.0.1:49999/callback"),
            ("resource", resource_uri.as_str()),
        ],
    ));
    let ro_access = ro_tokens["access_token"].as_str().unwrap().to_owned();
    let ro_refresh = ro_tokens["refresh_token"].as_str().unwrap().to_owned();

    // Verify persisted state.json never stores plaintext OAuth tokens and has 0600 mode on Unix
    let state_path = crate::config::DataPaths::new(&dir).mcp_state_file();
    let disk_state = fs::read_to_string(&state_path).unwrap();
    assert!(!disk_state.contains(&ro_access));
    assert!(!disk_state.contains(&ro_refresh));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&state_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    // Read-only OAuth token can call verge_status (200), but calling write tool -> 403 insufficient_scope
    let ro_read = post_mcp(
        &client,
        port,
        &ro_access,
        json!({
            "jsonrpc": "2.0",
            "id": 100,
            "method": "tools/call",
            "params": { "name": "verge_status", "arguments": {} }
        }),
    );
    assert_eq!(ro_read.status(), 200);

    let ro_write = post_mcp(
        &client,
        port,
        &ro_access,
        json!({
            "jsonrpc": "2.0",
            "id": 101,
            "method": "tools/call",
            "params": { "name": "verge_set_mode", "arguments": { "mode": "direct" } }
        }),
    );
    assert_eq!(ro_write.status(), 403);
    let scope_hdr = ro_write
        .headers()
        .get("www-authenticate")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(scope_hdr.contains(r#"error="insufficient_scope""#));
    assert!(scope_hdr.contains(r#"scope="verge:write""#));

    // 7. CIMD client flow with read_write scope
    let cimd_id = "https://client.example.com/oauth/metadata.json";
    let cimd_html = get_query(
        &client,
        format!("{base}/oauth/authorize"),
        &[
            ("response_type", "code"),
            ("client_id", cimd_id),
            ("redirect_uri", "http://127.0.0.1:45555/cb"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("scope", "verge:read verge:write"),
        ],
    )
    .text()
    .unwrap();
    assert!(cimd_html.contains("CIMD Example Client"));
    let cimd_status_url = extract_status_url(&cimd_html);
    let cimd_req_id = extract_query_param(&cimd_status_url, "id");
    handle
        .resolve_auth_request(&cimd_req_id, true, true)
        .unwrap();
    let cimd_approved = resp_json(
        client
            .get(format!("{base}{cimd_status_url}"))
            .send()
            .unwrap(),
    );
    let cimd_code = Url::parse(cimd_approved["redirect_url"].as_str().unwrap())
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .into_owned();
    let rw_tokens = resp_json(post_form(
        &client,
        format!("{base}/oauth/token"),
        &[
            ("grant_type", "authorization_code"),
            ("code", cimd_code.as_str()),
            ("code_verifier", verifier),
            ("client_id", cimd_id),
            ("redirect_uri", "http://127.0.0.1:45555/cb"),
        ],
    ));
    let rw_access = rw_tokens["access_token"].as_str().unwrap().to_owned();
    let rw_refresh = rw_tokens["refresh_token"].as_str().unwrap().to_owned();

    // Write tool succeeds while global mode is ReadWrite
    let rw_ok = post_mcp(
        &client,
        port,
        &rw_access,
        json!({
            "jsonrpc": "2.0",
            "id": 200,
            "method": "tools/call",
            "params": { "name": "verge_set_mode", "arguments": { "mode": "direct" } }
        }),
    );
    assert_eq!(rw_ok.status(), 200);

    // Switching global access_mode back to ReadOnly IMMEDIATELY blocks verge:write token
    handle
        .shared_state()
        .update_settings(McpSettings {
            enabled: true,
            port,
            access_mode: McpAccessMode::ReadOnly,
            static_token_enabled: true,
        })
        .unwrap();
    let rw_blocked = post_mcp(
        &client,
        port,
        &rw_access,
        json!({
            "jsonrpc": "2.0",
            "id": 201,
            "method": "tools/call",
            "params": { "name": "verge_set_mode", "arguments": { "mode": "rule" } }
        }),
    );
    assert_eq!(rw_blocked.status(), 403);

    // Refresh token rotates; replaying the consumed refresh token immediately revokes ALL active
    // access + refresh tokens for that grant!
    let refreshed = resp_json(post_form(
        &client,
        format!("{base}/oauth/token"),
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", rw_refresh.as_str()),
            ("client_id", cimd_id),
        ],
    ));
    let rw_access2 = refreshed["access_token"].as_str().unwrap().to_owned();
    let rw_refresh2 = refreshed["refresh_token"].as_str().unwrap().to_owned();
    assert_ne!(rw_access, rw_access2);
    // Before replay, rw_access2 works on read tools
    assert_eq!(
        post_mcp(
            &client,
            port,
            &rw_access2,
            json!({ "jsonrpc": "2.0", "id": 2010, "method": "tools/list" }),
        )
        .status(),
        200
    );
    // Replay old rw_refresh -> 400 invalid_grant AND revokes rw_access2 + rw_refresh2!
    let old_refresh_err = post_form(
        &client,
        format!("{base}/oauth/token"),
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", rw_refresh.as_str()),
            ("client_id", cimd_id),
        ],
    );
    assert_eq!(old_refresh_err.status(), 400);
    assert_eq!(
        post_mcp(
            &client,
            port,
            &rw_access2,
            json!({ "jsonrpc": "2.0", "id": 2011, "method": "tools/list" }),
        )
        .status(),
        401,
        "replay of consumed refresh token must immediately revoke rotated access token"
    );
    let rotated_refresh_revoked = post_form(
        &client,
        format!("{base}/oauth/token"),
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", rw_refresh2.as_str()),
            ("client_id", cimd_id),
        ],
    );
    assert_eq!(
        rotated_refresh_revoked.status(),
        400,
        "replay of consumed refresh token must immediately revoke rotated refresh token"
    );

    // Re-authorize same client_id with ReadWrite then downgrade to ReadOnly:
    // old ReadWrite access + refresh tokens MUST be invalidated immediately!
    handle
        .shared_state()
        .update_settings(McpSettings {
            enabled: true,
            port,
            access_mode: McpAccessMode::ReadWrite,
            static_token_enabled: true,
        })
        .unwrap();
    let reauth_rw_html = get_query(
        &client,
        format!("{base}/oauth/authorize"),
        &[
            ("response_type", "code"),
            ("client_id", cimd_id),
            ("redirect_uri", "http://127.0.0.1:45555/cb"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("scope", "verge:read verge:write"),
        ],
    )
    .text()
    .unwrap();
    let reauth_rw_url = extract_status_url(&reauth_rw_html);
    let reauth_rw_id = extract_query_param(&reauth_rw_url, "id");
    handle
        .resolve_auth_request(&reauth_rw_id, true, true)
        .unwrap();
    let reauth_rw_code = Url::parse(
        resp_json(client.get(format!("{base}{reauth_rw_url}")).send().unwrap())["redirect_url"]
            .as_str()
            .unwrap(),
    )
    .unwrap()
    .query_pairs()
    .find(|(k, _)| k == "code")
    .unwrap()
    .1
    .into_owned();
    let reauth_rw_tokens = resp_json(post_form(
        &client,
        format!("{base}/oauth/token"),
        &[
            ("grant_type", "authorization_code"),
            ("code", reauth_rw_code.as_str()),
            ("code_verifier", verifier),
            ("client_id", cimd_id),
            ("redirect_uri", "http://127.0.0.1:45555/cb"),
        ],
    ));
    let old_write_at = reauth_rw_tokens["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let old_write_rt = reauth_rw_tokens["refresh_token"]
        .as_str()
        .unwrap()
        .to_owned();

    // Downgrade same client_id to ReadOnly
    let reauth_ro_html = get_query(
        &client,
        format!("{base}/oauth/authorize"),
        &[
            ("response_type", "code"),
            ("client_id", cimd_id),
            ("redirect_uri", "http://127.0.0.1:45555/cb"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("scope", "verge:read"),
        ],
    )
    .text()
    .unwrap();
    let reauth_ro_url = extract_status_url(&reauth_ro_html);
    let reauth_ro_id = extract_query_param(&reauth_ro_url, "id");
    handle
        .resolve_auth_request(&reauth_ro_id, true, false)
        .unwrap();
    let reauth_ro_code = Url::parse(
        resp_json(client.get(format!("{base}{reauth_ro_url}")).send().unwrap())["redirect_url"]
            .as_str()
            .unwrap(),
    )
    .unwrap()
    .query_pairs()
    .find(|(k, _)| k == "code")
    .unwrap()
    .1
    .into_owned();
    let reauth_ro_tokens = resp_json(post_form(
        &client,
        format!("{base}/oauth/token"),
        &[
            ("grant_type", "authorization_code"),
            ("code", reauth_ro_code.as_str()),
            ("code_verifier", verifier),
            ("client_id", cimd_id),
            ("redirect_uri", "http://127.0.0.1:45555/cb"),
        ],
    ));
    let new_ro_at = reauth_ro_tokens["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        post_mcp(
            &client,
            port,
            &old_write_at,
            json!({ "jsonrpc": "2.0", "id": 2012, "method": "tools/list" }),
        )
        .status(),
        401,
        "downgraded re-authorization must invalidate old write access token"
    );
    assert_eq!(
        post_form(
            &client,
            format!("{base}/oauth/token"),
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", old_write_rt.as_str()),
                ("client_id", cimd_id),
            ],
        )
        .status(),
        400,
        "downgraded re-authorization must invalidate old write refresh token"
    );

    // RFC 7009 /oauth/revoke immediately invalidates active token -> 401
    let revoke_resp = post_form(
        &client,
        format!("{base}/oauth/revoke"),
        &[("token", new_ro_at.as_str())],
    );
    assert_eq!(revoke_resp.status(), 200);
    let after_revoke = post_mcp(
        &client,
        port,
        &new_ro_at,
        json!({ "jsonrpc": "2.0", "id": 202, "method": "tools/list" }),
    );
    assert_eq!(after_revoke.status(), 401);

    // Port migration audience check (RFC 8707): moving server to a new port immediately invalidates
    // tokens bound to the old port's resource URI, and refresh without resource MUST fail!
    let port2 = handle.start_on_port(0).unwrap();
    assert_ne!(port2, port);
    handle
        .shared_state()
        .update_settings(McpSettings {
            enabled: true,
            port: port2,
            access_mode: McpAccessMode::ReadWrite,
            static_token_enabled: true,
        })
        .unwrap();
    let base2 = format!("http://127.0.0.1:{port2}");
    assert_eq!(
        post_mcp(
            &client,
            port2,
            &ro_access,
            json!({ "jsonrpc": "2.0", "id": 2020, "method": "tools/list" }),
        )
        .status(),
        401,
        "access token bound to old port resource must be rejected on new port"
    );
    assert_eq!(
        post_form(
            &client,
            format!("{base2}/oauth/token"),
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", ro_refresh.as_str()),
                ("client_id", client_id.as_str()),
            ],
        )
        .status(),
        400,
        "refresh token bound to old port resource must be rejected on new port even when resource param is omitted"
    );
    let port = port2;
    let base = base2;

    // RevokeMcpClient immediately invalidates client's access + refresh tokens -> 401 / 400
    handle.revoke_client(&client_id).unwrap();
    let revoked_call = post_mcp(
        &client,
        port,
        &ro_access,
        json!({ "jsonrpc": "2.0", "id": 203, "method": "tools/list" }),
    );
    assert_eq!(revoked_call.status(), 401);
    let revoked_refresh = post_form(
        &client,
        format!("{base}/oauth/token"),
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", ro_refresh.as_str()),
            ("client_id", client_id.as_str()),
        ],
    );
    assert_eq!(revoked_refresh.status(), 400);

    // Static token toggle & rotation
    let static_tok1 = handle
        .shared_state()
        .ensure_static_token()
        .unwrap()
        .unwrap();
    assert!(handle.shared_state().static_token().as_ref() == Some(&static_tok1));
    assert_eq!(
        post_mcp(
            &client,
            port,
            &static_tok1,
            json!({ "jsonrpc": "2.0", "id": 300, "method": "tools/list" }),
        )
        .status(),
        200
    );
    handle
        .shared_state()
        .update_settings(McpSettings {
            enabled: true,
            port,
            access_mode: McpAccessMode::ReadOnly,
            static_token_enabled: false,
        })
        .unwrap();
    assert!(handle.shared_state().static_token().is_none());
    assert_eq!(
        post_mcp(
            &client,
            port,
            &static_tok1,
            json!({ "jsonrpc": "2.0", "id": 301, "method": "tools/list" }),
        )
        .status(),
        401
    );
    handle
        .shared_state()
        .update_settings(McpSettings {
            enabled: true,
            port,
            access_mode: McpAccessMode::ReadOnly,
            static_token_enabled: true,
        })
        .unwrap();
    let static_tok2 = handle.rotate_static_token().unwrap().static_token.unwrap();
    assert!(handle.shared_state().static_token().as_ref() == Some(&static_tok2));
    assert_eq!(
        post_mcp(
            &client,
            port,
            &static_tok1,
            json!({ "jsonrpc": "2.0", "id": 302, "method": "tools/list" }),
        )
        .status(),
        401
    );
    assert_eq!(
        post_mcp(
            &client,
            port,
            &static_tok2,
            json!({ "jsonrpc": "2.0", "id": 303, "method": "tools/list" }),
        )
        .status(),
        200
    );

    handle.shutdown();
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn cimd_and_redirect_uri_security_validators_reject_ssrf_and_unsafe_callbacks() {
    // CIMD URL SSRF checks
    assert!(validate_cimd_client_id_url("https://mcp.example.com/client.json").is_ok());
    for bad_url in [
        "http://mcp.example.com/client.json",
        "https://127.0.0.1/client.json",
        "https://[::1]/client.json",
        "https://localhost/client.json",
        "https://service.local/client.json",
        "https://10.0.0.5/client.json",
        "https://mcp.example.com/",
    ] {
        assert!(
            validate_cimd_client_id_url(bad_url).is_err(),
            "CIMD validator must reject {bad_url}"
        );
    }

    // CIMD document verification
    let valid_doc = json!({
        "client_id": "https://mcp.example.com/client.json",
        "client_name": "Example AI",
        "redirect_uris": ["http://127.0.0.1:8080/cb", "claude://oauth/cb"]
    });
    assert!(
        validate_cimd_document(
            "https://mcp.example.com/client.json",
            "http://127.0.0.1:51234/cb",
            &serde_json::to_vec(&valid_doc).unwrap()
        )
        .is_ok()
    );
    assert!(
        validate_cimd_document(
            "https://other.example.com/client.json",
            "http://127.0.0.1:51234/cb",
            &serde_json::to_vec(&valid_doc).unwrap()
        )
        .is_err()
    );
    let bad_redirect_doc = json!({
        "client_id": "https://mcp.example.com/client.json",
        "redirect_uris": ["https://attacker.example/steal"]
    });
    assert!(
        validate_cimd_document(
            "https://mcp.example.com/client.json",
            "https://attacker.example/steal",
            &serde_json::to_vec(&bad_redirect_doc).unwrap()
        )
        .is_err()
    );

    // Redirect URI checks
    assert!(validate_redirect_uri("http://127.0.0.1:8080/callback").is_ok());
    assert!(validate_redirect_uri("http://localhost:3000/cb").is_ok());
    assert!(validate_redirect_uri("http://[::1]:3000/cb").is_ok());
    assert!(validate_redirect_uri("vscode://verge.mcp/callback").is_ok());
    assert!(validate_redirect_uri("https://public.example/cb").is_err());
    assert!(validate_redirect_uri("http://public.example/cb").is_err());
    assert!(validate_redirect_uri("javascript:alert(1)").is_err());
    assert!(validate_redirect_uri("data:text/plain,abc").is_err());
}

#[test]
fn dcr_metadata_bounds_and_atomic_persistence_protect_state_consistency() {
    let dir = temp_data_dir("mcp-bounds");
    let store = FileMcpStore::open(&dir).unwrap();
    let backend = Arc::new(MockBackend::new());
    let mut handle = McpServerHandle::new_for_test(
        store,
        Arc::new(|_, _| Err("not used".into())),
        backend,
        None,
        None,
        None,
    );
    let port = handle.start_on_port(0).unwrap();
    handle
        .shared_state()
        .update_settings(McpSettings {
            enabled: true,
            port,
            access_mode: McpAccessMode::ReadWrite,
            static_token_enabled: true,
        })
        .unwrap();
    let client = http_client();
    let base = format!("http://127.0.0.1:{port}");

    // > 8 redirect_uris rejected with 400
    let nine_uris: Vec<String> = (0..9)
        .map(|idx| format!("http://127.0.0.1:{}/cb", 40000 + idx))
        .collect();
    let too_many_uris = post_json(
        &client,
        format!("{base}/oauth/register"),
        json!({ "client_name": "TooMany", "redirect_uris": nine_uris }),
    );
    assert_eq!(too_many_uris.status(), 400);

    // > 128 char client_name rejected with 400
    let long_name = "a".repeat(129);
    let too_long_name = post_json(
        &client,
        format!("{base}/oauth/register"),
        json!({ "client_name": long_name, "redirect_uris": ["http://127.0.0.1:41111/cb"] }),
    );
    assert_eq!(too_long_name.status(), 400);

    // > 8 KiB single client metadata rejected with 400
    let huge_path = "x".repeat(4500);
    let huge_client = post_json(
        &client,
        format!("{base}/oauth/register"),
        json!({
            "client_name": "HugeClient",
            "redirect_uris": [
                format!("http://127.0.0.1:41111/{huge_path}"),
                format!("http://127.0.0.1:41112/{huge_path}")
            ]
        }),
    );
    assert_eq!(huge_client.status(), 400);

    // Issue an OAuth token so we can test /oauth/revoke error propagation when disk write fails
    let reg = resp_json(post_json(
        &client,
        format!("{base}/oauth/register"),
        json!({ "client_name": "PersistTest", "redirect_uris": ["http://127.0.0.1:42222/cb"] }),
    ));
    let cid = reg["client_id"].as_str().unwrap().to_owned();
    let (at, _rt, _) = handle
        .shared_state()
        .issue_oauth_tokens(
            cid,
            "PersistTest".into(),
            vec!["verge:read".into()],
            Some(format!("{base}/mcp")),
        )
        .unwrap();

    // Replace state.json with a directory so atomic rename fails deterministically;
    // in-memory state MUST NOT diverge and /oauth/revoke MUST return 500 instead of 200!
    {
        let state_path = crate::config::DataPaths::new(&dir).mcp_state_file();
        let backup_bytes = fs::read(&state_path).unwrap();
        fs::remove_file(&state_path).unwrap();
        fs::create_dir(&state_path).unwrap();
        let before_token = handle.snapshot().static_token;
        assert!(handle.rotate_static_token().is_err());
        assert_eq!(
            handle.snapshot().static_token,
            before_token,
            "failed disk write must not mutate in-memory static token"
        );
        let revoke_fail = post_form(
            &client,
            format!("{base}/oauth/revoke"),
            &[("token", at.as_str())],
        );
        assert_eq!(
            revoke_fail.status(),
            500,
            "/oauth/revoke must propagate storage failure instead of returning 200"
        );
        fs::remove_dir(&state_path).unwrap();
        fs::write(&state_path, backup_bytes).unwrap();
        assert_eq!(
            post_mcp(
                &client,
                port,
                &at,
                json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
            )
            .status(),
            200
        );
    }

    handle.shutdown();
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn cimd_slow_resolver_does_not_hang_server_shutdown() {
    let dir = temp_data_dir("mcp-cimd-shutdown");
    let store = FileMcpStore::open(&dir).unwrap();
    let backend = Arc::new(MockBackend::new());
    let mut handle = McpServerHandle::new_for_test(
        store,
        Arc::new(|_, _| {
            std::thread::sleep(std::time::Duration::from_secs(30));
            Err("slow".into())
        }),
        backend,
        None,
        None,
        None,
    );
    let port = handle.start_on_port(0).unwrap();
    let base = format!("http://127.0.0.1:{port}");
    let challenge =
        pkce_s256_challenge("a_very_secure_pkce_code_verifier_with_at_least_43_chars_99999");

    let bg = std::thread::spawn(move || {
        let client = Client::builder()
            .timeout(std::time::Duration::from_secs(2))
            .build()
            .unwrap();
        let mut url = Url::parse(&format!("{base}/oauth/authorize")).unwrap();
        {
            let mut qp = url.query_pairs_mut();
            for (k, v) in [
                ("response_type", "code"),
                ("client_id", "https://slow.example.com/client.json"),
                ("redirect_uri", "http://127.0.0.1:43333/cb"),
                ("code_challenge", challenge.as_str()),
                ("code_challenge_method", "S256"),
            ] {
                qp.append_pair(k, v);
            }
        }
        let _ = client.get(url.as_str()).send();
    });
    std::thread::sleep(std::time::Duration::from_millis(150));

    let started = std::time::Instant::now();
    handle.shutdown();
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_secs(3),
        "shutdown must complete via shutdown_timeout instead of hanging 30s on blocking DNS (took {elapsed:?})"
    );
    let _ = bg.join();
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn cimd_timeout_keeps_semaphore_permit_until_blocking_resolver_exits() {
    use std::sync::mpsc;

    let dir = temp_data_dir("mcp-cimd-permit-hold");
    let store = FileMcpStore::open(&dir).unwrap();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let state = Arc::new(McpSharedState::with_cimd_resolver(
        store,
        Arc::new(move |cid, _| {
            let _ = entered_tx.send(cid.to_owned());
            let _ = release_rx.lock().unwrap().recv();
            Err("slow dns finished".into())
        }),
        None,
        None,
        None,
    ));
    let initial_permits = state.cimd_semaphore().available_permits();
    assert_eq!(
        initial_permits,
        super::security::CIMD_MAX_CONCURRENT_FETCHES
    );

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let timed_out = runtime.block_on(super::oauth::resolve_cimd_with_timeout(
        &state,
        "https://slow-dns.example.com/client.json".into(),
        "http://127.0.0.1:43334/cb".into(),
        std::time::Duration::from_millis(80),
    ));
    assert!(timed_out.is_err(), "outer timeout must fire first");
    assert_eq!(
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap(),
        "https://slow-dns.example.com/client.json"
    );
    assert_eq!(
        state.cimd_semaphore().available_permits(),
        initial_permits - 1,
        "permit must remain held while blocking resolver thread is still running"
    );

    release_tx.send(()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while state.cimd_semaphore().available_permits() != initial_permits
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        state.cimd_semaphore().available_permits(),
        initial_permits,
        "permit must be released once the blocking resolver exits"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn refresh_replay_detected_beyond_history_cap_and_propagates_write_errors() {
    let dir = temp_data_dir("mcp-refresh-family-replay");
    let store = FileMcpStore::open(&dir).unwrap();
    let client_updates = Arc::new(Mutex::new(Vec::<Vec<crate::domain::McpClientGrant>>::new()));
    let client_updates_cb = client_updates.clone();
    let state = Arc::new(McpSharedState::new(
        store,
        None,
        None,
        Some(Arc::new(move |clients| {
            client_updates_cb.lock().unwrap().push(clients);
        })),
    ));
    let port = 31415u16;
    state.set_runtime_status(Some(port), None);
    state
        .update_settings(McpSettings {
            enabled: true,
            port,
            access_mode: McpAccessMode::ReadWrite,
            static_token_enabled: false,
        })
        .unwrap();
    let resource = Some(super::security::canonical_resource_uri(port));
    let (_at_initial, rt_initial, _) = state
        .issue_oauth_tokens(
            "vrg_cli_family".into(),
            "Family Test Client".into(),
            vec![MCP_SCOPE_READ.into(), MCP_SCOPE_WRITE.into()],
            resource.clone(),
        )
        .unwrap();

    // Rotate 70 times (> MAX_CONSUMED_REFRESH_HASHES_PER_GRANT = 64) so rt_initial is evicted from
    // the consumed hash ring buffer, yet family/generation tracking must still detect its replay.
    let mut current_rt = rt_initial.clone();
    let mut current_at = String::new();
    for _ in 0..70 {
        let (next_at, next_rt, _, _) = state
            .refresh_oauth_tokens(
                &current_rt,
                Some("vrg_cli_family"),
                resource.as_deref(),
                port,
            )
            .unwrap();
        current_at = next_at;
        current_rt = next_rt;
    }
    assert!(state.authenticate_bearer(&current_at).is_some());

    // Replay gen-1 refresh token -> must revoke entire grant and invalidate current_at & current_rt.
    let replay_err = state
        .refresh_oauth_tokens(
            &rt_initial,
            Some("vrg_cli_family"),
            resource.as_deref(),
            port,
        )
        .unwrap_err();
    assert_eq!(replay_err, "invalid_grant");
    assert!(
        state.authenticate_bearer(&current_at).is_none(),
        "replaying evicted gen-1 refresh token must revoke active successor access token"
    );
    assert_eq!(
        state
            .refresh_oauth_tokens(
                &current_rt,
                Some("vrg_cli_family"),
                resource.as_deref(),
                port
            )
            .unwrap_err(),
        "invalid_grant"
    );
    assert!(
        client_updates
            .lock()
            .unwrap()
            .last()
            .and_then(|list| list.iter().find(|g| g.client_id == "vrg_cli_family"))
            .is_some_and(|grant| grant.revoked),
        "clients callback must observe replay revocation"
    );

    // Second part: simulate disk persistence failure during replay revocation -> must propagate
    // server_error (never swallow) AND fail closed in memory so successor tokens cannot be used.
    let (at_second, rt_second, _) = state
        .issue_oauth_tokens(
            "vrg_cli_disk_fail".into(),
            "Disk Fail Client".into(),
            vec![MCP_SCOPE_READ.into()],
            resource.clone(),
        )
        .unwrap();
    let (at_successor, rt_successor, _, _) = state
        .refresh_oauth_tokens(
            &rt_second,
            Some("vrg_cli_disk_fail"),
            resource.as_deref(),
            port,
        )
        .unwrap();
    let _ = at_second;
    assert!(state.authenticate_bearer(&at_successor).is_some());

    let mcp_state = crate::config::DataPaths::new(&dir).mcp_state_file();
    let mcp_dir = mcp_state.parent().unwrap().to_path_buf();
    fs::remove_dir_all(&mcp_dir).unwrap();
    fs::write(&mcp_dir, b"block-directory-creation").unwrap();

    let err = state
        .refresh_oauth_tokens(
            &rt_second,
            Some("vrg_cli_disk_fail"),
            resource.as_deref(),
            port,
        )
        .unwrap_err();
    assert_eq!(
        err, "server_error",
        "persistence failure during replay revocation must propagate server_error"
    );
    assert!(
        state.authenticate_bearer(&at_successor).is_none(),
        "successor access token must still be invalidated in memory on persistence failure"
    );
    assert_eq!(
        state
            .refresh_oauth_tokens(
                &rt_successor,
                Some("vrg_cli_disk_fail"),
                resource.as_deref(),
                port,
            )
            .unwrap_err(),
        "invalid_grant"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn approving_reauth_immediately_invalidates_old_codes_and_tokens_and_emits_client_updates() {
    let dir = temp_data_dir("mcp-reauth-immediate-revoke");
    let store = FileMcpStore::open(&dir).unwrap();
    let backend = Arc::new(MockBackend::new());
    let client_updates = Arc::new(Mutex::new(Vec::<Vec<crate::domain::McpClientGrant>>::new()));
    let client_updates_cb = client_updates.clone();
    let mut handle = McpServerHandle::new_for_test(
        store,
        Arc::new(|_, _| Err("not used".into())),
        backend,
        None,
        None,
        Some(Arc::new(move |clients| {
            client_updates_cb.lock().unwrap().push(clients);
        })),
    );
    let port = handle.start_on_port(0).unwrap();
    handle
        .shared_state()
        .update_settings(McpSettings {
            enabled: true,
            port,
            access_mode: McpAccessMode::ReadWrite,
            static_token_enabled: false,
        })
        .unwrap();
    let client = http_client();
    let base = format!("http://127.0.0.1:{port}");
    let verifier = "a_very_secure_pkce_code_verifier_with_at_least_43_chars_77777";
    let challenge = pkce_s256_challenge(verifier);

    let dcr = resp_json(post_json(
        &client,
        format!("{base}/oauth/register"),
        json!({
            "client_name": "Realtime Client",
            "redirect_uris": ["http://127.0.0.1:46666/cb"]
        }),
    ));
    let client_id = dcr["client_id"].as_str().unwrap().to_owned();

    // 1. First ReadWrite authorization -> exchange -> verify live clients update emitted.
    let html_1 = get_query(
        &client,
        format!("{base}/oauth/authorize"),
        &[
            ("response_type", "code"),
            ("client_id", client_id.as_str()),
            ("redirect_uri", "http://127.0.0.1:46666/cb"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("scope", "verge:read verge:write"),
        ],
    )
    .text()
    .unwrap();
    let status_1 = extract_status_url(&html_1);
    let req_1 = extract_query_param(&status_1, "id");
    handle.resolve_auth_request(&req_1, true, true).unwrap();
    let code_1 = Url::parse(
        resp_json(client.get(format!("{base}{status_1}")).send().unwrap())["redirect_url"]
            .as_str()
            .unwrap(),
    )
    .unwrap()
    .query_pairs()
    .find(|(k, _)| k == "code")
    .unwrap()
    .1
    .into_owned();
    let tokens_1 = resp_json(post_form(
        &client,
        format!("{base}/oauth/token"),
        &[
            ("grant_type", "authorization_code"),
            ("code", code_1.as_str()),
            ("code_verifier", verifier),
            ("client_id", client_id.as_str()),
            ("redirect_uri", "http://127.0.0.1:46666/cb"),
        ],
    ));
    let old_write_at = tokens_1["access_token"].as_str().unwrap().to_owned();
    let old_write_rt = tokens_1["refresh_token"].as_str().unwrap().to_owned();
    assert!(
        client_updates
            .lock()
            .unwrap()
            .last()
            .and_then(|list| list.iter().find(|g| g.client_id == client_id))
            .is_some_and(|grant| grant.scopes.iter().any(|s| s == MCP_SCOPE_WRITE)),
        "initial /oauth/token exchange must emit McpClientsUpdated with granted scopes"
    );

    // 2. Approve a second ReadWrite auth code, leave it unredeemed, then approve a ReadOnly
    // downgrade BEFORE redeeming either code.
    let html_2 = get_query(
        &client,
        format!("{base}/oauth/authorize"),
        &[
            ("response_type", "code"),
            ("client_id", client_id.as_str()),
            ("redirect_uri", "http://127.0.0.1:46666/cb"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("scope", "verge:read verge:write"),
        ],
    )
    .text()
    .unwrap();
    let status_2 = extract_status_url(&html_2);
    let req_2 = extract_query_param(&status_2, "id");
    handle.resolve_auth_request(&req_2, true, true).unwrap();
    let unredeemed_write_code = Url::parse(
        resp_json(client.get(format!("{base}{status_2}")).send().unwrap())["redirect_url"]
            .as_str()
            .unwrap(),
    )
    .unwrap()
    .query_pairs()
    .find(|(k, _)| k == "code")
    .unwrap()
    .1
    .into_owned();

    let html_3 = get_query(
        &client,
        format!("{base}/oauth/authorize"),
        &[
            ("response_type", "code"),
            ("client_id", client_id.as_str()),
            ("redirect_uri", "http://127.0.0.1:46666/cb"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("scope", "verge:read"),
        ],
    )
    .text()
    .unwrap();
    let status_3 = extract_status_url(&html_3);
    let req_3 = extract_query_param(&status_3, "id");
    let snap_after_downgrade = handle.resolve_auth_request(&req_3, true, false).unwrap();
    assert!(
        snap_after_downgrade
            .clients
            .iter()
            .find(|g| g.client_id == client_id)
            .is_some_and(|grant| !grant.scopes.iter().any(|s| s == MCP_SCOPE_WRITE)),
        "snapshot must reflect read-only downgrade immediately at GUI approval"
    );

    // WITHOUT redeeming req_3's code yet: old write AT, old write RT, and unredeemed write code
    // must ALL already be dead.
    assert_eq!(
        post_mcp(
            &client,
            port,
            &old_write_at,
            json!({ "jsonrpc": "2.0", "id": 3001, "method": "tools/list" }),
        )
        .status(),
        401,
        "old write access token must be invalidated immediately upon GUI approval"
    );
    assert_eq!(
        post_form(
            &client,
            format!("{base}/oauth/token"),
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", old_write_rt.as_str()),
                ("client_id", client_id.as_str()),
            ],
        )
        .status(),
        400,
        "old write refresh token must be invalidated immediately upon GUI approval"
    );
    assert_eq!(
        post_form(
            &client,
            format!("{base}/oauth/token"),
            &[
                ("grant_type", "authorization_code"),
                ("code", unredeemed_write_code.as_str()),
                ("code_verifier", verifier),
                ("client_id", client_id.as_str()),
                ("redirect_uri", "http://127.0.0.1:46666/cb"),
            ],
        )
        .status(),
        400,
        "prior unredeemed write auth code must be invalidated immediately upon GUI approval"
    );

    // The freshly approved read-only code still redeems cleanly and emits client update.
    let ro_code = Url::parse(
        resp_json(client.get(format!("{base}{status_3}")).send().unwrap())["redirect_url"]
            .as_str()
            .unwrap(),
    )
    .unwrap()
    .query_pairs()
    .find(|(k, _)| k == "code")
    .unwrap()
    .1
    .into_owned();
    let ro_resp = post_form(
        &client,
        format!("{base}/oauth/token"),
        &[
            ("grant_type", "authorization_code"),
            ("code", ro_code.as_str()),
            ("code_verifier", verifier),
            ("client_id", client_id.as_str()),
            ("redirect_uri", "http://127.0.0.1:46666/cb"),
        ],
    );
    assert_eq!(ro_resp.status(), 200);
    let ro_json = resp_json(ro_resp);
    assert_eq!(ro_json["scope"].as_str(), Some("verge:read"));

    handle.shutdown();
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn tap_status_distinguishes_unknown_supported_and_legacy_for_same_0_1_0_version() {
    let dir = temp_data_dir("tap-status-capability");
    let store = FileMcpStore::open(&dir).unwrap();
    let backend = Arc::new(MockBackend::new());
    let mut handle = McpServerHandle::new_for_test(
        store,
        Arc::new(|_, _| Err("not used".into())),
        backend.clone(),
        None,
        None,
        None,
    );
    let port = handle.start_on_port(0).unwrap();
    handle
        .shared_state()
        .update_settings(McpSettings {
            enabled: true,
            port,
            access_mode: McpAccessMode::ReadOnly,
            static_token_enabled: true,
        })
        .unwrap();
    let token = handle
        .shared_state()
        .ensure_static_token()
        .unwrap()
        .expect("static token");
    let client = http_client();

    let call_tap_status = |id: u64| {
        let resp = post_mcp(
            &client,
            port,
            &token,
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": "tap_status", "arguments": {} }
            }),
        );
        assert_eq!(resp.status(), 200);
        resp_json(resp)
    };

    // 1. Unknown (stopped 0.1.0 binary, capability not yet observed)
    {
        let mut st = backend.inner.lock().unwrap();
        st.tap_running = false;
        st.tap_core_version = Some("0.1.0".into());
        st.tap_diagnostics_capability = crate::tap::TapDiagnosticsCapability::Unknown;
    }
    let unknown = call_tap_status(1);
    let unknown_sc = &unknown["result"]["structuredContent"];
    assert_eq!(unknown_sc["core_version"], "0.1.0");
    assert_eq!(unknown_sc["diagnostics_capability"], "unknown");
    assert!(unknown_sc.get("compatibility_hint").is_none());
    let unknown_text = unknown["result"]["content"][0]["text"].as_str().unwrap();
    assert!(!unknown_text.contains("legacy verge-tapd"));

    // 2. Supported (new 0.1.0 binary with status.diagnostics=true)
    {
        let mut st = backend.inner.lock().unwrap();
        st.tap_running = true;
        st.tap_core_version = Some("0.1.0".into());
        st.tap_diagnostics_capability = crate::tap::TapDiagnosticsCapability::Supported;
    }
    let supported = call_tap_status(2);
    let supported_sc = &supported["result"]["structuredContent"];
    assert_eq!(supported_sc["core_version"], "0.1.0");
    assert_eq!(supported_sc["diagnostics_capability"], "supported");
    assert!(supported_sc.get("compatibility_hint").is_none());
    let supported_text = supported["result"]["content"][0]["text"].as_str().unwrap();
    assert!(!supported_text.contains("legacy verge-tapd"));

    // 3. Legacy (old 0.1.0 binary with status.diagnostics=false)
    {
        let mut st = backend.inner.lock().unwrap();
        st.tap_running = true;
        st.tap_core_version = Some("0.1.0".into());
        st.tap_diagnostics_capability = crate::tap::TapDiagnosticsCapability::Legacy;
    }
    let legacy = call_tap_status(3);
    let legacy_sc = &legacy["result"]["structuredContent"];
    assert_eq!(legacy_sc["core_version"], "0.1.0");
    assert_eq!(legacy_sc["diagnostics_capability"], "legacy");
    let hint = legacy_sc["compatibility_hint"]
        .as_str()
        .expect("legacy tap_status must include compatibility_hint");
    assert!(hint.contains("diagnostics"));
    assert!(hint.contains("pagination"));
    assert!(hint.contains("waiting"));
    let legacy_text = legacy["result"]["content"][0]["text"].as_str().unwrap();
    assert!(legacy_text.contains(hint));
    assert!(legacy_text.contains("pagination"));
    assert!(legacy_text.contains("waiting"));

    handle.shutdown();
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn verge_node_upsert_tool_schema_documents_yaml_batch_and_exposes_batch_output_fields() {
    let dir = temp_data_dir("node-upsert-schema");
    let store = FileMcpStore::open(&dir).unwrap();
    let backend = Arc::new(MockBackend::new());
    let mut handle = McpServerHandle::new_for_test(
        store,
        Arc::new(|_, _| Err("not used".into())),
        backend,
        None,
        None,
        None,
    );
    let port = handle.start_on_port(0).unwrap();
    handle
        .shared_state()
        .update_settings(McpSettings {
            enabled: true,
            port,
            access_mode: McpAccessMode::ReadWrite,
            static_token_enabled: true,
        })
        .unwrap();
    let token = handle
        .shared_state()
        .ensure_static_token()
        .unwrap()
        .expect("static token");
    let client = http_client();

    let tools_resp = post_mcp(
        &client,
        port,
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/list",
            "params": {}
        }),
    );
    assert_eq!(tools_resp.status(), 200);
    let tools_json = resp_json(tools_resp);
    let tools = tools_json["result"]["tools"].as_array().unwrap();
    let upsert_tool = tools
        .iter()
        .find(|tool| tool["name"] == "verge_node_upsert")
        .expect("verge_node_upsert tool must be registered");
    let description = upsert_tool["description"].as_str().unwrap_or_default();
    assert!(description.contains("proxies:"));
    assert!(description.contains("display_name"));
    let out_props = &upsert_tool["outputSchema"]["properties"];
    assert!(out_props["node_id"].is_object());
    assert!(out_props["node_ids"].is_object());
    assert!(out_props["count"].is_object());
    assert_eq!(out_props["node"], json!(true));
    assert!(out_props["nodes"].is_object());

    let call_resp = post_mcp(
        &client,
        port,
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "verge_node_upsert",
                "arguments": {
                    "yaml": "  - name: A\n    type: socks5\n    server: 198.51.100.1\n    port: 1080\n"
                }
            }
        }),
    );
    assert_eq!(call_resp.status(), 200);
    let call_json = resp_json(call_resp);
    let sc = &call_json["result"]["structuredContent"];
    assert_eq!(sc["count"], 1);
    assert_eq!(sc["node_ids"], json!(["nd_mock0001"]));
    assert_eq!(sc["nodes"].as_array().unwrap().len(), 1);

    handle.shutdown();
    let _ = fs::remove_dir_all(dir);
}
