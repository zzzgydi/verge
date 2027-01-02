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

- **UI Face**: `Cell Sans` (thin-editorial **Regular 400** default across every page, header,
  row, metric, badge, and label; Medium 500 reserved solely for minimal showcase anchors;
  Latin variant `Cell Sans Latin` for `ja` / `zh-Hant` fallbacks).
- **Monospace Face**: `Google Sans Code` for rates, latencies, ports, versions, rule
  payloads, logs, and token symbols.
- **OpenType Tabular Numerals**: Apply `.tabular()` (`tnum`) to every live metric so
  digits stay rock-steady during 1 Hz / 120Hz updates.
- **Zero Hardcoded Sizes/Weights**: All production UI text flows strictly through
  `cell_ui::TwExt::type_style(style::*)` (enforced by Shackles Gate 11).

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
| Primary Brand | `PRIMARY` / `RING` | `#796295` | `#C9ABE6` | Verge Muted Violet — primary buttons, focus rings, active 3D switches |
| Primary Ink | `PRIMARY_FOREGROUND` | `#FAFAFA` | `#16121D` | Text & glyphs on `PRIMARY` fills |
| Primary Wash | `EXCITE_WASH` / `SELECTION` | `#F1EBF8` / `#ECE5F4` | `#322742` / `#3D3050` | Subtle tinted violet washes & selection fills |
| Foreground Ink | `FOREGROUND` | `#1A1A1A` | `#ECECEC` | Headlines, body text, and neutral icons |
| Info (Slate Blue) | `INFO` | `#4C74B8` | `#7BA7EB` | Restrained slate-blue info badges & downlink telemetry |
| Success | `SUCCESS` | `#2D8A56` | `#5CC088` | Connected state, trusted CA & `< 200 ms` latency |
| Warning | `WARNING` | `#B87D14` | `#E2AE52` | Upgrade available, paused state & `200–799 ms` latency |
| Destructive | `DESTRUCTIVE` | `#DC2627` | `#DC2627` | Errors, destructive actions & timeout |

**Verge Delay Tiers** (`crate::cell_bridge::delay_tone` / `delay_badge_variant`):
- `1..200 ms` → `palette::SUCCESS` / `BadgeVariant::Success`
- `200..800 ms` → `palette::WARNING` / `BadgeVariant::Warning`
- `>= 800 ms` → `palette::PRIMARY` (`NEON_STRONG` alias, muted violet) / `BadgeVariant::Tinted`
- `0` (failed/timeout) → `palette::DESTRUCTIVE` / `BadgeVariant::Danger`

## 4. Surfaces, Geometry & Materials

- **GPU Squircles (`Rounding::squircle`)**: Continuous-curvature corners rendered on
  the GPU via `Surface` / `TwSurfaceExt` (`radius::SM` 4px, `MD` 6px, `LG` 10px,
  `CARD` 14px, `SURFACE` 24px). Capsules use `Rounding::capsule()`.
- **Liquid Glass (`cell_ui::frosted`)**: Single-pass GPU refraction, `blur(8px)`,
  `saturate(150%)`, bevel speculars, and cutout shadows — automatically falling back
  to opaque `skin::floating(cx)` when Reduce Transparency is enabled or on Linux.
- **Progressive Blur Edges & Text Fade (`cell_bridge::*`)**: Sticky headers wear
  `top_frost`, scrollable lists wear `list_rims` (once per outer viewport, zero per-row
  blur cost), horizontal strips wear `icon_rims_x`, and overflowing single-line labels
  replace blunt `...` ellipsis cliffs with smoothstep per-glyph `fade_text` /
  `fade_text_tail` and 5-stop Oklab `fade_start` / `fade_end` flanking icons.
- **Zero-Hard-Edge Optical Blur Count (`number_flow.rs`)**: 17-tap normalized anisotropic
  Gaussian glyph painter via `ShapedLine::paint` + `with_element_opacity` in a single
  unclipped canvas (zero screen-space framebuffer blur cuts, zero neighbor bleed;
  enforced by Shackles Gate 12).
- **120Hz ProMotion Telemetry & MitM Flows**: `TrafficChartView` and MitM `flows.rs`
  bind directly to GPUI `window.request_animation_frame()` with `O(1)` lookup indices,
  `SharedString` `RowDisplay` caching, and 120Hz animated flow insertions.
- **Core Controls**:
  - **Buttons**: Cream capsule `Button` (`Primary`, `Secondary`, `Danger`, `Photon`,
    `Glass`, `Muted`, `Ghost`, `Selected`, `Dashed`, `Icon` 36×36 circle).
  - **Inputs & Search**: `cell_ui::SearchField` (hairline capsule search bar with clear
    button and shortcut hint) and `cell_ui::Input` (single-line capsule form field with
    restrained `RING` focus border).
  - **Select & Menus**: `cell_ui::Select` (`Field` / `Pill`) and `cell_ui::Menu` via
    `cell_bridge::cell_dropdown` / `cell_context_menu` / `cell_menu_pill_trigger`.
  - **3D Switches**: CNC-milled track + ceramic thumb + Verge Muted Violet (`cx.theme().primary`)
    active dimple (`Small` 36×20 in dialogs, `Medium` 44×24 on primary rows, `Large` 52×28),
    strictly centered via `INNER_PAD = TRACK_INSET - BORDER_WIDTH` and even integer dimples
    (enforced by Shackles Gate 17).
  - **5×5 LED Matrix `Lamp`**: Pure-GPUI CrommaCode `surface::lamp` port
    (`LampState::{Running, Waiting, Error, Done}`) for traffic-light status tabs and
    live sidebar indicators, with zero-CPU static `Done`/`Error` frames.
  - **Platform Window Chrome & Sidebar**: macOS renders zero top header bar (frameless
    traffic lights at `(12, 12)` over a `38pt` safe drag strip); expanded sidebar shows
    only the Verge logo + wordmark at rest (collapse icon fades in on row hover), while
    collapsed `76px` sidebar swaps the logo slot for a centered `44×36` rounded-rect
    `SidebarOpen` button and renders active selections as `44×36` squircles
    (`radius::CONTROL`), never circles. Windows / Linux CSD uses the unified `48px`
    CrommaCode `TitleBar` header.
  - **Segmented**: Liquid Glass capsule track (`Segmented::new(...).glass(true)`) or
    transparent pill bar with spring-driven 4-axis thumb.
  - **Badges**: Unified capsule `Badge` (`Primary`, `Tinted`, `Secondary`, `Outline`,
    `Success`, `Warning`, `Danger`, `Info`, `Beta`) with optional `.dot(true)` 6px live
    status indicator.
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
2. **Verge × Cell System**: interactive Light/Dark polarity switcher previewing Verge
   Muted Violet (`#796295` / `#C9ABE6`) alongside Cell's neutral ramp, slate-blue `INFO`,
   Verge latency tiers, 11-tier Cell Sans + `Google Sans Code` telemetry metrics,
   interactive `SearchField`, `Input`, `Select (Pill)`, `cell_dropdown` (`Menu`), 3D
   Switches, Cream & Glass Buttons, Liquid Glass Segmented, unified `BadgeVariant`s
   with live `.dot(true)` indicators, squircle radii, and a 64-icon click-to-copy
   Hugeicons Stroke Rounded matrix.

## 7. Verification & Mechanical Gates

Run `scripts/check-design-system.sh` to enforce all **17 Shackles Constitution Gates**:
1. Zero external `/BARNBURNS/cell` path references in Cargo manifests or source files.
2. Zero `kubai_icons` imports anywhere in `apps/verge/src/`.
3. Embedded Cell Sans, Cell Sans Latin, Google Sans Code fonts and Hugeicons SVGs exist.
4. Valid GEB protocol markers exist across `GEMINI.md` maps.
5. Zero raw `gpui_kit::component::input::Input` in `apps/verge/src/pages/`.
6. Zero `PopupMenuItem` / `dropdown_menu` / `context_menu` in `apps/verge/src/pages/`.
7. Zero `gpui_kit::component::switch` in `apps/verge/src/`.
8. Zero `c::NEON` / `c::AZURE` / `tag_pill(` in `apps/verge/src/pages/` and `apps/verge/src/view/`.
9. All direct i18n `tr` / `fmt` keys exist in both `en.json` and `zh-CN.json`.
10. Zero AI-slop sparkles icons (`Icon::Sparkles` / `sparkles.svg`).
11. Zero hardcoded text sizes or bold/semibold weights in `apps/verge/src/`.
12. Zero screen-space backdrop blur hard cuts in `number_flow.rs`.
13. Zero hardcoded numeric spacing literals in `pages/` / `view/` / `gui.rs`.
14. Zero hardcoded `line_height(px(` / `font_weight(` / `font_medium(` helpers in `pages/` / `view/` / `gui.rs`.
15. Zero hardcoded CJK UI strings outside `locales/` and search keywords.
16. Zero hardcoded English UI prose strings outside `locales/` and technical allowlist.
17. `Switch` thumb subtracts 1px border via `INNER_PAD` for strict geometric centering.
