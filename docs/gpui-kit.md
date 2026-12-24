# GPUI Kit integration

Verge uses the stable `gpui-kit 1.1.0` release.
`Cargo.lock` resolves its default GPUI backend to the official `gpui 0.3.0`
family (without enabling the optional `gpui-fast` backend). Use the
[official documentation](https://gpui-kit.com/docs/) together with the source
of the locked release when checking signatures; website examples may include
changes newer than the release.

## Dependencies and imports

The application has one UI dependency:

```toml
[dependencies]
gpui-kit = { version = "1.1.0", features = ["tree-sitter-yaml", "tree-sitter-javascript"] }

[dev-dependencies]
gpui-kit = { version = "1.1.0", features = ["test-support"] }
```

Use the facade throughout application code:

| Purpose | Import / entry point |
| --- | --- |
| GPUI entities, windows, elements, actions, macros | `gpui_kit::{...}` |
| Styled controls, theme, Root, scrolling | `gpui_kit::component::{...}` |
| Behavior primitives and semantic tokens | `gpui_kit::base::{...}` |
| Default component icon assets | `gpui_kit::assets::Assets` |
| Platform APIs | `gpui_kit::platform::{...}` |
| Bootstrap | `gpui_kit::application()` and `gpui_kit::init(cx)` |
| Window creation | `gpui_kit::open_window(options, cx, build).await` inside `cx.spawn`; returns `(AnyWindowHandle, Entity<V>)` |
| UI tests | `#[gpui_kit::test]` and explicit test type imports |

Do not add a separate Zed Git GPUI dependency or alias an old component package.
The Kit dependency selects compatible GPUI types. The lockfile still contains
`gpui-component` and `gpui-component-macros`: these are the styled layer and its
macros inside GPUI Kit, both at 1.1.0, not leftover application dependencies.
Because Cargo still resolves disabled optional dependencies, the root
`Cargo.toml` temporarily patches unused optional `gpui-fast*` crates to
compile-guarded stubs under `crates/gpui-fast-stubs/` to avoid an
`icu_properties` version conflict (`^2.4` vs `~2.3`) with `boa_engine =0.22.0`;
those stubs are never compiled into `verge`.

Default features include components and the standard icon assets. Verge's custom
`Assets` source (`apps/verge/src/assets.rs`) serves `branding/logo.svg` and the
complete Kubai Line monochrome static SVG icon set (`apps/verge/src/kubai_icons/`),
resolving all referenced application and component icons to Kubai Line and falling
back to `gpui_kit::assets::Assets` only for non-overridden paths. `test-support` is enabled only
for development tests. YAML and JavaScript grammars enable syntax highlighting in
`EditorState`; declaring a language without its grammar feature renders plain text.
No JavaScript shell or webview is enabled.

## Window and state ownership

- Initialize Kit before constructing any component-backed views. Open windows
  with `gpui_kit::open_window`; its Base Root owns the component window state and
  automatically mounts sheet, dialog and notification layers. Do not render
  these layers manually from `MainView`.
- Retain inputs, editors, subscriptions, scroll handles and page entities across
  renders. `render` describes the current frame and does not perform backend IO.
- Continue sending typed requests to the daemon. Keep the existing feature modules
  and helper privilege boundary; a dependency migration does not require a crate
  for each page.
- Read semantic colors from the component theme. After applying Verge's palette
  through `Theme::global_mut`, call `Theme::sync_base(cx)` so Base text, scrolling
  and other shared facilities receive the same theme.
- Follow [DESIGN.md](../DESIGN.md) for product design and layout, and
  [UI implementation notes](ui-guidelines.md) for retained state and geometry.

## Validation and platform scope

Run `./scripts/check-rust-workspaces.sh` for the application, UI interaction tests
and helper, followed by strict Clippy. Test modules
should import Kit types explicitly: a glob import also brings in its `test` macro
and can shadow Rust's ordinary `#[test]`.

For pixels on macOS, Kit exposes `HeadlessAppContext::with_platform` and
`capture_screenshot` with the Metal renderer. Initialize AppKit on the main thread;
an ordinary Rust test harness uses worker threads. Use production views and assets,
and keep screenshot checks separate from event/state assertions.

The current [installation guide](https://gpui-kit.com/docs/installation) specifies
macOS 15+ for development, and `gpui 0.3.0` / `gpui-macros 0.3.0` require Rust
`1.100.1` (`>= 1.100` for `DropGuard` and `str::trim_prefix`). The repository's
`rust-toolchain.toml` pins bare `cargo` invocations to `stable`, and workspace
scripts resolve installed `1.100.1` or `stable` (`>= 1.100`) via
`scripts/rust-toolchain.sh`. The application bundle also requires macOS 15.0;
both build scripts set `MACOSX_DEPLOYMENT_TARGET=15.0`. The prebuilt Mihomo
executable may carry an older Mach-O minimum; the application bundle requires
macOS 15.0.

References: [setup](https://gpui-kit.com/docs/getting-started),
[assets](https://gpui-kit.com/docs/assets),
[coding](https://gpui-kit.com/docs/coding-guides),
[design](https://gpui-kit.com/docs/design-guides),
[testing](https://gpui-kit.com/docs/test).
