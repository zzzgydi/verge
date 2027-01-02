# Verge Design Specification (Cell Desktop GPUI Edition)

This is the authoritative specification for Verge's interface. Every page and shared
component builds 1:1 on the locally vendored **Cell Desktop GPUI Design System**
([crates/cell-ui](crates/cell-ui/src/lib.rs)) and its token sources in
[design-system](design-system/README.md).

## 1. Architecture & Principles

- **100% Locally Vendored `cell_ui`**: Verge path-depends on `crates/cell-ui` and
  `crates/cell-ui/fx` with vendored GPUI patches under `crates/cell-ui/vendor/`.
  Zero external `/BARNBURNS/cell` references exist in manifests or source.
- **Single Seam (`cell_bridge.rs`)**: [apps/verge/src/cell_bridge.rs](apps/verge/src/cell_bridge.rs)
  maps Verge telemetry semantics, delay tiers, squircle looks, and Hugeicons Stroke
  Rounded paths onto `cell_ui` primitives.
- **Cross-Platform Parity**: Desktop GPUI shares exact color tones, 11 typography tiers,
  spacing rhythm, squircle curvature, and Hugeicons glyphs with Cell iOS and Web.
- **Honest Telemetry**: Missing measurements render as explicit unknown states (`—`,
  `Untested`, `Offline`, `Timeout`), never fabricated zeros.

## 2. Typography

Embedded fonts live under `crates/cell-ui/fonts/ttf/` and are registered via
`cell_ui::install_fonts(cx)`:

- **UI Face**: `Cell Sans` (Regular 400 & Medium 500 only — two-weight discipline;
  Latin variant `Cell Sans Latin` for `ja` / `zh-Hant` fallbacks).
- **Monospace Face**: `Google Sans Code` for rates, latencies, ports, versions, rule
  payloads, logs, and token symbols.
- **OpenType Tabular Numerals**: Apply `.tabular()` (`tnum`) to every live metric so
  digits stay rock-steady during 1 Hz updates.

| Token (`cell_ui::tokens::style`) | Size / Line (px) | Weight | Usage |
| --- | --- | --- | --- |
| `HERO` | 36 / 44 | 400 | Hero display headings |
| `PAGE` | 28 / 36 | 400 | Page titles & primary KPIs |
| `HEAD` | 22 / 28 | 400 | Compact headers & modal titles |
| `TITLE` | 16 / 22 | 500 | Section headings |
| `PROSE` | 16 / 26 | 400 | Long-form reading |
| `BODY` | 14 / 22 | 400 | Multi-line descriptions |
| `BASE` / `BASE_MEDIUM` | 14 / 20 | 400 / 500 | Default rows, buttons, labels |
| `CHAT` / `CHAT_MEDIUM` | 13 / 20 | 400 / 500 | Dense streams & rule payloads |
| `NOTE` | 12 / 18 | 400 | Metadata & helper copy |
| `LABEL` / `LABEL_MEDIUM` | 12 / 16 | 400 / 500 | Controls, badges, navigation |
| `CAPTION` / `CAPTION_MEDIUM` | 11 / 16 | 400 / 500 | Timestamps, token tags, caps |

## 3. Color Palette & Polarity

All colors flow through `cell_ui::palette` (`Tone::new(light, dark)`) resolved at
render time by `cell_ui::theme::ink(tone, cx)`. Never hard-code RGB literals in pages.

| Role | Token | Light | Dark | Usage |
| --- | --- | --- | --- | --- |
| Window Frame | `WINDOW` | `#E1E1E1` | `#141414` | Outer frame & sidebar rail |
| Canvas | `BACKGROUND` | `#F2F2F2` | `#141414` | Primary page canvas |
| Elevated Pane | `PANE` | `#F2F2F2` | `#1B1B1B` | Secondary column & nav drawer |
| Card Surface | `CARD` | `#FAFAFA` | `#222222` | Opaque cards & main workspace |
| Popover | `POPOVER` | `#FAFAFA` | `#2B2B2B` | Menus & floating overlays |
| Recessed Well | `MUTED` | `#EAEAEA` | `#2B2B2B` | Inset tonal wells & inactive tracks |
| Hairline | `HAIRLINE` | `#1A1A1A · 8%` | `#ECECEC · 7%` | 1px dividers & card strokes |
| Strong Hairline | `HAIRLINE_STRONG` | `#1A1A1A · 14%` | `#ECECEC · 12%` | Active edges & control rings |
| Primary Ink | `PRIMARY` / `FOREGROUND` | `#1A1A1A` | `#ECECEC` | Headlines & primary cream button |
| Signature Accent | `NEON` | `#FF3782` | `#FF3782` | Restrained brand highlight & Photon CTA |
| Secondary Accent | `AZURE` | `#007CFF` | `#007CFF` | Upload telemetry, info accent, update pill |
| Success | `SUCCESS` | `#2A9B4F` | `#2A9B4F` | Connected state & `< 200 ms` latency |
| Warning | `WARNING` | `#DB9A0D` | `#DB9A0D` | Degraded state & `200–799 ms` latency |
| Destructive | `DESTRUCTIVE` | `#DC2627` | `#DC2627` | Errors, destructive actions & timeout |

**Verge Delay Tiers** (`crate::cell_bridge::delay_tone`):
- `1..200 ms` → `palette::SUCCESS`
- `200..800 ms` → `palette::WARNING`
- `>= 800 ms` → `palette::NEON_STRONG`
- `0` (failed/timeout) → `palette::DESTRUCTIVE`

## 4. Surfaces, Geometry & Materials

- **GPU Squircles (`Rounding::squircle`)**: Continuous-curvature corners rendered on
  the GPU via `Surface` / `TwSurfaceExt` (`radius::SM` 4px, `MD` 6px, `LG` 10px,
  `CARD` 14px, `SURFACE` 24px). Capsules use `Rounding::capsule()`.
- **Liquid Glass (`cell_ui::frosted`)**: Single-pass GPU refraction, `blur(8px)`,
  `saturate(150%)`, bevel speculars, and cutout shadows — automatically falling back
  to opaque `skin::floating(cx)` when Reduce Transparency is enabled or on Linux.
- **Progressive Blur Edges (`FrostEdge`)**: `DashboardPanel` mounts `HeaderFrost` and
  `FooterFrost` (`cell_ui::primitives::soft_edge`) behind floating 48px headers so
  scrolled content dissolves smoothly without hard clipping borders.
- **Core Controls**:
  - **Buttons**: Cream capsule `Button` (`Primary`, `Secondary`, `Danger`, `Photon`,
    `Glass`, `Muted`, `Ghost`, `Selected`, `Dashed`, `Icon` 36×36 circle).
  - **3D Switches**: CNC-milled track + ceramic thumb + `--neon` active dimple
    (`Small` 36×20, `Medium` 44×24, `Large` 52×28).
  - **Segmented**: Liquid Glass capsule track (`Segmented::new(...).glass(true)`) with
    spring-driven 4-axis thumb.
  - **Badges**: Monochrome capsule `Badge` (`Primary`, `Secondary`, `Danger`, `Outline`,
    `Beta`) for static status labels only.
  - **HUD Toasts**: Single-slot 148×148 frosted square HUD via `push_toast` +
    `toast_layer`.

## 5. Iconography (Hugeicons Stroke Rounded)

All icons resolve to embedded **Hugeicons Stroke Rounded** SVGs in
`crates/cell-ui/icons/cell-icons/`, aligned 1:1 with Cell iOS. Use `cell_ui::Icon::*`
enums directly (`icon.el(I::MD, color)`) or `cell_bridge::hugeicon`. Legacy Lucide and
Kubai paths are prohibited in `apps/verge/src/pages/` and `apps/verge/src/view/`.

## 6. Live Design System Showcase

Verge ships an interactive, in-app Design System page at
[apps/verge/src/pages/design_system.rs](apps/verge/src/pages/design_system.rs):

1. **Cell UI Showcase (12 Sections)**: mounts `cell_ui::showcase::ShowcaseView` with
   live section switching, scroll reset, interactive state updates, and click-to-copy
   token toasts via `cell_ui::push_toast`.
2. **Verge × Cell System**: interactive Light/Dark polarity switcher previewing Cell
   tokens, Verge latency tiers, 11-tier Cell Sans + `Google Sans Code` telemetry
   metrics, 3D Switches, Cream & Glass Buttons, Liquid Glass Segmented, squircle radii,
   and a 64-icon click-to-copy Hugeicons Stroke Rounded matrix.

## 7. Verification & Mechanical Gates

Run `scripts/check-design-system.sh` to enforce:
1. Zero external `/BARNBURNS/cell` path references in Cargo manifests or source files.
2. Zero `kubai_icons` imports in `apps/verge/src/pages/` and `apps/verge/src/view/`.
3. Embedded Cell Sans, Cell Sans Latin, Google Sans Code fonts and Hugeicons SVGs exist.
4. Valid GEB protocol markers exist across `GEMINI.md` maps.
