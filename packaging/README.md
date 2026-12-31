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

The [Release workflow](../.github/workflows/release.yml) reads the app version from `apps/verge/Cargo.toml`. Set the repository variable `VERGE_UPDATE_PUBLIC_KEY` before building so each app embeds the verification key. Store the matching `VERGE_UPDATE_PRIVATE_KEY` only as a secret in the protected `release` environment. Both use standard Base64 of 32 raw bytes. The private value is an Ed25519 seed. The signer rejects missing or mismatched keys.

Manual runs build artifacts only. For a tag push, the tag must match the app version exactly, including the leading `v` on the tag. The workflow checks eight required downloads and their SHA-256 files before creating an unpublished draft.

| Tag | Draft type | Update metadata |
| --- | --- | --- |
| `vX.Y.Z` | Stable | `stable.json` and `stable.json.sig` |
| `vX.Y.Z-beta.N` or `vX.Y.Z-rc.N` | Prerelease | `beta.json` and `beta.json.sig` |

The workflow verifies and uploads each optional Linux package separately. It reports failures in the workflow summary and signs a manifest covering only successfully uploaded packages. A required upload or signing failure triggers cleanup of the current draft. Before publishing, review the draft assets and keep the manifest and detached signature together. Editing the JSON, even its final newline, invalidates the signature.
