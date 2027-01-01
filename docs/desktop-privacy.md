# Desktop privacy policy

**Verge maintainers do not provide proxy servers or relay your traffic.** The desktop app does not automatically send them your profiles, subscription URLs, proxy passwords, browsing history, network traffic, captured data, logs or diagnostic reports. It also sends no usage analytics or crash reports to the maintainers.

Verge is an open-source proxy client that runs on your device without a Verge account. Your rules determine whether your device connects directly or through a proxy. Automatic tasks such as update checks and subscription refreshes contact the sites that provide those services.

Updated January 1, 2027. This policy covers Verge on macOS, Windows and Linux. Features vary by version and platform.

## What maintainers can see

- **Information you share.** When you export diagnostics in **Settings → System**, Verge saves a file where you choose. It does not automatically submit the file to the maintainers. They can see the files, screenshots and text you share in a report. Others can see public posts too. Verge redacts some sensitive details automatically. Check the file before sharing it.
- **Download counts.** [GitHub](https://docs.github.com/en/rest/releases/assets) shows a total download count for each release asset. The count does not identify who installed or used Verge.
- **Website analytics.** The home page and guides load Google Analytics only with your consent. Maintainers can then see statistics such as page views and download clicks. The website cannot read the desktop app’s profiles or traffic. See the [website privacy notice](https://useverge.app/en/privacy/).

## Who receives network requests

Some requests start automatically in the background or when you open a page. The exit IP is the source address the recipient sees. For direct requests, this may be your network’s public IP. For proxied requests, it is usually the proxy’s exit IP.

| When a request occurs | Who receives what |
| --- | --- |
| Importing or refreshing a subscription | **Your subscription provider** receives the URL path and parameters (which may include an access token), User-Agent and exit IP. Scheduled refreshes repeat these requests. Switch to manual refresh or remove the subscription to stop them. |
| Downloading proxy lists, rule sets or geographic data | **The configured download site or GitHub** receives the requested path, headers and exit IP. Your configuration may schedule updates. |
| Visiting a website or using an app | **The destination service** receives your request and exit IP. **A proxy you use** may see the source and destination addresses and unencrypted content. |
| Resolving a domain | **The DNS provider** may receive the domain name and source IP, depending on your DNS settings and routing. |
| Opening the Test page or running network checks | **IP lookup services and test sites** see the exit IP and request headers. When cached results are missing or stale, Verge may automatically make direct and proxied requests. Latency tests, active diagnostics, health checks and Smart Failover can also contact test sites. |
| Checking for or downloading updates | **[GitHub and its download services](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement)** receive the exit IP, headers and requested resource names. After certain failures, Verge may retry without the app’s proxy. GitHub may then see your network’s public IP. |
| Connecting to Tailscale | **The coordination service and identity provider** may receive account, device and connection details during sign-in, device registration and networking. See the [Tailscale privacy policy](https://tailscale.com/legal/privacy-policy) or your self-hosted service’s documentation. |

**Update checks.** By default, Verge checks for app updates when the desktop app opens and every 24 hours while the window stays open. Turn off **Automatically check for updates** in **Settings → About** to stop these checks. Automatic checks for Mihomo and Verge Tap are off by default. You can change each in **Settings → Cores**. Manual checks still go online.

**Network tests.** Choose a service or enter a custom one in **Test → IP Detection Source**. Built-in lookups may use [Cloudflare](https://www.cloudflare.com/privacypolicy/), [IPinfo](https://ipinfo.io/privacy-policy), [ipwho.is](https://ipwhois.io/privacy), [IP.SB](https://ip.sb/), [ipapi](https://ipapi.co/privacy/) or [ipify](https://www.ipify.org/). Automatic selection may try another service if a lookup fails.

**System networking.** System proxy, TUN and DNS overrides can affect other apps. You can turn them off separately. Network scenes can read the current Wi-Fi name locally to match rules. Restrict access to LAN listeners and external controllers and protect their credentials.

## What capture and AI tools can access

**Verge Tap processes captures on your device.** It can record, pause or rewrite requests within the capture scope. HTTPS decryption requires the relevant device or app to trust the local CA certificate. Records may include full URLs, cookies, tokens, request and response bodies and WebSocket messages. Inspect only authorized traffic, limit the scope and protect the CA private key. Stopping capture leaves existing records and certificate trust in place.

**MCP is off by default and listens only on loopback when enabled.** Authorized AI clients can read profiles, diagnostics and capture details within their permissions. Even a read-only client may send results to an external model provider. Redaction can miss sensitive information. During OAuth authorization, Verge may also fetch app metadata from a URL supplied by the AI client. That site sees the exit IP and request headers.

Write access lets a client change settings. Review the policies of the AI client and model provider. You can revoke grants, rotate tokens or disable the service in **Settings → MCP**.

## Local storage and removal

Verge stores profiles and capture records on your device. Profile files can contain subscription URLs and proxy passwords. Some credentials are stored separately in Keychain on macOS or in files under your user account on Windows and Linux. Protect the data directory and your backups.

Profiles generally remain until you delete them. Logs rotate. Capture retention depends on storage limits and the clear-on-start setting. Uninstalling can leave files and system settings behind. To clean up, follow these steps.

1. Stop capture, clear recorded flows, turn off the system proxy and TUN, and revoke MCP and Tailscale access.
2. Remove trust for the capture CA on each device and browser where you added it. If you installed the privileged helper, uninstall it separately in **Settings → System** in Verge.
3. Note the data directory shown in Verge settings. Quit and uninstall the app. When you no longer need them, remove that directory, separately stored credentials and exported copies.

Each external service decides how it retains and deletes the data it receives. Contact the maintainers through the [project repository](https://github.com/zzzgydi/verge). For sensitive or security-related reports, use [private security reporting](https://github.com/zzzgydi/verge/security/advisories/new). Keep real subscriptions, keys and traffic out of public posts.
