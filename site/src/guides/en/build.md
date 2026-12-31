---
title: Build from Source
description: Install platform prerequisites and build release packages of Verge from the public source repository on macOS, Linux, or Windows.
---

## Get the source code

These commands check out v0.2.0. Substitute another release tag to build a different version.

```bash
git clone --branch v0.2.0 https://github.com/zzzgydi/verge.git
cd verge
```

All platforms require **Rust `1.100+`** (`stable` toolchain with `rustfmt` and `clippy`) and **Python 3**. The build scripts download the pinned `verge-mihomo` and `verge-tapd` binaries for your platform and verify their SHA-256 digests.

## macOS (Apple Silicon, macOS 15+)

You need an Apple Silicon Mac running macOS 15 or newer, Xcode Command Line Tools, Rust `1.100+`, Python 3.11+ with pip, and `jq`. The first DMG build downloads and verifies the pinned packaging tools.

```bash
xcode-select --install
brew install jq python
rustup update stable
rustup component add --toolchain stable rustfmt clippy
```

```bash
make release
```

The build writes to `dist/` by default. Set `VERGE_DIST_DIR` to use a different absolute path.

- `Verge.app` bundles Mihomo, the helper and Verge Tap. Local builds use ad hoc signing by default.
- `Verge-macos-arm64.dmg` is the installer. Open it and drag Verge into Applications.
- `Verge-macos-arm64.zip` is for in-app updates. Both the DMG and ZIP have a matching `.sha256` file.

For UI development, `make dev` launches a separate copy with its own data. It cannot change the system proxy, enable TUN or update the app. Run `make dev-stop` when finished.

## Linux (x86_64 and ARM64)

Build on the target architecture using a native GNU/Linux Rust toolchain. Official packages target Ubuntu 24.04 with a glibc 2.39 baseline. Building on a newer distribution may raise the glibc requirement.

Run these commands on Ubuntu. The first script uses `sudo` to install build tools and development libraries for graphics and audio.

```bash
./scripts/install-linux-build-deps.sh
./scripts/build-linux-release.sh
```

Look in `dist/` for `Verge-linux-x86_64.tar.gz` or `Verge-linux-arm64.tar.gz` and its `.sha256` file. Extract the full archive and run `./verge-gpui`. For a per-user install, run `./verge-gpui --install-for-user`. Once Verge is running, use `~/.local/bin/verge cli status` to check its status.

The release page may also offer deb, rpm, Arch and AppImage packages. Each format is built separately. Availability varies by release.

## Windows (x86_64 and ARM64)

Install the Rust MSVC toolchain, Visual Studio C++ Build Tools, Windows SDK, PowerShell 5.1+ and Python 3. ARM64 also requires Clang. Install Inno Setup 6.3 or later and add the directory containing `ISCC.exe` to `PATH`.

```powershell
.\scripts\build-windows-release.ps1
```

The script defaults to the Rust host architecture. Look in `dist/` for the two packages and their checksums. The `<arch>` in each filename is either `x86_64` or `arm64`.

- `Verge-windows-<arch>-setup.exe` installs Verge for the current user.
- `Verge-windows-<arch>.zip` is portable. Extract the whole archive and run `verge-gpui.exe` with the bundled folders alongside it.

## Verification and updates

Run `./scripts/check-rust-workspaces.sh` for workspace tests and Clippy. Releases bundle the core versions pinned in `assets/mihomo/manifest.json` and `assets/tap/manifest.json`. To test a local [capture](/en/docs/capture/) binary, set `VERGE_TAPD_PATH` before launching the app.

Official builds use a signed manifest to verify the update version, size and SHA-256. Builds without a valid embedded `VERGE_UPDATE_PUBLIC_KEY` cannot verify or install a newer release in the app. Rebuild from a newer tag or [install the official release](/en/#get).
