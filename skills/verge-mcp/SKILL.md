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
   - **Node Pool**. Inspect `verge_nodes_list` before editing. Use `verge_node_upsert` with a `socks5://`, `vless://` or `ss://` URI, a structured `proxy`, or Mihomo YAML (mapping, list or `proxies:` list). Batch imports omit `node_id` and `display_name`, return `node_ids` and share one undo snapshot. Manual edits preserve the ID and can restore destination-bound `[REDACTED]` placeholders. Editing a static subscription node in the desktop app creates a new manual copy. A pool edit takes effect on the next Pipeline compilation or when the user applies changes. Regenerate Composed profiles separately.
   - **Identity and visibility**. Each static source keeps the name-to-ID map in `profiles/<id>/lock.json`. Refresh preserves identical nodes and unambiguous renames. Changed connection parameters and ambiguous matches get new IDs. Use `verge_node_set_hidden` with a pool ID or canonical reference (`manual:<id>`, `sub:<profile_id>:<id>`, `provider:<profile_id>:<provider>:<name>`). `verge_node_delete` requires `confirmed: true` and reports blocking Pipeline references, including disabled steps.
   - **Route metrics**. `verge_node_probe_ip` accepts up to 24 manual or static subscription targets, with optional `dialers` ordered from entry to the relay immediately before the exit. Probes use isolated Mihomo processes. Compare routes in the desktop Node Pool by selecting several nodes, then choosing an exit. `profiles/node-metrics.json` stores up to 1,000 routes without a TTL, keyed by exit ID and ordered relay IDs. A revision covers the connection parameters of every hop. Check `revision_stale` before relying on an observation.
   - **Composed profiles**. `verge_compose_profile` accepts a version 1 recipe. Omit `profile_id` to create or supply a Composed profile ID to replace. Use `dry_run: true` first and resolve warnings. Each `verge-nodes` entry selects a `node-id`. Give repeated selections distinct aliases. A `dialer` names another instance in the same recipe. Group members and routing targets use final names. Optional `verge-merge` merges extra top-level Mihomo keys (for example `hosts`, `tcp-concurrent`, `mode`) and is preserved across regeneration; it always rejects `proxies`, `proxy-groups`, `rules`, and `rule-providers`, and over MCP also blocks protected network/inbound/control-plane keys (`dns`, `tun`, `listeners`, `external-controller*`, `secret`, listen ports, `sniffer`, etc.). Returned YAML is always redacted. An unresolved dependency, name conflict, cycle, empty group or zero usable nodes can block generation. The recipe lives in `profiles/<id>/composed.yaml`. Explicit regeneration rotates `source.yaml` into `previous.yaml` and overwrites manual edits. Mihomo updates HTTP rule sets independently.
   - **Pipeline JavaScript files**. For `op: js`, supply inline `code` or a `file` path. The daemon reads files relative to `profiles/` for global steps and `profiles/<id>/` for per-profile steps. For example, `file: scripts/route.js` in profile `office` loads `profiles/office/scripts/route.js` into the Boa sandbox. This field selects the script to execute. It does not enable Node.js `require()`.
   - **Structured 9-op `pipeline.yaml` v1 transforms (global or per-profile)**: supports all 9 orthogonal `kebab-case` ops (`proxy-node` with 4-way `target` union `node-id`/`proxy`/`inline`/`uri`, `chain-provider` with `dialer` + Mihomo v1.19.36 `override-expr`, `upsert-group`, `filter-group`, `prepend-rules`, `append-rules`, `remove-rules`, `raw-yaml`, and `js` with `code`/`file`). Verge writes `pipeline.schema.json` into `profiles/` and each `profiles/<id>/` for editor validation, and MCP tool inputs reuse the typed `PipelineStep` JSON Schema. Inspect via `verge_pipeline_get` (returns `revision` + comment-stripped, credential-redacted semantic view including redacted `proxy-node` `inline`/`uri` and `[REDACTED JS: N lines, M bytes]` for inline `op: js`), preview via `verge_pipeline_preview`, and mutate incrementally with `verge_pipeline_upsert_step`, `verge_pipeline_remove_step`, or `verge_pipeline_reorder` passing `expected_revision` for CAS conflict protection. Agent `raw-yaml` writes are restricted to the 12-key allowlist (`rules`, `rule-providers`, `proxy-groups`, `proxies`, `proxy-providers`, `mode`, `log-level`, `tcp-concurrent`, `unified-delay`, `find-process-mode`, `keep-alive-interval`, `keep-alive-idle` — `global-client-fingerprint` is excluded). Agents can add, modify, toggle (`enabled`), reorder, and remove `op: js` steps (`code` or existing relative `file` under `profiles/` for global / `profiles/<id>/` for profile; no arbitrary file writes), keeping `[REDACTED JS: ...]` intact on unchanged inline code for toggle/rename; all `op: js` changes run under the Boa 0.22 sandbox, control-plane/network key guards, `mihomo -t` validation, and UndoRing v2.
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
