# Development & Building

This guide covers building Verge from source, running an isolated development instance alongside a daily-driver installation, packaging release artifacts, and running the test suite.

---

## Requirements

### macOS (Primary)
- **macOS 15+** (Apple Silicon for `.app` / `.dmg` packaging)
- **Xcode Command Line Tools**
- **Rust `1.100+`** (`stable` via `rust-toolchain.toml`, with `rustfmt` and `clippy`)
- **Python 3** and **`jq`** for development. DMG packaging requires Python 3.11+ with pip. The packaging script checks `python3` on your PATH first, then looks for an installed interpreter via `uv` or Homebrew.

```bash
xcode-select --install
brew install jq python
rustup update stable
rustup component add --toolchain stable rustfmt clippy
```

### Linux (`x86_64`)
Install Rust `1.100+`, Python 3, and the GPUI system libraries (`pkg-config`, `cmake`, `libasound2-dev`, `libfreetype-dev`, `libfontconfig1-dev`, `libxkbcommon-dev`, `libxkbcommon-x11-dev`, `libwayland-dev`, `libxcb1-dev`, `libxcb-shape0-dev`, `libxcb-xfixes0-dev`, `libvulkan-dev`, `libssl-dev`). See `.github/workflows/release.yml` for the exact CI setup.

### Windows (`x86_64` or `arm64`)
Install Rust `1.100+` (`msvc` toolchain), PowerShell 5.1+, and Python 3.

---

## Running in Development (macOS)

```bash
git clone https://github.com/zzzgydi/verge.git
cd verge
make dev
```

`make dev` builds and launches `dist/Verge Dev.app` (`com.zzzgydi.verge.dev`) with isolated storage at `~/Library/Application Support/Verge Dev` and a separate Keychain service, so it runs safely alongside `/Applications/Verge.app`.

Dev builds automatically block host-level mutations: system proxy/PAC, TUN, privileged helper installation/uninstallation, global hotkeys, login items, and in-app self-updates.

### Common `make` Targets

| Command | Description |
| --- | --- |
| `make dev` | Build and launch isolated `Verge Dev.app` |
| `make dev-build` | Rebuild `Verge Dev.app` and stop the previous Dev daemon without opening a window |
| `make dev-stop` | Stop the Dev daemon, core, and GUI |
| `VERGE_DEV_PROFILE=release make dev` | Run Dev with release optimizations while keeping Dev isolation |
| `make mihomo` | Prepare the pinned `verge-mihomo` binary in local cache |
| `make mihomo-check` | Check upstream Mihomo releases against `assets/mihomo/manifest.json` |
| `make mihomo-upgrade` | Advance the pinned Mihomo manifest and refresh local cache |
| `make tapd` | Fetch and verify the pinned `verge-tapd` binary in the local cache |
| `make tapd-check` / `make tapd-upgrade` | Check or advance `assets/tap/manifest.json` |

---

## Environment Overrides

| Variable | Purpose |
| --- | --- |
| `VERGE_DATA_DIR` | Absolute data directory path (Dev defaults to `~/Library/Application Support/Verge Dev`; stable defaults to `~/Library/Application Support/Verge`) |
| `VERGE_DEV_PROFILE` | `dev` (default) or `release` optimization for `make dev` |
| `VERGE_DIST_DIR` | Absolute output directory for `make release` (defaults to `<repo>/dist`) |
| `VERGE_MIHOMO_BIN` | Override the Mihomo executable path |
| `VERGE_MIHOMO_CACHE_DIR` | Override the local Mihomo cache directory |
| `VERGE_MIHOMO_MANIFEST` | Override the Mihomo sidecar manifest path |
| `VERGE_TAPD_PATH` | Use a local `verge-tapd` build instead of downloading and verifying the pinned binary |
| `VERGE_TAPD_CACHE_DIR` | Override the local `verge-tapd` cache directory |
| `VERGE_TAPD_MANIFEST` | Override the `verge-tapd` sidecar manifest path |
| `VERGE_CONTROLLER` | Override the loopback controller address |
| `VERGE_SECRET` | Override the controller secret |
| `VERGE_NETWORK_SERVICES` | Comma-separated macOS network service names |
| `VERGE_HELPER_SOCKET` | Override the privileged-helper Unix socket path |
| `VERGE_CODESIGN_IDENTITY` | Apple Developer ID code-signing identity for `make release` (defaults to ad-hoc `-`) |

---

## Building Release Artifacts

### macOS (`arm64`)

```bash
make release
```

Outputs in `dist/` (or `$VERGE_DIST_DIR`):

- `Verge.app` — Standalone application bundle with pinned `verge-mihomo`, `verge-helper`, and `verge-tapd`
- `Verge-macos-arm64.dmg` & `.sha256` — Drag-to-install DMG with the same Finder layout locally and in CI. The first build installs hash-pinned Python wheels from `scripts/dmg-requirements.txt` into `.cache/`. Packaging mounts the image read-only to verify the background, icon positions, Applications link and app contents.
- `Verge-macos-arm64.zip` & `.sha256` — In-app updater archive

With Developer ID signing:

```bash
VERGE_CODESIGN_IDENTITY="Developer ID Application: Example (TEAMID)" make release
```

- **Local signing vs. CI notarization**: `make release` (`apps/verge/scripts/build-macos-app.sh`) handles local code signing (ad-hoc `-` by default, or your `VERGE_CODESIGN_IDENTITY`) and packaging; Apple notarization (`xcrun notarytool`) and stapling (`xcrun stapler`) run in `.github/workflows/release.yml` when Apple signing and notary secrets are configured. Note that `release.yml` creates a `--draft` GitHub Release for manual review before publication.
- **In-app self-update verification**: Verge verifies `Verge-macos-arm64.zip` against `Verge-macos-arm64.zip.sha256`, checks `codesign --verify --deep --strict`, and enforces same-signer identity matching (an ad-hoc build only upgrades to an ad-hoc build; a Developer ID build only upgrades to the same signing authority). See [SECURITY.md](../SECURITY.md) for details.

Useful helpers:
- `make release-size` — Print artifact sizes
- `make release-run` — Build and launch the release bundle from the terminal

### Linux (`x86_64`)

```bash
./scripts/build-linux-release.sh
```

Produces `dist/Verge-linux-x86_64.tar.gz` and `.sha256`.

### Windows (`x86_64` or `arm64`)

```powershell
./scripts/build-windows-release.ps1
```

The script defaults to the Rust host. The release workflow builds `Verge-windows-x86_64.zip` and `Verge-windows-arm64.zip` on separate Windows runners. Each ZIP has its own `.sha256`. The script checks the PE architecture of every bundled executable before compression.

---

## Update behavior

Use **Settings → About** for Verge and **Settings → Cores** for Mihomo and
Verge Tap. Each component has its own automatic check, disabled by default.
Manual checks open the release notes for a new version or briefly report
the result without adding a settings row. Enabled background checks run at
startup and every 24 hours while the GUI is open. Select the notification
to review a release. Only **Update now** starts downloading.
If the published version changes before installation, check again to review it.

Mihomo follows the version pinned in `assets/mihomo/manifest.json` on the
Verge main branch. Verge checks both the archive and executable digests.
On restart the managed executable takes precedence only if its manifest
is newer than the bundled one and its digest matches. Explicit
`VERGE_MIHOMO_BIN` and `VERGE_MIHOMO_MANIFEST` overrides retain precedence.

Builds bundle the Verge Tap version pinned in `assets/tap/manifest.json`.
In-app updates check [Verge Tap releases](https://github.com/zzzgydi/verge-tap/releases)
independently and verify the archive against the published checksum when present.
At runtime, an explicit `VERGE_TAPD_PATH` takes priority over the managed
binary in the data directory, followed by the bundled binary.

## Testing

CI checks shell syntax and Python tests on Ubuntu before starting platform jobs.
Changes limited to Markdown, `docs/`, `site/`, or `skills/` skip all platform jobs.
Other pushes to `main` and all manual CI runs test every platform.
On `v2` and pull requests, Linux and Windows run by default. CI adds macOS
for native platform, helper, build, and packaging changes, and when a changed
Rust file contains Apple-specific markers in either revision. Use **Run workflow**
on **CI** to request a full check for changes with indirect platform effects.

If GitHub fails to assign a Mac, the default branch's `Retry unassigned macOS CI`
workflow can rerun that job up to twice while the commit is current. It requires
a failed CI run, no runner or steps, and an explicit acquisition failure annotation.
It leaves cancelled workflows, test failures, and releases alone.

```bash
# Full Rust workspace test suite + strict Clippy (-D warnings)
./scripts/check-rust-workspaces.sh

# Release manifest helper unit tests
python3 -m unittest scripts/test_mihomo_release.py
python3 -m unittest scripts/test_tap_release.py

# Loopback capture and MCP integration with the pinned cores
make test-tap-e2e

# Opt-in real Mihomo contract tests (requires binary matching assets/mihomo/manifest.json)
MIHOMO_BIN=/absolute/path/to/verge-mihomo cargo test -p verge --test mihomo_contract -- --ignored
MIHOMO_BIN=/absolute/path/to/verge-mihomo cargo test -p verge --test mihomo_runtime_contract -- --ignored
```
