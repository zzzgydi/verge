# Profile scripts

Use **Profiles → Global Script** to transform every profile, or select a profile and open **Profile Script** to change just that one. A script can add rules or adjust groups while keeping the original YAML intact across subscription refreshes.

```javascript
function main(config, profileName, context) {
  config.rules = ["DOMAIN,example.com,DIRECT", ...(config.rules ?? [])];
  console.log(profileName, context.profileId);
  return config;
}
```

Verge calls `main` with the configuration object, the profile name and `{ profileId, apiVersion: 1 }`. You can omit unused trailing arguments. Return a plain object containing JSON-compatible values. The worker rejects promises, accessors, cycles, `undefined`, non-finite numbers and unsafe integers. Input YAML must use string keys and contain no tagged values.

## Preview, Publish & Enable

A script has a published version, an optional draft and an independent **Enabled** switch. The editor opens the saved draft when one exists.

1. Select **Preview result** to inspect the transformed YAML and console output. For a global script, choose the profile to preview. A profile script always previews its own profile.
2. With the script disabled, **Save** stores a draft. **Publish** checks the editor revision, tests the script against affected profiles and replaces the published version. Publishing a new or disabled script leaves it off.
3. Turn on **Enabled** to run the published version. The switch preserves both the published script and any draft.
4. While enabled, **Save** publishes and applies edits. Use **Save draft** to keep the running version unchanged.

Applying a script validates affected profiles with Mihomo. If the running profile is affected, Verge reloads it and checks core health. A failed apply triggers rollback. If the script changed elsewhere before publication, reload the editor and review the changes.

## Execution Order

The [configuration compiler](architecture.md#six-stage-runtime-configuration-pipeline) runs the global pipeline, then the profile pipeline, then the standalone global and profile scripts. Network overrides and managed runtime settings come last. A desktop script preview includes network overrides. Activation also requires Mihomo validation.

For JavaScript that must run between other pipeline steps, add an `op: js` step. It runs at its position in the pipeline, independently of the standalone script switches.

```yaml
version: 1
steps:
  - id: add-example-rule
    name: Add example rule
    op: js
    with:
      code: |
        function main(config) {
          config.rules = ["DOMAIN,example.com,DIRECT", ...(config.rules ?? [])];
          return config;
        }
```

Choose exactly one of `with.code` or `with.file`. The daemon resolves a UTF-8 script file relative to `profiles/` for a global step or `profiles/<id>/` for a profile step. For example, `file: scripts/route.js` in profile `office` reads `profiles/office/scripts/route.js`. Use a dedicated file so the step stays independent of the editor's drafts and published scripts.

## Storage & Privacy

| Scope | Published | Draft |
| --- | --- | --- |
| Global | `profiles/global-script.js` | `profiles/global-script.draft.js` |
| Profile | `profiles/<id>/script.js` | `profiles/<id>/script.draft.js` |

The daemon stores enable switches in `profiles/profiles.json`. It caches compiled YAML and console output in `runtime/compiled/<id>/`. Cache inputs include the profile name, source YAML, active pipelines, referenced nodes and script contents, including files loaded by JavaScript steps. Network overrides apply after the cached result.

Desktop scripts can read credentials present in their input. Review scripts before enabling them and avoid logging secrets. The [MCP script preview](cli-and-mcp.md) redacts credentials before execution and leaves the compilation cache unchanged.

## Runtime Limits

Boa 0.22 runs synchronously in a short-lived worker with no filesystem, network, process, timer or module-loading APIs. The clock is fixed at the Unix epoch. The worker never drains Promise jobs.

Each worker has a five-second timeout. Each pipeline JavaScript step runs separately, so a profile with several steps can take longer. On macOS the parent also samples resident memory against a soft 256 MiB limit.

| Resource | Limit |
| --- | --- |
| Script source | 256 KiB per script |
| Worker input | 12 MiB |
| JSON result | 4 MiB |
| Serialized preview | 8 MiB |
| Console output | 256 records and 64 KiB per worker |
