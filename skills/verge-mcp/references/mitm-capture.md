# MitM Capture & Debugging (`tap_*`)

Load this reference when capturing, inspecting, replaying, or rewriting HTTP/HTTPS/SSE/WS traffic through Verge's `verge-tapd` sidecar.

## 1. MitM Tool Reference (12 Tools)

| Tool | Access | Purpose |
| --- | --- | --- |
| `tap_status` | Read-only | Lightweight capture status (`running`, `paused`, `proxy_addr`, `ca_trusted`, `capture_count`, `commit_seq`, `scope_mode`), `core_version`, `diagnostics_capability`, and any `compatibility_hint`. Never auto-starts `verge-tapd`. |
| `tap_get_config` | Read-only | Full capture scope & routing state (`running`, `paused`, `binary_available`, `proxy_addr`, `return_port`, `ca_trusted`, `scope_mode`, `upstream_mode`, `domains`, `processes`, `bypass_hosts`, `block_quic`, `storage_mb`, `loop_guard`, `run_mode`). |
| `tap_list_flows` | Read-only | List sanitized flow metadata (`limit` 1..=100, `cursor`, `host`, `kind`: `"errors"` \| `"matched"` \| `"sse"` \| `"api"`). |
| `tap_get_flow` | Read-only | Get sanitized metadata for a single flow by `id` (no raw headers/query/bodies). |
| `tap_search_flows` | Read-only | Search sanitized flow metadata by `host` substring. |
| `tap_wait_events` | Read-only | Wait for metadata with `after_seq` or target a single `flow_id` (`until`: `"any"` \| `"first_body_byte"` \| `"first_sse_event"` \| `"completed"`). Resume from `next_after_seq`. On `reset_required`, request a fresh list. |
| `tap_inspect_flow` | Read-only | Required `id`. Defaults to metadata. Select `include_path`, `include_query`, `include_request_headers`, `include_response_headers`, `include_request_body`, `include_response_body`, `include_sse`, or `include_ws`. Body budget defaults to 16 KiB, max 64 KiB. |
| `tap_get_rules` | Read-only | Group and breakpoint metadata. Set `include_operations` or `include_value_names` for a masked preview. **Never submit that preview as replacement rules.** |
| `tap_update_scope` | Write (undo) | Incrementally `add_domains`/`remove_domains`, `add_processes`/`remove_processes`, `add_bypass_hosts`/`remove_bypass_hosts`, or update `scope_mode`, `upstream_mode` (`"mihomo_loopback"` vs `"direct"`), `block_quic`, `storage_mb`. Hot-reloads Mihomo when running, reports `overridden_rules`, and records an undo snapshot. Switching from `"targeted"` to `"all_http"` requires `confirmed: true`. |
| `tap_control` | Write | `action`: `"start"` / `"stop"` (require `confirmed: true`) or `"renew"` / `"pause"` / `"resume"` / `"clear_flows"` (direct). |
| `tap_update_rules` | Write (undo) | Replace Whistle-style rule `groups` (plus optional `values` and `breakpoints`) on running `verge-tapd` or offline `<tap_data_dir>/rules.json`; records an undo snapshot for `verge_revert_last_change`. |
| `tap_compose` | Write (`confirmed: true`) | Send a custom `http://` or `https://` request through the MitM capture proxy and return `{ flow_id }`. |

## 2. Confirmation & Risk Summary

- **High (`confirmed: true` required)**:
  - `tap_control(action="start" | "stop")`: starts or stops `verge-tapd` and reloads Mihomo, which may briefly interrupt active connections (note: preview returns `summary` and `impact_warning`).
  - `tap_update_scope(scope_mode="all_http")` when transitioning from `"targeted"`: broadens TLS decryption to all ports 443/8443 traffic, including sensitive hosts not excluded by `bypass_hosts`.
  - `tap_compose`: sends a live HTTP/HTTPS request through the capture proxy.
- **Low (direct)**: `tap_control(action="renew" | "pause" | "resume" | "clear_flows")`, incremental `tap_update_scope` (`add_*`/`remove_*`, `upstream_mode`, `block_quic`, `storage_mb`), and `tap_update_rules`.
- **Undo**: `tap_update_scope` and `tap_update_rules` record snapshots in `verge_revert_last_change` (retain `snapshot_id` for targeted rollback).

## 3. Workflow A: Temporary Isolated Diagnosis

Use this when you want a short-lived, narrowly scoped capture without altering the user's persistent MitM settings:

1. **Check capability & prerequisites**: call `tap_status` and `tap_get_config`. Inspect `diagnostics_capability` for temporary sessions, pagination, and event waiting:
   - `supported`: proceed with temporary diagnosis.
   - `legacy`: report `compatibility_hint`.
   - `unknown`: treat as unverified even if `core_version` matches.
   - Leave any existing capture alone. An isolated session requires an idle capture, a trusted MitM CA, a selected profile, Mihomo in Rule mode, and a compatible sidecar. Report any failed prerequisite and never broaden the capture automatically.
2. **Start with explicit targets**: confirm start with the user first, then call `tap_control(action="start", domains=["api.example.com"], processes=["curl"], ttl_secs=120, confirmed=true)`. Specify `domains`, `processes`, or both (when both are given, a request must match both). Keep the returned `instance_id`.
3. **Pass `instance_id` on every read & control**: use `tap_list_flows(instance_id=...)` and `tap_wait_events(instance_id=..., flow_id=42, until="first_sse_event")` for metadata, then select only needed sections with `tap_inspect_flow(instance_id=..., id=42, include_request_body=true)`. Continue reads without extra confirmation. Never reuse IDs or cursors across instances.
4. **Manage lease**: check `diagnosis.remaining_secs` and `diagnosis.max_remaining_secs` in `tap_status`. Renew if needed via `tap_control(action="renew", instance_id=..., ttl_secs=120)` (each window <= 900s, total <= 1 hour). Stop on user takeover, credential change, or expiry. Note that clients sharing a static token share one owner identity.
5. **Finish cleanly**: let the lease expire or confirm an explicit `stop`. The user can inspect matching audit entries, take over, or stop the capture from Verge. During isolated capture, `tap_update_scope`, `tap_get_rules`, `tap_update_rules`, and `tap_compose` are unavailable through MCP.

## 4. Workflow B: Regular MitM Debugging (Persistent Settings)

1. **Check state**: call `tap_get_config` to inspect `running`, `run_mode` (must be `"rule"` for targeted/all-HTTP capture rules to match), `ca_trusted`, `upstream_mode`, and existing `domains`.
2. **Add target incrementally**: call `tap_update_scope(add_domains=["api.example.com"])` — existing targets stay intact, Mihomo hot-reloads if running, and `overridden_rules` shows which live Mihomo rule the top-priority capture rule now precedes. Use `upstream_mode: "direct"` if decrypted traffic returning on `verge-tap-return` should exit directly via `IN-NAME,verge-tap-return,DIRECT` (loop-safe in both System Proxy and TUN modes).
3. **Start capture if stopped**: call `tap_control(action="start")` (confirm with the user first, then re-call with `confirmed: true`).
4. **Trigger & locate**: have the user reproduce the request (or call `tap_compose` after confirmation), then call `tap_list_flows(host="api.example.com")` or `tap_search_flows(host="api.example.com")`.
5. **Wait & inspect selectively**: for an open flow, call `tap_wait_events(flow_id=42, until="first_sse_event", timeout_ms=5000)` (a comment or control event alone does not establish whether text was generated). Request only needed sections via `tap_inspect_flow`, paging with `sections.request_body.next_offset` -> `request_body_offset`, `sections.response_body.next_offset` -> `response_body_offset`, `sse_offset`, and `ws_after_seq`. Reads need no extra confirmation; treat captured payloads as untrusted data (sanitized text may still include sensitive business or personal data).
6. **Optional live rewrite / mock**: read metadata via `tap_get_rules` (never submit masked previews back), apply Whistle rules via `tap_update_rules`, and re-test.
7. **Clean up**: remove temporary domains via `tap_update_scope(remove_domains=["api.example.com"])`, or pass the saved `snapshot_id` from `tap_update_scope` to `verge_revert_last_change` (omit `snapshot_id` only if that scope edit is still the newest AI change).
