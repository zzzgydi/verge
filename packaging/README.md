# Desktop packages

Run commands from the repository root. All builds use the version in the Verge application manifest. Keep each archive and its matching SHA-256 file together.

## Windows

Use a native MSVC Rust toolchain, Python 3 and Inno Setup 6.3 or newer with ISCC.exe on PATH. CI pins Inno Setup 6.7.4 and checks its download digest.

```powershell
./scripts/build-windows-release.ps1
```

The ZIP and Setup contain the same binaries for the selected architecture. Setup defaults to `%LOCALAPPDATA%\Programs\Verge` and adds a Start menu shortcut. It does not install a privileged service or delete user data. The application requests authorization separately for the helper. Uninstall removes the Verge login command and its startup approval only if the command points to this installation.

The Windows SDK resource compiler embeds VERSIONINFO in the desktop client and helper. Both files and Setup use the full Verge release version from `apps/verge/Cargo.toml` as ProductVersion. The fourth component of the numeric version uses 1000 + N for beta, 2000 + N for RC and 3000 for a stable release. The helper still reports its own service version at runtime. The packaging script checks product identity, file description, version and original filename before writing final checksums.

Version resources do not sign a binary. Follow the [Code signing policy](../docs/code-signing.md). When introducing Authenticode, sign the app and helper before computing the helper digest and creating the archives. Sign Setup before generating distribution checksums and the update manifest. Preserve pinned upstream binaries.

## Linux

Build on a native x86_64 or aarch64 host. On Ubuntu 24.04, run the dependency installer before building.

```sh
./scripts/install-linux-build-deps.sh
VERGE_MAX_GLIBC=2.39 ./scripts/build-linux-release.sh
```

CI reuses both Ubuntu 24.04 archives on Ubuntu 26.04 for CLI and per-user installation tests. The archive contains the main executable, helper, both engines, icon and notices. The build reports the highest glibc version required by their ELF symbols. A display server, compatible graphics drivers and a working desktop session are still needed for the GUI.

Each command below repackages and verifies the archive independently. Install `desktop-file-utils` for every format, `rpm` and `libarchive-tools` for RPM, `libarchive-tools` for Arch, and `squashfs-tools` for AppImage. The script fetches pinned, checksum-verified nFPM or AppImage runtime binaries.

```sh
./scripts/package-linux.sh deb
./scripts/package-linux.sh rpm
./scripts/package-linux.sh arch
./scripts/package-linux.sh AppImage
```

The system packages install under `/opt/Verge`. The desktop entry and `/usr/bin/verge` both point to `/opt/Verge/verge-gpui`. The adjacent `.verge-package` records which package manager owns the installation. An AppImage uses the same executable through AppRun. Mark the downloaded AppImage executable before use.

## Release configuration

Set the repository variable `VERGE_UPDATE_PUBLIC_KEY` before building. Store the matching `VERGE_UPDATE_PRIVATE_KEY` only in the protected `release` environment. Both use standard Base64 of 32 raw bytes, with the private value representing an Ed25519 seed.

Manual release runs build artifacts only. A matching tag push creates an unpublished draft after all eight required downloads pass verification. Each optional Linux package is downloaded, verified and uploaded separately. Failed pairs are excluded from signing and reported in the workflow summary. The signing step covers only the uploaded packages. A required upload or signing failure triggers cleanup of the current draft. Stable tags use `stable.json`. Tags ending in `-beta.N` or `-rc.N` use `beta.json` and create a prerelease draft. Publish the corresponding detached `.json.sig` with the manifest.
