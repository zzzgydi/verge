# Network Settings, Automation, Tailscale & Troubleshooting

Load this reference when inspecting or modifying network settings, system proxy/PAC, Wi-Fi automation/failover, Tailscale, app preferences, GeoData, or troubleshooting connectivity.

## 1. Domain-Specific Guidance

- **Runtime & TUN status**: `verge_status` returns runtime status, `app_version`, `helper_status` (including `protocol_version`/`helper_version` when incompatible), `data_directory`, redacted `external_controller` (`{ enabled, address, has_secret }`, never exposes `secret`), redacted `tun_failure_alert` & `startup_config_quarantine` (also on `verge_doctor`), `desktop_capabilities`, and `global_hotkey_status`. When TUN mode is unavailable, check `verge_status.helper_status` and `verge_status.tun_failure_alert` first (`not_installed` / `incompatible` means the user must install or repair the privileged Helper manually in Verge Settings).
- **Network Test config & Node Pool probes**:
  - Inspect with `verge_get_network_test_config` (custom test sites with redacted URLs, active & custom IP/ASN provider with path/query redaction, and all 7 built-in presets).
  - Update with `verge_update_network_test_config` (add/remove public HTTP(S) custom sites, switch preset, or configure `custom_ip_provider` / switch `ip_provider_active` to `"custom"` from another provider with `confirmed: true`; undoable and synced to GUI).
  - Run isolated Node Pool latency tests with `verge_node_delay_test` (up to 24 `manual:`/`sub:`/`provider:` refs; persists metrics for manual/static subscription nodes while live `provider:` results are returned without persisting) or compare direct vs 1–23 relays with `verge_node_compare_routes`.
- **DNS override**: before editing `dns_yaml`, read the persisted redacted `dns_yaml` via `verge_get_global_layers` (returned even when `dns_override_enabled` is `false`). **Do not round-trip `[REDACTED]` placeholders back into `verge_update_network_settings(dns_yaml=...)`**: unlike `verge_update_profile_yaml`, DNS writes replace `dns_yaml` verbatim without restoring redacted resolver tokens or paths. If the existing `dns_yaml` contains `[REDACTED]` endpoints, ask the user before overwriting or have them edit it in Verge Settings.
- **System proxy bypass & PAC**:
  - Always inspect with `verge_get_system_proxy` first (`effective_bypass`, per-service `services[]`, `partial_enabled`).
  - Prefer incremental `verge_update_system_proxy(add_bypass=[...], remove_bypass=[...])` instead of replacing `bypass` wholesale so existing user entries are never cleared (`bypass` is mutually exclusive with `add_bypass`/`remove_bypass`).
- **Automation (Wi-Fi scenes & smart failover)**:
  - Inspect with `verge_get_automation`.
  - Update with `verge_update_automation` using `observe_enabled`, `active_probes_enabled`, `failover_policy` (`{ enabled?, target_groups?, failure_threshold?, cooldown_secs? }`), and incremental `upsert_scene` / `delete_scene_id` (mutually exclusive with full `network_scenes`; max 32 rules).
  - Roll back an automatic failover switch with `verge_revert_failover(event_id=...)`.
- **Tailscale**:
  - Inspect with `verge_tailscale_status` (returns full persisted `settings` and `subnets` even when disabled).
  - Update with `verge_update_tailscale_settings`. First-time Tailscale sign-in still requires browser auth in Verge Settings.
- **Safe app preferences & update check**:
  - Use `verge_get_app_settings` + `verge_update_app_settings` (`theme`, `accent_color` / `clear_accent_color`, `language`, `log_limit`, `update_channel`, `auto_update_checks`, `global_hotkey` / `clear_global_hotkey`, `tailremote_targets`).
  - Read-only only (never writable over MCP): `launch_at_login` and redacted `external_controller` (`{ enabled, address, has_secret }`, never exposes `secret`). Completely excluded from MCP: `mcp` settings/tokens/OAuth/audit, helper install/uninstall, app quit/restart, and settings scope resets.
  - `verge_check_app_update` is a read-only version check (reporting `channel`) and never downloads or installs updates.
- **GeoData**:
  - `verge_update_geodata` (`kind`: `"geoip"` | `"geosite"` | `"country"`) downloads the official database and briefly reloads Mihomo core. Cannot be undone via `verge_revert_last_change`.

## 2. Risk & Confirmation Matrix

For **High** risk operations, call first without `confirmed: true`, show the returned impact preview (`needs_confirmation: true` with tool-specific details) to the user, and re-call with `confirmed: true` only after explicit approval. **Low** risk operations apply directly. (For `verge_delete_profile`, see `references/profiles-and-scripts.md`.)

| Tool & Parameters | Risk Level | Impact & Undo |
| --- | --- | --- |
| `verge_update_network_settings`: `mixed_port`, `system_proxy_enabled`, `tun_enabled`, `dns_override_enabled`, active `dns_yaml`, `allow_lan: true` | **High** (`confirmed: true`) | Changes listen port, OS proxy, TUN routes, DNS resolution, or LAN exposure; active connections or this AI session may drop briefly. Recorded in undo ring. |
| `verge_update_system_proxy`: `enabled`, `host`, `pac_mode`, `pac_script`, `use_default_bypass: false`, wildcard `*`/`*.*` bypass, or clearing all bypasses (`bypass: []` / `remove_bypass`) | **High** (`confirmed: true`) | Changes OS proxy mode/host/PAC, bypasses all traffic, or strips bypass rules; may disrupt active connections. Recorded in undo ring. |
| `verge_update_automation`: adding or modifying `network_scenes` whose action sets `system_proxy` | **High** (`confirmed: true`) | Automatically toggles OS system proxy on network change; may briefly disrupt active connections. Recorded in undo ring. |
| `verge_update_tailscale_settings`: `enabled`, `exit_node` / `clear_exit_node` | **High** (`confirmed: true`) | Changes Tailscale outbound or full-traffic exit node; first-time login requires browser sign-in in Verge Settings. Recorded in undo ring. |
| `verge_update_network_test_config`: setting `custom_ip_provider`, or switching `ip_provider_active` from another provider to `"custom"` | **High** (`confirmed: true`) | Routes exit-IP probes to a third-party HTTPS endpoint. Recorded in undo ring. |
| `verge_update_geodata`: `kind` (`geoip` / `geosite` / `country`) | **High** (`confirmed: true`) | Downloads official Geo database and briefly reloads Mihomo core. **Not undoable** via `verge_revert_last_change`. |
| `verge_update_network_settings`: `log_level`, `unified_delay`, `ipv6`, `allow_lan: false` | **Low** | Applies directly; recorded in undo ring. |
| `verge_update_network_test_config`: `add_custom_site`, `remove_custom_site_id`, preset `ip_provider_active` (non-`custom`) | **Low** | Applies directly after public HTTP(S) URL validation; recorded in undo ring. |
| `verge_update_system_proxy`: `add_bypass`, `remove_bypass` (non-emptying, non-wildcard-all), `guard_enabled`, `guard_interval_secs`, `validate_bypass` | **Low** | Applies directly after domain validation; recorded in undo ring. |
| `verge_update_tailscale_settings`: `hostname`, `route_ips`, `magic_dns`, `subnets` | **Low** | Applies directly after domain validation; recorded in undo ring. |
| `verge_update_automation` (without adding/modifying `action.system_proxy`), `verge_update_app_settings` | **Low** | Applies directly after domain validation; recorded in undo ring. |

## 3. Fast Troubleshooting Recipes

- For slow system proxy changes, call `verge_logs(source="app", level="info", limit=50)`. Look for `System proxy` entries with `phase`, `elapsed_ms`, `backend`, and `reason`. Use `source="mihomo"` for core logs or `source="tap"` for capture service logs. Omitting `source` combines App and Mihomo.
- **Website unreachable**: `verge_status` -> `verge_doctor` -> `verge_explain_rule` -> `verge_connections(host=...)` -> `verge_logs(level="warning")` -> `verge_delay_test`.
- **TUN unavailable**: check `verge_status.helper_status` first (`not_installed` / `incompatible` -> user must install or repair Helper in Verge Settings).
- **System proxy bypass issue**: `verge_get_system_proxy` -> inspect `effective_bypass` and per-service `services[]` (`partial_enabled`) -> `verge_update_system_proxy(add_bypass=[...])`.
- **Auto-switch on Wi-Fi or node failure**: `verge_get_automation` -> `verge_update_automation(upsert_scene=..., failover_policy=...)`; undo an unwanted failover via `verge_revert_failover(event_id=...)`.
- **Slow node**: `verge_proxies` -> `verge_test_group_delay(group=...)` and report measured delays; switch via `verge_select_fastest_proxy` or `verge_select_proxy` only if the user asks to switch.
- **Bad script or config edit**: pass the change's `snapshot_id` to `verge_revert_last_change` (omit `snapshot_id` only when reverting the single newest AI change; the ring buffer retains up to 5 recent reversible changes and each call reverts one snapshot).
