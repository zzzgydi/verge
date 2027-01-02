# Verge Design System Assets & Architecture

This directory stores the cross-platform design token sources and quick-reference
documentation backing Verge's locally vendored **Cell Desktop GPUI** crate
([crates/cell-ui](../crates/cell-ui/src/lib.rs)).

## Directory Contents

| File | Purpose |
| --- | --- |
| `tokens/common.yaml` | Shared cross-platform color palette, typography, spacing, and constant definitions |
| `tokens/law.yaml` | Structural and visual design laws shared across all five Cell platforms |
| `tokens/big.yaml` | Large-screen density overrides (desktop & web spacing, radii, icons, avatars, chat) |
| `tokens/small.yaml` | Mobile density overrides (reference for iOS / Android / HarmonyOS parity) |
| `tokens/desktop.yaml` | Desktop-specific layout and shell metrics |
| `tokens/web.yaml` | Web-specific overrides (parity reference for `ShowcaseView`) |
| `tokens/ios.yaml` | iOS overrides (parity reference for Hugeicons & Liquid Glass geometry) |
| `tokens/android.yaml` | Android overrides |
| `tokens/harmony.yaml` | HarmonyOS overrides |
| `UI_METHODS.md` | Condensed API cheat sheet for Cell Tailwind-for-GPUI DSL primitives |
| `hugeicons.json` | Canonical semantic-name → Hugeicons Stroke Rounded glyph mapping table |

Generated Rust tables inside `crates/cell-ui/src/foundation/` (`palette_gen.rs`,
`tokens_gen.rs`, `timing_gen.rs`, `limits_gen.rs`, `prices_gen.rs`, `covers_gen.rs`,
`storage_gen.rs`, `flags_gen.rs`) originate from these YAML sources.

## `crates/cell-ui` Six-Layer Architecture

Dependencies strictly flow downward from layer 6 to layer 1:

1. **`foundation/`**: `Tone`, generated `palette` & `tokens`, `theme::ink`, `typeface`
   (`Cell Sans`, `Cell Sans Latin`, `Google Sans Code`), `motion` springs/curves,
   `access` (Reduce Transparency / Contrast / Motion), `layer` z-order, and `icons`
   (`Icon` enum + `Assets` loader).
2. **`geometry/`**: Pure GPUI-free math for continuous-curvature squircles, capsules,
   shadows, bubbles, cutouts, and avatars.
3. **`primitives/`**: `Surface` / `Look` / `Rounding`, `skin` shadow recipes, `fade`,
   `soft_edge` (`FrostEdge` / `HeaderFrost` / `FooterFrost`), `picture`, and
   Tailwind-for-GPUI `dsl` (`TwExt`, `TwSurfaceExt`, layout & label builders).
4. **`effects/`**: GPU `frosted` Liquid Glass, `aura`, `dust`, `heatwave`,
   `lucy_shimmer`, `particle_rays`, and `kinetic_scroll` physics.
5. **`components/`**: Reusable UI primitives (`Button`, `Switch`, `Segmented`, `Badge`,
   `DashboardPanel`, `ModalShell`, `Menu`, `Settings*`, `ScrollBody`, `Toast`, etc.).
6. **`chat/` · `maker/` · `viewer/` · `showcase/`**: Domain composites and the built-in
   12-section `ShowcaseView` mounted inside `apps/verge/src/pages/design_system.rs`.

## Adding a Hugeicons Stroke Rounded Glyph (iOS-Aligned)

1. Check `design-system/hugeicons.json` to locate the canonical Hugeicons Stroke Rounded
   slug matching Cell iOS (keep the same semantic name across platforms).
2. Place the normalized monochrome SVG (`currentColor`, rounded stroke caps/joins) in
   `crates/cell-ui/icons/cell-icons/<glyph>.svg`.
3. Add a single line inside the `icons!` macro table in
   `crates/cell-ui/src/foundation/icons.rs`:
   ```rust
   /// Short semantic description
   MyIcon "my-icon",
   ```
4. If the icon also replaces a legacy Lucide/gpui-kit asset path, add the mapping arm in
   `resolve_hugeicon_svg` inside `apps/verge/src/cell_bridge.rs`.
5. Run `scripts/check-design-system.sh` and preview the glyph inside the in-app
   **Verge × Cell System → Hugeicons Gallery**.
