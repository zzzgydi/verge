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

Verge adds the rule at the top of the active profile’s [Profile Merge](/en/docs/profiles/). You can remove it there later.

## When to use TUN

Start with **System Proxy** for browsers and other apps that respect system settings. Consider TUN for apps that ignore these settings or need UDP. TUN changes system routing, so choose a time when a brief interruption is acceptable.

1. In **Settings → Network**, follow any prompts to install or repair the helper. On some platforms you manage it in **Settings → System**.
2. Enable Mihomo DNS. You can omit `fake-ip-range`. If you set it explicitly, use `198.18.0.1/16`. The built-in DNS override template also works.
3. Enable **TUN Mode**. You can usually turn off System Proxy to avoid overlapping routes. Reopen the app and check **Connections**.

TUN starts off when Verge restarts. Turn TUN off before changing IPv6 settings.
