# Architecture & Runtime Details

This document covers Verge's process architecture, workspace layout, configuration compilation pipeline, system networking, MitM sidecar, Tailscale routing, and local storage paths.

---

## Dual-Process Model

Verge ships as a single executable (`verge-gpui`) operating in two modes:

```text
Verge.app
  |
  +-- GUI mode: GPUI Kit window (9 pages) & session-only UI state
  |
  +-- --daemon: menu bar (with MitM submenu), typed command dispatcher,
          persistence, 500-entry log ring buffer, MCP server, Mihomo & system integration
          |
          +-- Local IPC (<data_dir>/daemon.sock: 0600 Unix socket on macOS/Linux; loopback TCP + per-session token on Windows)
          +-- Local Streamable HTTP MCP server (127.0.0.1:31415/mcp, opt-in)
          +-- Mihomo sidecar (verge-mihomo, SHA-256 verified)
          +-- Optional MitM capture sidecar (verge-tapd, managed on demand when provided)
          +-- Privileged helper (verge-helper, protocol v2, macOS) for TUN
```

The GUI communicates exclusively through typed IPC requests over `<data_dir>/daemon.sock` (a private `0600` Unix domain socket with peer UID verification on macOS/Linux, or a loopback TCP endpoint paired with a per-session 256-bit random token stored in `daemon.sock` on Windows). The GUI never directly performs network management, sidecar/core control, or persistent state mutations (using AppKit only for read-only UI/accessibility checks such as Reduced Motion). On macOS, closing the last window exits the GUI process while the daemon keeps running in the menu bar; reopening the app reconnects and restores recent logs and live state. (Non-macOS platforms currently use a stub tray implementation.)

---

## Workspace Layout

| Path | Responsibility |
| --- | --- |
| `apps/verge` | Main application crate: GPUI UI (9 pages), daemon, IPC, local CLI & MCP server (55 tools), 6-stage config pipeline, Mihomo & `verge-tapd` controllers, network testing, and platform integration |
| `apps/verge-helper` | Narrowly scoped privileged helper for TUN lifecycle (protocol v2, lease-isolated) |
| `crates/verge-helper-protocol` | Versioned shared protocol between `verge` and `verge-helper` |
| `crates/gpui-fast-stubs` | Workspace `[patch.crates-io]` compile-guarded stubs resolving optional dependency version conflicts (zero compiled runtime code) |
| `assets/icons` | Application, site brand, and menu bar icons |
| `assets/branding` | Brand artwork |
| `assets/mihomo/manifest.json` | Pinned Mihomo release metadata (`verge-mihomo`) and SHA-256 checksums across macOS, Linux, and Windows |
| `assets/tap/manifest.json` | Optional `verge-tapd` release metadata for multi-platform bundling and in-app core updates (currently `unreleased` until the first `verge-tap` release is pinned) |
| `skills/verge-mcp/SKILL.md` | Agent Skill for MCP-compatible AI assistants |

Additional UI & framework docs:
- [DESIGN.md](../DESIGN.md) — Visual specification and layout patterns
- [docs/gpui-kit.md](gpui-kit.md) — GPUI Kit 1.1.0 & official `gpui 0.3.0` integration details
- [docs/ui-guidelines.md](ui-guidelines.md) — Retained state and geometry constraints

---

## Six-Stage Runtime Configuration Pipeline

**Settings → Network** stores persistent network overrides independently of subscription YAML in `<data_dir>/profiles/network-settings.yaml`. On activation, reload, or profile switch, the daemon compiles the active configuration through a symmetric six-stage pipeline:

```text
Source YAML
  -> Global Merge        (merge.yaml, independent on/off switch)
  -> Profile Merge       (profile-merges/<id>.yaml, independent on/off switch)
  -> Global JS Script    (Boa 0.22 sandbox, independent on/off switch)
  -> Profile JS Script   (Boa 0.22 sandbox, independent on/off switch)
  -> System Inject       (Network overrides, DNS, TUN, Tailscale, MitM loop-safe routing, internal controller)
```

- **Dual Merge Syntax**: Both Global Merge and Profile Merge support **native Clash/Mihomo YAML** (`rules` auto-prepended, `prepend-*`/`append-*` directives for `rules`, `proxies`, and `proxy-groups`, scalar overrides, deep map merging) as well as structured Verge Merge rules. Disabling a Merge layer skips it during compilation while preserving your draft YAML.
- **Atomic Validation & Rollback**: Compiled output is written atomically to `<data_dir>/profiles/runtime-config.yaml`, validated with `mihomo -t`, and verified via health checks before committing. Validation or startup failures automatically roll back to the last working configuration.
- **Secrets & Internal Controller**: On macOS, the optional external controller secret is stored in Keychain, and runtime YAML containing sensitive fields is written owner-readable only (`0600`). Verge communicates with Mihomo over a private Unix socket (`<data_dir>/control/mihomo.sock`) on macOS/Linux (or a loopback TCP controller on Windows), so disabling the external TCP controller never disconnects Verge.

---

## System Proxy & TUN Mode

### System Proxy
On macOS, Verge snapshots network services through SystemConfiguration and falls back to [sysproxy-rs](https://github.com/zzzgydi/sysproxy-rs) for command-line reads. The optional Helper writes all changed services in one transaction. Without it, Verge applies only the differences using `networksetup`. Setting an HTTP, HTTPS, SOCKS or PAC address also enables it, so only restoring a disabled address needs a subsequent switch-off. If only the switch changed, Verge preserves the saved address. Both paths retain recovery records, rollback, post-write verification and the optional proxy guard. Changing the mixed port retargets only enabled system proxy endpoints managed by Verge.

### TUN Mode (`verge-helper`)
TUN mode is managed via the narrowly scoped privileged helper `verge-helper` (protocol v2):
- Leases a connection-bound `utun` file descriptor to an unprivileged Mihomo process.
- Activates routes and temporary DNS only after listener verification.
- Tears down network state when the lease closes, with a watchdog stopping the core if the daemon exits unexpectedly.
- Requires Mihomo DNS and the default `fake-ip-range: 198.18.0.1/16`. Disable TUN before changing IPv6 routing. TUN starts off after an application restart.

---

## Optional MitM Capture Sidecar (`verge-tapd`)

Verge integrates the standalone Go capture engine `verge-tapd` as an optional, on-demand sidecar. Until `assets/tap/manifest.json` pins a published `verge-tap` release, builds skip bundling `verge-tapd` unless a local binary is supplied (e.g., via `VERGE_TAPD_PATH` or the local cache):

- **Loop-Safe Routing**: During the `System Inject` stage, Verge injects a temporary loopback return listener (`verge-tap-return`). In **Mihomo Loopback** mode (default), capture rules exclude traffic arriving on `verge-tap-return` (`NOT,((IN-NAME,verge-tap-return))`) so decrypted traffic returns through normal Mihomo proxy routing without looping. In **Direct** mode, Verge prepends `IN-NAME,verge-tap-return,DIRECT` so decrypted traffic exits directly.
- **Atomic Start & Clear**: With `clear_on_start` enabled (default), `verge-tapd` starts paused and clears previous flows only after Mihomo reloads cleanly, rolling back on failure without losing prior history.
- **Offline & Live Rules**: Whistle-style rewrite and breakpoint rules persist in `<tap_data_dir>/rules.json` (`0600`), validated against `verge-tapd`'s rule grammar so edits made offline apply cleanly on the next start.
- **Live Inspection**: Supports HTTP/HTTPS, Server-Sent Events (SSE), and WebSocket frames, with local-timezone timestamps and QR-code CA certificate distribution for LAN devices.

---

## Tailscale Routing & TailRemote

Powered by [Mihomo's Tailscale outbound](https://wiki.metacubex.one/en/config/proxies/tailscale/):

1. Activate a profile and select **Rule** mode on **Overview**.
2. Open **Settings → Tailscale**, confirm your device name, and click **Connect**.
3. Complete browser sign-in when prompted; Verge rechecks automatically on return and shows the assigned Tailscale virtual IP once reported by Mihomo.
4. Enable System Proxy or TUN Mode to reach permitted machines by Tailscale IP or `.ts.net` hostname (apps that bypass system proxies or use UDP generally require TUN).

**Advanced** settings expose independent controls for:
- IP routing (`100.64.0.0/10`, `fd7a:115c:a1e0::/48`)
- MagicDNS (`+.ts.net` when Mihomo DNS is enabled)
- Approved subnet CIDRs
- Optional exit node IPv4 scoped to `Verge-Tailscale`
- **TailRemote** quick launcher for remote desktops (default port `7443`)

Manage device permissions with [Tailscale Grants](https://tailscale.com/docs/features/access-control/grants/grants-explained) and [Machines](https://login.tailscale.com/admin/machines).

---

## Data Directory, Logs & Diagnostics

- **Default data directory (macOS)**: `~/Library/Application Support/Verge` (Dev builds use `~/Library/Application Support/Verge Dev`).
- **Log retention**: Rotated log files are written to `logs/verge.log` (up to 3 archives, 2 MiB each), and the daemon retains a 500-entry in-memory sliding window sent to the GUI on reconnect.
- **Diagnostic exports**: Automatically redact controller secrets, subscription URLs, authentication headers, and user home paths.

---

## Pages & Keyboard Shortcuts (macOS)

| Shortcut | Page | Summary |
| --- | --- | --- |
| `⌘1` | **Overview** | Core status, live traffic KPIs, mode/proxy/TUN switches, Diagnostics entry |
| `⌘2` | **Proxies** | Proxy groups, node latency benchmarks, node selection |
| `⌘3` | **Profiles** | Local/remote profiles, Global/Profile Merge, Global/Profile JS scripts, System Inject preview |
| `⌘4` | **Rules** | Searchable routing rules including MitM capture rules |
| `⌘5` | **Connections** | Live connections, traffic share pie breakdown, one-click rule pinning |
| `⌘6` | **Test** | Local physical network info, Direct vs. Proxy IPv4/IPv6 & site probes, Route Probe |
| `⌘7` | **MitM** | Live Flows (HTTP/HTTPS/SSE/WS), animated Routing canvas, Rewrite & Breakpoint Rules |
| `⌘8` | **Logs** | Decoupled Mihomo and MitM log streams with dynamic level filtering |
| `⌘9` / `⌘,` | **Settings** | General, Network, Tailscale, Automation, MCP, MitM, Cores, System, and About |
