# Desktop privacy policy

Updated December 31, 2026. This policy covers Verge on macOS, Windows and Linux. Features vary by version and platform. The [website privacy notice](https://useverge.app/en/privacy/) covers website analytics and cookies separately.

Verge requires no Verge account. Profiles and captured traffic are stored on your device. The desktop client has no built-in service that sends usage analytics or crash reports to Verge maintainers. Network features, including scheduled tasks, contact the services described below.

## What leaves your device

- **Subscriptions and rules.** Importing or refreshing a remote profile sends its URL parameters, User-Agent and the connection's exit IP to the provider. Scheduled updates repeat these requests. Proxy lists, rules and geographic data may also be fetched from their respective sources. Choose manual refresh or remove the subscription to stop scheduled requests.
- **Routing, DNS and TUN.** Mihomo routes traffic directly or through proxies according to your rules. Destinations, proxies and DNS providers may see IP addresses, domains or content depending on the protocol and encryption. System proxy and TUN can affect other apps. Turn off system proxy, TUN or DNS overrides to stop that routing. Restrict LAN listeners and external controllers and protect their credentials.
- **Network tests and automation.** Latency tests, diagnostics, health checks and failover send requests to test destinations. IP lookups may contact [Cloudflare](https://www.cloudflare.com/privacypolicy/), [IPinfo](https://ipinfo.io/privacy-policy), [IP.SB](https://ip.sb/), [ipapi](https://ipapi.co/privacy/), [ipify](https://www.ipify.org/) or a custom service. A direct test can expose your public IP. Network scenes can read the current Wi-Fi name locally to match rules. Review test destinations, schedules and scenes in settings.
- **Updates.** Checks and downloads for Verge, Mihomo and Verge Tap contact [GitHub and its download infrastructure](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement). These services can see the exit IP, request headers and requested resources. Verge v2 checks for app updates automatically by default. You can turn this off in settings. Manual checks still contact the service.
- **Tailscale.** When you connect, authentication, device registration and networking may share account, device and connection details with the coordination service and identity provider. See the [Tailscale privacy policy](https://tailscale.com/privacy-policy) or your own service's policy.

## Traffic capture, certificates and AI tools

When you start Verge Tap, requests in scope can be recorded, paused or rewritten. HTTPS inspection requires the relevant device or app to trust the local CA. Captures can include full URLs, cookies, tokens, request and response bodies and WebSocket messages. Inspect only authorized traffic, limit capture scope and protect the CA private key. Stopping capture leaves existing records and certificate trust in place.

The optional MCP server is off by default and listens only on loopback. Authorized clients can read configuration, diagnostics and capture details within their permissions. Write access can also change settings. An AI client may pass tool results to an external model provider. Review the client's and provider's policies, revoke grants, rotate tokens or disable MCP as needed. Redaction may miss sensitive data.

## Local storage and removal

Profile files may contain subscription URLs and node passwords. Some separate credentials use Keychain on macOS and files under the user account on Windows and Linux. Protect your account, data directory and backups. Inspect diagnostics, exported profiles and screenshots before sharing them.

Profiles generally remain until deleted. Logs rotate. Capture retention depends on storage limits and the clear-on-start setting. To remove local data and system changes, follow these steps.

1. Stop capture, clear recorded flows, turn off system proxy and TUN, and revoke MCP and network access grants.
2. Remove trust for the capture CA on each device and browser where you added it. Uninstall the privileged helper separately in Verge's System settings if installed.
3. Note the data directory shown in Verge settings. Quit and uninstall the app. When you no longer need them, remove that directory, separate credentials and any exported copies. Uninstalling can leave these files behind.

Each external service controls its own retention and deletion. Contact the maintainer through the [project repository](https://github.com/zzzgydi/verge). For a sensitive or security-related report, use [private security reporting](https://github.com/zzzgydi/verge/security/advisories/new). Keep real subscriptions, keys and traffic out of public posts.
