---
title: Build from Source
description: Install platform prerequisites and build release packages of Verge from the public source repository on macOS, Linux, or Windows.
---

## Get the source code

Clone the public repository and enter the project directory:

```bash
git clone https://github.com/zzzgydi/verge.git
cd verge
```

All platforms require **Rust `1.100+`** (`stable` toolchain with `rustfmt` and `clippy`) and **Python 3**. The build scripts automatically download and SHA-256 verify the pinned `verge-mihomo` proxy core for your target platform.

## macOS (Apple Silicon, macOS 15+)

You need an Apple Silicon Mac running macOS 15 or newer, Xcode Command Line Tools, Rust `1.100+`, Python 3, and `jq`:

```bash
xcode-select --install
brew install jq
rustup update stable
rustup component add --toolchain stable rustfmt clippy
```

```bash
make release
```

Outputs are written to `dist/` (or an absolute path set via `VERGE_DIST_DIR`):

- `Verge.app`: Standalone application bundle with verified `verge-mihomo`, `verge-helper`, and optional `verge-tapd` when supplied.
- `Verge-macos-arm64.dmg` and `.sha256`: Drag-to-install disk image and checksum.
- `Verge-macos-arm64.zip` and `.sha256`: In-app updater archive and checksum.

Drag `Verge.app` into Applications and open it.

For UI development, `make dev` launches a separate copy with its own data. This build cannot modify the system proxy, TUN or update settings. Run `make dev-stop` when finished.

## Linux (x86_64)

Along with Rust `1.100+` and Python 3, install the desktop graphics and audio development libraries (Debian / Ubuntu example):

```bash
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  pkg-config cmake libasound2-dev libfreetype-dev libfontconfig1-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
  libxcb1-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libvulkan-dev libssl-dev
```

```bash
./scripts/build-linux-release.sh
```

Outputs in `dist/`:

- `Verge-linux-x86_64.tar.gz` and `.sha256`: Portable archive containing `verge-gpui`, `sidecar/verge-mihomo`, and `helper/verge-helper`.

Extract the archive and run `./verge-gpui` from the extracted directory. Keep the bundled folders together.

## Windows (x86_64 / ARM64)

Install Rust `1.100+` (`msvc` toolchain with Visual Studio C++ build tools), PowerShell 5.1+, and Python 3.

Run in PowerShell:

```powershell
./scripts/build-windows-release.ps1
```

Outputs in `dist/`:

- `Verge-windows-x86_64.zip` and `.sha256`: Portable archive containing `verge-gpui.exe`, `sidecar/verge-mihomo.exe`, and `helper/verge-helper.exe` (building on Windows ARM64 produces `Verge-windows-arm64.zip`).

Extract the archive and run `verge-gpui.exe` on Windows. Keep the other folders alongside it.

## Optional capture core and verification

- **Bundling `verge-tapd`**: The MitM capture core is optional. While `assets/tap/manifest.json` is unpinned, build scripts skip it automatically. If you have a local `verge-tapd` binary, point `VERGE_TAPD_PATH` to it before running the build script to bundle it (see [Traffic Capture (MitM)](/en/docs/capture/) for usage).
- **Run local checks**: Run `./scripts/check-rust-workspaces.sh` to run the Rust test suite and Clippy checks after source edits.
- **Next step**: Once built and installed, head to [Quick Start](/en/docs/) to import your first profile and verify connectivity.
