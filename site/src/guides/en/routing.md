---
title: Modes, rules and TUN
description: First check whether your app sends a request to Verge. Then check how Verge chooses an outbound route.
---

## Choose a mode

Switch modes at the bottom of **Overview**. Modes affect only traffic that reaches Verge.

- **Rule** works well for everyday use. Mihomo reads rules from top to bottom. The first match sends the request directly, through a group, or to a blocking policy.
- **Global** sends traffic to a single outbound. Choose a node for GLOBAL in **Proxies** to check whether routing rules are causing a problem.
- **Direct** skips proxy nodes. Switch back to Rule to restore routing, including rules for capture and Tailscale.

## Test and switch nodes

Select a group in **Proxies** and click **Test group**. In a manual group, choose a node yourself or click **Fastest** after testing. Automatic and fallback groups follow their own selection policies.

A latency test measures access to its test target. To check a specific site, enter the domain in **Test → Route Probe** and run the probe. Look at both the matched rule and the outbound chain.

## Pin a route for one site

Suppose a site that should use a direct connection goes through a proxy.

1. Select Rule mode. Visit the site, find its domain in **Connections** and select a matching entry.
2. Click **Pin route**. Choose **Exact domain** and select the direct policy. Choose **Domain suffix** only if you want to include subdomains.
3. Review the preview, click **Apply rule** and open a new connection to check the result.

Verge saves the rule in the **Pinned Routes** step of the active profile’s [Profile Merge](/en/docs/profiles/). If the pipeline is off, enable it before testing with a new connection. To revert the last pin, click **Undo** in the notification.

## Use the proxy in a terminal

Click the copy button next to **Overview → Listen port** or **Settings → Network → Proxy port**. Review and run the command in your terminal. The proxy variables apply to that session and the programs you start from it.

On Windows the buttons and tray menu copy a PowerShell command. For Git Bash, hold **Shift** while clicking either button in the window. On macOS and Linux the default is an `export` command for Bash and Zsh.

## When to use TUN

Start with **System Proxy** for browsers and other apps that respect system settings. Consider TUN for apps that ignore these settings or need UDP. TUN changes system routing, so choose a time when a brief interruption is acceptable.

1. In **Settings → System**, install, upgrade or repair the helper as prompted. This requires separate system authorization. Then open **Settings → Network**.
2. Enable Mihomo DNS. You can omit `fake-ip-range`. If you set it explicitly, use `198.18.0.1/16`. Builds after v0.2.1-beta.2 also accept `198.18.0.1/15`. The built-in DNS override template also works. Open the DNS dialog under **Settings → Network** and switch to **Effective DNS** to inspect merged upstreams, `nameserver-policy`, `fake-ip-filter`, their config sources, and per-domain resolution (or run `verge-gpui cli explain-dns [domain]`).
3. Enable **TUN Mode**. You can usually turn off System Proxy to avoid overlapping routes. Reopen the app and check **Connections**.

TUN starts off by default. Enable **Restore TUN on startup** under **Settings → Network** to resume TUN with the same profile after a normal exit. Check for warnings, since traffic may go direct if recovery fails. On macOS you can also toggle TUN from the status menu. During an in-app update, Verge tries to restore TUN if it was active. Check its status afterward. Turn TUN off before changing IPv6 settings.
