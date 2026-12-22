# Verge Design Specification

This is the authoritative specification for Verge's interface. Read it before
changing a page or shared component. When another UI document conflicts with this
one, follow this document. Technical integration details live in
[GPUI Kit integration](docs/gpui-kit.md).

## Product And Platform

Verge is a native macOS network utility with a precision desktop craft inspired
by Linear, Raycast and Apple's native utilities: deep tonal surface hierarchy,
crisp hairline borders, subtle micro-elevation, tabular telemetry typography and
predictable keyboard interaction.

The application uses Rust and GPUI Kit. Preserve this architecture, existing
functionality, retained state and typed daemon actions. SwiftUI is a reference
for native interaction patterns, not a requirement to rewrite the application.
Use AppKit only for platform integration that GPUI cannot provide. macOS 15 is
the baseline; do not require a newer appearance API to use the app.

## Visual Direction

- Build depth through deliberate tonal steps: a deep obsidian (dark) or cool
  alabaster (light) outer window frame, an elevated main workspace canvas, crisp
  cards with hairline borders and micro-shadows (including subtle 1px top inner
  specular highlights in dark mode), and recessed inset wells inside cards to
  avoid heavy double-boxed borders.
- Use restrained ambient violet gradients only for focal hero surfaces, brand
  emblems and translucent chart area fills; keep data surfaces quiet, opaque and
  legible. Keep brand violet for selected controls, active rail indicators, links
  and primary accents, not saturated backgrounds.
- Keep radii disciplined (6–12px), shadows micro and grounded, and surfaces free
  of loud neon glows or faux glass blur panels.
- Use the system UI typeface supplied by GPUI on macOS. No bundled display font.
  Enable OpenType tabular numerals (`tnum`) on live rates, latencies, ports and
  counters so numbers never jitter. Use monospaced text for ports, versions,
  source, addresses and logs when useful.
- Keep useful data visible, not ornamental placeholders. A missing value is
  unknown, not zero. Never draw fabricated traffic or invent successful checks.

## Shared Geometry

All dimensions are logical pixels. `appearance::metrics` owns shared values.

| Element | Size |
| --- | --- |
| Spacing scale | 4, 8, 12, 16, 20, 24, 32 |
| Body / metadata | 14 / 12 |
| Page title / section title | 20 semibold / 14-16 medium |
| Primary metric | 24 medium |
| Page inset / section gap | 20 / 16 |
| Group inset / radius | 16 / 10 |
| Main content pane radius / right and bottom inset | 12 / 8 |
| Control radius | 6 |
| Header / control / compact action height | 32 / 32 / 28 |
| Sidebar row | 36 |
| Proxy row / row gap | 64 / 8 |
| Settings maximum width | 920 |

Keep the 16px rem basis separate from the explicit 14px body size. Window growth
reveals more content rather than increasing type or padding. The supported minimum
window is 960 x 640; also review at 1280 x 800. There is no mobile layout or WebView.

## Window And Navigation

- Preserve native window controls, dragging, menus and fullscreen behavior.
- Keep the top and left window frame connected. All pages sit inside one rounded
  main content surface, with 8px of frame visible on the right and bottom.
- One stable sidebar contains Overview, Proxies, Profiles, Rules, Connections,
  Logs, Intelligence and Settings in that order. Selection uses a quiet tint and
  readable label. Collapsing retains icon alignment and accessible labels.
- Each page uses the shared single-line `PageHeader`: title left, relevant actions
  right. Filters occupy a separate compact row. Headers stay outside body scrolling.
- Do not add a global bottom status bar, an empty footer, fake navigation history
  or a nonfunctional global search field to match a reference image.
- Core state belongs with the current configuration; connection counts belong in
  telemetry and Connections. Show actionable errors near their affected controls
  or in the existing global error region, never hide them in a status bar.

## Overview

Overview shares the unified `content-pane` surface (`background`, matching all
other pages) divided by `1px` `border` hairlines with zero nested panel chrome
or inner shadows, flush to the pane edges so standard desktop windows
(`1100 x 720`, `1160 x 700`, `1280 x 800`) present the full dashboard on one
screen without scrolling.

1. **Fixed topbar (`32px` `PageHeader`, `1px` bottom hairline)**: Title left with inline core state pill (`Running`,
   `Offline` with refresh/tray-restart hint, `Unknown`) and monospaced `Mihomo`
   version; actions right (`Manage profiles`, `Check network`, `Optimize`, and
   Kubai-animated `Refresh`).
2. **Band 1 (Top, `flex_shrink_0`, `1px` bottom hairline) — Four-cell tabular KPI strip**: Download rate (`chart_1`, with
   total/peak), Upload rate (`chart_2`, with total/peak), Primary Latency
   (anchored to the first visible proxy group's resolved leaf node with cycle
   guard; truthful states for measured `{ms} ms`, `Timeout`, `Untested`,
   `Direct`, `Offline`, and `—` — never fabricated `0 ms`), and Active
   Connections (with `Mihomo` memory, clickable to Connections). Live `1Hz`
   updates retain bounded telemetry state inside `Telemetry` and
   `TelemetryKpiStrip` without directly notifying `MainView` (GPUI 0.3.8 still
   walks uncached ancestor views when a child entity repaints, so `MainView`
   keeps Home sync cheap and side-effect-free).
3. **Band 2 (Middle, `flex_1`, `min_h 220px`, `1px` bottom hairline) — Full-width traffic waveform + integrated `44px` vertical health rail (first-priority vertical compression zone)**:
   The shape-preserving Hermite traffic spline spans the full remaining width
   with vertical gradient fills, live endpoint markers, and single-line measured
   Y-axis ticks (`min_h 120px` chart floor). Flush to its right edge, a `44px`
   vertical health rail (`home-health-rail`, `1px` left hairline) stacks three
   controls with zero asymmetric empty space at any window height:
   - Top: one-click test-all shortcut (`home-test-all-nodes`, Kubai `Zap` /
     `CircleStop` / spinner) wired directly into `ProxyPage`'s real batch delay
     tester with live progress, cancellation, and offline/empty guards.
   - Middle (`flex_1`): vertical 4-tier latency pillar (`home-latency-pillar`,
     `< 200 ms`, `≥ 200 ms`, failed, untested) that opens a leftward deferred
     latency-gradient popover on hover (with seamless hover bridge & close
     debounce) or pins on click without displacing waveform width.
   - Bottom: circular AI optimization button (`home-health-report`, Kubai
     `Sparkles` + semantic status dot) whose hover card presents the full
     non-truncated optimization status summary with a report link, and whose
     click opens the `600px` optimization Sheet directly.
   When window height shrinks, Band 2 compresses first while Band 1 and Band 3
   keep their fixed heights until Band 2 reaches its `220px` safe floor.
4. **Band 3 (Bottom, `flex_shrink_0`, `min_h 168px`, flush to `content-pane` bottom edge) — Three-segment hairline pipeline**: Equal columns divided by `1px`
   hairlines (~`168–170px` tall on desktop 3-column layout, no extra bottom
   border) for Local Proxy (monospaced port, `System Proxy` switch with fixed
   right pending slot that never shifts switch bounds, and clickable `TUN` /
   `DNS` / `IPv6` capsules linking to `Settings -> Network`), Active Profile
   (source badge, update time, truncated profile name with tooltip, wrapping
   clickable resource counts for Groups, Rules and Providers linking to Proxies,
   Rules and Profiles, and `mode_selector`), and Current Proxies (at
   most two groups with `group_box` fills, protocol/UDP tooltips and semantic
   delay pills, plus `All proxies` link to Proxies). An ambient vector-quad
   pipeline beam glides periodically across the dividers only when active on
   desktop 3-column layout and stops immediately (0 frames, 0 timers) under
   reduced motion, inactive window, page change, proxy off, or offline core.
5. **Responsive fallback**: Below `820px` available content width (e.g. `960 x 640`
   with expanded sidebar), Band 1 folds to `2 x 2`, Band 3 folds to `2 + 1`,
   and `home-body` scrolls vertically while keeping `PageHeader` fixed.

## Page Patterns

| Page | Pattern |
| --- | --- |
| Proxies | Route workbench with global search, batch test/stop, expand/collapse pair, quick group-jump pills with fleet health summary, and a Global exit banner. Disclosure groups show resolved leaf chains, live active latency, mini health bars, and inline test/locate controls above a recessed 40px group command bar (test/stop with progress, one-click pick fastest, filter with match count, sort, UDP-only, hide unavailable) and tree-guided 64px selectable node cards with signal-strength latency pills and context actions. |
| Profiles | A compact document list with restrained selected treatment, source/update metadata and existing actions. No large decorative icon tiles. |
| Rules | A virtualized data list with thin row separators and compact provider sections. Preserve full-value tooltips and copy actions. |
| Connections | A native-style table with column alignment, useful counts, filtering and reachable close/detail actions. Preserve user column widths. |
| Logs | A flat, two-axis scrollable log viewport. Severity colors the marker, not the entire message. Preserve physical newlines and selectable details. |
| Intelligence | A bounded reading column, restrained welcome actions and a stable composer. Assistant text has no enclosing card; user messages and confirmation groups use subtle grouping. Keep reasoning separate, Stop visible, and changes explicitly confirmed. |
| Settings | Compact category controls and bounded grouped forms with separators. Labels and descriptions align on the left, controls on the right. Long forms scroll without losing Save/Test actions. |

Sheets and dialogs follow the same palette, typography and radii. Reuse GPUI Kit
controls and Root-owned overlay behavior. Do not duplicate global overlay layers.

## Color And Accessibility

- Light and dark themes use the same hierarchy, not identical RGB values.
  Semantic tokens live in `appearance.rs`; do not hard-code colors inside pages.
- Purple identifies download, blue identifies upload. Labels, samples and paths
  must agree. Success, warning and failure colors are reserved for actual states.
- Normal text meets WCAG AA 4.5:1 on normal, selected, hovered and pressed surfaces.
  Selection and status cannot rely on color alone. Keep visible keyboard focus,
  tooltips for truncated values, and accessible names on icon-only actions.
- Preserve Command-1 through Command-8 navigation, Command-R refresh, proxy arrow
  navigation, Enter/Space actions and Command-C copy. Respect reduced motion;
  never animate changing traffic numbers or page layouts for decoration.
- Hover must preserve selection. Incoming delay values and their semantic colors
  update together. Waiting, failed and offline states have explicit text.

## Implementation And Review

Audit the current structure before implementing. Prefer shared components over
page-specific styling, and do not change business logic to simplify a mockup.
Keep inputs, scroll handles and feature entities retained; keep lists virtualized.
Update declared row geometry and hit regions together when dimensions change.

Render the actual GPUI interface, not an HTML approximation. Review all eight pages
in light and dark themes at both window sizes. Include populated, loading, empty,
long-name, error and selected states; exercise scrolling, filters, keyboard paths
and confirmations. Use synthetic preview data without accessing user credentials
or changing system network settings. Report any unverified native behavior.

Before finishing, remove anything still too decorative, too web-like or redundant.
When in doubt, simplify.
