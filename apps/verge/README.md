# Verge GPUI application

`verge` is the main application crate. Its `verge-gpui` binary is both the GPUI window entry
point and the daemon entry point. Run `scripts/check-rust-workspaces.sh` from the repository root
to validate the workspace.

The crate keeps UI state, typed protocol messages, daemon orchestration, configuration, Mihomo,
and platform integration in separate Rust modules. Views emit typed requests and do not call
Mihomo or macOS APIs directly.

UI changes follow the shared [UI guidelines](../../docs/ui-guidelines.md), with dimensions
in `src/appearance/metrics.rs` and common page headers and panels in `src/pages/components.rs`.

The daemon owns the native tray, the Mihomo and Verge Tap processes, local storage,
and network settings. See the [architecture guide](../../docs/architecture.md)
for the profile compiler and [IPC compatibility](src/ipc/README.md) for the
GUI and daemon handshake.

## Build and test

Run these commands from the repository root on Apple Silicon with macOS 15 or later.

```bash
cargo check --locked -p verge --all-targets
make dev
```

`make dev` verifies the pinned cores and builds `dist/Verge Dev.app` with an
isolated data directory. Use `make dev-stop` to stop the development instance.
`make release` builds the app, DMG and updater ZIP locally. It uses ad hoc
signing by default.

See [development and testing](../../docs/development.md) for prerequisites,
build options and test commands, and [desktop packaging](../../packaging/README.md)
for Windows, Linux and release configuration.

## Application updates

The [updater](src/application/signed_update.rs) checks the signed manifest for
the selected channel and installation format. The embedded update public key
must match the release signing key. macOS also verifies the app bundle and
signing identity. See [update behavior](../../docs/development.md#update-behavior)
and [integrity checks](../../SECURITY.md#5-integrity-and-updates).
