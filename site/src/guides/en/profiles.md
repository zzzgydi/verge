---
title: Profiles and overrides
description: To keep a domain on a direct route across subscription updates, store the rule separately in an override.
---

## Choose a profile source

Under **Profiles → List → My Profiles**, select a profile and click **Set as Active**. The profile marked **In Use** controls routing.

- **Remote** profiles fetch YAML from a subscription URL. Click **Update Now** beside the source to refresh it. Use **More → Edit details** to change the name, URL, update interval or User-Agent. Leave the interval blank for manual updates.
- **Local** profiles can be edited in **Full YAML**. Remote profiles also allow source edits, but the next refresh overwrites them.
- **Composed** profiles use the nodes, proxy groups and routing rules you choose. Verge saves the recipe so you can edit it or generate the profile again.

Click **Update all subscriptions** to download remote profiles one at a time, with the active subscription last. Verge skips subscriptions already updating and continues after individual failures. Check the results in the list and click **Update Now** on a failed subscription to retry. The adjacent refresh button reloads the local list and overrides only.

## Compose a profile from the Node Pool

1. Open **Profiles → Node Pool**. Click **Import Node** and paste a proxy URI or Mihomo proxy YAML. The pool also lists static nodes from subscriptions and local profiles. Live provider entries are read-only.
2. Use **Batch Delay** to test selected nodes. With no selection, it tests the filtered results. Use **Probe IP** on a manual or static node to check its exit address.
3. Click **Compose Profile**. Pick nodes and give each route a unique alias. To route through a relay, select it under **Dialer** for the exit node. Set up groups and routing. Manage reusable rule sets under **Rules → Rule Sets**.
4. Click **Preview YAML**, review it, then click **Generate Profile**. Return to the list and set the new profile as active.

If you haven’t set a custom listener, the generated profile includes `mixed-port: 7897` for HTTP and SOCKS. Override it in **Settings → Network → Proxy port**.

Editing a static subscription node creates a manual copy. Existing references still point to the original. After editing a manual node, click **Apply changes** to refresh pipelines that reference its ID. Composed profiles store copies of nodes. Click **Regenerate** to bring in changes. This overwrites manual edits to **Full YAML**.

## Keep rules across refreshes

**Global Merge** affects every profile. **Profile Merge** affects only the selected profile. Each runs a pipeline of ordered steps. You can turn off a single step or the entire pipeline.

To route `example.com` and its subdomains directly, open **Profile Merge → Steps**. Choose **Add Step → Prepend Rules** and enter this line in the rules field.

```text
DOMAIN-SUFFIX,example.com,DIRECT
```

Click **Apply**, then **Preview**. Save the result and check that the pipeline is enabled. You can also edit the pipeline in **Raw YAML**. This example shows a complete pipeline with one step. Keep any other steps you already have.

```yaml
version: 1
steps:
  - id: direct-example
    name: Example
    enabled: true
    op: prepend-rules
    with:
      rules:
        - DOMAIN-SUFFIX,example.com,DIRECT
```

[Pinning a route in Connections](/en/docs/routing/) updates the **Pinned Routes** step of the active profile. Pinning leaves a disabled pipeline off.

## Apply a rule conditionally

Use **Global Script** or **Profile Script** when a rule depends on the input. For example, the function below adds a direct route only for a profile named “Everyday”. Use this instead of the YAML above if you need that condition.

```javascript
function main(config, profileName) {
  if (profileName !== "Everyday") return config;
  config.rules = [
    "DOMAIN-SUFFIX,example.com,DIRECT",
    ...(config.rules ?? []),
  ];
  return config;
}
```

Click **Preview result** to check the output. For a new script, click **Publish**, then turn on **Enabled**. Publishing and enabling are separate actions.

- With the script disabled, **Save** only updates the draft.
- With the script enabled, **Save** publishes and applies your changes. Choose **Save draft** to keep the running version unchanged.

Scripts run synchronously in a local sandbox with a five-second limit and no access to files or the network. Return a plain object containing JSON-compatible values. Avoid `async` and promises.

## Which changes take effect last?

Verge starts with the remote, local or composed source YAML. It runs **Global Merge → Profile Merge → Global Script → Profile Script** in that order. A JS step inside a pipeline runs at its position in the sequence. Verge then adds system settings such as ports, DNS, TUN and capture rules. Mihomo validates and loads the result.

If the result looks wrong, compare **Merged Preview** with **Runtime Config**. Disable the step you just edited and check again. Look in [Logs](/en/docs/diagnostics/) for validation errors.
