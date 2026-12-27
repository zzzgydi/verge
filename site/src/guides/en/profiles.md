---
title: Profiles and overrides
description: To keep a domain on a direct route across subscription updates, store the rule separately in an override.
---

## Update a subscription

In **Profiles**, find the card marked **In Use**. Click **Update** to fetch the latest subscription. Open **Edit** to change its URL or update interval. Leave the interval blank to update manually.

You can inspect the source in **Full YAML**. The next refresh can overwrite changes there, so keep custom rules in a separate merge layer.

## Choose where to apply a rule

- **Global Merge** at the top of **Profiles** applies to every profile.
- **Profile Merge** on a card applies only to that profile. It also stores rules added with [Pin route in Connections](/en/docs/routing/).

You can switch off either layer without deleting its contents. For example, the following override routes `example.com` and its subdomains directly.

```yaml
prepend-rules:
  - DOMAIN-SUFFIX,example.com,DIRECT
```

Click **Preview draft** to check the merged output before clicking **Save**.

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

Click **Preview result** to check the generated YAML. **Save** keeps a draft. **Save and enable** validates the change and reloads the active profile. **Disable** stops applying the script but keeps the draft.

Scripts run locally with a five-second limit and no access to files or the network. Return a plain configuration object. Asynchronous functions and promises are unsupported.

## Which changes take effect last?

Whenever you activate, reload, or switch a profile, Verge builds the final running configuration in this order:

1. Source YAML (remote subscription or local file)
2. **Global Merge**
3. **Profile Merge**
4. **Global Script**
5. **Profile Script**
6. **System Inject** (settings from **Settings → Network** such as proxy port, DNS override, TUN, Tailscale, and on-demand MitM capture rules)

If the result looks wrong, compare **Merged Preview** and **Runtime Config**. Turn off the layer you just edited and check again. Look in [Logs](/en/docs/diagnostics/) for validation errors.
