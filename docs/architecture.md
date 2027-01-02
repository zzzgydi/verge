# Architecture & Runtime Details

The desktop app uses two long-lived processes. The GUI renders the window and handles user input. The daemon owns profiles, persistent settings, network state and the running cores.

## Dual-Process Model

```text
verge-gpui (GPUI window)     verge-gpui cli
          |                        |
          +------- local IPC ------+
                     |
             verge-gpui --daemon
                     |
                     +-- Menu bar / system tray, settings and logs
                     +-- Local Streamable HTTP MCP server (opt-in)
                     +-- Mihomo (verge-mihomo)
                     +-- Isolated probe and script workers (on demand)
                     +-- MitM capture sidecar (verge-tapd, on demand)
                     +-- Privileged helper (verge-helper, separately installed)
```

On macOS, closing the last window exits the GUI and leaves the daemon running in the menu bar. Reopening Verge connects to that daemon and restores the current state. Use **Quit** to stop the daemon and release managed network settings.

The daemon holds `runtime/verge.lock` for its data directory. The GUI and CLI use IPC protocol v13 through `runtime/daemon.sock`. On macOS and Linux this is a `0600` Unix domain socket with peer UID verification. On Windows the file holds a loopback TCP port and a random 256-bit session token. Keep it private.

The optional [MCP server](cli-and-mcp.md) listens on loopback at `http://127.0.0.1:31415/mcp` by default when enabled. GUI, CLI and MCP operations share the daemon's configuration store.

---

## Workspace Layout

| Path | Responsibility |
| --- | --- |
| `apps/verge` | GPUI window, daemon, IPC, CLI, MCP server, configuration compiler, core controllers and platform integration |
| `apps/verge-helper` | Privileged TUN helper and optional macOS system proxy writer |
| `crates/verge-helper-protocol` | Versioned shared protocol between `verge` and `verge-helper` |
| `crates/gpui-fast-stubs` | Workspace `[patch.crates-io]` compile-guarded stubs resolving optional dependency version conflicts (zero compiled runtime code) |
| `assets/icons` | Application, site brand, and menu bar icons |
| `assets/branding` | Brand artwork |
| `assets/mihomo/manifest.json` | Pinned Mihomo release metadata (`verge-mihomo`) and SHA-256 checksums across macOS, Linux, and Windows |
| `assets/rulesets/catalog.json` | Built-in rule set catalog |
| `assets/tap/manifest.json` | Pinned `verge-tapd` build inputs with per-target archive and executable SHA-256 digests |
| `skills/verge-mcp/SKILL.md` | Agent Skill for MCP-compatible AI assistants |

### UI & Framework Documentation

- [DESIGN.md](../DESIGN.md) — Visual specification and layout patterns
- [docs/gpui-kit.md](gpui-kit.md) — GPUI Kit 1.1.0 & official `gpui 0.3.0` integration details
- [docs/ui-guidelines.md](ui-guidelines.md) — Retained state and geometry constraints

---

## Profiles, Node Pool & Rule Sets

Each profile has an editable `profiles/<id>/source.yaml`. A **Local** profile starts from user-supplied YAML. A **Remote** profile downloads a subscription and replaces the source on refresh. A **Composed** profile generates the source from a separate `composed.yaml` recipe.

**Profiles → Node Pool** combines manual nodes with static proxies from local and remote profiles. Manual nodes live in `profiles/nodes.json`. Each source profile records its static node IDs in `lock.json`. If refreshing or deleting another source would remove a node required by the active pipeline, replace or disable the reference first. Editing a static node creates a manual copy with its own ID. Runtime provider entries are read-only and cannot be selected for composition. Exit IP and ASN probes run in temporary Mihomo processes with separate listeners and working directories. Probe results live in `profiles/node-metrics.json`.

**Compose Profile** builds a recipe from node IDs, groups and routing rules. A node can appear more than once with distinct aliases and dialers. By default, the generated YAML includes the mixed proxy port (7897) unless you supply your own listener settings. Saved network overrides take precedence. Changes to the pool leave the generated YAML intact. Review the recipe before regenerating or saving changes to it, since either action can overwrite manual source edits.

**Rules → Rule Sets** combines the built-in catalog with user entries from `config/rulesets.json`. Verge supports HTTP, local file and inline sources. If a required remote rule set is unavailable when switching to a composed profile, Verge keeps the current configuration running. The desktop app lets you retry, change the download route or explicitly continue with pending rules.

## Six-Stage Runtime Configuration Pipeline

```text
Source YAML         profiles/<id>/source.yaml
  → Global Pipeline profiles/global-pipeline.yaml
  → Profile Pipeline profiles/<id>/pipeline.yaml
  → Global Script   profiles/global-script.js
  → Profile Script  profiles/<id>/script.js
  → System Inject   network overrides, TUN, Tailscale, MitM and controller settings
```

The global and profile pipelines each have an independent switch. Within a version 1 pipeline, enabled steps run in order. Each step has an `id`, a `name`, an `op` and parameters under `with`. Verge writes `pipeline.schema.json` alongside the pipeline files.

| Purpose | Operations |
| --- | --- |
| Add proxies or chain a provider | `proxy-node`, `chain-provider` |
| Create or modify groups | `upsert-group`, `filter-group` |
| Change routing rules | `prepend-rules`, `append-rules`, `remove-rules` |
| Apply YAML overrides or run JavaScript at a specific step | `raw-yaml`, `js` |

Verge wraps plain Clash/Mihomo YAML overrides in a single `raw-yaml` step. Pinning a route from **Connections** updates the reserved `verge-pinned-routes` step and preserves the profile pipeline's enabled state. The two [standalone scripts](profile-scripts.md) have their own switches and run after both pipelines.

**Settings → Network** saves overrides in `config/settings-network.json`. These take precedence over profile and script values. On macOS, Verge stores the optional external controller secret in Keychain. The daemon controls Mihomo independently through `runtime/mihomo.sock` on macOS and Linux or a private loopback TCP endpoint on Windows.

For a profile switch, the daemon validates a candidate with `mihomo -t` before replacing `runtime/runtime-config.yaml`. It checks core health after applying the candidate and attempts to restore the previous configuration if activation fails.

---

## System Proxy & TUN Mode

### System Proxy

Verge verifies the local proxy listener before enabling the system proxy. It saves the previous state in `runtime/system-proxy-recovery.json` and verifies changes after applying them. Ordinary system proxy use works without the privileged helper.

| Platform | Integration |
| --- | --- |
| macOS | SystemConfiguration snapshots, optional helper writes and a `networksetup` fallback |
| Windows | Per-user WinINet settings, including bypass, automatic detection and PAC |
| Linux | GNOME via `gsettings` or KDE via its configuration tools |

On Windows and Linux, a separate recovery process watches for unexpected daemon exits. It checks whether Verge still owns the proxy endpoints before restoring settings.

### TUN Mode (`verge-helper`)

TUN requires a separately authorized helper. Verge checks helper protocol v3 and the helper program version independently. An older protocol requires a helper upgrade.

- On macOS and Linux, the helper leases a TUN descriptor to the unprivileged core. It activates routes and temporary DNS after the daemon verifies core health and the TUN listener.
- On macOS, upgrade the helper to 0.1.4 or later. It installs sub-range TUN capture routes (`1.0.0.0/8` through `128.0.0.0/1`, plus `40::/10` through `8000::/1` when IPv6 is enabled) directly on the `utun` interface so `0.0.0.0` / `::` default lookups for outbound sockets bound to physical uplinks (`IP_BOUND_IF` / `IPV6_BOUND_IF`) remain intact without modifying physical interface routes. On network changes or wake, the daemon signals the active lease to recheck that capture routes remain intact. Any legacy `-ifscope` uplink routes recorded in `/var/run` by earlier helper versions are reclaimed on startup or lease activation, and `utun` capture routes are automatically removed by the kernel when the descriptor closes.
- On Linux, the helper configures per-link DNS when systemd-resolved is available. When TUN is on, the active Home and Settings pages check system resolver routes every 30 seconds. A warning indicates an outside route or an inconclusive check. Verge does not overwrite `/etc/resolv.conf`. The check cannot verify application-specific DNS or all split DNS policies.
- On Windows, the helper service starts its verified copy of Mihomo and ties its lifetime to the named pipe lease. The daemon checks the adapter and proxy listener before accepting the new core.

Enable Mihomo DNS and use `198.18.0.1/16` (default) or `198.18.0.1/15` for `fake-ip-range`. Disable TUN before changing IPv6 routing. TUN starts off by default. An opt-in local setting records the active profile ID at normal shutdown with a live TUN lease. The next launch consumes it once before core startup and only attempts to restore TUN with the same healthy profile. The CLI cannot change this setting or toggle TUN. A verified in-app update can restore TUN, mode and selector choices after the new core starts with the same profile.

---

## MitM Capture Sidecar (`verge-tapd`)

Verge starts the bundled `verge-tapd` only for capture. Build scripts verify the archive and executable against `assets/tap/manifest.json`. The separate Verge Tap desktop app is optional.

- **Routing** uses a temporary `verge-tap-return` listener. In **Mihomo Loopback** mode, capture rules skip traffic from this listener so decrypted requests continue through normal routing. **Direct** mode sends return traffic directly to its destination.
- **Capture startup** mirrors `config/tap/rules.json` and `config/tap/mock/` into `runtime/tap/`. With `clear_on_start` enabled, Verge starts capture paused and clears earlier flows only after Mihomo reloads successfully.
- **Live inspection** covers HTTP, HTTPS, Server-Sent Events and WebSocket frames. The desktop app can display a QR code for installing the local CA certificate on a LAN device.

---

## Tailscale Routing & TailRemote

Verge uses [Mihomo's Tailscale outbound](https://wiki.metacubex.one/en/config/proxies/tailscale/) to route selected traffic through a tailnet.

1. Activate a profile and select **Rule** mode on **Overview**.
2. Open **Settings → Tailscale**, confirm your device name, and click **Connect**.
3. Complete browser sign-in when prompted; Verge rechecks automatically on return and shows the assigned Tailscale virtual IP once reported by Mihomo.
4. Enable System Proxy or TUN Mode to reach permitted machines by Tailscale IP or `.ts.net` hostname (apps that bypass system proxies or use UDP generally require TUN).

### Advanced Settings

- IP routing (`100.64.0.0/10`, `fd7a:115c:a1e0::/48`)
- MagicDNS (`+.ts.net` when Mihomo DNS is enabled)
- Approved subnet CIDRs
- Optional exit node IPv4 scoped to `Verge-Tailscale`
- **TailRemote** quick launcher for remote desktops (default port `7443`)

Manage device permissions with [Tailscale Grants](https://tailscale.com/docs/features/access-control/grants/grants-explained) and [Machines](https://login.tailscale.com/admin/machines).

---

## Data Directory, Logs & Diagnostics

Paths in this document are relative to the Verge data directory. On macOS, the default is `~/Library/Application Support/Verge`. Development builds use `~/Library/Application Support/Verge Dev`.

| Directory | Contents |
| --- | --- |
| `config/` | Application and network settings, automation, test sites, IP providers, rule sets and capture rules |
| `profiles/` | Version 2 profile manifest (`profiles.json`), node pool, metrics, global transforms and per-profile directories |
| `runtime/` | IPC and lock files, generated YAML, compiled scripts, Mihomo and capture state, managed binaries, updates and recovery records |

Keep the data directory private. It can contain subscription URLs, credentials and capture data. Deleting `runtime/` also removes managed binaries and recovery records. For troubleshooting, use the redacted diagnostics export. The daemon keeps 500 recent log entries in memory and rotates `runtime/logs/verge.log` at 2 MiB with up to three archives.

Verge moves incompatible configuration files to `backups/incompatible-<timestamp>/` and shows a startup notice. Back up the full data directory before upgrading. The settings importer accepts version 3 exports.

---

## Pages & Keyboard Shortcuts (macOS)

| Shortcut | Page | Summary |
| --- | --- | --- |
| `⌘1` | **Overview** | Core status, live traffic KPIs, mode/proxy/TUN switches, Diagnostics entry |
| `⌘2` | **Proxies** | Proxy groups, node latency benchmarks, node selection |
| `⌘3` | **Profiles** | Local, remote and composed profiles, Node Pool, pipelines and scripts |
| `⌘4` | **Rules** | Searchable routing rules and the Rule Sets catalog |
| `⌘5` | **Connections** | Live connections, traffic share pie breakdown, one-click rule pinning |
| `⌘6` | **Test** | Local physical network info, Direct vs. Proxy IPv4/IPv6 & site probes, Route Probe |
| `⌘7` | **MitM** | Live Flows (HTTP/HTTPS/SSE/WS), animated Routing canvas, Rewrite & Breakpoint Rules |
| `⌘8` | **Logs** | Decoupled Mihomo and MitM log streams with dynamic level filtering |
| `⌘9` / `⌘,` | **Settings** | General, Network, Tailscale, Automation, MCP, MitM, Cores, System, and About |
