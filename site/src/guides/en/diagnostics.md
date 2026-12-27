---
title: Troubleshooting
description: Start by checking whether one site is failing or the whole connection is down.
---

## One website won’t load

Open **Connections**, refresh the page and search for its domain. Select a connection to see the rule and the actual outbound node.

- **Unexpected route.** Run **Test → Route Probe** for the domain. If the matching rule needs an exception, [pin a route](/en/docs/routing/).
- **Still using the old node.** Existing connections can keep using their original route. Disconnect just that entry and reload the page.
- **No matching connection.** Check whether the app uses the system proxy and whether the domain is on the bypass list. Reopen the app to force a new connection if necessary.

## Several websites won’t load

Compare direct and proxied access in **Test → IP & Sites**. If both fail, check your network and DNS. Try another test site in case the target is down. If only the proxy fails, check the active profile, core and system proxy in **Overview**.

Click **Network diagnostics** to check these settings together. Active probes require permission. They use a small amount of traffic to reach test endpoints at Google and Cloudflare and may influence automatic group selection.

If Verge suggests a switch, review the group and proposed node before confirming. Retry the site that originally failed after switching.

## Find the right logs

Open **Logs**, choose a source and look for warnings or errors from the time you reproduced the problem.

| Problem | Source |
| --- | --- |
| DNS, matching rules or connecting to nodes | Mihomo |
| Applying system proxy settings or using the app | App |
| Capture component failures | Tap |

To share a report, export diagnostics in **Settings → System**. Review the file first and remove subscription links, credentials, private hostnames and personal paths.
