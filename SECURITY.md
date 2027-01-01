# Security Policy

## Supported Versions

Security fixes target the `0.2.x` release series on macOS 15+ (Apple Silicon). The project also builds Windows and Linux packages for x86_64 and ARM64. Reports for those builds are welcome. Please include your Verge version, operating system, architecture and installation format.

## Reporting a Vulnerability

Please **do not** report security vulnerabilities through public GitHub Issues, Discussions, or Pull Requests.

Use [GitHub Security Advisories](https://github.com/zzzgydi/verge/security/advisories/new) to report privately. Remove credentials, real subscriptions and captured traffic from examples. Include the following details.

- A description of the vulnerability and affected component (GUI, daemon IPC, privileged TUN helper, local MCP server, profile script sandbox, or updater).
- Reproduction steps or a minimal proof of concept.
- Your assessment of impact and any suggested mitigation.

We aim to acknowledge reports within 72 hours and coordinate a fix and disclosure timeline with the reporter.

## Security Architecture & Boundaries

### 1. Desktop IPC and privileged helper

The GUI and daemon run under your account. Desktop IPC uses protocol v13 over a private Unix socket on macOS and Linux, or loopback TCP with a 256-bit session token on Windows. Restart both processes after upgrading.

The optional `verge-helper` uses a separate protocol (v3). Installing, upgrading or removing the helper requires administrator authorization. Its service version is independent of the desktop version.

- **macOS and Linux** — The helper leases a TUN file descriptor to an unprivileged Mihomo process. The lease ends when the connection closes. The helper socket at `/var/run/verge-helper.sock` has mode `0600` and belongs to the installing user. The helper checks the peer UID using `getpeereid` on macOS or `SO_PEERCRED` on Linux and accepts the installing UID or root. The macOS helper also supports validated system proxy and PAC changes.
- **Windows** — For TUN, the `VergeHelper` service runs an elevated copy of Mihomo under a local named-pipe lease. The pipe ACL grants access to the installing user, administrators and LocalSystem. The service verifies its protected copy of Mihomo against the install-time SHA-256 digest before launch and ties its lifetime to the lease through a Windows Job Object.

The helper trusts the local account. Other processes running as the installing user can request the operations exposed by the helper without a new administrator prompt for each request.

### 2. Local Streamable HTTP + OAuth 2.1 MCP Server

- Disabled by default. Enable it in **Settings → MCP**.
- Binds strictly to loopback (`127.0.0.1:<port>`, default `31415`) and never listens on LAN interfaces.
- Defaults to **Read-only** mode (`verge:read`). Write operations additionally require enabling **Read & Write** mode in Verge Settings and holding `verge:write` scope.
- Authenticates via OAuth 2.1 (PKCE `S256`, Dynamic Client Registration, CIMD, refresh token rotation with replay protection) with **native Verge desktop approval** so background processes cannot silently authorize themselves, or via an optional revocable Static Bearer Token.
- Certain destructive and connectivity-affecting operations return an impact preview and require the client to resubmit with `confirmed: true`. The client is responsible for obtaining user consent. See [CLI and MCP](docs/cli-and-mcp.md) for the per-tool rules.
- MCP tools cannot manage MCP credentials, grants, audit logs or server settings, install or remove the helper, quit or restart Verge, install Verge or core updates, edit the external controller or read its secret, set low-level TUN parameters, import or export settings or diagnostics on disk, reset settings scopes or change `launch_at_login`.

### 3. Credential Storage & Redaction

- macOS stores the external controller secret in Keychain. Windows and Linux use files under the user account for some credentials. Protect the data directory and backups, including profile YAML, capture data and the local CA private key. See [Desktop privacy](docs/desktop-privacy.md).
- Logs, diagnostics and MCP inspection tools redact known sensitive values and fields. The MCP pipeline view omits YAML comments and masks inline JavaScript. Clients can still read user-authored script text and Tap rules through dedicated tools. Keep secrets out of scripts and rules, and inspect output before sharing it.

### 4. Sandboxed Profile Scripts

Profile, global and pipeline JavaScript transforms run inside an isolated Boa 0.22 worker subprocess with no filesystem, network, process, timer, or module-loading host APIs, a fixed Unix-epoch clock, a 5-second timeout, and bounded script/input/output sizes.

### 5. Integrity and updates

The Verge 0.2.x app updater accepts a single detached ML-DSA-65 signature per manifest. It uses the public key embedded at build time to verify `stable.json.sig` or `beta.json.sig` against the corresponding JSON file. Verification uses pure ML-DSA-65 with an empty context and covers the original UTF-8 bytes, including the final LF.

The updater checks the release version, channel, package name and GitHub download URL against the verified manifest. It then checks the downloaded package against the signed size and SHA-256 digest. A missing key, invalid signature or missing package blocks the update. There is no fallback to another signature algorithm or to the separate `.sha256` files provided for manual downloads. See [release configuration](packaging/README.md#release-configuration) for the key and signature formats.

- **macOS** — The updater also checks the bundle version, runs `codesign --verify --deep --strict` and compares the signing identity with the installed app. It rejects transitions between ad hoc and Developer ID signatures. Check the release notes for the build's Developer ID and Apple notarization status.
- **Windows** — Verge executables and Setup currently ship without Authenticode signatures. The [code signing policy](docs/code-signing.md) explains how to check the publisher and downloads.
- **Core updates** — Mihomo and Verge Tap use separate update paths. Mihomo verifies archive and executable digests against Verge's pinned manifest. Verge Tap checks its release archive against an accompanying checksum when available.
