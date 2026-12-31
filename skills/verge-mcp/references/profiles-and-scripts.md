# Profiles, Global Layers & Boa JS Scripts

Load this reference when inspecting or editing Clash/Mihomo profiles, routing rules, global merge layers, or Boa JS transform scripts.

## 1. Inspecting Profiles & Global Layers

- `verge_profiles`: lists all saved profiles (active and inactive) with `id`, `name`, `source_kind` (`local`, `remote`, or `composed`), and `is_active`.
- `verge_get_profile_detail`: accepts `profile_id` or `name`. For large profiles, call once to inspect `top_level_keys`, then re-call with `section` (e.g. `"proxies"`, `"proxy-groups"`, `"rules"`, `"dns"`) to filter output. Output is still bounded by `max_chars`; raise `max_chars` up to `262144` if `yaml_truncated` is `true`. Also returns 3-state script metadata (`script_enabled`, `script_has_published`, `script_has_draft`, `script_revision`).
- `verge_get_composition`: inspects a `composed` profile's stored `composed.yaml` recipe (with `verge-merge` and group URLs recursively redacted), `has_previous_snapshot`, and unified-pool `missing_node_ids`.
- `verge_rulesets_list`: lists built-in and custom Rule Sets (URLs redacted, local paths omitted), composed-profile `references`, `unreadable` composed recipes, and the 4 built-in routing `templates` (`basic`, `domestic`, `on_demand`, `custom`).
- `verge_get_global_layers`: returns global MergeConfig overrides, 3-state global JS script metadata (`global_script_enabled`, `global_script_has_published`, `global_script_has_draft`, `global_script_revision`), persisted redacted `dns_yaml` (returned even when `dns_override_enabled` is `false` so you can read before editing), non-secret network settings, and `undo_history_count`.
- **Automatic scrubbing**: profile/config reads and previews scrub recognized sensitive fields—passwords, UUIDs, private keys, inline PEM TLS keys, passphrases, `tuic-server`/`users`, `authentication`, controller secrets, provider headers, and subscription URLs—and scripts pass through text redaction. Returned text can still retain unrecognized sensitive data, so avoid embedding raw secrets in scripts or YAML.

## 2. Editing Layers & Redaction Contract

- **`local` profile (`verge_update_profile_yaml` / `verge_create_local_profile`)**
  - Prefer direct YAML editing on `local` profiles.
  - When updating an existing profile, **keep `[REDACTED]` / `[REDACTED_URL]` on unchanged existing nodes, providers, and top-level sensitive keys**—Verge restores their real credentials on disk automatically.
  - Supply real credentials only for newly added or renamed entries (never solicit existing secrets in chat unless the user is creating a brand-new node). Any unresolved `[REDACTED]` placeholder (including in `verge_create_local_profile`) is rejected before writing.
- **`remote` subscription profile (`verge_set_profile_script` preferred)**
  - Prefer `verge_set_profile_script` so subscription refreshes never overwrite user changes.
  - Calling `verge_update_profile_yaml` on a remote profile without `allow_remote_overwrite: true` mutates nothing and returns `{ needs_confirmation: true, recommended_tool: "verge_set_profile_script", impact_warning }`. Pass `allow_remote_overwrite: true` only after the user explicitly confirms overwriting the subscription YAML.
- **`composed` profile & Rule Sets (`verge_compose_profile` / `verge_regenerate_composed_profile` / `verge_ruleset_upsert` / `verge_ruleset_delete`)**
  - Always inspect with `verge_get_composition` and preview with `dry_run: true` before saving or regenerating. Unlike `verge_update_profile_yaml`, `verge_compose_profile` does **not** restore `[REDACTED]` / `[REDACTED_URL]` placeholders—if `verge_get_composition` contains redacted `verge-groups` URLs or `verge-merge` credentials, do not blindly round-trip them via `verge_compose_profile` (use `verge_regenerate_composed_profile` after updating pool nodes, or ask the user to edit in Verge desktop / supply unredacted values).
  - Editing `source.yaml` directly on a `composed` profile via `verge_update_profile_yaml` does not modify `composed.yaml` and will be overwritten on the next regeneration (which rotates `source.yaml` into `previous.yaml`).
  - `verge_ruleset_upsert` accepts `inline` (`format: "yaml"`) or public `http` URLs; local `file` sources and built-in/desktop-file overwrites are rejected. `verge_ruleset_delete` requires `confirmed: true` and blocks deletion when referenced by any composed profile.
- **Cross-profile rules, Pipeline toggle & 3-state Scripts**
  - `verge_add_rule` (call with `dry_run: true` first) for pinned routing rules on the **currently active** profile only (for inactive profiles, use `verge_pipeline_upsert_step` with `prepend-rules`).
  - `verge_pipeline_get` (returns scope-isolated `warnings` + `revision`), `verge_pipeline_preview`, `verge_pipeline_upsert_step`, `verge_pipeline_remove_step`, `verge_pipeline_reorder`, and `verge_pipeline_set_enabled` (toggles enabled state without clobbering `pipeline.yaml` comments) for structured 9-op pipelines.
  - `verge_merge_apply` for safe top-level MergeConfig keys.
  - `verge_set_global_script` / `verge_set_profile_script` saves + publishes + enables when `enabled: true` (when `enabled: false`, it disables execution while saving the new script only as a draft and preserving any previously published script); for orthogonal 3-state control, use `verge_save_script_draft` -> `verge_publish_script_draft` (requires `expected_revision` CAS; preserves current `enabled` state) -> `verge_set_script_enabled` (On/Off toggle on the published script).
- **Deleting a profile (`verge_delete_profile`)**
  - Carries `destructiveHint: true` and defaults to `confirmed: false`. Call without `confirmed: true` first, show the impact preview in chat, and re-call with `confirmed: true` only after explicit approval. Permanently deletes a non-active profile and **cannot be undone** via `verge_revert_last_change`.

## 3. Boa 0.22 JS Sandbox & Preview Workflow

Verge runs profile and global scripts in an isolated Boa 0.22 worker subprocess:
- **Entry point**: `function main(config, profileName, context)` where `context` is `{ profileId, apiVersion: 1 }`.
- **Pipeline order**: `source YAML -> global Merge -> profile Merge -> global script -> profile script -> network overrides -> runtime controller/TUN`.
- **Hard sandbox rules**:
  - No filesystem, network, timers, or module imports.
  - No `async` functions or Promises.
  - Do not leave `undefined`, `NaN`, `Infinity`, cycles, or accessors in the returned object.
  - Script size <= 256 KiB; 5-second timeout; fixed Unix-epoch clock.

**Mandatory preview before saving**:
1. Call `verge_preview_script` with `scope: "profile"` or `"global"`, `profile_id`, `script`, and `enabled`.
2. Inspect `mihomo_valid`, `console_logs`, `warnings`, and the redacted structured `diff` (`proxies_added/removed/modified`, `proxy_groups_*`, `rules_added/removed_sample`, `diff_preview`).
3. Call `verge_set_profile_script` or `verge_set_global_script` only after `mihomo_valid` is `true` and all warnings are understood.

## 4. Safe `main(config)` Script Templates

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
