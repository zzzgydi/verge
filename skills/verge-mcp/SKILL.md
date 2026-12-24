---
name: verge-mcp
description: Operate Verge's local Streamable HTTP MCP server safely to inspect redacted Clash/Mihomo profiles (active or inactive), author and sandbox-preview Boa JS transform scripts, add custom proxy nodes or routing rules, adjust network settings with disconnect-risk confirmation, and roll back recent AI changes.
---

# Verge MCP Operational Guide

Use this skill whenever the user asks to inspect, troubleshoot, edit, or automate Verge's Mihomo profiles, JS transform scripts, routing rules, proxy groups, or network settings through the Verge MCP server.

## 1. Standard End-to-End Workflow

1. **Inspect redacted state first**
   - Call `verge_profiles` to list all saved profiles (active and inactive) and check each profile's `id`, `name`, `source_kind` (`local` vs `remote`), and `is_active`.
   - Call `verge_get_profile_detail` (supports `profile_id` or `name`, plus optional `section` such as `"proxies"`, `"proxy-groups"`, `"rules"`, `"dns"` for large configs) to inspect the redacted YAML and current JS script.
   - Call `verge_get_global_layers` when checking global MergeConfig overrides, the global JS script, non-secret network settings, or `undo_history_count`.
   - Never ask the user to paste secrets unless they are creating a brand-new node; all read/preview outputs automatically scrub passwords, UUIDs, private keys, passphrases, `tuic-server`/`users`, `authentication`, controller secrets, provider headers, and subscription URLs.

2. **Pick the right editing layer (`local` vs `remote` vs global)**
   - **`local` profile**: prefer direct YAML editing via `verge_update_profile_yaml` (or create a fresh local profile with `verge_create_local_profile`). When editing an existing profile, **keep `[REDACTED]` / `[REDACTED_URL]` on unchanged existing nodes, providers, and top-level sensitive keys**—Verge automatically restores their real credentials on disk—and supply real credentials only for newly added or renamed entries. Any unresolved `[REDACTED]` placeholder (including in `verge_create_local_profile`) is rejected before writing.
   - **`remote` subscription profile**: prefer `verge_set_profile_script` so subscription refreshes never overwrite the user's changes. If you call `verge_update_profile_yaml` on a remote profile without `allow_remote_overwrite: true`, Verge returns soft guidance (`needs_confirmation: true`, `recommended_tool: "verge_set_profile_script"`). Only pass `allow_remote_overwrite: true` if the user explicitly confirms they want to overwrite the subscription YAML directly.
   - **Cross-profile rules / settings**: use `verge_add_rule` (with `dry_run: true` first) for pinned routing rules, `verge_merge_apply` for safe top-level MergeConfig keys, or `verge_set_global_script` for logic shared across all profiles.

3. **Sandbox-preview every JS script before applying**
   - Always call `verge_preview_script` (`scope: "profile"` or `"global"`, `profile_id`, `script`, `enabled`) BEFORE calling `verge_set_profile_script` or `verge_set_global_script`.
   - `verge_preview_script` executes the script in Verge's Boa 0.22 sandbox, validates the merged result with `mihomo -t`, and returns `console_logs`, `warnings`, and a redacted structured `diff` (`proxies_added/removed/modified`, `proxy_groups_*`, `rules_added/removed_sample`, `diff_preview`) without modifying disk.
   - Do not apply a script until `mihomo_valid` is `true` and all warnings are understood.

4. **Use Agent-side soft confirmation for destructive or connectivity-affecting actions**
   - `verge_delete_profile` (`destructiveHint: true`) and high-impact `verge_update_network_settings` (`destructiveHint: true`: changes to `mixed_port`, `system_proxy_enabled`, `tun_enabled`, `dns_override_enabled`, active `dns_yaml`, or enabling `allow_lan`) default to `confirmed: false`.
   - Call them first without `confirmed: true` to receive `{ needs_confirmation: true, risk, impact_warning, changes_summary }` without mutating state.
   - Present the exact changes and disconnect/irreversibility warning clearly to the user in chat. Only re-call with `confirmed: true` after explicit user confirmation.
   - Low-risk network settings (`log_level`, `unified_delay`, `ipv6`, disabling `allow_lan`) apply directly without requiring an extra confirmation round-trip.

5. **Summarize concisely & mention rollback**
   - After any write completes, report in plain language:
     - What changed (target profile/layer, added nodes/rules/settings).
     - Whether Mihomo reloaded (`reloaded: true/false`).
     - Rollback availability: Verge keeps a bounded ring buffer of the **5 most recent AI changes** (`verge_revert_last_change`, optional `snapshot_id`), leaving zero `.bak` files on disk. Note that `verge_delete_profile` is permanent and cannot be undone via `verge_revert_last_change`.

## 2. Boa JS `main(config)` Safe Script Templates

Verge runs profile and global scripts in an isolated Boa 0.22 worker subprocess:
- Entry point: `function main(config, profileName, context)` (`context` has `{ profileId, apiVersion: 1 }`).
- Pipeline order: `source YAML -> global Merge -> global script -> profile script -> network overrides -> runtime controller/TUN`.
- **Hard sandbox rules**: no filesystem/network/timers/modules; no `async`/Promises; do not leave `undefined`, `NaN`, `Infinity`, cycles, or accessors in the returned object; script size ≤ 256 KiB; 5-second timeout; fixed Unix-epoch clock.

### Template A: Append Custom Proxy Nodes & Attach to Proxy Groups

```javascript
function main(config, profileName, context) {
  const next = Object.assign({}, config || {});
  const proxies = Array.isArray(next.proxies) ? next.proxies.slice() : [];
  const customNodes = [
    {
      name: "My-Custom-Node",
      type: "ss",
      server: "example.net",
      port: 443,
      cipher: "aes-256-gcm",
      password: "replace-with-user-password",
      udp: true,
    },
  ];

  const existingNames = new Set(
    proxies.filter((item) => item && typeof item.name === "string").map((item) => item.name)
  );
  for (const node of customNodes) {
    if (!existingNames.has(node.name)) {
      proxies.push(node);
      existingNames.add(node.name);
    }
  }
  next.proxies = proxies;

  const targetGroups = new Set(["PROXY", "Auto"]);
  const addedNames = customNodes.map((node) => node.name);
  const groups = Array.isArray(next["proxy-groups"]) ? next["proxy-groups"] : [];
  next["proxy-groups"] = groups.map((group) => {
    if (!group || typeof group !== "object" || !targetGroups.has(group.name)) {
      return group;
    }
    // Preserve groups using `use` (proxy-providers) or `proxies` safely.
    const members = Array.isArray(group.proxies) ? group.proxies.slice() : [];
    for (const name of addedNames) {
      if (!members.includes(name)) {
        members.unshift(name);
      }
    }
    return Object.assign({}, group, { proxies: members });
  });

  return next;
}
```

### Template B: Prepend Custom Routing Rules (RuleProviders-Compatible)

```javascript
function main(config, profileName, context) {
  const next = Object.assign({}, config || {});
  const existingRules = Array.isArray(next.rules) ? next.rules.slice() : [];
  const pinned = [
    "DOMAIN-SUFFIX,openai.com,PROXY",
    "DOMAIN-SUFFIX,anthropic.com,PROXY",
    "DOMAIN-SUFFIX,internal.corp,DIRECT",
  ];

  // Avoid duplicates and keep rule-providers intact.
  const seen = new Set(existingRules);
  const toPrepend = pinned.filter((rule) => !seen.has(rule));
  next.rules = toPrepend.concat(existingRules);

  // If adding a RULE-SET rule, verify the provider exists in `rule-providers`.
  const providers = next["rule-providers"];
  if (providers && typeof providers === "object" && providers["custom-direct"]) {
    const ruleSetLine = "RULE-SET,custom-direct,DIRECT";
    if (!next.rules.includes(ruleSetLine)) {
      next.rules.unshift(ruleSetLine);
    }
  }

  return next;
}
```

### Template C: Global Script Scoped by Profile Name / ID

```javascript
function main(config, profileName, context) {
  const next = Object.assign({}, config || {});
  // Apply universally: ensure tcp-concurrent is enabled.
  next["tcp-concurrent"] = true;

  // Optionally customize only a specific profile without touching others.
  if (context && context.profileId === "work-vpn") {
    const rules = Array.isArray(next.rules) ? next.rules.slice() : [];
    const corpRule = "DOMAIN-SUFFIX,corp.example.com,DIRECT";
    if (!rules.includes(corpRule)) {
      rules.unshift(corpRule);
    }
    next.rules = rules;
  }

  return next;
}
```

## 3. Network Settings Risk Checklist & Troubleshooting

| Setting | Risk Level | Impact & Guidance |
| --- | --- | --- |
| `mixed_port` | **High** (`confirmed: true`) | Changes local HTTP/SOCKS listen port; existing connections and this AI session may drop briefly. |
| `system_proxy_enabled` | **High** (`confirmed: true`) | Rewrites OS proxy settings; may interrupt active connections or AI API calls. |
| `tun_enabled` | **High** (`confirmed: true`) | Rebuilds OS routing table via TUN interface; requires running core and non-dev channel. |
| `dns_override_enabled` / active `dns_yaml` | **High** (`confirmed: true`) | Alters DNS resolution path; invalid or unreachable nameservers can cause temporary DNS outage. |
| `allow_lan: true` | **High** (`confirmed: true`) | Exposes local proxy listener to other devices on the LAN. |
| `log_level`, `unified_delay`, `ipv6`, `allow_lan: false` | **Low** | Safe to apply directly without extra confirmation. |

### Fast Troubleshooting Recipes
- **Website unreachable**: `verge_status` -> `verge_doctor` -> `verge_explain_rule` -> `verge_connections(host=...)` -> `verge_logs(level="warning")` -> `verge_delay_test`.
- **Slow node**: `verge_proxies` -> `verge_test_group_delay(group=...)` -> `verge_select_fastest_proxy` or `verge_select_proxy`.
- **Bad script or config edit**: immediately call `verge_revert_last_change` (reverts up to 5 recent changes cleanly).
- **Inspecting huge profiles**: call `verge_get_profile_detail` once to see `top_level_keys`, then re-call with `section: "proxy-groups"` or `section: "rules"` to filter the output (still bounded by `max_chars`; raise `max_chars` up to `262144` if `yaml_truncated` is still `true`).
