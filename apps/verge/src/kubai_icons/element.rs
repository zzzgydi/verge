//! Window-scoped GPUI state registry and element renderer for Kubai Line micro-motion icons.

#![cfg_attr(all(target_os = "linux", not(test)), allow(dead_code))]
use std::collections::HashMap;
#[cfg(not(all(target_os = "linux", not(test))))]
use std::sync::Arc;
#[cfg(not(test))]
use std::time::Instant;

use gpui_kit::component::button::Button;
use gpui_kit::component::theme::ThemeMode;
use gpui_kit::component::{ActiveTheme as _, Disableable as _};
use gpui_kit::{
    App, Bounds, Context, Element, ElementId, Entity, GlobalElementId, Hsla, InspectorElementId,
    InteractiveElement as _, IntoElement, LayoutId, Length, ParentElement as _, Pixels, Position,
    SharedString, Size, Stateful, StatefulInteractiveElement as _, Style, Styled as _, Window, div,
    px,
};

use crate::pages::settings::SettingsCategory;
use crate::ui::Page;

use super::data::KubaiLineIcon;
use super::motion::{LineMotion, LinePlayback};
use super::render::{DEFAULT_CACHE_CAPACITY, KubaiRasterCache, RgbColor};
#[cfg(not(all(target_os = "linux", not(test))))]
use super::render::{
    FrameCacheKey, LinePalette, build_frame_svg, quantize_frame_time, rasterize_frame_svg,
};
use super::schema::{DEFAULT_STROKE_WIDTH, KubaiLineVariant};

const MAX_SLOT_ENTRIES: usize = 128;

/// Semantic slot identifier for page-level header and toolbar action icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolbarIconSlot {
    HomeRefresh,
    HomeDiagnostics,
    HomeTestAll,
    HomePopoverTestAll,
    HomeKpiDownload,
    HomeKpiUpload,
    ProxiesRefresh,
    ProxiesTestAll,
    ProfilesRefresh,
    ProfilesImport,
    RulesRefresh,
    ConnectionsPauseToggle,
    ConnectionsViewRadar,
    ConnectionsViewCards,
    ConnectionsViewTable,
    ConnectionsExpandAll,
    ConnectionsSort,
    ConnectionsClearClosed,
    ConnectionsInspectorToggle,
    ConnectionsDetailCopyTarget,
    ConnectionsDetailCopyRule,
    ConnectionsDetailPinRoute,
    ConnectionsDetailClose,
    TestRetestAll,
    TestAddSite,
    TestProbeRun,
}

/// Semantic slot identifier for per-proxy-group toolbar and header actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProxyGroupActionSlot {
    HeaderTestOrStop,
    HeaderLocate,
    PickFastest,
}

/// Stable cross-page icon slot so playback survives collapse/expand, state swaps, and re-renders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KubaiIconSlot {
    SidebarNav(Page),
    SidebarToggle,
    SettingsTab(SettingsCategory),
    Toolbar(ToolbarIconSlot),
    ProxyGroupAction(usize, ProxyGroupActionSlot),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ThemeSignature {
    mode: ThemeMode,
    background: [u8; 4],
    foreground: [u8; 4],
    sidebar: [u8; 4],
    active_fg: [u8; 4],
    idle_fg: [u8; 4],
    primary: [u8; 4],
    danger: [u8; 4],
    accent_fg: [u8; 4],
    muted_fg: [u8; 4],
}

#[derive(Clone, Copy)]
struct SlotState {
    icon: KubaiLineIcon,
    interactive: bool,
    pointer_hovered: bool,
    playback: LinePlayback,
}

/// Window-scoped GPUI entity owning Kubai Line icon motion state and the bounded GPU texture cache.
///
/// Registers an `on_release` cleanup hook that drops every cached `RenderImage` from GPU
/// sprite atlases when the view is torn down.
pub struct KubaiIcons {
    #[cfg(not(test))]
    epoch: Instant,
    slots: HashMap<KubaiIconSlot, SlotState>,
    cache: KubaiRasterCache,
    last_theme_signature: Option<ThemeSignature>,
    last_scale_milli: Option<u32>,
    window_active: bool,
    #[cfg(not(all(target_os = "linux", not(test))))]
    cleanup_scheduled: bool,
    #[cfg(test)]
    test_time_offset_ms: f64,
}

impl KubaiIcons {
    pub fn new(window_active: bool, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            this.drop_all_images(cx);
        })
        .detach();
        Self {
            #[cfg(not(test))]
            epoch: Instant::now(),
            slots: HashMap::with_capacity(32),
            cache: KubaiRasterCache::new(DEFAULT_CACHE_CAPACITY),
            last_theme_signature: None,
            last_scale_milli: None,
            window_active,
            #[cfg(not(all(target_os = "linux", not(test))))]
            cleanup_scheduled: false,
            #[cfg(test)]
            test_time_offset_ms: 0.0,
        }
    }

    fn now_ms(&self) -> f64 {
        // Rendering a test frame must not advance the animation clock.
        #[cfg(test)]
        {
            self.test_time_offset_ms
        }
        #[cfg(not(test))]
        {
            self.epoch.elapsed().as_secs_f64() * 1000.0
        }
    }

    fn prune_idle_slots_if_needed(&mut self, now_ms: f64) {
        if self.slots.len() <= MAX_SLOT_ENTRIES {
            return;
        }
        self.slots.retain(|_, entry| {
            if entry.pointer_hovered || entry.playback.is_hovered() {
                return true;
            }
            let motion = LineMotion::new(entry.icon.def(), KubaiLineVariant::Outline);
            entry.playback.is_running(&motion, now_ms)
        });
    }

    fn slot_mut(
        &mut self,
        slot: KubaiIconSlot,
        icon: KubaiLineIcon,
        now_ms: f64,
        reduce_motion: bool,
        window_active: bool,
    ) -> &mut SlotState {
        self.prune_idle_slots_if_needed(now_ms);
        let entry = self.slots.entry(slot).or_insert_with(|| SlotState {
            icon,
            interactive: true,
            pointer_hovered: false,
            playback: LinePlayback::default(),
        });
        if entry.icon != icon {
            entry.icon = icon;
            entry.playback.reset_motion_preserve_hover();
            if entry.interactive && entry.playback.is_hovered() && window_active && !reduce_motion {
                let motion = LineMotion::new(icon.def(), KubaiLineVariant::Outline);
                entry.playback.play(&motion, now_ms, reduce_motion);
            }
        }
        entry
    }

    fn deactivate_all_slots(&mut self, now_ms: f64) -> bool {
        let mut changed = false;
        for entry in self.slots.values_mut() {
            entry.pointer_hovered = false;
            let motion = LineMotion::new(entry.icon.def(), KubaiLineVariant::Outline);
            if entry.playback.on_window_deactivated(&motion, now_ms) {
                changed = true;
            }
        }
        changed
    }

    /// Clears hover state on page-scoped icon slots so unmounted toolbars never retain
    /// stale hover flags across page switches.
    pub fn clear_page_hovers(&mut self) {
        let now_ms = self.now_ms();
        for (slot, entry) in &mut self.slots {
            if matches!(
                slot,
                KubaiIconSlot::SettingsTab(_)
                    | KubaiIconSlot::Toolbar(_)
                    | KubaiIconSlot::ProxyGroupAction(_, _)
            ) {
                entry.pointer_hovered = false;
                let motion = LineMotion::new(entry.icon.def(), KubaiLineVariant::Outline);
                entry.playback.on_window_deactivated(&motion, now_ms);
            }
        }
    }

    fn set_slot_noninteractive(&mut self, slot: KubaiIconSlot, icon: KubaiLineIcon) {
        if let Some(entry) = self.slots.get_mut(&slot) {
            entry.icon = icon;
            entry.interactive = false;
            entry.playback = LinePlayback::default();
        }
    }

    /// Synchronizes host window activation; losing focus converges active loops to 0% CPU.
    pub fn set_window_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.window_active == active {
            return;
        }
        self.window_active = active;
        if !active {
            let now_ms = self.now_ms();
            if self.deactivate_all_slots(now_ms) {
                cx.notify();
            }
        }
    }

    /// Runs once per render pass to sync theme/DPI invalidation and drop GPU tiles
    /// evicted on an earlier frame (never freeing a tile referenced by the current frame).
    pub fn begin_frame(&mut self, window: &mut Window, cx: &App) {
        let active = window.is_window_active();
        if self.window_active != active {
            self.window_active = active;
            if !active {
                let now_ms = self.now_ms();
                self.deactivate_all_slots(now_ms);
            }
        }
        let theme = cx.theme();
        let theme_signature = ThemeSignature {
            mode: theme.mode,
            background: RgbColor::from_hsla(theme.background).to_rgba8(),
            foreground: RgbColor::from_hsla(theme.foreground).to_rgba8(),
            sidebar: RgbColor::from_hsla(theme.sidebar).to_rgba8(),
            active_fg: RgbColor::from_hsla(theme.sidebar_accent_foreground).to_rgba8(),
            idle_fg: RgbColor::from_hsla(theme.sidebar_foreground).to_rgba8(),
            primary: RgbColor::from_hsla(theme.primary).to_rgba8(),
            danger: RgbColor::from_hsla(theme.danger).to_rgba8(),
            accent_fg: RgbColor::from_hsla(theme.accent_foreground).to_rgba8(),
            muted_fg: RgbColor::from_hsla(theme.muted_foreground).to_rgba8(),
        };
        let scale_milli = (window.scale_factor() * 1000.0).round() as u32;
        if self.last_theme_signature != Some(theme_signature)
            || self.last_scale_milli != Some(scale_milli)
        {
            self.last_theme_signature = Some(theme_signature);
            self.last_scale_milli = Some(scale_milli);
            self.cache.invalidate_all();
        }
        self.flush_ready_drops(window);
    }

    /// Updates pointer hover state for a row, tab, or button slot.
    pub fn set_hovered(
        &mut self,
        slot: KubaiIconSlot,
        icon: KubaiLineIcon,
        hovered: bool,
        window_active: bool,
        cx: &mut Context<Self>,
    ) {
        self.set_hovered_interactive(slot, icon, hovered, window_active, true, cx);
    }

    /// Updates pointer hover state while decoupling physical hover tracking from whether
    /// the control is currently allowed to animate (`interactive && window_active`).
    pub fn set_hovered_interactive(
        &mut self,
        slot: KubaiIconSlot,
        icon: KubaiLineIcon,
        hovered: bool,
        window_active: bool,
        interactive: bool,
        cx: &mut Context<Self>,
    ) {
        self.window_active = window_active;
        let now_ms = self.now_ms();
        let reduce_motion = cx.reduce_motion();
        let motion = LineMotion::new(icon.def(), KubaiLineVariant::Outline);
        if !interactive {
            self.prune_idle_slots_if_needed(now_ms);
            self.slots.insert(
                slot,
                SlotState {
                    icon,
                    interactive: false,
                    pointer_hovered: window_active && hovered,
                    playback: LinePlayback::default(),
                },
            );
            return;
        }
        let entry = self.slot_mut(slot, icon, now_ms, reduce_motion, window_active);
        entry.interactive = true;
        entry.pointer_hovered = window_active && hovered;
        if entry
            .playback
            .hover(hovered, &motion, now_ms, reduce_motion, window_active)
        {
            cx.notify();
        }
    }

    /// Triggers a single play cycle when not already animating (e.g. keyboard navigation or toggle).
    pub fn trigger_play(
        &mut self,
        slot: KubaiIconSlot,
        icon: KubaiLineIcon,
        cx: &mut Context<Self>,
    ) {
        let now_ms = self.now_ms();
        let reduce_motion = cx.reduce_motion();
        let window_active = self.window_active;
        let motion = LineMotion::new(icon.def(), KubaiLineVariant::Outline);
        let entry = self.slot_mut(slot, icon, now_ms, reduce_motion, window_active);
        if entry.playback.play(&motion, now_ms, reduce_motion) {
            cx.notify();
        }
    }

    pub fn is_hovered(&self, slot: KubaiIconSlot) -> bool {
        self.slots
            .get(&slot)
            .is_some_and(|entry| entry.playback.is_hovered())
    }

    pub fn clear_cache(&mut self) {
        self.cache.invalidate_all();
    }

    fn flush_ready_drops(&mut self, window: &mut Window) {
        for image in self.cache.take_ready_drops() {
            let _ = window.drop_image(image);
        }
    }

    fn drop_all_images(&mut self, cx: &mut App) {
        for image in self.cache.drain_all() {
            cx.drop_image(image, None);
        }
    }

    #[allow(clippy::too_many_arguments)]
    #[cfg(not(all(target_os = "linux", not(test))))]
    fn resolve_frame(
        &mut self,
        slot: KubaiIconSlot,
        icon: KubaiLineIcon,
        variant: KubaiLineVariant,
        stroke_width: f64,
        device_px: u16,
        palette: LinePalette,
        window_active: bool,
        interactive: bool,
        cx: &App,
    ) -> (Option<Arc<gpui_kit::RenderImage>>, bool) {
        let now_ms = self.now_ms();
        let reduce_motion = cx.reduce_motion();
        // Only active playback or a raster miss needs the motion tracks.
        let motion = std::cell::LazyCell::new(|| LineMotion::new(icon.def(), variant));

        let active_time_ms = if !interactive {
            self.set_slot_noninteractive(slot, icon);
            None
        } else {
            let entry = self.slot_mut(slot, icon, now_ms, reduce_motion, window_active);
            if !window_active {
                entry.pointer_hovered = false;
                if entry.playback != LinePlayback::default() {
                    entry.playback.on_window_deactivated(&motion, now_ms);
                }
            }
            if !entry.interactive {
                entry.interactive = true;
                if window_active && entry.pointer_hovered {
                    entry
                        .playback
                        .hover(true, &motion, now_ms, reduce_motion, window_active);
                }
            }
            if reduce_motion {
                entry.playback.cancel_for_reduced_motion();
                None
            } else {
                // A completed one-shot may still be hovered. Ignore hover when
                // checking for outstanding start/leave timestamps.
                let mut resting = entry.playback;
                resting.reset_motion_preserve_hover();
                if entry.playback == resting {
                    None
                } else {
                    entry.playback.settle_if_done(&motion, now_ms)
                }
            }
        };
        let is_animating = active_time_ms.is_some();

        let (frame_slot, sampled_ms) = match active_time_ms {
            Some(_) => quantize_frame_time(&motion, active_time_ms),
            None => (0, None),
        };
        let cache_key =
            FrameCacheKey::new(icon, variant, stroke_width, device_px, palette, frame_slot);
        let image = if let Some(cached) = self.cache.get(&cache_key) {
            Some(cached)
        } else {
            let poses = motion.poses_at(sampled_ms);
            let svg_markup = build_frame_svg(icon.def(), variant, stroke_width, palette, &poses);
            let rendered = rasterize_frame_svg(&cx.svg_renderer(), &svg_markup, device_px);
            if let Some(ref img) = rendered {
                self.cache.insert(cache_key, img.clone());
            }
            rendered
        };

        (image, is_animating)
    }

    #[cfg(test)]
    pub(crate) fn advance_test_clock_ms(&mut self, delta_ms: f64) {
        self.test_time_offset_ms += delta_ms;
    }

    #[cfg(test)]
    pub(crate) fn is_slot_animating(&self, slot: KubaiIconSlot) -> bool {
        let Some(entry) = self.slots.get(&slot) else {
            return false;
        };
        let motion = LineMotion::new(entry.icon.def(), KubaiLineVariant::Outline);
        entry.playback.is_running(&motion, self.now_ms())
    }

    #[cfg(test)]
    pub(crate) fn slot_elapsed_ms(&self, slot: KubaiIconSlot) -> Option<f64> {
        let entry = self.slots.get(&slot)?;
        let motion = LineMotion::new(entry.icon.def(), KubaiLineVariant::Outline);
        entry.playback.time_ms(&motion, self.now_ms())
    }

    #[cfg(test)]
    pub(crate) fn cache_len(&self) -> usize {
        self.cache.len()
    }

    #[cfg(test)]
    pub(crate) fn cached_images(&self) -> Vec<Arc<gpui_kit::RenderImage>> {
        self.cache.cached_images()
    }

    #[cfg(test)]
    pub(crate) fn has_pending_drops(&self) -> bool {
        self.cache.has_pending_drops()
    }
}

#[cfg(not(all(target_os = "linux", not(test))))]
fn schedule_deferred_drop_flush(weak_icons: gpui_kit::WeakEntity<KubaiIcons>, window: &mut Window) {
    window.on_next_frame(move |window, cx| {
        let needs_one_more = weak_icons
            .update(cx, |state, _| {
                state.flush_ready_drops(window);
                let more = state.cache.has_pending_drops();
                state.cleanup_scheduled = more;
                more
            })
            .unwrap_or(false);
        if needs_one_more {
            schedule_deferred_drop_flush(weak_icons, window);
        }
    });
}

/// GPUI element painting a crisp HiDPI Kubai Line icon via `window.paint_image`.
pub struct KubaiIconElement {
    #[cfg_attr(all(target_os = "linux", not(test)), allow(dead_code))]
    icons: Entity<KubaiIcons>,
    #[cfg_attr(all(target_os = "linux", not(test)), allow(dead_code))]
    slot: KubaiIconSlot,
    icon: KubaiLineIcon,
    size: Pixels,
    color: Option<Hsla>,
    background: Option<Hsla>,
    stroke_width: f64,
    variant: KubaiLineVariant,
    interactive: bool,
}

pub fn kubai_line_icon(
    icons: Entity<KubaiIcons>,
    slot: KubaiIconSlot,
    icon: KubaiLineIcon,
    size: Pixels,
    color: Hsla,
) -> KubaiIconElement {
    KubaiIconElement {
        icons,
        slot,
        icon,
        size,
        color: Some(color),
        background: None,
        stroke_width: DEFAULT_STROKE_WIDTH,
        variant: KubaiLineVariant::Outline,
        interactive: true,
    }
}

/// Creates a Kubai Line icon element that inherits its foreground color from `window.text_style()`.
pub fn kubai_line_icon_inherit(
    icons: Entity<KubaiIcons>,
    slot: KubaiIconSlot,
    icon: KubaiLineIcon,
    size: Pixels,
) -> KubaiIconElement {
    KubaiIconElement {
        icons,
        slot,
        icon,
        size,
        color: None,
        background: None,
        stroke_width: DEFAULT_STROKE_WIDTH,
        variant: KubaiLineVariant::Outline,
        interactive: true,
    }
}

fn slot_hover_element_id(slot: KubaiIconSlot) -> ElementId {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    slot.hash(&mut hasher);
    ElementId::NamedInteger(SharedString::new_static("kubai-hover"), hasher.finish())
}

/// Populates a `gpui-component` `Button` with a Kubai Line icon (relying on `Button::loading`
/// for its single built-in `Spinner` when loading) without registering `.on_hover` on the
/// `Button` itself, keeping `Button::tooltip` safe.
#[allow(clippy::too_many_arguments)]
pub fn kubai_button_content(
    button: Button,
    icons: Entity<KubaiIcons>,
    slot: KubaiIconSlot,
    icon: KubaiLineIcon,
    icon_size: Pixels,
    label: Option<SharedString>,
    disabled: bool,
    loading: bool,
) -> Button {
    let interactive = !disabled && !loading;
    let button = button.disabled(disabled).loading(loading);
    let button = if interactive {
        button.cursor_pointer()
    } else {
        button
    };
    if loading {
        let suspend = KubaiSlotSuspendElement { icons, slot, icon };
        if let Some(label_text) = label {
            button
                .accessibility_label(label_text.clone())
                .child(
                    div()
                        .min_w_0()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(label_text),
                )
                .child(suspend)
        } else {
            button.px_0().child(suspend)
        }
    } else {
        let leading =
            kubai_line_icon_inherit(icons, slot, icon, icon_size).interactive(interactive);
        if let Some(label_text) = label {
            button
                .accessibility_label(label_text.clone())
                .child(leading)
                .child(
                    div()
                        .min_w_0()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(label_text),
                )
        } else {
            button.px_0().child(leading)
        }
    }
}

/// Wraps an interactive button or dropdown trigger with a whole-target pointer hover tracker
/// that never conflicts with `gpui-component`'s internal `Button::tooltip` hover handler.
pub fn kubai_hover_wrap(
    child: impl IntoElement,
    icons: Entity<KubaiIcons>,
    slot: KubaiIconSlot,
    icon: KubaiLineIcon,
    interactive: bool,
) -> Stateful<gpui_kit::Div> {
    div()
        .id(slot_hover_element_id(slot))
        .flex()
        .flex_shrink_0()
        .items_center()
        .on_hover(move |hovered, window, cx| {
            let active = window.is_window_active();
            icons.update(cx, |state, cx| {
                state.set_hovered_interactive(slot, icon, *hovered, active, interactive, cx);
            });
        })
        .child(child)
}

/// Zero-layout element rendered while `Button::loading(true)` shows its built-in `Spinner` so the slot's playback
/// stops immediately while `kubai_hover_wrap` continues tracking physical pointer enter/leave.
struct KubaiSlotSuspendElement {
    icons: Entity<KubaiIcons>,
    slot: KubaiIconSlot,
    icon: KubaiLineIcon,
}

impl IntoElement for KubaiSlotSuspendElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for KubaiSlotSuspendElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            position: Position::Absolute,
            size: Size::new(
                Length::Definite(px(0.).into()),
                Length::Definite(px(0.).into()),
            ),
            ..Style::default()
        };
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        cx: &mut App,
    ) {
        self.icons.update(cx, |state, _| {
            state.set_slot_noninteractive(self.slot, self.icon);
        });
    }
}

/// Wires a Kubai Line micro-motion icon into a `gpui-component` `Button` without disturbing
/// tooltip, click target, focus ring, loading spinner, or test IDs.
///
/// Whole-button pointer hover triggers the icon's spring motion. Disabled and loading buttons
/// stay strictly static (never starting hover playback).
#[allow(clippy::too_many_arguments)]
pub fn attach_kubai_button_icon(
    button: Button,
    icons: Entity<KubaiIcons>,
    slot: KubaiIconSlot,
    icon: KubaiLineIcon,
    icon_size: Pixels,
    label: Option<SharedString>,
    disabled: bool,
    loading: bool,
) -> Stateful<gpui_kit::Div> {
    let interactive = !disabled && !loading;
    let button = kubai_button_content(
        button,
        icons.clone(),
        slot,
        icon,
        icon_size,
        label,
        disabled,
        loading,
    );
    kubai_hover_wrap(button, icons, slot, icon, interactive)
}

#[allow(dead_code)]
impl KubaiIconElement {
    pub fn stroke_width(mut self, stroke_width: f64) -> Self {
        self.stroke_width = stroke_width;
        self
    }

    pub fn variant(mut self, variant: KubaiLineVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn background(mut self, background: Hsla) -> Self {
        self.background = Some(background);
        self
    }

    pub fn interactive(mut self, interactive: bool) -> Self {
        self.interactive = interactive;
        self
    }
}

impl IntoElement for KubaiIconElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for KubaiIconElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            size: Size::new(
                Length::Definite(self.size.into()),
                Length::Definite(self.size.into()),
            ),
            flex_shrink: 0.0,
            ..Style::default()
        };
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
            return;
        }
        let foreground = self.color.unwrap_or_else(|| window.text_style().color);

        // On Linux (wgpu / Vulkan, especially Mesa llvmpipe), GPUI's PolychromeSprite
        // atlas path can sample tile (0, 0) across distinct RenderImage tiles. Rendering
        // Kubai Line icons through GPUI's MonochromeSprite `paint_svg` pipeline preserves
        // stroke weights, mask knockouts, 8-bit alpha shading, and GPU foreground tinting
        // at 2x supersampling without hitting PolychromeSprite.
        #[cfg(all(target_os = "linux", not(test)))]
        {
            paint_kubai_monochrome_svg(
                bounds,
                self.icon,
                self.variant,
                self.stroke_width,
                foreground,
                window,
                cx,
            );
        }

        #[cfg(not(all(target_os = "linux", not(test))))]
        {
            let scale_factor = window.scale_factor();
            let device_px = (f32::from(bounds.size.width) * scale_factor)
                .ceil()
                .clamp(1.0, 1024.0) as u16;
            let bg = self.background.unwrap_or_else(|| cx.theme().sidebar);
            let palette = LinePalette::derived(foreground, bg);
            let icons_handle = self.icons.clone();
            let window_active = window.is_window_active();

            let (image, is_animating, schedule_cleanup) = self.icons.update(cx, |state, cx| {
                let (image, is_animating) = state.resolve_frame(
                    self.slot,
                    self.icon,
                    self.variant,
                    self.stroke_width,
                    device_px,
                    palette,
                    window_active,
                    self.interactive,
                    cx,
                );
                let schedule_cleanup =
                    !is_animating && state.cache.has_pending_drops() && !state.cleanup_scheduled;
                if schedule_cleanup {
                    state.cleanup_scheduled = true;
                }
                (image, is_animating, schedule_cleanup)
            });

            if let Some(image) = image {
                let _ = window.paint_image(
                    bounds,
                    bounds,
                    gpui_kit::Corners::default(),
                    image,
                    0,
                    false,
                );
            }

            if is_animating {
                window.request_animation_frame();
            } else if schedule_cleanup {
                schedule_deferred_drop_flush(icons_handle.downgrade(), window);
            }
        }
    }
}

#[cfg(all(target_os = "linux", not(test)))]
fn paint_kubai_monochrome_svg(
    bounds: Bounds<Pixels>,
    icon: KubaiLineIcon,
    variant: KubaiLineVariant,
    stroke_width: f64,
    foreground: Hsla,
    window: &mut Window,
    cx: &App,
) {
    let key = kubai_monochrome_svg_key(icon, variant, stroke_width);
    let svg = super::render::build_static_svg(icon.def(), variant, stroke_width);
    let _ = window.paint_svg(
        bounds,
        key,
        Some(svg.as_bytes()),
        gpui_kit::TransformationMatrix::unit(),
        foreground,
        cx,
    );
}

#[cfg(any(all(target_os = "linux", not(test)), test))]
fn kubai_monochrome_svg_key(
    icon: KubaiLineIcon,
    variant: KubaiLineVariant,
    stroke_width: f64,
) -> SharedString {
    let stroke_milli = (super::schema::normalize_stroke_width(stroke_width) * 1000.0)
        .round()
        .clamp(1.0, f64::from(u16::MAX)) as u16;
    let variant_tag = match variant {
        KubaiLineVariant::Outline => "outline",
        KubaiLineVariant::Fill => "fill",
        KubaiLineVariant::LineDuo => "duo",
        KubaiLineVariant::SolidTint => "tint",
    };
    SharedString::from(format!(
        "kubai-mono://{}/{variant_tag}/{stroke_milli}",
        icon.def().name
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn hover_ids_are_stable_and_distinct_across_slots() {
        let id = slot_hover_element_id(KubaiIconSlot::SidebarToggle);
        assert!(matches!(&id, ElementId::NamedInteger(_, _)));
        assert_eq!(id, slot_hover_element_id(KubaiIconSlot::SidebarToggle));
        assert_ne!(
            id,
            slot_hover_element_id(KubaiIconSlot::SidebarNav(Page::Home))
        );
    }

    #[test]
    fn linux_monochrome_svg_keys_are_distinct_across_all_icons() {
        let mut keys = std::collections::HashSet::new();
        for &icon in KubaiLineIcon::ALL {
            let key =
                kubai_monochrome_svg_key(icon, KubaiLineVariant::Outline, DEFAULT_STROKE_WIDTH);
            assert!(
                keys.insert(key),
                "duplicate monochrome SVG key for {:?}",
                icon
            );
            let svg = super::super::render::build_static_svg(
                icon.def(),
                KubaiLineVariant::Outline,
                DEFAULT_STROKE_WIDTH,
            );
            assert!(
                svg.contains("<svg"),
                "static svg missing root for {:?}",
                icon
            );
        }
    }
    use std::cell::RefCell;
    use std::collections::HashSet;
    use std::rc::Rc;
    use std::sync::mpsc;

    use gpui_kit::component::Root;
    use gpui_kit::component::theme::{Theme, ThemeMode};
    use gpui_kit::{AppContext as _, ElementId, Modifiers, TestAppContext, point, px, size};

    use super::*;
    use crate::view::MainView;

    fn open_test_main_view(
        cx: &mut TestAppContext,
        reduce_motion: bool,
    ) -> (Entity<MainView>, &mut gpui_kit::VisualTestContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::appearance::apply(ThemeMode::Dark, cx);
            cx.set_reduce_motion(reduce_motion);
        });
        let (tx, _rx) = mpsc::sync_channel(32);
        let holder: Rc<RefCell<Option<Entity<MainView>>>> = Default::default();
        let slot = holder.clone();
        let (_, visual_cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MainView::new(tx, window, cx));
            *slot.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        visual_cx.update(|window, app| {
            window.activate_window();
            Theme::change(ThemeMode::Dark, Some(window), app);
            crate::appearance::apply(ThemeMode::Dark, app);
        });
        visual_cx.simulate_resize(size(px(1080.), px(720.)));
        visual_cx.run_until_parked();
        let view = holder.borrow().clone().expect("MainView mounted");
        (view, visual_cx)
    }

    fn bounds_for_id(cx: &mut gpui_kit::VisualTestContext, id: &'static str) -> Bounds<Pixels> {
        cx.update(|window, _| {
            gpui_kit::base::test_support::snapshots(window)
                .into_iter()
                .find(|element| element.visible() && element.path().contains(&ElementId::from(id)))
                .map(|element| element.bounds())
        })
        .or_else(|| cx.debug_bounds(id))
        .unwrap_or_else(|| panic!("expected visible element `{id}`"))
    }

    #[gpui_kit::test]
    fn sidebar_whole_row_hover_animates_converges_and_navigates(cx: &mut TestAppContext) {
        let (view, cx) = open_test_main_view(cx, false);
        let icons = cx.read_entity(&view, |main, _| main.kubai_icons.clone());

        assert!(
            cx.read_entity(&icons, |state, _| state.cache_len()) >= 8,
            "all 8 sidebar icons should rasterize at rest"
        );

        let settings_bounds = bounds_for_id(cx, "nav-Settings");
        let label_point = point(
            settings_bounds.origin.x + settings_bounds.size.width - px(24.),
            settings_bounds.center().y,
        );
        cx.simulate_mouse_move(label_point, None, Modifiers::default());
        cx.run_until_parked();

        assert!(cx.read_entity(&icons, |state, _| {
            state.is_hovered(KubaiIconSlot::SidebarNav(Page::Settings))
                && state.is_slot_animating(KubaiIconSlot::SidebarNav(Page::Settings))
        }));

        let mut frame_callbacks = 0usize;
        for _ in 0..8 {
            cx.update(|window, app| {
                icons.update(app, |state, _| state.advance_test_clock_ms(60.0));
                frame_callbacks += window.simulate_next_frame(app);
            });
            cx.run_until_parked();
        }
        assert!(frame_callbacks > 0, "animating icon must schedule frames");

        cx.update(|window, app| {
            icons.update(app, |state, _| state.advance_test_clock_ms(2000.0));
            let _ = window.simulate_next_frame(app);
        });
        cx.run_until_parked();
        for _ in 0..3 {
            cx.update(|window, app| {
                let _ = window.simulate_next_frame(app);
            });
            cx.run_until_parked();
        }

        assert!(
            !cx.read_entity(&icons, |state, _| {
                state.is_slot_animating(KubaiIconSlot::SidebarNav(Page::Settings))
            }),
            "one-shot icon must settle after span"
        );
        let idle_callbacks = cx.update(|window, app| window.simulate_next_frame(app));
        assert_eq!(
            idle_callbacks, 0,
            "settled sidebar must schedule 0 frames (0% CPU)"
        );

        cx.simulate_click(settings_bounds.center(), Modifiers::default());
        cx.run_until_parked();
        assert_eq!(
            cx.read_entity(&view, |main, _| main.state.page),
            Page::Settings
        );
    }

    #[gpui_kit::test]
    fn sidebar_collapse_expand_and_theme_switch_drop_evicted_atlas_images(cx: &mut TestAppContext) {
        let (view, cx) = open_test_main_view(cx, false);
        let icons = cx.read_entity(&view, |main, _| main.kubai_icons.clone());

        cx.update(|_, app| assert_eq!(app.theme().mode, ThemeMode::Dark));
        let dark_images = cx.read_entity(&icons, |state, _| state.cached_images());
        assert!(!dark_images.is_empty());
        cx.update(|window, _| {
            assert!(
                dark_images
                    .iter()
                    .all(|img| window.has_image_atlas_entry(img)),
                "painted icons must reside in sprite atlas"
            );
        });

        cx.update(|window, app| {
            Theme::change(ThemeMode::Light, Some(window), app);
            crate::appearance::apply(ThemeMode::Light, app);
            view.update(app, |_, cx| cx.notify());
        });
        cx.run_until_parked();
        for _ in 0..3 {
            cx.update(|window, app| {
                let _ = window.simulate_next_frame(app);
            });
            cx.run_until_parked();
        }

        cx.update(|window, app| {
            let remaining = dark_images
                .iter()
                .filter(|img| window.has_image_atlas_entry(img))
                .count();
            assert_eq!(
                remaining,
                0,
                "evicted dark-theme icons must be dropped from GPU sprite atlas (mode={:?}, pending={})",
                app.theme().mode,
                icons.read(app).has_pending_drops()
            );
        });
        assert!(!cx.read_entity(&icons, |state, _| state.has_pending_drops()));

        let toggle_bounds = bounds_for_id(cx, "sidebar-toggle");
        cx.simulate_click(toggle_bounds.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(cx.read_entity(&icons, |state, _| {
            state.is_slot_animating(KubaiIconSlot::SidebarToggle)
        }));

        let proxies_bounds = bounds_for_id(cx, "nav-Proxies");
        cx.simulate_mouse_move(proxies_bounds.center(), None, Modifiers::default());
        cx.run_until_parked();
        assert!(cx.read_entity(&icons, |state, _| {
            state.is_hovered(KubaiIconSlot::SidebarNav(Page::Proxies))
                && state.is_slot_animating(KubaiIconSlot::SidebarNav(Page::Proxies))
        }));

        cx.simulate_mouse_move(point(px(600.), px(400.)), None, Modifiers::default());
        cx.run_until_parked();
        cx.update(|window, app| {
            icons.update(app, |state, _| state.advance_test_clock_ms(3000.0));
            let _ = window.simulate_next_frame(app);
        });
        cx.run_until_parked();
        assert!(!cx.read_entity(&icons, |state, _| {
            state.is_slot_animating(KubaiIconSlot::SidebarNav(Page::Proxies))
        }));
    }

    #[gpui_kit::test]
    fn inactive_window_converges_looping_hover_and_blocks_background_hover(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = open_test_main_view(cx, false);
        let icons = cx.read_entity(&view, |main, _| main.kubai_icons.clone());

        let proxies_bounds = bounds_for_id(cx, "nav-Proxies");
        cx.simulate_mouse_move(proxies_bounds.center(), None, Modifiers::default());
        cx.run_until_parked();
        assert!(cx.read_entity(&icons, |state, _| {
            state.is_hovered(KubaiIconSlot::SidebarNav(Page::Proxies))
                && state.is_slot_animating(KubaiIconSlot::SidebarNav(Page::Proxies))
        }));

        // Deactivate window while cursor stays parked on the looping Proxies row.
        cx.deactivate_window();
        cx.run_until_parked();
        assert!(
            !cx.read_entity(&icons, |state, _| {
                state.is_hovered(KubaiIconSlot::SidebarNav(Page::Proxies))
            }),
            "hover must clear when window loses focus"
        );

        // Advance past the current loop cycle so the spinning globe converges cleanly to 0% CPU.
        cx.update(|window, app| {
            icons.update(app, |state, _| state.advance_test_clock_ms(1200.0));
            let _ = window.simulate_next_frame(app);
        });
        cx.run_until_parked();
        for _ in 0..3 {
            cx.update(|window, app| {
                let _ = window.simulate_next_frame(app);
            });
            cx.run_until_parked();
        }
        assert!(!cx.read_entity(&icons, |state, _| {
            state.is_slot_animating(KubaiIconSlot::SidebarNav(Page::Proxies))
        }));
        assert_eq!(
            cx.update(|window, app| window.simulate_next_frame(app)),
            0,
            "deactivated window must reach 0 scheduled frames"
        );

        // Moving the pointer across another row while unfocused must not start background motion.
        let connections_bounds = bounds_for_id(cx, "nav-Connections");
        cx.simulate_mouse_move(connections_bounds.center(), None, Modifiers::default());
        cx.run_until_parked();
        assert!(!cx.read_entity(&icons, |state, _| {
            state.is_hovered(KubaiIconSlot::SidebarNav(Page::Connections))
                || state.is_slot_animating(KubaiIconSlot::SidebarNav(Page::Connections))
        }));
        assert_eq!(cx.update(|window, app| window.simulate_next_frame(app)), 0);

        // Reactivating the window restores normal hover interaction.
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        let settings_bounds = bounds_for_id(cx, "nav-Settings");
        cx.simulate_mouse_move(settings_bounds.center(), None, Modifiers::default());
        cx.run_until_parked();
        assert!(cx.read_entity(&icons, |state, _| {
            state.is_hovered(KubaiIconSlot::SidebarNav(Page::Settings))
                && state.is_slot_animating(KubaiIconSlot::SidebarNav(Page::Settings))
        }));
    }

    #[gpui_kit::test]
    fn sidebar_toggle_icon_switch_resets_playback_origin_and_preserves_hover(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = open_test_main_view(cx, false);
        let icons = cx.read_entity(&view, |main, _| main.kubai_icons.clone());

        let toggle_bounds = bounds_for_id(cx, "sidebar-toggle");
        cx.simulate_mouse_move(toggle_bounds.center(), None, Modifiers::default());
        cx.run_until_parked();
        assert!(cx.read_entity(&icons, |state, _| {
            state.is_hovered(KubaiIconSlot::SidebarToggle)
                && state.is_slot_animating(KubaiIconSlot::SidebarToggle)
        }));

        // Advance 250ms into PanelLeftClose hover motion, then click to switch to PanelLeftOpen.
        cx.update(|window, app| {
            icons.update(app, |state, _| state.advance_test_clock_ms(250.0));
            let _ = window.simulate_next_frame(app);
        });
        cx.run_until_parked();
        let before_click = cx
            .read_entity(&icons, |state, _| {
                state.slot_elapsed_ms(KubaiIconSlot::SidebarToggle)
            })
            .expect("PanelLeftClose should be mid-motion");
        assert!(
            before_click >= 240.0,
            "expected >=240ms elapsed, got {before_click}"
        );

        cx.simulate_click(toggle_bounds.center(), Modifiers::default());
        cx.run_until_parked();

        let (hovered_after, elapsed_after) = cx.read_entity(&icons, |state, _| {
            (
                state.is_hovered(KubaiIconSlot::SidebarToggle),
                state.slot_elapsed_ms(KubaiIconSlot::SidebarToggle),
            )
        });
        assert!(
            hovered_after,
            "hover state must survive icon identity switch"
        );
        let restarted_ms = elapsed_after.expect("PanelLeftOpen must start animating from 0ms");
        assert!(
            restarted_ms < 80.0,
            "switched toggle icon must restart near 0ms instead of inheriting {before_click}ms (got {restarted_ms}ms)"
        );
    }

    #[gpui_kit::test]
    fn lru_eviction_past_capacity_drops_stale_atlas_entries_and_keeps_next_frame_visible(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = open_test_main_view(cx, false);
        let icons = cx.read_entity(&view, |main, _| main.kubai_icons.clone());

        let initial_images = cx.read_entity(&icons, |state, _| state.cached_images());
        let mut seen_images: HashSet<gpui_kit::ImageId> =
            initial_images.iter().map(|img| img.id).collect();
        let mut early_animated_images: Vec<Arc<gpui_kit::RenderImage>> = Vec::new();

        // Drive > DEFAULT_CACHE_CAPACITY distinct quantized frames across multiple icons to trigger real LRU eviction.
        for (selector, step_count) in [
            ("nav-Settings", 45usize),
            ("nav-Rules", 45usize),
            ("nav-Proxies", 50usize),
            ("nav-Connections", 50usize),
            ("nav-Logs", 45usize),
            ("nav-Profiles", 45usize),
            ("nav-Home", 45usize),
        ] {
            let bounds = bounds_for_id(cx, selector);
            cx.simulate_mouse_move(bounds.center(), None, Modifiers::default());
            cx.run_until_parked();
            for _ in 0..step_count {
                cx.update(|window, app| {
                    icons.update(app, |state, _| state.advance_test_clock_ms(12.0));
                    let _ = window.simulate_next_frame(app);
                });
                cx.run_until_parked();
                let current = cx.read_entity(&icons, |state, _| state.cached_images());
                for image in current {
                    if seen_images.insert(image.id) && early_animated_images.len() < 20 {
                        early_animated_images.push(image);
                    }
                }
                assert!(
                    cx.read_entity(&icons, |state, _| state.cache_len()) <= DEFAULT_CACHE_CAPACITY,
                    "cache length must never exceed DEFAULT_CACHE_CAPACITY"
                );
            }
        }

        assert!(
            seen_images.len() > DEFAULT_CACHE_CAPACITY,
            "test must generate more than {DEFAULT_CACHE_CAPACITY} unique frames (generated {})",
            seen_images.len()
        );

        // Move pointer off sidebar and settle all animations + deferred drop frames.
        cx.simulate_mouse_move(point(px(600.), px(400.)), None, Modifiers::default());
        cx.run_until_parked();
        cx.update(|window, app| {
            icons.update(app, |state, _| state.advance_test_clock_ms(3000.0));
            let _ = window.simulate_next_frame(app);
        });
        cx.run_until_parked();
        for _ in 0..3 {
            cx.update(|window, app| {
                let _ = window.simulate_next_frame(app);
            });
            cx.run_until_parked();
        }

        // At least some early animated images must have been evicted and dropped from GPU atlas.
        let dropped_early = cx.update(|window, _| {
            early_animated_images
                .iter()
                .filter(|img| !window.has_image_atlas_entry(img))
                .count()
        });
        assert!(
            dropped_early > 0,
            "LRU eviction past {DEFAULT_CACHE_CAPACITY} entries must drop evicted tiles from atlas"
        );
        assert!(!cx.read_entity(&icons, |state, _| state.has_pending_drops()));

        // Force one more fresh frame and verify all currently cached icons are valid and non-empty.
        cx.update(|_, app| view.update(app, |_, cx| cx.notify()));
        cx.run_until_parked();
        let active_images = cx.read_entity(&icons, |state, _| state.cached_images());
        assert!(active_images.len() >= 8);
        cx.update(|window, _| {
            let live_non_empty = active_images
                .iter()
                .filter(|img| {
                    window.has_image_atlas_entry(img)
                        && img.as_bytes(0).is_some_and(|bytes| {
                            bytes.as_chunks::<4>().0.iter().any(|px| px[3] > 0)
                        })
                })
                .count();
            assert!(
                live_non_empty >= 8,
                "next frame after LRU eviction must keep all 8 sidebar icons live and visible"
            );
        });
    }

    #[gpui_kit::test]
    fn home_kpi_arrow_hover_plays_once_and_respects_reduce_motion(cx: &mut TestAppContext) {
        let (view, cx) = open_test_main_view(cx, false);
        let icons = cx.read_entity(&view, |main, _| main.kubai_icons.clone());

        let dl_bounds = bounds_for_id(cx, "home-kpi-download");
        let ul_bounds = bounds_for_id(cx, "home-kpi-upload");
        let dl_slot = KubaiIconSlot::Toolbar(ToolbarIconSlot::HomeKpiDownload);
        let ul_slot = KubaiIconSlot::Toolbar(ToolbarIconSlot::HomeKpiUpload);

        assert!(!cx.read_entity(&icons, |state, _| state.is_slot_animating(dl_slot)));
        assert!(!cx.read_entity(&icons, |state, _| state.is_slot_animating(ul_slot)));

        // Hover download KPI cell -> triggers ArrowDown once.
        cx.simulate_mouse_move(dl_bounds.center(), None, Modifiers::default());
        cx.run_until_parked();
        assert!(cx.read_entity(&icons, |state, _| {
            state.is_hovered(dl_slot) && state.is_slot_animating(dl_slot)
        }));

        // Advance past duration -> settles to idle (0% CPU) even while still hovered.
        cx.update(|window, app| {
            icons.update(app, |state, _| state.advance_test_clock_ms(2000.0));
            let _ = window.simulate_next_frame(app);
        });
        cx.run_until_parked();
        assert!(
            !cx.read_entity(&icons, |state, _| state.is_slot_animating(dl_slot)),
            "ArrowDown hover motion must play once and settle to 0% idle CPU"
        );

        // Hover upload KPI cell -> triggers ArrowUp once.
        cx.simulate_mouse_move(ul_bounds.center(), None, Modifiers::default());
        cx.run_until_parked();
        assert!(cx.read_entity(&icons, |state, _| {
            state.is_hovered(ul_slot) && state.is_slot_animating(ul_slot)
        }));

        // Reduced motion disables KPI arrow playback completely.
        cx.update(|window, app| {
            app.set_reduce_motion(true);
            let _ = window.simulate_next_frame(app);
        });
        cx.run_until_parked();
        cx.simulate_mouse_move(dl_bounds.center(), None, Modifiers::default());
        cx.run_until_parked();
        assert!(
            !cx.read_entity(&icons, |state, _| state.is_slot_animating(dl_slot)),
            "reduce_motion must keep KPI arrow icons static"
        );
    }

    #[gpui_kit::test]
    fn settings_secondary_nav_hover_animates_and_disabled_button_stays_static(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = open_test_main_view(cx, false);
        let icons = cx.read_entity(&view, |main, _| main.kubai_icons.clone());

        // Seed settings snapshot and navigate to Settings.
        cx.update(|_, app| {
            view.update(app, |main, cx| {
                main.state.application_settings =
                    Some(crate::domain::ApplicationSettingsSnapshot {
                        settings: crate::domain::ApplicationSettings::default(),
                        data_directory: String::new(),
                        app_version: None,
                        network_scene_status: crate::domain::NetworkSceneStatus::default(),
                    });
                main.navigate(Page::Settings, cx);
            });
        });
        cx.run_until_parked();

        let tab_bounds = bounds_for_id(cx, "settings-category-settings.group.automation");
        let tab_label_point = point(
            tab_bounds.origin.x + tab_bounds.size.width - px(10.),
            tab_bounds.center().y,
        );
        cx.simulate_mouse_move(tab_label_point, None, Modifiers::default());
        cx.run_until_parked();
        assert!(cx.read_entity(&icons, |state, _| {
            state.is_hovered(KubaiIconSlot::SettingsTab(SettingsCategory::Automation))
                && state.is_slot_animating(KubaiIconSlot::SettingsTab(SettingsCategory::Automation))
        }));

        // Switch to Connections -> Closed tab where clear-closed-connections is disabled (0 closed).
        cx.update(|_, app| {
            view.update(app, |main, cx| {
                main.navigate(Page::Connections, cx);
            });
        });
        cx.run_until_parked();
        let closed_tab_bounds = bounds_for_id(cx, "connections-tab-closed");
        cx.simulate_click(closed_tab_bounds.center(), Modifiers::default());
        cx.run_until_parked();

        let clear_bounds = bounds_for_id(cx, "clear-closed-connections");
        cx.simulate_mouse_move(clear_bounds.center(), None, Modifiers::default());
        cx.run_until_parked();
        assert!(
            !cx.read_entity(&icons, |state, _| {
                state.is_hovered(KubaiIconSlot::Toolbar(
                    ToolbarIconSlot::ConnectionsClearClosed,
                )) || state.is_slot_animating(KubaiIconSlot::Toolbar(
                    ToolbarIconSlot::ConnectionsClearClosed,
                ))
            }),
            "disabled toolbar button must strictly remain static on hover"
        );
    }

    #[gpui_kit::test]
    fn multi_page_toolbar_hover_and_play_pause_switch_converge_cleanly(cx: &mut TestAppContext) {
        let (view, cx) = open_test_main_view(cx, false);
        let icons = cx.read_entity(&view, |main, _| main.kubai_icons.clone());

        // Home refresh button hover animates RotateCw.
        let home_refresh = bounds_for_id(cx, "refresh-home");
        cx.simulate_mouse_move(home_refresh.center(), None, Modifiers::default());
        cx.run_until_parked();
        assert!(cx.read_entity(&icons, |state, _| {
            state.is_hovered(KubaiIconSlot::Toolbar(ToolbarIconSlot::HomeRefresh))
                && state.is_slot_animating(KubaiIconSlot::Toolbar(ToolbarIconSlot::HomeRefresh))
        }));

        // Switch to Connections (with a loaded snapshot so skeleton loading rows are not active)
        // and test Pause <-> Play identity switch replay.
        cx.update(|_, app| {
            view.update(app, |main, cx| {
                main.state.connections = Some(Arc::new(crate::domain::ConnectionSnapshot {
                    upload_total: 0,
                    download_total: 0,
                    connection_count: 0,
                    connections: Vec::new(),
                }));
                main.navigate(Page::Connections, cx);
            });
        });
        cx.run_until_parked();
        assert!(
            !cx.read_entity(&icons, |state, _| {
                state.is_hovered(KubaiIconSlot::Toolbar(ToolbarIconSlot::HomeRefresh))
            }),
            "navigating away must clear hover on unmounted page toolbar slots"
        );

        let pause_bounds = bounds_for_id(cx, "connections-pause-toggle");
        cx.simulate_mouse_move(pause_bounds.center(), None, Modifiers::default());
        cx.run_until_parked();
        assert!(cx.read_entity(&icons, |state, _| {
            state.is_hovered(KubaiIconSlot::Toolbar(
                ToolbarIconSlot::ConnectionsPauseToggle,
            )) && state.is_slot_animating(KubaiIconSlot::Toolbar(
                ToolbarIconSlot::ConnectionsPauseToggle,
            ))
        }));

        cx.update(|window, app| {
            icons.update(app, |state, _| state.advance_test_clock_ms(220.0));
            let _ = window.simulate_next_frame(app);
        });
        cx.run_until_parked();
        let before_click = cx
            .read_entity(&icons, |state, _| {
                state.slot_elapsed_ms(KubaiIconSlot::Toolbar(
                    ToolbarIconSlot::ConnectionsPauseToggle,
                ))
            })
            .expect("Pause should be mid-motion");
        assert!(before_click >= 210.0);

        cx.simulate_click(pause_bounds.center(), Modifiers::default());
        cx.run_until_parked();

        let restarted_ms = cx
            .read_entity(&icons, |state, _| {
                state.slot_elapsed_ms(KubaiIconSlot::Toolbar(
                    ToolbarIconSlot::ConnectionsPauseToggle,
                ))
            })
            .expect("Play icon must replay from 0ms after toggle");
        assert!(
            restarted_ms < 80.0,
            "switched Play icon must restart near 0ms instead of inheriting {before_click}ms (got {restarted_ms}ms)"
        );

        // Settle all animations and verify 0 scheduled frames.
        cx.simulate_mouse_move(point(px(600.), px(400.)), None, Modifiers::default());
        cx.run_until_parked();
        cx.update(|window, app| {
            icons.update(app, |state, _| state.advance_test_clock_ms(3000.0));
            let _ = window.simulate_next_frame(app);
        });
        cx.run_until_parked();
        for _ in 0..3 {
            cx.update(|window, app| {
                let _ = window.simulate_next_frame(app);
            });
            cx.run_until_parked();
        }
        assert_eq!(
            cx.update(|window, app| window.simulate_next_frame(app)),
            0,
            "settled multi-page UI must schedule 0 frames"
        );
        assert!(
            cx.read_entity(&icons, |state, _| state.cache_len()) <= DEFAULT_CACHE_CAPACITY,
            "cache must remain strictly bounded across page switches"
        );
    }

    #[gpui_kit::test]
    fn loading_button_hover_leave_and_stay_sync_cleanly_after_loading_ends(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = open_test_main_view(cx, false);
        let icons = cx.read_entity(&view, |main, _| main.kubai_icons.clone());
        let slot = KubaiIconSlot::Toolbar(ToolbarIconSlot::HomeRefresh);

        // Scenario A: hover -> enter loading -> pointer leaves while loading -> loading ends.
        let home_refresh = bounds_for_id(cx, "refresh-home");
        cx.simulate_mouse_move(home_refresh.center(), None, Modifiers::default());
        cx.run_until_parked();
        assert!(cx.read_entity(&icons, |state, _| {
            state.is_hovered(slot) && state.is_slot_animating(slot)
        }));

        cx.update(|_, app| {
            view.update(app, |main, cx| {
                main.state.pending.insert("runtime_settings");
                cx.notify();
            });
        });
        cx.run_until_parked();
        assert!(
            !cx.read_entity(&icons, |state, _| {
                state.is_hovered(slot) || state.is_slot_animating(slot)
            }),
            "loading button must stop icon playback while Spinner is mounted"
        );

        cx.simulate_mouse_move(point(px(600.), px(400.)), None, Modifiers::default());
        cx.run_until_parked();

        cx.update(|_, app| {
            view.update(app, |main, cx| {
                main.state.pending.remove("runtime_settings");
                cx.notify();
            });
        });
        cx.run_until_parked();
        assert!(
            !cx.read_entity(&icons, |state, _| {
                state.is_hovered(slot) || state.is_slot_animating(slot)
            }),
            "pointer leaving during loading must not leave stale hovered=true once loading ends"
        );
        // Drain frame callbacks queued by Spinner while loading was active, then verify 0 frames.
        cx.update(|window, app| {
            let _ = window.simulate_next_frame(app);
        });
        cx.run_until_parked();
        assert_eq!(
            cx.update(|window, app| window.simulate_next_frame(app)),
            0,
            "idle icon after pointer left during loading must schedule 0 frames"
        );

        // Sibling case: hover -> enter loading -> pointer stays -> loading ends -> hover syncs.
        cx.simulate_mouse_move(home_refresh.center(), None, Modifiers::default());
        cx.run_until_parked();
        cx.update(|_, app| {
            view.update(app, |main, cx| {
                main.state.pending.insert("runtime_settings");
                cx.notify();
            });
        });
        cx.run_until_parked();
        assert!(!cx.read_entity(&icons, |state, _| state.is_slot_animating(slot)));

        cx.update(|_, app| {
            view.update(app, |main, cx| {
                main.state.pending.remove("runtime_settings");
                cx.notify();
            });
        });
        cx.run_until_parked();
        assert!(
            cx.read_entity(&icons, |state, _| {
                state.is_hovered(slot) && state.is_slot_animating(slot)
            }),
            "pointer staying over button across loading must re-sync hover when loading ends"
        );
    }

    #[gpui_kit::test]
    fn disabled_button_pointer_enter_syncs_hover_on_reenable(cx: &mut TestAppContext) {
        let (view, cx) = open_test_main_view(cx, false);
        let icons = cx.read_entity(&view, |main, _| main.kubai_icons.clone());
        let slot = KubaiIconSlot::Toolbar(ToolbarIconSlot::ConnectionsClearClosed);

        // Navigate to Connections -> Closed tab with 1 active connection and 0 closed (disabled).
        cx.update(|_, app| {
            view.update(app, |main, cx| {
                main.state.connections = Some(Arc::new(crate::domain::ConnectionSnapshot {
                    upload_total: 100,
                    download_total: 200,
                    connection_count: 1,
                    connections: vec![crate::domain::Connection {
                        id: "c1".into(),
                        host: "example.com".into(),
                        network: "tcp".into(),
                        chains: vec!["DIRECT".into()],
                        rule: "Match".into(),
                        start: "2026-12-21T00:00:00Z".into(),
                        ..Default::default()
                    }],
                }));
                main.navigate(Page::Connections, cx);
            });
        });
        cx.run_until_parked();

        let closed_tab_bounds = bounds_for_id(cx, "connections-tab-closed");
        cx.simulate_click(closed_tab_bounds.center(), Modifiers::default());
        cx.run_until_parked();

        // Scenario B: pointer enters disabled button and stays parked.
        let clear_bounds = bounds_for_id(cx, "clear-closed-connections");
        cx.simulate_mouse_move(clear_bounds.center(), None, Modifiers::default());
        cx.run_until_parked();
        assert!(
            !cx.read_entity(&icons, |state, _| {
                state.is_hovered(slot) || state.is_slot_animating(slot)
            }),
            "disabled button must never animate or report active hover while disabled"
        );

        // Close c1 so closed_count becomes 1 and clear-closed-connections re-enables without pointer move.
        cx.update(|_, app| {
            view.update(app, |main, cx| {
                main.state.connections = Some(Arc::new(crate::domain::ConnectionSnapshot {
                    upload_total: 100,
                    download_total: 200,
                    connection_count: 0,
                    connections: Vec::new(),
                }));
                main.sync_connections(cx);
                cx.notify();
            });
        });
        cx.run_until_parked();
        assert!(
            cx.read_entity(&icons, |state, _| {
                state.is_hovered(slot) && state.is_slot_animating(slot)
            }),
            "pointer parked over disabled button must sync hovered=true and animate upon re-enable"
        );

        // Moving pointer away and settling must return to 0 scheduled frames.
        cx.simulate_mouse_move(point(px(600.), px(400.)), None, Modifiers::default());
        cx.run_until_parked();
        cx.update(|window, app| {
            icons.update(app, |state, _| state.advance_test_clock_ms(3000.0));
            let _ = window.simulate_next_frame(app);
        });
        cx.run_until_parked();
        for _ in 0..3 {
            cx.update(|window, app| {
                let _ = window.simulate_next_frame(app);
            });
            cx.run_until_parked();
        }
        assert_eq!(
            cx.update(|window, app| window.simulate_next_frame(app)),
            0,
            "re-enabled button must settle to 0 scheduled frames after pointer leaves"
        );
    }
}
