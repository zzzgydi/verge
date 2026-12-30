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
  Logs, and Settings in that order. Selection uses a quiet tint and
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
   version; actions right (primary `Diagnostics` with Kubai `Sparkles` icon, and
   Kubai-animated `Refresh`).
2. **Band 1 (Top, `flex_shrink_0`, `min_h 120px`, `1px` bottom hairline) — Four-cell tabular KPI strip**: `28px` tabular numbers with generous vertical breathing room (`py 20px`) and per-digit `NumberFlow` odometer rolling (`pages/home/number_flow.rs`, `380ms` `ease_out_quint` directional roll on changed places, `200ms` cross-fade on unit/non-numeric changes, instant snap with 0 frames under `reduce_motion`, inactive window, or off-Home) for Download rate (`chart_1`, with total/peak), Upload rate (`chart_2`, with total/peak), Primary Latency
   (anchored to the first visible proxy group's resolved leaf node with cycle
   guard; truthful states for measured `{ms} ms`, `Timeout`, `Untested`,
   `Direct`, `Offline`, and `—` — never fabricated `0 ms`), and Active
   Connections (with `Mihomo` memory, clickable to Connections). Live `1Hz`
   updates retain bounded telemetry state inside `Telemetry` and
   `TelemetryKpiStrip` without directly notifying `MainView` (gpui 0.3.0 still
   walks uncached ancestor views when a child entity repaints, so `MainView`
   keeps Home sync cheap and side-effect-free).
3. **Band 2 (Middle, `flex_1`, `min_h 220px`, `1px` bottom hairline) — Full-width traffic waveform + integrated `44px` vertical health rail (first-priority vertical compression zone)**:
   A single compact top row pairs the auto-scaled unit (`MB/s`, left) with the
   Download/Upload legend (right) directly above the shape-preserving Hermite
   traffic spline with vertical gradient fills, live endpoint markers, and
   single-line measured Y-axis ticks (`min_h 120px` chart floor). Flush to its
   right edge, a `44px`
   vertical health rail (`home-health-rail`, `1px` left hairline) stacks three
   controls with zero asymmetric empty space at any window height:
   - Top: one-click test-all shortcut (`home-test-all-nodes`, Kubai `Zap` /
     `CircleStop` / spinner) wired directly into `ProxyPage`'s real batch delay
     tester with live progress, cancellation, and offline/empty guards.
   - Middle (`flex_1`): vertical 5-tier latency pillar (`home-latency-pillar`,
     `< 200 ms`, `200–799 ms`, `≥ 800 ms`, failed, untested — using dedicated graphical fill
     tokens from `appearance::delay_bar_colors` so light-mode fills stay crisp
     while WCAG AA text tokens remain unchanged) that opens a leftward deferred
     latency-gradient popover on hover (with seamless hover bridge & close
     debounce) or pins on click without displacing waveform width.
   - Bottom: circular network diagnostics button (`home-health-report`, Kubai
     `Sparkles` + semantic status dot) whose hover card presents the full
     non-truncated diagnostics status summary with a link, and whose
     click opens the `450px` single-column hairline diagnostics Sheet directly
     (3-layer main view with a single Primary CTA, inline group picker and
     switch confirmation card, dynamic local checks, on-demand evidence, plus
     lightweight top-bar History and Settings subviews).
   When window height shrinks, Band 2 compresses first while Band 1 and Band 3
   keep their fixed heights until Band 2 reaches its `220px` safe floor.
4. **Band 3 (Bottom, `flex_shrink_0`, `min_h 168px`, flush to `content-pane` bottom edge) — Three-segment hairline pipeline**: Equal columns divided by `1px`
   hairlines (~`168–170px` tall on desktop 3-column layout, no extra bottom
   border) for Local Proxy (clickable monospaced port `home-proxy-port` linking
   to `Settings -> Network`, clean `System Proxy` switch row without redundant
   static on/off subtitle while preserving the fixed right pending slot that
   never shifts switch bounds, and clickable `TUN` / `DNS` / `IPv6` capsules
   linking to `Settings -> Network`), Active Profile
   (source badge, update time, truncated profile name with tooltip, wrapping
   clickable resource counts for Groups, Rules and Providers linking to Proxies,
   Rules and Profiles, and `mode_selector`), and Current Proxies (at
   most two groups with `group_box` fills, protocol/UDP tooltips and semantic
   delay pills, plus trailing-chevron `All proxies >` link to Proxies). An ambient vector-quad
   pipeline beam glides periodically across the dividers only when active on
   desktop 3-column layout and stops immediately (0 frames, 0 timers) under
   reduced motion, inactive window, page change, proxy off, or offline core.
5. **Responsive fallback**: Below `820px` available content width (e.g. `960 x 640`
   with expanded sidebar), Band 1 folds to `2 x 2`, Band 3 folds to `2 + 1`,
   and `home-body` scrolls vertically while keeping `PageHeader` fixed.

## Page Patterns

| Page | Pattern |
| --- | --- |
| Proxies | Full-bleed hairline workbench sharing Overview's flush `content-pane` canvas (`1px` `border` dividers, zero nested cards). Fixed topbar holds title, `mode_selector`, global cross-group search, drag region, shared batch test/stop with progress, and Kubai-animated refresh. Rule mode uses a three-column layout: left independently scrollable group navigation (`240px` desktop, `196px` compact, top horizontal strip below `660px` width) with active `3px` primary rail, fixed-width semantic delay/Tailnet pills, and `3px` concentric 5-tier mini health bars; middle active-group command band (resolved landing chain with protocol/UDP, pick fastest, locate, test/stop group, and retained per-group `GroupFilter` controls for search, sort, UDP-only, hide unavailable, and clear) above a virtualized full-bleed `1/2/3`-column `1px` hairline node matrix (`64px` rows, `3px` primary left bar + soft accent fill + Active badge, right-aligned delay actions sized to their text or Tailnet-only status + IP); and rightmost `42px` vertical latency pillar rail with quick group test, concentric 5-tier pillar, tabular node total, and smooth leftward interruptible latency-distribution popover with overlapping hover bridge and 0-frame idle convergence. Global mode hides the left rail and expands `GLOBAL` across the matrix + right rail; Direct mode shows a clean centered empty state with a shortcut back to Rule mode. |
| Profiles | Full-bleed hairline Master-Detail workspace (F1 × F3): deduplicated topbar with title/count, `+ Import Profile`, and Kubai-animated `Refresh`; left rail (`256px`, folding to a compact horizontal selector strip below `760px` content width) split into scrollable profile list above and pinned Global Merge / Global Script / Runtime Config entries below; right detail pane showing restrained profile overview (nameplate, 3-cell hairline action band for Raw YAML / Profile Script / Merged Preview, clean property list, guarded delete) or full-height inline editors/viewers with `← Back` drill-out (no drawer/sheet popups for global or per-profile editors); flush bottom Active Chain footer linking every live assembly stage and showing core status. |
| Rules | Full-bleed `1px` hairline layout inside `content-pane`: fixed topbar (`PageHeader` with match count, search, type/target filters, clear, and Kubai refresh), a segmented R2 switcher separating Routing Rules from Providers (with per-provider update and bounded Update All), a clickable `8px` concentric-radius R3 target spectrum bar (no `overflow_hidden` corner clipping) with synced legend filtering, and a virtualized hairline table with monospaced priority numbers (`#001`), type badges, monospaced payloads, semantic exit pills, full-value tooltips, and clipboard copy with feedback. |
| Connections | Full-bleed C1 × C3 hairline workbench sharing Overview and Proxies' flush `content-pane` canvas (`1px` `border` dividers, zero nested cards). Fixed three-band header: topbar (title, Active/Closed segmented counts, live search, drag region, three-view switcher for Aggregated Radar / Stream / Table, Kubai Pause/Resume, Close All or Clear Closed), optional full-bleed Pin Route undo banner, compact 4-cell tabular summary strip (live download `chart_1`, live upload `chart_2`, total traffic, Proxy/Direct/Tailscale outbound split), and secondary filter/tool band (All/Proxy/Direct/Tailscale quick-filter pills, protocol filter, Radar/Stream aggregation switcher, sort controls, and Inspector toggle). Master-Detail body pairs a virtualized list (C3 Aggregated Radar by domain/chain/process with `2.5px` semantic left rails and concentric rounded bandwidth share bars, C1 Connection Stream with optional domain/chain grouping, or full-bleed `DataTable` preserving user column widths and sorting) with a collapsible `296px` right live inspector supporting Group Aggregate and Single Connection views, safe selection fallback, smooth interruptible collapse/expand (`reduce_motion` and 0-frame idle convergence), and automatic fallback to the details Sheet below `840px` content width (`960 x 640` with expanded sidebar). |
| Logs | Full-bleed unified `content-pane` surface divided by `1px` hairlines: fixed `PageHeader` topbar (title, App / Mihomo / Verge Tap source switcher with Mihomo selected by default, include/exclude search, clear current source), fixed quick-filter level pill strip with live tabular counts and semantic dots (`All`, `Problems`, `ERROR`, `WARNING`, `INFO`, `DEBUG`, plus dynamic extra levels), virtualized two-axis monospace log stream with `1px` row hairlines, `2.5px` left severity accents for error/warning, line numbers, level capsules and zero inline copy buttons. Clicking an unselected row smoothly slides open a `312px` right inspector drawer (`240px` overlay below `760px` content width; `180ms` ease-out open / `140ms` close, interruptible, 0% idle CPU, respecting reduced motion, window blur and page switch) showing structured metadata when parsed cleanly, wrapped selectable monospace payload, and a fixed bottom `Copy full log` action; clicking the selected row again smoothly closes the drawer. |
| Settings | Full-bleed S1 hairline workspace sharing the flush `content-pane` canvas (`1px` `border` dividers, zero nested cards): fixed `56px` `PageHeader` topbar with real-time cross-category search and inline match highlighting; `192px` left navigation rail with 9 pure Kubai Line icon + label entries (`General`, `Network`, `Tailscale`, `Automation`, `MCP`, `MitM`, `Cores`, `System`, `About` — no secondary group headers or trailing status badges) using a `3px` primary left rail + `group_box` active fill (folding to a compact horizontal scrollable strip below `760px` content width); right scrollable frameless hairline stream where each section pairs a `group_box` header band (`title` + 1-line subtitle) with `1px` hairline rows (`label` + plain description left, `28px`-aligned `Switch` / `Segmented` / `Input` / `Button` controls right, subtle hover fill, and right/bottom scroll clearance). |

About hosts Verge updates. Cores groups Mihomo and Verge Tap, each with a short
purpose statement. Manual checks open the release notes dialog for newer versions.
Other results use brief notifications and leave the rows in place. Each
component has its own opt-in check at startup and every 24 hours. Background
checks only notify. Only the explicit Update now button starts installation.

Sheets and dialogs follow the same palette, typography and radii. Reuse GPUI Kit
controls and Root-owned overlay behavior. Do not duplicate global overlay layers.

## Color And Accessibility

- The default accent is muted violet (`#796295` in light mode, `#C9ABE6` in dark
  mode). The macOS app icon keeps its violet mark on warm porcelain (`#F6F2E9`)
  in both modes. Edit `assets/branding/app-icon.svg` and regenerate both icon
  sets with `swift scripts/generate-packaging-assets.swift` on macOS with
  `rsvg-convert` installed. Normal builds use the checked-in icons.
- General places the accent swatch beside the theme selector. Its popover
  offers six presets, a rounded color grid, HSL sliders and HEX input. The
  first preset restores the adaptive violet. Derive selection, hover, focus and pressed colors for
  each appearance. Keep the app icon, traffic, routing and health colors fixed.
- Light and dark themes use the same hierarchy, not identical RGB values.
  Semantic tokens live in `appearance.rs`; do not hard-code colors inside pages.
- Purple identifies download, blue identifies upload. Labels, samples and paths
  must agree. Success, warning and failure colors are reserved for actual states.
- Normal text meets WCAG AA 4.5:1 on normal, selected, hovered and pressed surfaces.
  Selection and status cannot rely on color alone. Keep visible keyboard focus,
  tooltips for truncated values, and accessible names on icon-only actions.
- Preserve Command-1 through Command-7 and Command-, navigation, Command-R refresh, proxy arrow
  navigation, Enter/Space actions and Command-C copy. Respect reduced motion;
  never animate changing traffic numbers or page layouts for decoration.
- Hover must preserve selection. Incoming delay values and their semantic colors
  update together. Waiting, failed and offline states have explicit text.

## Implementation And Review

Audit the current structure before implementing. Prefer shared components over
page-specific styling, and do not change business logic to simplify a mockup.
Keep inputs, scroll handles and feature entities retained; keep lists virtualized.
Update declared row geometry and hit regions together when dimensions change.

Render the actual GPUI interface, not an HTML approximation. Review all seven pages
in light and dark themes at both window sizes. Include populated, loading, empty,
long-name, error and selected states; exercise scrolling, filters, keyboard paths
and confirmations. Use synthetic preview data without accessing user credentials
or changing system network settings. Report any unverified native behavior.

Before finishing, remove anything still too decorative, too web-like or redundant.
When in doubt, simplify.
