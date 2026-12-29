---
name: verge-mcp
description: Operate Verge's local Streamable HTTP MCP server safely to diagnose issues using App, Mihomo, and Verge Tap logs, inspect or edit Clash/Mihomo profiles, author and preview Boa JS transform scripts, manage routing rules, system proxy/PAC, Wi-Fi automation/failover, Tailscale, safe app preferences, GeoData, MitM HTTP/HTTPS capture (`tap_*`), and roll back recent AI changes.
---

# Verge MCP Operational Guide

Use this skill when working with Verge through its local MCP server. Follow the core safety rules below on every task, and read only the references relevant to the tools you will use.

## Core Rules

1. **Inspect redacted state first**
   - Start with `verge_status` and the relevant read tool (`verge_profiles`, `verge_get_profile_detail`, `verge_get_global_layers`, `verge_pipeline_get`, `verge_nodes_list`, `verge_get_system_proxy`, `verge_get_automation`, `verge_tailscale_status`, `verge_get_app_settings`, or `tap_status` / `tap_get_config`) before mutating state.
   - Use `verge_logs(source="app")` for Verge events and system proxy timings, `source="mihomo"` for routing and connection errors, or `source="tap"` for capture service failures. Omitting `source` combines App and Mihomo only.
   - Never ask the user to paste secrets unless they are creating a brand-new node. Read and preview outputs scrub recognized credential fields and patterns, but sanitized outputs and captured payloads may still contain sensitive data—handle them carefully.

2. **Pick the right configuration layer**
   - **`local` profile**: edit YAML via `verge_update_profile_yaml` (or create one via `verge_create_local_profile`). Keep `[REDACTED]` / `[REDACTED_URL]` on unchanged existing entries so Verge restores their real credentials on disk.
   - **`remote` subscription**: prefer `verge_set_profile_script` so subscription refreshes never overwrite changes. Only pass `allow_remote_overwrite: true` to `verge_update_profile_yaml` after explicit user confirmation.
   - **Independent Node Pool (`profiles/nodes.json`) & Permanent Exit-IP Telemetry (`profiles/node-telemetry.json`)**: inspect all 3 origins (`manual`, `subscription`, and live read-only `provider` nodes from Mihomo `/providers/proxies` — never with fabricated credentials, `content_fp`, or telemetry) via `verge_nodes_list` (enriched with permanent cached `telemetry`: `ipv4`, `ipv6`, `probed_at`, `chain_fingerprint`, and `revision_stale` when `node_revision != content_fp`). Import or rotate credentials on a manual node via `verge_node_upsert` (`uri`: `socks5://`/`vless://`/`ss://`, native Mihomo `yaml`, or structured `proxy`; passing `node_id` preserves the stable ID across password/session rotations, restores destination-bound `[REDACTED]` placeholders, and reloads Mihomo if referenced by the active profile). Toggle visibility on any origin via `verge_node_set_hidden` (`node_id` or `node_ref`), and delete unreferenced manual nodes via `verge_node_delete` (blocked with full reference list if referenced in any enabled or disabled pipeline; telemetry cleanup is best-effort; prefer `verge_node_set_hidden`). Run on-demand isolated exit IPv4/IPv6 + ASN/IP-type probes via `verge_node_probe_ip` (`node_ids` / `node_refs`, optional `profile_id` for manual-node chains; `sub:` nodes always use static `source.yaml` proxies, `timeout_secs` 5..=30, batch cap 24; spawns isolated ephemeral `verge-mihomo` cores with <= 8 targets/core and <= 3 concurrent nodes and at most three HTTP requests per node, rejects read-only `provider:...` refs, and persists permanent telemetry updated only by strictly newer probes, capacity cap 1,000 evicted by oldest `probed_at`).
   - **Composed profiles (`verge_compose_profile`)**: build a reproducible standalone profile from a `ComposedRecipe` (`fixed_nodes`, `dynamic_sources`, `groups`, `rule_suite`). Always preview with `dry_run: true` first. Fixed manual nodes are deep-copied from the Node Pool (deleting a manual node never mutates an already-generated `source.yaml`; missing fixed `node_id`s are reported in `missing_node_ids` with warnings and skipped, and the desktop app's regenerate action prunes missing fixed refs from the manifest), dynamic sources deep-copy filtered static nodes from `profiles/<id>/source.yaml` only (never recursive composed profiles or providers), groups never emit empty members (fallback `DIRECT`), and offline rule suites (`cn_direct_global_proxy` default, `ai_dev_proxy`, `minimal_direct_proxy`, plus `custom_rules` before the trailing `MATCH`) never emit a `dns:` key. Saving writes `profiles/<id>/source.yaml` with `previous.yaml` rotation and reloads the active core if referenced; because it creates or overwrites a full profile and recipe, it is not reverted by `verge_revert_last_change`.
   - **Structured 9-op `pipeline.yaml` v1 transforms (global or per-profile)**: supports all 9 orthogonal `kebab-case` ops (`proxy-node` with 4-way `target` union `node-id`/`proxy`/`inline`/`uri`, `chain-provider` with `dialer` + Mihomo v1.19.36 `override-expr`, `upsert-group`, `filter-group`, `prepend-rules`, `append-rules`, `remove-rules`, `raw-yaml`, and `js`). Inspect via `verge_pipeline_get` (returns `revision` + comment-stripped, credential-redacted semantic view including redacted `proxy-node` `inline`/`uri`), preview via `verge_pipeline_preview`, and mutate incrementally with `verge_pipeline_upsert_step`, `verge_pipeline_remove_step`, or `verge_pipeline_reorder` passing `expected_revision` for CAS conflict protection. Agent `raw-yaml` writes are restricted to the 12-key allowlist (`rules`, `rule-providers`, `proxy-groups`, `proxies`, `proxy-providers`, `mode`, `log-level`, `tcp-concurrent`, `unified-delay`, `find-process-mode`, `keep-alive-interval`, `keep-alive-idle` — `global-client-fingerprint` is excluded), and agents cannot mutate `op: js` steps.
   - **Quick rule pins & cross-profile overrides**: use `verge_add_rule` (`dry_run: true` first; writes reserved step `verge-pinned-routes` and never auto-enables a disabled pipeline — check `pipeline_disabled`), `verge_merge_apply`, or `verge_set_global_script`.

3. **Preview every JS script before saving**
   - Always call `verge_preview_script` (Boa 0.22 sandbox + `mihomo -t` + redacted diff) before `verge_set_profile_script` or `verge_set_global_script`. Do not save until `mihomo_valid` is `true` and all warnings are understood.

4. **Confirm high-impact actions before mutating**
   - For tools that support a `confirmed` or `allow_remote_overwrite` gate, call once without that flag to receive `needs_confirmation: true` with tool-specific impact details (such as `impact_warning`, `risk`, `changes_summary`, `summary`, or `recommended_tool`) without mutating state. Show the exact changes and disconnect/data-loss/irreversibility impact in chat, and re-call with confirmation only after explicit approval.
   - Direct tools without a `confirmed` parameter execute on the first call; for disruptive or state-clearing actions (such as `verge_close_connections` or `tap_control(action="clear_flows")`), obtain explicit user approval before calling if the user has not already requested it.

5. **Summarize changes & rollback accurately**
   - Report what changed, whether Mihomo reloaded (`reloaded: true/false`), and retain any returned `snapshot_id`.
   - Verge keeps a bounded ring buffer of up to **5 recent reversible AI changes** (protected by SHA-256 post-state target fingerprints, zero `.bak` files on disk). Each `verge_revert_last_change` call reverts **one** snapshot; pass `snapshot_id` for targeted rollback (omitting it reverts the newest snapshot).
   - `verge_delete_profile` and `verge_update_geodata` cannot be undone via `verge_revert_last_change`.

## Progressive References

For simple runtime actions (`verge_status`, `verge_set_mode`, `verge_select_proxy`, `verge_delay_test`, or `verge_revert_last_change`), call the MCP tool directly without loading extra references.

Otherwise, read each reference relevant to the tools you will use, and skip the others:

- **Profiles, routing rules, global merge layers, or Boa JS scripts** -> [references/profiles-and-scripts.md](references/profiles-and-scripts.md)
  Profile inspection (`section`/`max_chars`), redaction preservation, remote-overwrite guidance, profile deletion, Boa 0.22 sandbox limits, preview workflow, and `main(config, profileName, context)` templates.
- **Network settings, system proxy/PAC, Wi-Fi automation/failover, Tailscale, app preferences, GeoData, or connectivity troubleshooting** -> [references/network-and-settings.md](references/network-and-settings.md)
  Domain-specific edit rules, high/low-risk confirmation matrix, and fast troubleshooting recipes.
- **Verge Tap startup failures, service logs, and MitM HTTP/HTTPS/SSE/WS debugging** -> [references/mitm-capture.md](references/mitm-capture.md)
  All 12 `tap_*` tools, temporary isolated diagnosis sessions, persistent MitM debugging, selective flow inspection, and Whistle rules.
