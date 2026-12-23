# Verge

[简体中文](README.zh-CN.md)

Verge is a native macOS proxy client built with Rust, GPUI Kit, and Mihomo. It uses a native UI, a persistent background daemon, typed application commands, and a narrowly scoped privileged helper.

> Development status: active rewrite. The GPUI branch is usable for development and testing, but release packaging is currently limited to macOS 15+ on Apple Silicon.

## Features

- Native GPUI interface with English and Simplified Chinese.
- Persistent menu bar daemon: closing the window does not stop proxying.
- Mihomo profiles from local YAML or remote subscriptions, with optional custom User-Agent and scheduled updates.
- Merge configuration, generated-config preview, validation, atomic writes, health checks, and rollback.
- Persistent network overrides: LAN, IPv6, unified delay, logging, mixed port, DNS, and external controller.
- Rule, Global, and Direct modes; proxy-group selection and delay tests.
- Live traffic, memory, connections, rules, providers, and logs.
- [Intelligent optimization](docs/intelligent-optimization.md): local network checks, confirmed node recovery, opt-in background reports, and optional AI explanations.
- macOS HTTP, HTTPS, SOCKS, PAC, and bypass settings with recovery records.
- TUN lifecycle through a versioned privileged helper.
- Launch at login, global shortcut, notifications, diagnostics, and settings import/export.
- Verified Mihomo updates and signed application self-updates.

## Architecture

Verge uses one executable in two modes:

```text
Verge.app
  |
  +-- GUI mode: GPUI window and session-only UI state
  |
  +-- --daemon: menu bar, command handling, persistence, Mihomo, system integration
          |
          +-- Unix socket IPC <data_dir>/daemon.sock
          +-- Mihomo sidecar
          +-- privileged helper for TUN
```

The GUI sends typed requests over a local Unix socket. It never calls Mihomo or macOS system APIs directly. The daemon owns the long-lived state, validates commands, manages the sidecar, and streams batched realtime events back to the GUI.

The workspace contains the application, its privileged helper, and their shared protocol:

| Path | Responsibility |
|---|---|
| `apps/verge` | Main application crate: GPUI, daemon, IPC, commands, profiles, Mihomo, and macOS integration |
| `apps/verge-helper` | Privileged TUN helper |
| `crates/verge-helper-protocol` | Small shared protocol between the application and privileged helper |
| `assets/icons` | Application and menu bar icons |
| `assets/branding` | Reusable brand artwork |
| `assets/mihomo/manifest.json` | Pinned Mihomo release and SHA-256 checksums |

The main crate is organized by Rust modules under `apps/verge/src/`. Module privacy keeps UI,
daemon, protocol, application, configuration, Mihomo, and platform responsibilities separated
without requiring a separate Cargo package for every layer.

The earlier React/Tauri/sing-box implementation and the Phase 0 spike projects have been removed.

UI dependency setup and API conventions: [GPUI Kit integration](docs/gpui-kit.md).

macOS system proxy writes use [sysproxy-rs](https://github.com/zzzgydi/sysproxy-rs)
from its Git `main` branch, with the resolved commit recorded in `Cargo.lock`.
Fresh read-only snapshots use SystemConfiguration, falling back to `networksetup`
when unavailable. UI/tray switches run as exclusive background transactions, and
normal disable restores only changed fields. Verge retains recovery records,
rollback, post-write verification, and the proxy guard; subprocesses have a five-second timeout.
Clicking the tray's system proxy toggle updates its icon and checkmark immediately, without
a switching label. A failed transaction restores the confirmed state and sends a system
notification. TUN retains icon priority while enabled.
The menu bar adds no progress text beside the icon, including during shutdown. Dev builds
retain a static `Dev` badge; quit progress appears only in the menu and hover tooltip.

## Runtime configuration

Settings → Network saves network overrides independently of subscription YAML. The daemon
combines the selected profile, Merge rules, and these overrides into
`<data_dir>/profiles/runtime-config.yaml`, validates it, and restarts Mihomo. Failed
validation or health checks restore the previous settings and runtime configuration.
The same merge runs when switching or updating profiles. Turning DNS override off restores
the profile's DNS mapping.

Overrides are stored in `<data_dir>/profiles/network-settings.yaml`. On macOS the external
controller secret is stored in Keychain; the runtime YAML containing it is owner-readable
only. The internal controller uses `<data_dir>/control/mihomo.sock` in a private directory,
so disabling the external TCP controller does not disconnect Verge. Changed ports retarget
only enabled system proxy endpoints that still point to Verge; existing recovery records
are preserved. Applying network settings restarts the core and can interrupt active connections.
Application settings exports include portable network overrides. External controller settings and credentials stay local. TUN remains a separate helper-managed runtime switch.

TUN descriptor handoff is implemented: the helper leases an utun device to an
unprivileged Mihomo process, and activates routes and temporary DNS only after
the listener is verified. Closing the lease tears down its network state; a
watchdog stops the core if the daemon exits. Real-system forwarding, DNS and
recovery acceptance is still pending. TUN requires enabled Mihomo DNS and the
default `fake-ip-range: 198.18.0.1/16`. Disable TUN before changing IPv6 routing.
With IPv6 disabled, IPv6 traffic is outside TUN; this is not a kill switch.
TUN starts off after an application restart.

## Requirements

- macOS 15 or newer for development and for the application bundle, following GPUI Kit's current requirements.
- Apple Silicon for the current `.app` packaging flow.
- Xcode Command Line Tools.
- Rust `1.100.1` (or newer `stable`) with `rustfmt` and `clippy`; the repository's `rust-toolchain.toml` selects `stable`, and build scripts prefer installed `1.100.1` or `stable` (`>= 1.100`).
- The pinned Mihomo arm64 binary (prepared by `make mihomo`) for real contract tests.

```bash
xcode-select --install
rustup update stable
rustup component add --toolchain stable rustfmt clippy
```

## Development

Clone the repository and run the GPUI application:

```bash
git clone git@github.com:zzzgydi/verge.git
cd verge
make dev
```

`make dev` builds and opens `dist/Verge Dev.app` with bundle ID
`com.zzzgydi.verge.dev`, a DEV icon, and its own data directory at
`~/Library/Application Support/Verge Dev`. Profiles, settings, logs, sockets,
locks, and Keychain services are separate from the installed Verge app.
The script prepares the pinned Mihomo binary in `.cache/mihomo/`, verifies its
SHA-256, and copies it into the Dev bundle. Apple Silicon macOS is supported.
Dev and Release builds also check Mihomo's latest stable GitHub release and warn
when it is newer than the pin; a failed network check does not block a build.
Builds never silently change the pinned version or the installed/running core.

After a successful build and signature check, the script gracefully quits only
the previous Dev daemon and opens the new build. A failed build leaves the old
Dev running. `make dev-stop` stops Dev, including its core and GUI;
`make dev-build` replaces the Dev bundle and stops the old Dev without opening a
new window. With a custom `VERGE_DATA_DIR`, pass the same value to `make dev-stop`.
For optimized performance testing, use `VERGE_DEV_PROFILE=release make dev`;
optimization does not change the Dev identity.

Dev can run alongside `/Applications/Verge.app`. Its backend blocks system proxy
and PAC changes, TUN, helper installation/removal, login items, global hotkeys,
and app replacement. Imported profiles and Merge rules cannot enable TUN.
Use Dev for UI, rules, connections, configuration, and AI work; system network
takeover needs a separate test session. Set different listener ports manually,
including mixed-port, DNS, and any HTTP/SOCKS/redir/tproxy or external controller
listeners. Send test traffic explicitly to Dev's proxy port. The installed
app's TUN and system DNS can still influence Dev's outbound traffic.

Start with fresh Dev data and import profiles as needed. Do not copy the entire
production data directory or Keychain references. Dev refuses the default
production directory and paths inside or above it, including symlinks.

To prepare Mihomo without starting the application:

```bash
make mihomo
```

To check for a newer stable release or explicitly advance the pin:

```bash
make mihomo-check
make mihomo-upgrade
```

`mihomo-upgrade` reads the digest published for the Apple Silicon asset on
GitHub, verifies the downloaded archive, records both archive and extracted
executable SHA-256 in `assets/mihomo/manifest.json`, and refreshes the local
`.cache/mihomo/` copy. Review the manifest diff and build Dev/Release again to
bundle the new version. This does not replace a running or installed core;
the Settings button updates an app-managed core only to its bundled pin.

The first GUI process starts the same executable with `--daemon` and connects to it over the local socket. Closing the window leaves the daemon and menu bar item running; use **Quit** from the menu bar to stop the complete application.

For isolated development data or a local Mihomo binary:

```bash
VERGE_DATA_DIR=/tmp/verge-dev \
VERGE_MIHOMO_BIN=/absolute/path/to/mihomo \
make dev
```

Useful development overrides:

| Variable | Purpose |
|---|---|
| `VERGE_DATA_DIR` | Absolute data path; Dev defaults to `~/Library/Application Support/Verge Dev`, stable to `~/Library/Application Support/Verge` |
| `VERGE_DEV_PROFILE` | `dev` (default) or `release` optimization, both with Dev identity |
| `VERGE_MIHOMO_BIN` | Use a specific Mihomo executable |
| `VERGE_MIHOMO_CACHE_DIR` | Override the repository Mihomo cache directory used by `make dev` |
| `VERGE_MIHOMO_MANIFEST` | Use a different sidecar manifest |
| `VERGE_CONTROLLER` | Set a loopback controller address |
| `VERGE_SECRET` | Set the controller secret |
| `VERGE_NETWORK_SERVICES` | Comma-separated macOS network services |
| `VERGE_HELPER_SOCKET` | Override the privileged-helper socket |

These variables are for development and testing. Do not put real secrets in shell history, committed files, or bug reports.

## Build the macOS application

Build a local Release app, drag-to-install DMG, and updater ZIP with one command:

```bash
make release
```

This prepares and verifies the pinned Mihomo binary, uses Rust `1.100.1`+ with
`--release --locked` for the application and helper, strips local symbols from
the bundled Rust binaries, and signs the app for local use. Cargo's original
binaries remain available for profiling. Mihomo keeps its upstream signature
and pinned SHA-256; the helper checksum is recorded after signing.

Outputs:

- `dist/Verge.app`: standalone application with Mihomo and the TUN helper bundled.
- `dist/Verge-macos-arm64.dmg`: drag Verge into Applications to install.
- `dist/Verge-macos-arm64.dmg.sha256`: DMG checksum.
- `dist/Verge-macos-arm64.zip`: application bundle used by the updater.
- `dist/Verge-macos-arm64.zip.sha256`: archive checksum.

Open the DMG, drag Verge onto Applications, and launch it from Applications for
daily use. `make release` only builds artifacts; it does not install, launch, or
stop an app. Keep the installed app outside `dist`, which is replaced on rebuild.
For an isolated build that leaves `dist/Verge.app` untouched, set
`VERGE_DIST_DIR` to an absolute output directory when running `make release`.

DMG packaging automatically downloads and verifies pinned `create-dmg` v1.3.0
into `.cache/`. Its Finder layout requires a macOS graphical session and permission
for the invoking terminal to control Finder. ZIP output remains available for
app updates. Run `make release-size` to inspect artifact sizes without rebuilding.

```bash
open dist/Verge-macos-arm64.dmg
```

To build and run the bundled executable from the terminal:

```bash
make release-run
# Use separate application data for a test run:
VERGE_DATA_DIR=/tmp/verge-release-test make release-run
```

`make release-run` uses the stable identity and data directory. Quit an existing
stable daemon before testing a replacement from `dist`; closing its window is
not enough. For concurrent development or performance tests, use `make dev` or
`VERGE_DEV_PROFILE=release make dev` instead. `make release-run` returns when the
GUI exits; the stable daemon still requires **Quit**.

Compare runtime memory using the same profile, page, traffic and observation
period. In Activity Monitor, include both `verge-gpui` processes (GUI and daemon)
and their `mihomo` child. File size and resident memory are different measurements;
a smaller Release binary does not guarantee the same reduction in memory.

A custom Mihomo binary and signing identity remain supported:

```bash
VERGE_MIHOMO_BIN=/absolute/path/to/mihomo \
VERGE_CODESIGN_IDENTITY="Developer ID Application: Example (TEAMID)" \
make release
```

The default signature is ad-hoc and is intended for local testing. The script
verifies the bundle with `codesign --verify --deep --strict`; notarization and
publishing are not included. A Developer ID on the outer bundle alone is not a
complete notarization workflow: signing the bundled Mihomo also changes its
pinned digest and requires coordinated build/runtime verification changes.

## Testing

Run the repository checks:

```bash
./scripts/check-rust-workspaces.sh
```

The check script tests the unified Rust workspace and runs Clippy for every target with warnings denied.

Real Mihomo contract tests are ignored by default:

```bash
MIHOMO_BIN=/absolute/path/to/mihomo \
  cargo test -p verge --test mihomo_contract -- --ignored

MIHOMO_BIN=/absolute/path/to/mihomo \
  cargo test -p verge --test mihomo_runtime_contract -- --ignored
```

The binary must match the pinned executable checksum in `assets/mihomo/manifest.json`.

## Use

1. Install Verge from the DMG and open it from Applications. For development, use `make dev`; system network controls remain with the installed app.
2. Open **Profiles** and import local YAML content or a remote subscription URL.
3. Activate the profile. Verge validates and materializes a private Mihomo runtime configuration before starting or reloading the core.
4. Use **Overview** or the menu bar to enable the system proxy and choose Rule, Global, or Direct mode.
5. Use **Proxies**, **Rules**, **Connections**, and **Logs** to inspect live state.
6. Use **Settings** for TUN, DNS, IPv6, SOCKS/PAC/bypass, launch at login, shortcuts, updates, and diagnostics.

Verge remembers the system proxy switch on this Mac. Quitting restores the previous
system settings; the next launch reapplies the proxy after the core passes its health
check. Turning the switch off keeps it off on later launches. Dev never restores system proxy.

Installing or removing the privileged helper, enabling TUN, and replacing the application can change system state. Verge asks for confirmation and macOS may request administrator authorization.

Application data is stored in `~/Library/Application Support/Verge` by default. Logs are written to `logs/verge.log` under that directory, with three rotated archives and a 2 MiB limit per file. GUI and daemon coordinate rotation through a shared file lock. Diagnostic exports redact controller secrets, subscription URLs, authentication headers, and the user home path.

### Connect to Tailscale

1. Activate a profile and choose **Rule** on Overview. Open **Settings → Tailscale**, confirm the local device name and select **Connect**. No destination is required.
2. Sign in through the browser when prompted. Verge checks again when you return. If your network requires device approval, check again after approval. Verge shows the local virtual IP when the core reports it.
3. Enable System Proxy or TUN Mode to reach permitted devices by Tailscale IP or full `.ts.net` name. Apps that ignore system proxies and UDP traffic may need TUN.

**Advanced** has separate controls for IP routing and MagicDNS. Turn off IP routing if `100.64.0.0/10` or `fd7a:115c:a1e0::/48` overlaps with your network. Verge adds a `+.ts.net` DNS policy when Mihomo DNS is enabled. Enter approved subnet CIDRs separated by commas to route them through Tailscale. An optional exit node IPv4 applies only to traffic directed to `Verge-Tailscale`. Other internet rules remain unchanged. Apply changes with the connection button above.

Verge uses [Mihomo’s Tailscale outbound](https://wiki.metacubex.one/en/config/proxies/tailscale/). Use it on approved devices and restrict access with [Tailscale grants](https://tailscale.com/docs/features/access-control/grants/grants-explained). Disabling routing retains the local identity. Remove the node in [Machines](https://login.tailscale.com/admin/machines) to revoke access. Reconnect to sign in again. Keep sign-in links and the core state directory private.

**TailRemote (optional)** has a separate shortcut below these settings. Paste a full device name or HTTPS URL to open the desktop. The default port is `7443`. If the page loads without video, check TUN, IP routing and WebRTC UDP access.

## AI assistant

Open **Settings → AI Assistant**, enter a Base URL including its API prefix (for
example `/v1`), model ID and API key. **Save** stores the settings without sending
a model request. **Test connection** saves any changes first, then checks the
connection. The key
and provider configuration are stored in the `ai` field of the app's `settings.json`,
with owner-only read/write permissions. Changing providers requires re-entering or
clearing the key. Loopback HTTP endpoints can be used for local models. Settings
exports exclude AI credentials.

AI turns have no tool-round cap or overall deadline. The model finishes the turn,
or you can press **Stop**. Connection establishment still times out after 10
seconds; context/response size limits and tool permissions remain enforced.
Retired timeout and tool-round fields in existing settings are ignored and removed
on the next AI settings save without clearing the key. Fully quit and reopen Verge
after upgrading so the GUI and daemon use the same protocol.

The conversation shows reasoning streamed by providers through `reasoning_content`
or `reasoning`, separately from the answer. It expands while thinking and collapses
when answer text arrives; click to reopen it. Providers that omit these fields do
not show a reasoning section. Reasoning is retained in the in-memory conversation,
not copied with the answer or sent as history on a new turn.

The welcome shortcuts start a network diagnosis, an optimization request, or a
configuration check. Optimization still prepares proposals for your confirmation;
clicking a shortcut does not authorize configuration changes. Existing drafts are
not overwritten.

**Custom instructions (System Prompt)** in AI settings appends your preferences to
the built-in prompt for chat and network report analysis. Leave it empty for the
default behavior; **Restore default** clears the draft and **Save** persists it.
The instructions are stored locally and sent to the configured model, so do not
include credentials. Connection tests ignore them. Tool permissions and separate
action confirmation remain enforced by the application.

A question shares bounded runtime and group summaries, rule types/outbounds,
connection counts and error counts. On-demand tools can read up to 20 active
connections (application, destination, matched rule and outbound chain), query
A/AAAA/CNAME through the core resolver, inspect DNS settings and rule-provider
summaries, read up to 20 sanitized recent logs, and check TUN/helper/lease state.
Full configurations and credentials are excluded; logs omit credential-bearing
lines, URLs and home paths. Inference runs on a background worker; Stop, closing
the window, or disconnecting cancels it. Conversation text stays in daemon memory
until a full quit. Use the information button in the chat header to review the
data sent and available actions.

The assistant can probe up to six nodes per turn, explain static domain rules,
run fresh Mihomo configuration validation, and prepare node, mode or global Merge
proposals. Merge proposals use an isolated copy of the existing compiler and
scripts; supported changes are domain rules, IPv6, unified delay and log level.
The app shows the changes, affected profiles and recovery behavior. Review and
confirm a proposal to apply it. Confirmations expire after five minutes, are
single-use and are rejected when the underlying state changes. Applied changes
are verified; failed changes attempt recovery with an explicit outcome. A local
audit retains at most 64 confirmation/result records. The model cannot confirm
changes. System proxy and TUN toggles also require confirmation and reuse the
app's normal network controls. The assistant can also inspect and propose bypass
additions/removals, restore default bypass entries, toggle PAC/default bypass/guard,
and change the guard interval. These preferences use the same saved settings as
the Settings page. When Verge owns the proxy, changes apply immediately; otherwise
they are saved without enabling it. Bypass applies to manual proxy; PAC still uses
the saved script and TUN rules are unchanged. The model cannot edit the PAC script.
System proxy toggles persist startup intent; TUN
is a runtime toggle. DNS proposals validate every profile and support DNS enable,
IPv6, enhanced mode, nameserver and fallback changes. They preserve other fields
and reject unrelated effects; turn TUN off before changing DNS. Helpers and
updates cannot be operated by the model. Rule-set contents are not expanded;
observed connections show past routing decisions, not predictions for new traffic.

Local mock-provider and pinned Mihomo tests cover the workflow. A real provider
connection test has succeeded; a complete real-model diagnostic conversation and
recommendation quality remain to be validated.

## Platform status

The domain and application layers keep platform APIs behind adapters, but the shipping implementation is currently macOS-first. Windows, Linux, and Intel macOS packages are not available yet. The AI assistant supports streaming diagnostics and separately confirmed node, mode and Merge proposals through an OpenAI-compatible Chat Completions endpoint. TUN descriptor integration is implemented; real-system forwarding, DNS, recovery and daily-use validation remain pending.

## License

[GNU General Public License v3.0](LICENSE)
