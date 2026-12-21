//! GPUI state store and element renderer for Kubai Line sidebar icons.

use std::sync::Arc;
use std::time::Instant;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::theme::ThemeMode;
use gpui_kit::{
    App, Bounds, Context, Corners, Element, ElementId, Entity, GlobalElementId, Hsla,
    InspectorElementId, IntoElement, LayoutId, Length, Pixels, RenderImage, Size, Style,
    WeakEntity, Window, px,
};

use crate::ui::Page;

use super::data::KubaiLineIcon;
use super::motion::{LineMotion, LinePlayback};
use super::render::{
    DEFAULT_CACHE_CAPACITY, FrameCacheKey, KubaiRasterCache, LinePalette, RgbColor,
    build_frame_svg, quantize_frame_time, rasterize_frame_svg,
};
use super::schema::{DEFAULT_STROKE_WIDTH, KubaiLineVariant};

const SLOT_COUNT: usize = 8;

/// Identifies a stable sidebar icon slot so playback survives collapse/expand and re-renders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarIconSlot {
    Nav(Page),
    SidebarToggle,
}

impl SidebarIconSlot {
    const fn index(self) -> usize {
        match self {
            Self::Nav(Page::Home) => 0,
            Self::Nav(Page::Proxies) => 1,
            Self::Nav(Page::Profiles) => 2,
            Self::Nav(Page::Rules) => 3,
            Self::Nav(Page::Connections) => 4,
            Self::Nav(Page::Logs) => 5,
            Self::Nav(Page::Settings) => 6,
            Self::SidebarToggle => 7,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ThemeSignature {
    mode: ThemeMode,
    active_fg: [u8; 4],
    idle_fg: [u8; 4],
    hover_fg: [u8; 4],
}

#[derive(Clone, Copy)]
struct SlotState {
    icon: KubaiLineIcon,
    playback: LinePlayback,
}

/// Retained GPUI entity owning sidebar icon motion state and the bounded GPU texture cache.
///
/// Registers an `on_release` cleanup hook that drops every cached `RenderImage` from GPU
/// sprite atlases when the view is torn down.
pub struct KubaiSidebarIcons {
    epoch: Instant,
    slots: [Option<SlotState>; SLOT_COUNT],
    cache: KubaiRasterCache,
    last_theme_signature: Option<ThemeSignature>,
    last_scale_milli: Option<u32>,
    window_active: bool,
    cleanup_scheduled: bool,
    #[cfg(test)]
    test_time_offset_ms: f64,
}

impl KubaiSidebarIcons {
    pub fn new(window_active: bool, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            this.drop_all_images(cx);
        })
        .detach();
        Self {
            epoch: Instant::now(),
            slots: [None; SLOT_COUNT],
            cache: KubaiRasterCache::new(DEFAULT_CACHE_CAPACITY),
            last_theme_signature: None,
            last_scale_milli: None,
            window_active,
            cleanup_scheduled: false,
            #[cfg(test)]
            test_time_offset_ms: 0.0,
        }
    }

    fn now_ms(&self) -> f64 {
        let base = self.epoch.elapsed().as_secs_f64() * 1000.0;
        #[cfg(test)]
        {
            base + self.test_time_offset_ms
        }
        #[cfg(not(test))]
        {
            base
        }
    }

    fn slot_mut(&mut self, slot: SidebarIconSlot, icon: KubaiLineIcon) -> &mut SlotState {
        let entry = self.slots[slot.index()].get_or_insert(SlotState {
            icon,
            playback: LinePlayback::default(),
        });
        if entry.icon != icon {
            entry.icon = icon;
            entry.playback.reset_motion_preserve_hover();
        }
        entry
    }

    fn deactivate_all_slots(&mut self, now_ms: f64) -> bool {
        let mut changed = false;
        for entry in self.slots.iter_mut().flatten() {
            let motion = LineMotion::new(entry.icon.def(), KubaiLineVariant::Outline);
            if entry.playback.on_window_deactivated(&motion, now_ms) {
                changed = true;
            }
        }
        changed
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

    /// Runs once per sidebar render pass to sync theme/DPI invalidation and drop GPU tiles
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
            active_fg: RgbColor::from_hsla(theme.sidebar_accent_foreground).to_rgba8(),
            idle_fg: RgbColor::from_hsla(theme.sidebar_foreground).to_rgba8(),
            hover_fg: RgbColor::from_hsla(theme.foreground).to_rgba8(),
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

    /// Updates pointer hover state for a full sidebar row or toggle button.
    pub fn set_hovered(
        &mut self,
        slot: SidebarIconSlot,
        icon: KubaiLineIcon,
        hovered: bool,
        window_active: bool,
        cx: &mut Context<Self>,
    ) {
        self.window_active = window_active;
        let now_ms = self.now_ms();
        let reduce_motion = cx.reduce_motion();
        let motion = LineMotion::new(icon.def(), KubaiLineVariant::Outline);
        let entry = self.slot_mut(slot, icon);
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
        slot: SidebarIconSlot,
        icon: KubaiLineIcon,
        cx: &mut Context<Self>,
    ) {
        let now_ms = self.now_ms();
        let reduce_motion = cx.reduce_motion();
        let motion = LineMotion::new(icon.def(), KubaiLineVariant::Outline);
        let entry = self.slot_mut(slot, icon);
        if entry.playback.play(&motion, now_ms, reduce_motion) {
            cx.notify();
        }
    }

    pub fn is_hovered(&self, slot: SidebarIconSlot) -> bool {
        self.slots[slot.index()].is_some_and(|entry| entry.playback.is_hovered())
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
    fn resolve_frame(
        &mut self,
        slot: SidebarIconSlot,
        icon: KubaiLineIcon,
        variant: KubaiLineVariant,
        stroke_width: f64,
        device_px: u16,
        palette: LinePalette,
        window_active: bool,
        cx: &App,
    ) -> (Option<Arc<RenderImage>>, bool) {
        let now_ms = self.now_ms();
        let reduce_motion = cx.reduce_motion();
        let motion = LineMotion::new(icon.def(), variant);
        let entry = self.slot_mut(slot, icon);
        if !window_active {
            entry.playback.on_window_deactivated(&motion, now_ms);
        }

        let active_time_ms = if reduce_motion {
            entry.playback.cancel_for_reduced_motion();
            None
        } else {
            entry.playback.settle_if_done(&motion, now_ms)
        };
        let is_animating = active_time_ms.is_some();

        let (frame_slot, sampled_ms) = quantize_frame_time(&motion, active_time_ms);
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
    pub(crate) fn is_slot_animating(&self, slot: SidebarIconSlot) -> bool {
        let Some(entry) = self.slots[slot.index()] else {
            return false;
        };
        let motion = LineMotion::new(entry.icon.def(), KubaiLineVariant::Outline);
        entry.playback.is_running(&motion, self.now_ms())
    }

    #[cfg(test)]
    pub(crate) fn slot_elapsed_ms(&self, slot: SidebarIconSlot) -> Option<f64> {
        let entry = self.slots[slot.index()]?;
        let motion = LineMotion::new(entry.icon.def(), KubaiLineVariant::Outline);
        entry.playback.time_ms(&motion, self.now_ms())
    }

    #[cfg(test)]
    pub(crate) fn cache_len(&self) -> usize {
        self.cache.len()
    }

    #[cfg(test)]
    pub(crate) fn cached_images(&self) -> Vec<Arc<RenderImage>> {
        self.cache.cached_images()
    }

    #[cfg(test)]
    pub(crate) fn has_pending_drops(&self) -> bool {
        self.cache.has_pending_drops()
    }
}

fn schedule_deferred_drop_flush(weak_icons: WeakEntity<KubaiSidebarIcons>, window: &mut Window) {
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
    icons: Entity<KubaiSidebarIcons>,
    slot: SidebarIconSlot,
    icon: KubaiLineIcon,
    size: Pixels,
    color: Hsla,
    background: Option<Hsla>,
    stroke_width: f64,
    variant: KubaiLineVariant,
}

pub fn kubai_line_icon(
    icons: Entity<KubaiSidebarIcons>,
    slot: SidebarIconSlot,
    icon: KubaiLineIcon,
    size: Pixels,
    color: Hsla,
) -> KubaiIconElement {
    KubaiIconElement {
        icons,
        slot,
        icon,
        size,
        color,
        background: None,
        stroke_width: DEFAULT_STROKE_WIDTH,
        variant: KubaiLineVariant::Outline,
    }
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
        let scale_factor = window.scale_factor();
        let device_px = (f32::from(bounds.size.width) * scale_factor)
            .ceil()
            .clamp(1.0, 1024.0) as u16;
        let bg = self.background.unwrap_or_else(|| cx.theme().sidebar);
        let palette = LinePalette::derived(self.color, bg);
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
            let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
        }

        if is_animating {
            window.request_animation_frame();
        } else if schedule_cleanup {
            schedule_deferred_drop_flush(icons_handle.downgrade(), window);
        }
    }
}

#[cfg(test)]
mod tests {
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
                .unwrap_or_else(|| panic!("expected visible element `{id}`"))
                .bounds()
        })
    }

    #[gpui_kit::test]
    fn sidebar_whole_row_hover_animates_converges_and_navigates(cx: &mut TestAppContext) {
        let (view, cx) = open_test_main_view(cx, false);
        let icons = cx.read_entity(&view, |main, _| main.sidebar_icons.clone());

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
            state.is_hovered(SidebarIconSlot::Nav(Page::Settings))
                && state.is_slot_animating(SidebarIconSlot::Nav(Page::Settings))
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
                state.is_slot_animating(SidebarIconSlot::Nav(Page::Settings))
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
        let icons = cx.read_entity(&view, |main, _| main.sidebar_icons.clone());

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
            state.is_slot_animating(SidebarIconSlot::SidebarToggle)
        }));

        let proxies_bounds = bounds_for_id(cx, "nav-Proxies");
        cx.simulate_mouse_move(proxies_bounds.center(), None, Modifiers::default());
        cx.run_until_parked();
        assert!(cx.read_entity(&icons, |state, _| {
            state.is_hovered(SidebarIconSlot::Nav(Page::Proxies))
                && state.is_slot_animating(SidebarIconSlot::Nav(Page::Proxies))
        }));

        cx.simulate_mouse_move(point(px(600.), px(400.)), None, Modifiers::default());
        cx.run_until_parked();
        cx.update(|window, app| {
            icons.update(app, |state, _| state.advance_test_clock_ms(3000.0));
            let _ = window.simulate_next_frame(app);
        });
        cx.run_until_parked();
        assert!(!cx.read_entity(&icons, |state, _| {
            state.is_slot_animating(SidebarIconSlot::Nav(Page::Proxies))
        }));
    }

    #[gpui_kit::test]
    fn inactive_window_converges_looping_hover_and_blocks_background_hover(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = open_test_main_view(cx, false);
        let icons = cx.read_entity(&view, |main, _| main.sidebar_icons.clone());

        let proxies_bounds = bounds_for_id(cx, "nav-Proxies");
        cx.simulate_mouse_move(proxies_bounds.center(), None, Modifiers::default());
        cx.run_until_parked();
        assert!(cx.read_entity(&icons, |state, _| {
            state.is_hovered(SidebarIconSlot::Nav(Page::Proxies))
                && state.is_slot_animating(SidebarIconSlot::Nav(Page::Proxies))
        }));

        // Deactivate window while cursor stays parked on the looping Proxies row.
        cx.deactivate_window();
        cx.run_until_parked();
        assert!(
            !cx.read_entity(&icons, |state, _| {
                state.is_hovered(SidebarIconSlot::Nav(Page::Proxies))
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
            state.is_slot_animating(SidebarIconSlot::Nav(Page::Proxies))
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
            state.is_hovered(SidebarIconSlot::Nav(Page::Connections))
                || state.is_slot_animating(SidebarIconSlot::Nav(Page::Connections))
        }));
        assert_eq!(cx.update(|window, app| window.simulate_next_frame(app)), 0);

        // Reactivating the window restores normal hover interaction.
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        let settings_bounds = bounds_for_id(cx, "nav-Settings");
        cx.simulate_mouse_move(settings_bounds.center(), None, Modifiers::default());
        cx.run_until_parked();
        assert!(cx.read_entity(&icons, |state, _| {
            state.is_hovered(SidebarIconSlot::Nav(Page::Settings))
                && state.is_slot_animating(SidebarIconSlot::Nav(Page::Settings))
        }));
    }

    #[gpui_kit::test]
    fn sidebar_toggle_icon_switch_resets_playback_origin_and_preserves_hover(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = open_test_main_view(cx, false);
        let icons = cx.read_entity(&view, |main, _| main.sidebar_icons.clone());

        let toggle_bounds = bounds_for_id(cx, "sidebar-toggle");
        cx.simulate_mouse_move(toggle_bounds.center(), None, Modifiers::default());
        cx.run_until_parked();
        assert!(cx.read_entity(&icons, |state, _| {
            state.is_hovered(SidebarIconSlot::SidebarToggle)
                && state.is_slot_animating(SidebarIconSlot::SidebarToggle)
        }));

        // Advance 250ms into PanelLeftClose hover motion, then click to switch to PanelLeftOpen.
        cx.update(|window, app| {
            icons.update(app, |state, _| state.advance_test_clock_ms(250.0));
            let _ = window.simulate_next_frame(app);
        });
        cx.run_until_parked();
        let before_click = cx
            .read_entity(&icons, |state, _| {
                state.slot_elapsed_ms(SidebarIconSlot::SidebarToggle)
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
                state.is_hovered(SidebarIconSlot::SidebarToggle),
                state.slot_elapsed_ms(SidebarIconSlot::SidebarToggle),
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
        let icons = cx.read_entity(&view, |main, _| main.sidebar_icons.clone());

        let initial_images = cx.read_entity(&icons, |state, _| state.cached_images());
        let mut seen_images: HashSet<gpui_kit::ImageId> =
            initial_images.iter().map(|img| img.id).collect();
        let mut early_animated_images: Vec<Arc<RenderImage>> = Vec::new();

        // Drive > 96 distinct quantized frames across multiple icons to trigger real LRU eviction.
        for (selector, step_count) in [
            ("nav-Settings", 35usize),
            ("nav-Rules", 35usize),
            ("nav-Proxies", 40usize),
            ("nav-Connections", 40usize),
            ("nav-Logs", 35usize),
            ("nav-Profiles", 35usize),
            ("nav-Home", 35usize),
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
}
