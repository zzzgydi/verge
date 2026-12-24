# Verge

[简体中文](README.zh-CN.md)

**Verge** is a native macOS proxy client built with Rust, **GPUI Kit 1.1.0** (official `gpui 0.3.0`), and **Mihomo**. It pairs a crisp 7-page full-bleed hairline desktop interface with a persistent menu bar daemon, a narrowly scoped privileged TUN helper, sandboxed JavaScript profile transforms, and a built-in local **Streamable HTTP + OAuth 2.1 MCP Server** for seamless AI assistant integration.

> **Platform**: macOS 15+ on Apple Silicon (`arm64`). Built with Rust `1.100+`.

---

## Features

- **Native 7-Page Hairline UI**: Full-bleed `1px` hairline layout across **Overview, Proxies, Profiles, Rules, Connections, Logs, and Settings** (`Command-1`–`Command-7`, `Command-,`), Light & Dark themes, Kubai Line monochrome icons, English & Simplified Chinese, and a persistent menu bar daemon (closing the window keeps proxying active).
- **Built-in Streamable HTTP + OAuth 2.1 MCP Server**: Loopback-only (`http://127.0.0.1:31415/mcp`) MCP server exposing **43 tools** (21 read + 22 write), **4 resources**, and **6 prompts** with zero-config OAuth 2.1 (PKCE `S256` + DCR + CIMD + native Verge desktop approval) and optional Static Bearer Token for **Cursor, Claude Code, Codex, and Orca**. See [Local CLI & MCP Server](docs/cli-and-mcp.md) and the bundled [Agent Skill](skills/verge-mcp/SKILL.md).
- **Sandboxed JS Profile & Global Scripts**: Transform individual profiles or all profiles globally with `function main(config, profileName, context)` inside an isolated Boa 0.22 worker subprocess with live diff preview and `mihomo -t` validation. See [Profile Scripts](docs/profile-scripts.md).
- **Tailscale (`tsnet`) Routing**: First-class Mihomo Tailscale outbound integration with browser sign-in, MagicDNS (`+.ts.net`), subnet CIDR routing, optional exit node, and a built-in **TailRemote** shortcut.
- **Floating Network Diagnostics, Smart Failover & Wi-Fi Scenes**: Unified Overview **Diagnostics** sheet with deterministic local checks, dual-target active probes, confirmed node recovery, automatic Smart Failover with revert, and Wi-Fi / network-scene automation (**Settings → Automation**). See [Intelligent Optimization](docs/intelligent-optimization.md).
- **One-Click Copy Proxy Environment Variables**: Copy ready-to-paste shell export commands (`http_proxy` / `https_proxy` / `all_proxy`) for terminal sessions in one click.
- **Profiles, Merge & Persistent Network Overrides**: Local YAML and remote subscriptions (custom User-Agent, scheduled updates), global Merge rules, generated-config preview, atomic writes, health checks, rollback, and independent network overrides (LAN, IPv6, unified delay, logging, mixed port, DNS, external controller).
- **System Proxy, TUN & Updates**: macOS HTTP/HTTPS/SOCKS/PAC/bypass management with recovery records and proxy guard, TUN lifecycle via a versioned privileged helper (`verge-helper`), verified Mihomo updates, and signed in-app self-updates.

---

## MCP Quick Start

Enable the local server in **Verge → Settings → MCP** (binds strictly to `127.0.0.1:31415`), then point any OAuth-capable MCP client at it — **3 lines, zero token setup**:

```toml
# Codex (~/.codex/config.toml)
[mcp_servers.verge]
url = "http://127.0.0.1:31415/mcp"
```

When your client connects, Verge presents a native desktop confirmation dialog to approve access (Read-only by default; Read & Write mode is opt-in with automatic credential redaction, soft confirmation on high-impact changes, and a 5-snapshot undo ring).

- Full setup for **Codex, Claude Code, Cursor, Orca, Browser MCP Inspector**, and the local CLI (`verge-gpui cli`): [docs/cli-and-mcp.md](docs/cli-and-mcp.md)
- Ready-to-use Agent Skill for coding assistants: [skills/verge-mcp/SKILL.md](skills/verge-mcp/SKILL.md)

---

## Installation & macOS Gatekeeper

### Install from Release

1. Download `Verge-macos-arm64.dmg` from [GitHub Releases](https://github.com/zzzgydi/verge/releases) (or build locally with `make release`).
2. Open the DMG and drag **Verge.app** into `/Applications`.
3. Launch **Verge** from `/Applications`.

### macOS Gatekeeper & Code Signing

- **Ad-hoc / Unnotarized Builds** (local builds or unsigned draft releases): macOS Gatekeeper quarantines downloaded unnotarized apps. After dragging **Verge.app** into `/Applications`, clear the quarantine attribute before opening:

  ```bash
  xattr -cr /Applications/Verge.app
  ```

- **Developer ID Signing & Notarization**: Both local packaging (`VERGE_CODESIGN_IDENTITY="Developer ID Application: ..."`) and `.github/workflows/release.yml` support full Apple Developer ID code signing and `xcrun notarytool` + `xcrun stapler` notarization when Apple signing secrets are configured.
- **In-App Self-Updates**: Verge verifies `Verge-macos-arm64.zip` against `Verge-macos-arm64.zip.sha256`, checks `codesign --verify --deep --strict`, and enforces same-signer identity matching (an ad-hoc build only upgrades to an ad-hoc build; a Developer ID build only upgrades to the same signing authority).

---

## Architecture

Verge ships as a single executable operating in two modes:

```text
Verge.app
  |
  +-- GUI mode: GPUI Kit window (7 pages) & session-only UI state
  |
  +-- --daemon: menu bar, typed command dispatcher, persistence, MCP server, Mihomo & system integration
          |
          +-- Unix socket IPC <data_dir>/daemon.sock
          +-- Local Streamable HTTP MCP server (127.0.0.1:31415/mcp, opt-in)
          +-- Mihomo sidecar (SHA-256 verified)
          +-- Privileged helper (verge-helper) for TUN
```

The GUI communicates exclusively through typed IPC requests over `<data_dir>/daemon.sock` and never touches Mihomo or macOS system APIs directly. The daemon owns persistent state, validates commands, manages the sidecar, and streams batched realtime telemetry back to the UI.

### Workspace Layout

| Path | Responsibility |
| --- | --- |
| `apps/verge` | Main application crate: GPUI UI, daemon, IPC, local CLI & MCP server, profile pipeline, Mihomo controller, and macOS integration |
| `apps/verge-helper` | Narrowly scoped privileged helper for TUN lifecycle |
| `crates/verge-helper-protocol` | Versioned shared protocol between `verge` and `verge-helper` |
| `assets/icons` | Application and menu bar icons |
| `assets/branding` | Brand artwork |
| `assets/mihomo/manifest.json` | Pinned Mihomo release metadata and SHA-256 checksums |
| `skills/verge-mcp/SKILL.md` | Agent Skill for MCP-compatible AI assistants |

Additional architecture and UI references:
- [DESIGN.md](DESIGN.md) — Visual specification and 7-page layout patterns
- [docs/gpui-kit.md](docs/gpui-kit.md) — GPUI Kit 1.1.0 & `gpui 0.3.0` integration details
- [docs/ui-guidelines.md](docs/ui-guidelines.md) — Retained state and geometry constraints

---

## Runtime Configuration & TUN

**Settings → Network** stores persistent network overrides independently of subscription YAML in `<data_dir>/profiles/network-settings.yaml`. On activation, reload, or profile switch, the daemon compiles the active pipeline:

`source YAML → global Merge → global JS script → profile JS script → network overrides → runtime controller/TUN`

The compiled result is written atomically to `<data_dir>/profiles/runtime-config.yaml`, validated with Mihomo, and verified by health checks before committing; validation or startup failures roll back to the previous working configuration.

- **Secrets & Internal Controller**: On macOS, the optional external controller secret is stored in Keychain and runtime YAML containing sensitive fields is owner-readable only. Verge talks to Mihomo over an internal Unix socket (`<data_dir>/control/mihomo.sock`), so disabling the external TCP controller never disconnects Verge.
- **System Proxy**: Writes use [sysproxy-rs](https://github.com/zzzgydi/sysproxy-rs) with SystemConfiguration snapshots (`networksetup` fallback), recovery records, rollback, post-write verification, and an optional proxy guard. Changing the mixed port retargets only enabled system proxy endpoints managed by Verge.
- **TUN Mode**: Managed via `verge-helper`, which leases a `utun` descriptor to an unprivileged Mihomo process and activates routes and temporary DNS only after listener verification. Closing the lease tears down network state, and a watchdog stops the core if the daemon exits. TUN requires Mihomo DNS and the default `fake-ip-range: 198.18.0.1/16`; disable TUN before changing IPv6 routing. TUN starts off after an application restart.

---

## Usage

1. Open **Profiles** (`Command-3`) and import local YAML or a remote subscription URL.
2. Activate the profile. Verge validates and compiles a private runtime configuration before starting or reloading Mihomo.
3. Use **Overview** (`Command-1`) or the menu bar to enable **System Proxy** and choose **Rule**, **Global**, or **Direct** mode.
4. Inspect live state in **Proxies** (`Command-2`), **Rules** (`Command-4`), **Connections** (`Command-5`), and **Logs** (`Command-6`).
5. Click **Diagnostics** on **Overview** for local health checks, node probes, and confirmed failover recovery.
6. Configure **Network**, **Tailscale**, **Automation** (Smart Failover & Wi-Fi scenes), **MCP**, **Updates**, and **System** in **Settings** (`Command-7` / `Command-,`).

Application data is stored in `~/Library/Application Support/Verge` by default. Rotated logs are written to `logs/verge.log` (up to 3 archives, 2 MiB each). Diagnostic exports redact controller secrets, subscription URLs, authentication headers, and user home paths.

### Connect to Tailscale

1. Activate a profile and select **Rule** mode on **Overview**. Open **Settings → Tailscale**, confirm the device name, and select **Connect**.
2. Complete browser sign-in when prompted. Verge automatically rechecks on return and displays the local virtual IP once reported by Mihomo.
3. Enable System Proxy or TUN Mode to reach permitted devices by Tailscale IP or `.ts.net` hostname (apps that ignore system proxies or use UDP may require TUN).

**Advanced** provides separate controls for IP routing (`100.64.0.0/10`, `fd7a:115c:a1e0::/48`), MagicDNS (`+.ts.net` when Mihomo DNS is enabled), approved subnet CIDRs, and an optional exit node IPv4 scoped to `Verge-Tailscale`. **TailRemote (optional)** offers a quick launcher for remote desktops (default port `7443`). Powered by [Mihomo’s Tailscale outbound](https://wiki.metacubex.one/en/config/proxies/tailscale/); manage access with [Tailscale Grants](https://tailscale.com/docs/features/access-control/grants/grants-explained) and [Machines](https://login.tailscale.com/admin/machines).

---

## Development & Building

### Requirements

- **macOS 15+** (Apple Silicon for `.app` / `.dmg` packaging)
- **Xcode Command Line Tools**
- **Rust `1.100+`** (`stable` via `rust-toolchain.toml`, with `rustfmt` and `clippy`)

```bash
xcode-select --install
rustup update stable
rustup component add --toolchain stable rustfmt clippy
```

### Run in Development

```bash
git clone https://github.com/zzzgydi/verge.git
cd verge
make dev
```

`make dev` builds and launches `dist/Verge Dev.app` (`com.zzzgydi.verge.dev`) with isolated data at `~/Library/Application Support/Verge Dev` so it can run safely alongside `/Applications/Verge.app`. Dev builds automatically block host-level system proxy/PAC/TUN/helper/hotkey/login-item/updater mutations.

- `make dev-build` — Rebuild `Verge Dev.app` and stop the previous Dev daemon without opening a window.
- `make dev-stop` — Stop the Dev daemon, core, and GUI.
- `VERGE_DEV_PROFILE=release make dev` — Run Dev with release optimizations while keeping Dev isolation.
- `make mihomo` / `make mihomo-check` / `make mihomo-upgrade` — Prepare, check, or advance the pinned Mihomo manifest (`assets/mihomo/manifest.json`).

### Environment Overrides

| Variable | Purpose |
| --- | --- |
| `VERGE_DATA_DIR` | Absolute data path (Dev defaults to `~/Library/Application Support/Verge Dev`; stable defaults to `~/Library/Application Support/Verge`) |
| `VERGE_DEV_PROFILE` | `dev` (default) or `release` optimization for `make dev` |
| `VERGE_DIST_DIR` | Absolute output directory for `make release` (defaults to `<repo>/dist`) |
| `VERGE_MIHOMO_BIN` | Override the Mihomo executable path |
| `VERGE_MIHOMO_CACHE_DIR` | Override the local Mihomo cache directory |
| `VERGE_MIHOMO_MANIFEST` | Override the sidecar manifest path |
| `VERGE_CONTROLLER` | Override the loopback controller address |
| `VERGE_SECRET` | Override the controller secret |
| `VERGE_NETWORK_SERVICES` | Comma-separated macOS network service names |
| `VERGE_HELPER_SOCKET` | Override the privileged-helper Unix socket path |

### Build Release Artifacts

```bash
make release
```

Outputs in `dist/` (or `$VERGE_DIST_DIR`):

- `Verge.app` — Standalone application bundle with Mihomo and `verge-helper`
- `Verge-macos-arm64.dmg` & `Verge-macos-arm64.dmg.sha256` — Drag-to-install DMG (uses `create-dmg` in interactive macOS sessions and headless `hdiutil` automatically in CI)
- `Verge-macos-arm64.zip` & `Verge-macos-arm64.zip.sha256` — In-app updater archive

Optional signing identity override:

```bash
VERGE_CODESIGN_IDENTITY="Developer ID Application: Example (TEAMID)" make release
```

Run `make release-size` to inspect artifact sizes, or `make release-run` to build and launch the release bundle from the terminal.

### Testing

```bash
# Workspace tests + strict Clippy (-D warnings)
./scripts/check-rust-workspaces.sh

# Mihomo release script unit tests
python3 -m unittest scripts/test_mihomo_release.py

# Opt-in real Mihomo contract tests (requires binary matching assets/mihomo/manifest.json)
MIHOMO_BIN=/absolute/path/to/mihomo cargo test -p verge --test mihomo_contract -- --ignored
MIHOMO_BIN=/absolute/path/to/mihomo cargo test -p verge --test mihomo_runtime_contract -- --ignored
```

---

## Security, Notices & License

- **Security Policy**: See [SECURITY.md](SECURITY.md) for security boundaries and private vulnerability reporting.
- **Third-Party Notices**: See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for open-source attributions (including Kubai Icons MIT notice, Mihomo, GPUI / GPUI Kit, rmcp, Boa, and sysproxy-rs).
- **License**: [GNU General Public License v3.0 or later (`GPL-3.0-or-later`)](LICENSE).
