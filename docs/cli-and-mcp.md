# Verge Local CLI & MCP Server

Verge exposes:
- Local CLI subcommands (`verge-gpui cli ...`) backed by the running Verge daemon over local IPC (`runtime/daemon.sock`: a `0600` Unix domain socket on macOS/Linux, or a loopback TCP endpoint authenticated by a per-session token stored in the same file on Windows).
- A built-in local Streamable HTTP MCP server (`http://127.0.0.1:<port>/mcp`, default port `31415`) managed in **Settings → MCP** with OAuth 2.1 (PKCE S256 + DCR + CIMD + native Verge GUI approval) and optional Static Bearer Token authentication.

Both interfaces enforce strict least-privilege security boundaries:
- Read-only inspection commands require no host privileges and work in the default Read-only mode.
- Profile/config reads, previews, and inspected MitM HTTP flows (`tap_inspect_flow`) automatically redact credentials (node passwords, UUIDs, private keys, inline PEM TLS keys, passphrases, `tuic-server`/`users`, `authentication`, controller secrets, provider headers, subscription URLs, and sensitive query/header/JSON keys). `verge_pipeline_get` strips YAML comments and redacts inline JS (`[REDACTED JS: ...]`) and credentials, while `tap_get_rules` omits rule arguments and variable values. User-authored standalone JS scripts still pass through text redaction—avoid embedding raw secrets in them.
- Over the local CLI IPC (`CommandActor::Agent`), high-risk host operations (privileged helper install/uninstall, system proxy toggling, TUN/core network changes, profile deletion, app updates/quit) remain blocked at the daemon boundary.
- Over the Streamable HTTP MCP server, write tools require **Read & Write** mode in Verge Settings plus `verge:write` scope, re-validate live authorization and `listener_generation` on every write, run Boa / `mihomo -t` validation where applicable before committing profile/script/config changes, and record bounded rollback snapshots for reversible writes that fit within the 4 MiB snapshot cap (up to 5 recent changes in memory, with zero `.bak` files written to disk; check whether a write returns `snapshot_id` and prefer passing it to `verge_revert_last_change`, because runtime/probe/destructive/regenerated/MitM tools such as `verge_set_mode`, `verge_select_proxy`, `verge_select_fastest_proxy`, `verge_close_connections`, `verge_switch_profile`, `verge_update_profile`, `verge_node_probe_ip`, `verge_node_delay_test`, `verge_node_compare_routes`, `verge_revert_failover`, `verge_delete_profile`, `verge_update_geodata`, `verge_compose_profile`, `verge_regenerate_composed_profile`, `tap_control`, and `tap_compose` do not record undo snapshots).
- Destructive tools (`verge_close_connections`, `verge_delete_profile`, `verge_node_delete`, `verge_ruleset_delete`, `verge_update_network_settings`, `verge_update_system_proxy`, `verge_update_tailscale_settings`, `verge_update_geodata`, `tap_control`, and `tap_compose`) carry `destructiveHint: true` (`verge_close_connections` has no `confirmed` parameter and executes directly). High-impact calls on confirmation-gated tools—as well as high-impact parameter combinations on mixed-risk tools (`verge_update_automation` when modifying `system_proxy`, `verge_update_network_test_config` when setting `custom_ip_provider` or switching `ip_provider_active` to `"custom"` from another provider, and `tap_update_scope` when switching to `all_http`)—use **Agent-side soft confirmation** (`confirmed: true`): calling without `confirmed: true` performs no mutation and returns `needs_confirmation: true` with tool-specific impact details (such as `impact_warning`, `risk`, `changes_summary`, or `summary`) so the user's AI client can confirm directly in chat before executing. Calling `verge_update_profile_yaml` on a remote subscription without `allow_remote_overwrite: true` similarly performs no mutation and returns soft guidance (`applied: false`, `needs_confirmation: true`, `recommended_tool: "verge_set_profile_script"`, `impact_warning`). Security redline operations—MCP self-configuration/tokens/OAuth/audit, privileged Helper install/uninstall, app quit/restart, Mihomo/Tap/app binary updates, editing `external_controller` or reading plaintext `external_controller.secret`, managed TUN low-level parameters, disk settings/diagnostics import/export, local `file`-backed ruleset reads/writes, settings scope resets, and writing `launch_at_login`—are strictly never exposed to MCP.

## CLI Socket Resolution

By default, the CLI resolves `runtime/daemon.sock` from the active Verge data directory (or `VERGE_DATA_DIR`). You can override the socket explicitly with:
- `--socket /path/to/daemon.sock`
- `VERGE_DAEMON_SOCKET=/path/to/daemon.sock`

## CLI Usage

All commands support `--json` for machine-readable output.

```bash
# Read-only inspection
verge-gpui cli status --json
verge-gpui cli proxies
verge-gpui cli connections --host github --limit 20
verge-gpui cli rules --query openai --limit 50
verge-gpui cli logs --level warning --limit 50
verge-gpui cli doctor --json
verge-gpui cli delay-test "HK-01" --timeout-ms 4000
verge-gpui cli explain-rule https://api.github.com/repos
verge-gpui cli explain-dns www.gstatic.com
verge-gpui cli explain-dns --json

# Controlled writes (validated with rollback)
verge-gpui cli mode rule
verge-gpui cli select PROXY "HK-01"
verge-gpui cli add-rule "DOMAIN-SUFFIX,github.com,PROXY" --dry-run
verge-gpui cli add-rule "DOMAIN-SUFFIX,github.com,PROXY"
verge-gpui cli merge preview --file ./merge.yaml
verge-gpui cli merge apply --file ./merge.yaml
```

A minimal `merge.yaml` can use a plain Mihomo override. Preview it before applying, as the apply command replaces the global pipeline.

```yaml
tcp-concurrent: true
```

## Streamable HTTP MCP Server Setup

Enable the local MCP server in **Verge → Settings → MCP**. The server binds strictly to `127.0.0.1:<port>` (default `http://127.0.0.1:31415/mcp`) and never listens on LAN interfaces.

### Authentication Modes

1. **Zero-Config Local OAuth 2.1 (Recommended)**
   - Point any OAuth-capable MCP client directly at `http://127.0.0.1:31415/mcp`.
   - Discovery (`/.well-known/oauth-protected-resource`, `/.well-known/oauth-authorization-server`), Dynamic Client Registration (`/oauth/register`), CIMD metadata URLs, PKCE `S256`, and refresh token rotation with replay protection are built in.
   - When a client opens `/oauth/authorize`, Verge shows a native confirmation dialog inside the Verge desktop app (and a fallback approval row at the top of **Settings → MCP**) so no background process can self-approve access.
2. **Optional Static Bearer Token**
   - When **Static Access Token** is enabled in **Settings → MCP**, you can copy ready-to-use snippets with an `Authorization: Bearer <token>` header or rotate the token anytime.

### Built-in Client Presets

**Settings → MCP** provides copy-ready configuration snippets (supporting both zero-config OAuth 2.1 and optional Static Bearer Token) for **10 AI clients**:
**Cursor**, **Claude Code**, **Codex**, **OpenCode**, **DeepSeek Harness**, **Kimi Code**, **MiniMax Code**, **Grok Build**, **Antigravity**, and **Pi** (plus the raw Streamable HTTP OAuth URL).

### Codex (`~/.codex/config.toml`)

OAuth 2.1 (no static token):

```toml
[mcp_servers.verge]
url = "http://127.0.0.1:31415/mcp"
```

Static Bearer token:

```toml
[mcp_servers.verge]
url = "http://127.0.0.1:31415/mcp"
http_headers = { Authorization = "Bearer <YOUR_STATIC_TOKEN>" }
```

### Claude Code (`~/.claude.json` or project `.mcp.json`)

```json
{
  "mcpServers": {
    "verge": {
      "type": "http",
      "url": "http://127.0.0.1:31415/mcp",
      "headers": {
        "Authorization": "Bearer <YOUR_STATIC_TOKEN>"
      }
    }
  }
}
```

(Omit `"headers"` to use zero-config OAuth 2.1.)

### Cursor (`.cursor/mcp.json`)

```json
{
  "mcpServers": {
    "verge": {
      "url": "http://127.0.0.1:31415/mcp",
      "headers": {
        "Authorization": "Bearer <YOUR_STATIC_TOKEN>"
      }
    }
  }
}
```

### Browser MCP Inspector

Trusted loopback origins (`http://127.0.0.1:*`, `http://localhost:*`, `http://[::1]:*`) are supported with `OPTIONS` CORS preflight and `WWW-Authenticate` / `Mcp-Session-Id` header exposure so browser-based MCP Inspector can connect directly to `http://127.0.0.1:31415/mcp`.

### Exposed MCP Surface (79 Tools / 4 Resources / 6 Prompts)

- **Proxy & configuration — Read-only & preview (`verge:read`, 27 tools)**:
  - Runtime & diagnostics: `verge_status` (includes `app_version`, `helper_status` with incompatible `protocol_version`/`helper_version`, `data_directory`, redacted `external_controller: { enabled, address, has_secret }`, redacted `tun_failure_alert` & `startup_config_quarantine`, `desktop_capabilities`, and `global_hotkey_status`), `verge_proxies`, `verge_connections`, `verge_rules`, `verge_logs`, `verge_doctor` (also includes redacted `tun_failure_alert` and `startup_config_quarantine`), `verge_tailscale_status` (always returns persisted `settings` and `subnets` even when disabled), `verge_profiles`, `verge_delay_test`, `verge_test_group_delay`, `verge_explain_rule`, `verge_merge_preview` (ephemeral, zero disk writes, JS input redacted), `verge_run_diagnostics` (plus read-only `dry_run: true` carve-outs on `verge_add_rule`, `verge_compose_profile`, and `verge_regenerate_composed_profile`)
  - `verge_logs` returns recent redacted entries with `source`, `level`, and `payload`. Omit `source` for the existing App and Mihomo timeline, or pass `"app"`, `"mihomo"`, or `"tap"`. Filtering by source and minimum level precedes the limit (1–500, default 50). Results run from oldest to newest. For macOS proxy timings, use `{"source":"app","level":"info","limit":50}`. Tap reads its own in-memory service logs without starting capture. No source reads log files.
  - Full profile, composed recipe, ruleset, pipeline & script inspection/preview (supports both active and inactive profiles): `verge_get_profile_detail` (includes 3-state script metadata: `script_enabled`, `script_has_published`, `script_has_draft`, `script_revision`), `verge_get_composition` (redacted `composed.yaml` recipe including `verge-merge`/`verge-groups` redaction, `has_previous_snapshot`, and unified-pool `missing_node_ids`), `verge_rulesets_list` (built-in + custom rulesets with redacted URLs and omitted local paths, composed-profile `references`, `unreadable`, and 4 built-in routing `templates`), `verge_get_global_layers` (includes redacted persisted `dns_yaml` even when DNS override is disabled and 3-state `global_script_*` metadata), `verge_pipeline_get` (`scope`: `"global"` | `"profile"`; returns `revision`, `enabled`, scope-isolated redacted `warnings`, and a comment-stripped, credential-redacted semantic view so `# comments` in `raw-yaml` never leak and inline `op: js` `code` is returned as `[REDACTED JS: N lines, M bytes]`), `verge_pipeline_preview` (zero-write ephemeral preview with typed `PipelineStep` JSON Schema input, comment-stripped redacted diff, and offline `mihomo -t` validation), `verge_preview_profile_merged`, `verge_preview_script`
  - `verge_nodes_list` accepts `source` (`all`, `manual`, `subscription`, `provider`), `profile_id` and `include_hidden`. Manual nodes and static Local/Remote proxies carry an eight-digit hexadecimal `node_id`, source details, redacted configuration and cached route metrics. Live Provider entries are read-only. Generated Composed copies stay out of this pool.
  - System proxy, network test config, automation, app preferences & update check: `verge_get_system_proxy` (full `SystemProxySettings` + live per-interface `SystemProxyState`), `verge_get_network_test_config` (custom test sites with redacted URLs, active & custom IP/ASN provider with path/query redaction, and all 7 built-in presets), `verge_get_automation` (`observe_enabled`, `active_probes_enabled`, `failover_policy`, `recent_failover_events`, `network_scenes[]`, live `network_scene_status`), `verge_get_app_settings` (`theme`, `accent_color`, `language`, `log_limit`, `update_channel`, `auto_update_checks`, read-only `launch_at_login`, `global_hotkey`, `tailremote_targets`, `app_version`, `data_directory`, `helper_status`, redacted `external_controller`, `desktop_capabilities`, `global_hotkey_status`), `verge_check_app_update` (read-only GitHub Release comparison with `channel`; never downloads or installs)
- **Proxy & configuration — Write (`verge:write` + global Read & Write mode, 40 tools)**:
  - Runtime, routing & structured 9-op `pipeline.yaml` v1 controls: `verge_set_mode`, `verge_select_proxy`, `verge_select_fastest_proxy`, `verge_close_connections`, `verge_switch_profile`, `verge_update_profile` (uses `update_scheduler` manual refresh lock & instance-meta check), `verge_add_rule` (writes reserved `verge-pinned-routes` step without auto-enabling disabled pipelines; returns `pipeline_disabled: true` when disabled), `verge_merge_apply`, `verge_pipeline_upsert_step`, `verge_pipeline_remove_step`, `verge_pipeline_reorder`, `verge_pipeline_set_enabled` (toggles global or per-profile pipeline enabled state via `MergeChange::Enabled` without rewriting `pipeline.yaml`, with `expected_revision` CAS, protected-key guards, and UndoRing v2) (full 9-op pipeline including `proxy-node` with 4-way `target` union `node-id`/`proxy`/`inline`/`uri`, `chain-provider` with `dialer` + `override-expr`, and `js` with `code`/`file`; editor-ready `pipeline.schema.json` is automatically written to `profiles/` and each `profiles/<id>/`, and MCP tool input schemas reuse the typed `PipelineStep` JSON Schema; all pipeline writes support `expected_revision` CAS, protect `verge-pinned-routes` op/uniqueness, enforce the 12-key `AGENT_ALLOWED_PIPELINE_KEYS` allowlist — `rules`, `rule-providers`, `proxy-groups`, `proxies`, `proxy-providers`, `mode`, `log-level`, `tcp-concurrent`, `unified-delay`, `find-process-mode`, `keep-alive-interval`, `keep-alive-idle`, excluding deprecated `global-client-fingerprint` — allow adding, modifying, toggling, reordering, and removing `op: js` steps under the existing Boa 0.22 sandbox, control-plane/network key guards, `[REDACTED JS: ...]` placeholder restoration, and existing scripts-root path scoping (`profiles/` for global, `profiles/<id>/` for profile; no arbitrary file writes), validate via `mihomo -t`, reload core if active, and record UndoRing v2 snapshots)
  - **Node Pool**. Inspect `verge_nodes_list` before editing. Use `verge_node_upsert` with a `socks5://`, `vless://` or `ss://` URI, a structured `proxy`, or Mihomo YAML (mapping, list or `proxies:` list). Batch imports omit `node_id` and `display_name`, return `node_ids` and share one undo snapshot. Manual edits preserve the ID and can restore destination-bound `[REDACTED]` placeholders. Editing a static subscription node in the desktop app creates a new manual copy. A pool edit takes effect on the next Pipeline compilation or when the user applies changes. Regenerate Composed profiles separately via `verge_regenerate_composed_profile`.
  - **Identity and visibility**. Each static source keeps the name-to-ID map in `profiles/<id>/lock.json`. Refresh preserves identical nodes and unambiguous renames. Changed connection parameters and ambiguous matches get new IDs. Use `verge_node_set_hidden` with a pool ID or canonical reference (`manual:<id>`, `sub:<profile_id>:<id>`, `provider:<profile_id>:<provider>:<name>`). `verge_node_delete` requires `confirmed: true`, reports blocking Pipeline references (including disabled steps), and surfaces non-blocking `affected_composed_profiles` hints.
  - **Route metrics, delay & route comparison**. `verge_node_probe_ip` accepts up to 24 manual or static subscription targets, with optional `dialers` ordered from entry to the relay immediately before the exit. `verge_node_delay_test` tests latency for up to 24 `manual:`/`sub:`/`provider:` refs using isolated ephemeral `verge-mihomo` or active provider healthchecks. `verge_node_compare_routes` compares direct vs 1–23 distinct relays for an exit node (measuring delay + exit IPv4/IPv6/ASN per route with replace semantics). All three share daemon concurrency bounds and persist metrics for manual and static subscription nodes to `profiles/node-metrics.json` (up to 1,000 routes, keyed by exit ID and ordered relay IDs; live `provider:` delay results are returned in the response without being persisted; check `revision_stale` before relying on an observation).
  - **Composed profiles & Rule Sets**. `verge_compose_profile` accepts a version 1 recipe (`dry_run: true` allowed in ReadOnly mode); `verge_get_composition` inspects a saved redacted `composed.yaml` recipe (note: `verge_compose_profile` does not restore `[REDACTED]` / `[REDACTED_URL]` placeholders, so never blindly round-trip redacted `verge-groups` URLs or `verge-merge` credentials); `verge_regenerate_composed_profile` re-runs composition from `composed.yaml` (`dry_run: true` allowed in ReadOnly mode; enforces bidirectional MCP protected-key guards). `verge_rulesets_list`, `verge_ruleset_upsert` (`inline` YAML or public `http` URLs; rejects `file` sources and built-in/desktop-file overwrites), and `verge_ruleset_delete` (`destructiveHint: true`, requires `confirmed: true`, blocks deletion when referenced or composed recipes are unreadable) manage `config/rulesets.json` with UndoRing v2. Omit `profile_id` on `verge_compose_profile` to create or supply a Composed profile ID to replace. Use `dry_run: true` first and resolve warnings. Each `verge-nodes` entry selects a `node-id`. Give repeated selections distinct aliases. A `dialer` names another instance in the same recipe. Group members and routing targets use final names. Optional `verge-merge` merges extra top-level Clash/Mihomo keys into the generated root mapping and is preserved verbatim across regeneration; reserved composer keys (`proxies`, `proxy-groups`, `rules`, `rule-providers`) and YAML merge directives (`<<`) are always rejected. Over MCP, `verge-merge` enforces the same `AGENT_ALLOWED_PIPELINE_KEYS` allowlist (`mode`, `log-level`, `tcp-concurrent`, `unified-delay`, `find-process-mode`, `keep-alive-interval`, `keep-alive-idle`, `proxy-providers` — blocking `tunnels`, `dns`, `tun`, `listeners`, `external-controller*`, `secret`, listen ports, `authentication`, `sniffer`, etc.) and refuses overwrites/regenerations that alter, delete, or re-introduce desktop-configured protected keys. Returned YAML stays redacted via `redact_yaml_str` (including `geox-url.{geoip,geosite,mmdb,asn}` URLs and `tls.key` / PEM private keys). An unresolved dependency, name conflict, cycle, empty group or zero usable nodes can block generation. The recipe lives in `profiles/<id>/composed.yaml`. Explicit regeneration rotates `source.yaml` into `previous.yaml` and overwrites manual edits. Mihomo updates HTTP rule sets independently.


    Example recipe with two routes through a shared exit. Replace the example IDs with IDs returned by `verge_nodes_list`.

    ```yaml
    version: 1
    verge-nodes:
      - { node-id: "3ec7829f", alias: Relay }
      - { node-id: "a81f35e7", alias: Home }
      - { node-id: "a81f35e7", alias: HomeViaRelay, dialer: Relay }
    verge-groups:
      - { name: Proxy, type: select, proxies: [Home, HomeViaRelay] }
    verge-routing:
      download-proxy: Proxy
      rules:
        - { ruleset: private, target: DIRECT }
        - { ruleset: github, target: Proxy, download-proxy: Relay }
      fallback: Proxy
    ```

    Edit rule sets under **Rules → Rule sets**. The catalog includes private networks and MetaCubeX/meta-rules-dat MRS providers. The desktop templates Basic, Domestic, On demand and Custom initialize editable routes. A per-rule download proxy takes precedence over the recipe default. When required providers fail to load, change the download proxy and retry or explicitly continue with incomplete rules.

  - **Pipeline JavaScript files**. For `op: js`, supply inline `code` or a `file` path. The daemon reads files relative to `profiles/` for global steps and `profiles/<id>/` for per-profile steps. For example, `file: scripts/route.js` in profile `office` loads `profiles/office/scripts/route.js` into the Boa sandbox. This field selects the script to execute. It does not enable Node.js `require()`.
  - Full profile, 3-state script, network & undo management: `verge_create_local_profile` (rejects unresolved `[REDACTED]` placeholders), `verge_update_profile_yaml` (auto-preserves real credentials when unchanged entries keep `[REDACTED]` placeholders; warns on `composed` profiles; soft guidance `{ applied: false, needs_confirmation: true, recommended_tool: "verge_set_profile_script", impact_warning }` on remote subscriptions unless `allow_remote_overwrite: true`), `verge_set_profile_script`, `verge_set_global_script`, `verge_save_script_draft` (writes `*.draft.js` without executing/publishing; blocks overwriting a draft referenced by pipeline `js.file`), `verge_publish_script_draft` (CAS publish via `expected_revision`, preserves orthogonal `enabled` state), `verge_set_script_enabled` (orthogonal On/Off toggle on published script), `verge_update_profile_meta`, `verge_delete_profile` (`destructiveHint: true`, requires `confirmed: true`), `verge_update_network_settings` (`destructiveHint: true`, high-impact connectivity changes require `confirmed: true`; rejects `[REDACTED]` placeholders in `dns_yaml`), `verge_revert_last_change` (reverts from bounded 5-snapshot ring buffer with SHA-256 target fingerprint drift protection)
  - System proxy, network test config, automation, Tailscale, app preferences & GeoData: `verge_update_system_proxy` (`destructiveHint: true`; safe incremental `add_bypass`/`remove_bypass` and guard options apply directly; `enabled`, `host`, `pac_mode`, `pac_script`, `use_default_bypass: false`, introducing wildcard-all bypass entries such as `*`/`*.*`, or clearing all bypasses via `bypass: []`/`remove_bypass` require `confirmed: true`), `verge_update_network_test_config` (add/remove public HTTP(S) custom test sites, switch IP/ASN presets, or configure/enable public HTTPS `custom` IP provider with `confirmed: true`; undoable and synced to GUI), `verge_update_automation` (`observe_enabled`, `active_probes_enabled`, `failover_policy`, `network_scenes` or incremental `upsert_scene`/`delete_scene_id`; adding or modifying a scene whose action sets `system_proxy` requires `confirmed: true`), `verge_revert_failover` (`event_id`), `verge_update_tailscale_settings` (`destructiveHint: true`; `enabled` toggle and `exit_node`/`clear_exit_node` require `confirmed: true`), `verge_update_app_settings` (`theme`, `accent_color`/`clear_accent_color`, `language`, `log_limit`, `update_channel`, `auto_update_checks`, `global_hotkey`/`clear_global_hotkey`, `tailremote_targets`; undoable and synced to GUI), `verge_update_geodata` (`destructiveHint: true`; `kind`: `"geoip"` | `"geosite"` | `"country"`, requires `confirmed: true`)
- **MitM capture & debugging (`verge-tapd`, 12 tools)**:
  - Read-only (`verge:read`, 8 tools) includes `tap_status`, `tap_get_config`, `tap_list_flows`, `tap_get_flow`, `tap_search_flows`, `tap_wait_events`, `tap_inspect_flow` and `tap_get_rules`. Rule previews omit arguments and variable values.
  - Check `tap_status.diagnostics_capability` before requesting a temporary session, paginated content or event waiting. `supported` confirms these features. For `legacy`, follow `compatibility_hint`. `unknown` means Verge has no verified result for this binary. The same indicator appears next to the core version in Settings → Cores and Settings → MitM. Starting a capture checks the sidecar’s status. Reading `tap_status` never starts a capture. Two binaries can share the same `core_version`.
  - **Changed defaults**. `tap_inspect_flow` with only an ID returns metadata. Explicitly select path, query, request or response headers, request or response body, SSE or WS via `include_*`. For example, `{"id":42,"include_response_body":true,"max_body_bytes":2048}` requests one sanitized page. Continue with `response_body_offset` from `sections.response_body.next_offset`. Per-section status distinguishes pending, unsupported, unavailable, truncated and more data. Business text can contain personal information. Reads use the existing authorization without repeated confirmation.
  - To compare an agent's result with the desktop, open the same request under **MitM → Flows → Timing**. Phase durations may overlap. Offsets marked `+` start at capture time. A rule can pre-read the body before the headers are ready for the client. A downstream flush does not prove that the client rendered text. Missing observations are omitted, while a measured zero remains visible.
  - **Overview** shows up to five recent successful AI reads for that capture instance and flow. The MCP call history in Settings provides the full retained audit list. Reading this history from the UI does not fetch payloads again.
  - With a diagnostics-capable sidecar, `tap_wait_events` follows metadata for up to 15 seconds. Use `flow_id` with `until` set to `first_body_byte`, `first_sse_event` or `completed`. A timeout leaves the flow open for further observation. Resume with `after_seq` from `next_after_seq` or refresh the list after a reset. Timing offsets are relative to capture start. Missing timings are unknown.
  - Write (`verge:write` + global Read & Write mode, 4 tools): `tap_update_scope` (incremental `add_domains`/`remove_domains`, `add_processes`/`remove_processes`, `add_bypass_hosts`/`remove_bypass_hosts`, plus `scope_mode`, `upstream_mode`, `block_quic`, `storage_mb`; switching to `all_http` requires `confirmed: true`; undoable), `tap_control` (`start`/`stop` require `confirmed: true`; `renew`, `pause`, `resume` and `clear_flows` apply directly), `tap_update_rules` (Whistle-style rule groups, values, and breakpoints—works online and offline; undoable), `tap_compose` (send a test HTTP/HTTPS request through the capture proxy; requires `confirmed: true`)
  - For an isolated session, call `tap_control` with `{"action":"start","domains":["api.example.com"],"processes":["curl"],"ttl_secs":120,"confirmed":true}` after confirming the start. Supply at least one target and at most 64 in total. A request must match one target in each supplied dimension. Existing bypass exclusions still apply. The capture must be idle, with an isolated-capable core, a trusted MitM CA, an active profile, and Mihomo in Rule mode.
  - Pass the returned `instance_id` to list, search, get, inspect, wait, and subsequent control calls. A flow ID or cursor alone cannot select a temporary session. The same credential and MCP listener generation must still be active. Clients sharing a static token share an identity. Use separate credentials for separate owners. Read calls need no further confirmation.
  - `tap_status` reports the owner, takeover state and remaining time. `renew` requests a window of 1–900 seconds from now without shortening the current window. The total lifetime is capped at one hour. The MitM page and MCP audit dialog let the user take over or stop. Takeover ends MCP access to the captured flows and cancels expiry. The isolated sidecar continues until stopped.
  - Temporary captures reuse the CA and isolate history, settings and rules. Regular preferences remain available for the next regular session. Runtime scope changes, rule tools and compose are unavailable via MCP during the session. Normal shutdown removes temporary files. After a forced exit, the next sidecar startup in the same data directory removes marked session remnants.
- **Resources (4)**: `verge://status`, `verge://proxies`, `verge://diagnostics/latest`, `verge://rules/summary`
- **Prompts (6)**: `diagnose_website`, `pick_best_node`, `route_domain`, `edit_profile_script`, `add_custom_nodes`, `configure_network_safely`

### Bundled Agent Skill (`skills/verge-mcp/SKILL.md`)

This repository ships a ready-to-use Agent Skill at `skills/verge-mcp/SKILL.md` that teaches Codex, Claude Code, Cursor, and other MCP-compatible assistants how to:
- inspect redacted profiles and distinguish `local` YAML editing from `remote` JS transform scripting,
- author Boa-safe `function main(config, profileName, context)` scripts and preview them with `verge_preview_script` before saving,
- surface connectivity/destructive impact previews for user confirmation in chat, and
- summarize changes concisely with `verge_revert_last_change` rollback instructions.

### Testing capture and MCP locally

Run `make test-tap-e2e` from the repository root with Cargo, Python 3 and curl.
The script uses the pinned Verge Tap and Mihomo binaries by default. To test a specific build, pass absolute
paths, for example:

```sh
VERGE_TAPD_PATH=/path/to/verge-tapd \
VERGE_TEST_MIHOMO_PATH=/path/to/verge-mihomo \
make test-tap-e2e
```

Use a tapd build with diagnostics and temporary capture support. The tests use
temporary data directories and synthetic loopback traffic. They do not change
the system proxy or install a CA.

- The HTTPS route test sends curl through Mihomo, tapd and the Mihomo return
  listener. Only the curl invocation trusts the temporary CA. Set
  `VERGE_TEST_TAP_PROCESS=1` to also require a process **and** domain match on
  hosts where Mihomo can resolve loopback client processes.
- The MCP tests exercise the start confirmation gate, then attach a real
  temporary tapd to a test backend in place of requiring a trusted CA and
  reloading a user's running engine. HTTP tool calls exercise event waiting,
  selective reads, redaction, audit, ownership, expiry and takeover.
- GPUI tests check timing and per-flow audit views separately. This suite
  does not automate the installed desktop app.
