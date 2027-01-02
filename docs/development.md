# Development & Building

This guide covers building Verge from source, running an isolated development instance alongside a daily-driver installation, packaging release artifacts, and running the test suite.

---

## Requirements

The default desktop build uses the native C/C++ toolchain for `aws-lc-rs`. The supported native targets need no separate CMake installation for the update verifier. The Ubuntu dependency installer already includes CMake.

### macOS (Primary)
- **macOS 15+** (Apple Silicon for `.app` / `.dmg` packaging)
- **Xcode Command Line Tools**
- **Rust `1.100+`** with `rustfmt` and `clippy`. The workspace selects `stable`. The macOS build and test scripts honor `RUSTUP_TOOLCHAIN` and otherwise prefer an installed `1.100.1` toolchain.
- **Python 3** and **`jq`** for development. DMG packaging requires Python 3.11+ with pip. The packaging script checks `python3` on your PATH first, then looks for an installed interpreter via `uv` or Homebrew.

```bash
xcode-select --install
brew install jq python
rustup update stable
rustup component add --toolchain stable rustfmt clippy
```

### Linux (`x86_64` or `arm64`)

Use a native GNU/Linux Rust `1.100+` toolchain and Python 3. On Ubuntu 24.04, run [the dependency installer](../scripts/install-linux-build-deps.sh) to install GPUI libraries and build tools. The [desktop workflow](../.github/workflows/desktop.yml) builds on both architectures and rejects archives requiring glibc newer than 2.39.

### Windows (`x86_64` or `arm64`)

Install Rust `1.100+` for MSVC, Visual Studio C++ Build Tools, the Windows SDK, PowerShell 5.1+ and Python 3. For ARM64, install **C++ Clang Compiler for Windows** in Visual Studio Build Tools and make `clang.exe` and `clang-cl.exe` available on `PATH`. Add Inno Setup 6.3+ to `PATH` so the packaging script can find `ISCC.exe`.

### Nix (Linux)

With flakes enabled, `nix develop` provides the toolchain that `rust-toolchain.toml` names, the GPUI libraries, Python 3 and `jq`. With [direnv](https://direnv.net), run `direnv allow` once and the shell loads whenever you enter the checkout.

`flake.lock` records which release `stable` means. Run `nix flake update rust-overlay` to move to a newer one.

---

## Running in Development (macOS)

```bash
git clone https://github.com/zzzgydi/verge.git
cd verge
make dev
```

`make dev` builds and launches `dist/Verge Dev.app` (`com.zzzgydi.verge.dev`) with isolated storage at `~/Library/Application Support/Verge Dev` and a separate Keychain service, so it runs safely alongside `/Applications/Verge.app`.

Dev builds block changes to the system proxy and PAC settings, TUN activation, helper installation and removal, capture CA installation, global hotkeys, login items and Verge self-updates.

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
| `VERGE_DATA_DIR` | Absolute data directory path (macOS defaults to `~/Library/Application Support/Verge Dev` for Dev and `~/Library/Application Support/Verge` for release builds) |
| `VERGE_DEV_PROFILE` | `dev` (default) or `release` optimization for `make dev` |
| `VERGE_DIST_DIR` | Output directory for desktop packages (defaults to `<repo>/dist`). Use an absolute path on macOS. |
| `VERGE_UPDATE_MLDSA65_PUBLIC_KEY` | Standard Base64 encoding of the 1952-byte raw ML-DSA-65 public key. The desktop build embeds it for in-app update verification. See [release configuration](../packaging/README.md#release-configuration). |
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

The build writes these files to `dist/` or `$VERGE_DIST_DIR`.

- `Verge.app` — Standalone application bundle with pinned `verge-mihomo`, `verge-helper`, and `verge-tapd`
- `Verge-macos-arm64.dmg` & `.sha256` — Drag-to-install DMG with the same Finder layout locally and in CI. The first build installs hash-pinned Python wheels from `scripts/dmg-requirements.txt` into `.cache/`. Packaging mounts the image read-only to verify the background, icon positions, Applications link and app contents.
- `Verge-macos-arm64.zip` & `.sha256` — In-app updater archive

To sign locally with an installed Developer ID identity, set `VERGE_CODESIGN_IDENTITY` for the build.

```bash
VERGE_CODESIGN_IDENTITY="Developer ID Application: Example (TEAMID)" make release
```

`make release` uses ad hoc signing by default. It verifies the app bundle locally and does not submit it to Apple. The [Release workflow](../.github/workflows/release.yml) uses Developer ID when the Apple signing credentials are configured. With notarization credentials as well, it submits the ZIP, staples the app, rebuilds the ZIP and DMG, then submits and staples the DMG. It regenerates checksums for the final files.

Use `make release-size` to print artifact sizes. `make release-run` rebuilds and opens the release app with its regular data directory unless you set `VERGE_DATA_DIR`.

### Linux (`x86_64` or `arm64`)

```bash
# On Ubuntu 24.04
./scripts/install-linux-build-deps.sh
VERGE_MAX_GLIBC=2.39 ./scripts/build-linux-release.sh
```

The native build creates `Verge-linux-<arch>.tar.gz` and its `.sha256` file. See [Linux packaging](../packaging/README.md#linux) for optional deb, RPM, Arch and AppImage builds.

### Windows (`x86_64` or `arm64`)

```powershell
./scripts/build-windows-release.ps1
```

The script uses `-Target`, then `CARGO_BUILD_TARGET`, then the Rust host triple. It builds `Verge-windows-<arch>.zip` and `Verge-windows-<arch>-setup.exe`, each with its own `.sha256`. Windows builds are [unsigned](code-signing.md).

### Release workflow

Run **Release** manually to build artifacts and optionally check a proposed tag against `apps/verge/Cargo.toml`. Desktop builds in GitHub Actions read the verification key from the repository variable. Branch pushes and manual dry runs have no access to the update signing seed.

A matching `v*` tag push starts the release workflow. After maintainer approval in the protected `release` environment, the release job creates a draft and signs the update manifest. Review the [release configuration](../packaging/README.md#release-configuration) before tagging. Publication is a separate manual step.

---

## Update behavior

Use **Settings → About** for Verge and **Settings → Cores** for Mihomo and Verge Tap. Automatic checks default to **on for Verge** and **off for both cores**. Enabled checks run when the GUI starts and every 24 hours while it stays open. Review the release notes and choose **Update now** to download. If the version changes before installation, check again.

**Stable** is the default app channel and follows GitHub's latest stable release. **Beta** compares published stable, beta and RC versions and selects the highest eligible version. Neither channel offers a downgrade. The app verifies the [ML-DSA-65 signature on the update manifest](../SECURITY.md#5-integrity-and-updates) before offering a newer release. A build without a valid embedded public key cannot verify or install a newer release in-app.

The updater matches the installed architecture and package format. macOS and Windows use ZIP archives, including Windows installations made with Setup. Linux uses the matching tarball, AppImage or native package. A missing package blocks that update. The updater checks startup after replacement and can restore the previous app on macOS and user-owned Windows and Linux installs. Native Linux packages use PackageKit (`/usr/bin/pkcon`) for installation and rely on the system package manager for recovery.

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

Changes limited to Markdown, `docs/`, `site/` or `skills/` normally skip the script checks and platform jobs. For code changes, CI checks shell syntax and runs Python tests on Ubuntu before starting platform jobs.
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

# All packaging and workflow tests, including manifest signing with ephemeral keys.
# Run in a Python 3.11+ virtual environment (CI uses Python 3.13).
python3 -m pip install --only-binary=:all: cryptography==51.0.1
python3 -m unittest scripts/test_*.py

# Exercise the actual Python signer and Rust updater with a temporary key.
cargo test --locked -p verge --lib -- --ignored --exact application::signed_update::tests::verifies_python_release_signatures

# Loopback capture and MCP integration with the pinned cores
make test-tap-e2e

# Opt-in real Mihomo contract tests (requires binary matching assets/mihomo/manifest.json)
MIHOMO_BIN=/absolute/path/to/verge-mihomo cargo test --locked -p verge --test mihomo_contract -- --include-ignored
MIHOMO_BIN=/absolute/path/to/verge-mihomo cargo test --locked -p verge --test mihomo_runtime_contract -- --include-ignored
```
