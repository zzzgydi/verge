# Security Policy

## Supported Versions

Security fixes are maintained for the current macOS release series:

| Version | Platform | Supported |
| --- | --- | --- |
| `0.1.x` | macOS 15+ (Apple Silicon) | Yes |

## Reporting a Vulnerability

Please **do not** report security vulnerabilities through public GitHub Issues, Discussions, or Pull Requests.

Instead, report vulnerabilities privately through [GitHub Security Advisories](https://github.com/zzzgydi/verge/security/advisories/new). Include:

- A description of the vulnerability and affected component (GUI, daemon IPC, privileged TUN helper, local MCP server, profile script sandbox, or updater).
- Reproduction steps or a minimal proof of concept.
- Your assessment of impact and any suggested mitigation.

We aim to acknowledge reports within 72 hours and coordinate a fix and disclosure timeline with the reporter.

## Security Architecture & Boundaries

Verge handles network traffic routing, system proxy/TUN configuration, and local AI automation. Its security model enforces strict privilege separation and credential redaction:

### 1. Privileged TUN Helper (`verge-helper`)

- Verge never runs the GPUI interface or the Mihomo proxy core as `root`.
- `verge-helper` communicates over a narrow, versioned local protocol (`crates/verge-helper-protocol`) and leases connection-bound `utun` descriptors (with per-lease identity binding) to an unprivileged Mihomo process.
- Installing, repairing, or uninstalling `verge-helper` requires explicit user confirmation and macOS administrator authorization. During installation, the helper binary is staged in a root-owned private directory with stripped ACLs/extended attributes and SHA-256 verified before atomic publication.
- Once installed, runtime TUN leasing and atomic system proxy updates do not prompt for administrator authorization on every toggle. Instead, `/var/run/verge-helper.sock` is restricted to mode `0600` owned by the installing user and enforces kernel peer-UID authentication (`getpeereid`) allowing only that UID (and `root`).
- **Trust boundary:** `verge-helper` authenticates callers by account UID rather than per-process code signing or foreground user prompts. Other unprivileged, unsandboxed processes running under the same macOS user account can connect to `/var/run/verge-helper.sock` and invoke its exposed IPC operations (connection-bound TUN leases and validated `http://`/`https://` system proxy / PAC writes), while other local accounts are blocked by both socket permissions and `getpeereid`.

### 2. Local Streamable HTTP + OAuth 2.1 MCP Server

- Disabled by default; enabled explicitly in **Settings → MCP**.
- Binds strictly to loopback (`127.0.0.1:<port>`, default `31415`) and never listens on LAN interfaces.
- Defaults to **Read-only** mode (`verge:read`). Write operations additionally require enabling **Read & Write** mode in Verge Settings and holding `verge:write` scope.
- Authenticates via OAuth 2.1 (PKCE `S256`, Dynamic Client Registration, CIMD, refresh token rotation with replay protection) with **native Verge desktop approval** so background processes cannot silently authorize themselves, or via an optional revocable Static Bearer Token.
- Destructive and connectivity-affecting tools require Agent-side soft confirmation (`confirmed: true`) after returning a structured impact preview.
- High-risk host redlines are **never** exposed over MCP: MCP self-configuration/tokens/OAuth/audit, privileged helper installation/removal, app quit/restart, Mihomo or app binary updates, `external_controller` editing or secret reading, low-level TUN parameters, disk settings/diagnostics import/export, settings scope resets, and `launch_at_login` writes.

### 3. Credential Storage & Redaction

- On macOS, the optional external controller secret is stored in Keychain; runtime YAML files containing sensitive fields are written with owner-only permissions.
- Diagnostic exports, rotated logs, MCP profile/config read & preview responses, and `tap_inspect_flow` automatically redact node passwords, UUIDs, private keys, passphrases, `tuic-server`/`users`, `authentication`, controller secrets, provider headers, subscription URLs, sensitive HTTP query/header/JSON keys, and the user's home path. User-authored custom scripts, Merge YAML comments, and Whistle-style rule files (`tap_get_rules`) are returned as written and should not contain raw secrets.

### 4. Sandboxed Profile Scripts

- Profile and global JavaScript transforms run inside an isolated Boa 0.22 worker subprocess with no filesystem, network, process, timer, or module-loading host APIs, a fixed Unix-epoch clock, a 5-second timeout, and bounded script/input/output sizes.

### 5. Integrity & Updates

- Bundled Mihomo binaries and in-app updates are verified against pinned or sidecar SHA-256 digests.
- In-app self-updates verify `codesign --verify --deep --strict` and enforce same-signer identity matching so an ad-hoc build cannot replace a Developer ID build (or vice versa).
