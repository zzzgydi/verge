mod presentation;
mod sections;
#[cfg(test)]
mod tests;
use crate::cell_bridge;
use crate::{
    appearance::{self, metrics},
    i18n::{self, Lang, tr},
    optimization::{Command, Phase, Plan, Report, Severity, Snapshot},
    ui::{Page, UiAction},
    view::MainView,
};
use cell_ui::palette as c;
use cell_ui::prelude::*;
use cell_ui::theme::is_dark;
use cell_ui::tokens::{icon as I, radius, role::line, space};
use cell_ui::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, FooterFrost, FrostEdge, FrostEdgeSize,
    FrostSide, Icon, skin, style,
};
use gpui_kit::component::{
    ActiveTheme as _, FocusTrapElement as _, StyledExt as _, WindowExt as _, h_flex,
    notification::Notification, scroll::ScrollableElement as _, v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use presentation::{
    LocalCheckItem, Next, Verdict, VisualState, format_config_audit_detail, node_samples, nodes,
    partition_local_checks, probe_stats, summarize,
};
#[cfg(not(test))]
use std::time::Instant;

const OVERLAY_ENTER_DURATION_MS: f64 = 220.0;
const OVERLAY_EXIT_DURATION_MS: f64 = 160.0;
const OVERLAY_SLIDE_PX: f32 = 20.0;
const OVERLAY_MARGIN_PX: f32 = 16.0;
const OVERLAY_MAX_WIDTH_PX: f32 = 440.0;
const OVERLAY_RADIUS_PX: f32 = radius::SURFACE;
const OVERLAY_INNER_RADIUS_PX: f32 = OVERLAY_RADIUS_PX - 1.0;
/// Aligns `optimization-topbar`'s bottom hairline flush with `home-topbar`'s bottom hairline
/// by keeping a fixed gap between the content pane and the card on every platform.
const OVERLAY_PANE_GAP_PX: f32 = OVERLAY_MARGIN_PX - metrics::WINDOW_INSET;
const OVERLAY_TOPBAR_HEIGHT_PX: f32 = metrics::FULL_BLEED_HEADER_HEIGHT - OVERLAY_PANE_GAP_PX;
const CARD_SHELL_RADIUS_PX: f32 = radius::CARD;
const CARD_SHELL_INNER_RADIUS_PX: f32 = CARD_SHELL_RADIUS_PX - 1.0;

fn ease_out_quint(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv * inv * inv
}

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

pub struct OverlayState {
    #[cfg(not(test))]
    epoch: Instant,
    focus_handle: FocusHandle,
    previous_focus: Option<FocusHandle>,
    progress: f32,
    from_progress: f32,
    target_open: bool,
    started_at_ms: f64,
    duration_ms: f64,
    animating: bool,
    #[cfg(test)]
    test_time_offset_ms: f64,
    #[cfg(test)]
    frames_requested: usize,
}

impl OverlayState {
    pub fn new(cx: &mut Context<MainView>) -> Self {
        Self {
            #[cfg(not(test))]
            epoch: Instant::now(),
            focus_handle: cx.focus_handle(),
            previous_focus: None,
            progress: 0.0,
            from_progress: 0.0,
            target_open: false,
            started_at_ms: 0.0,
            duration_ms: 0.0,
            animating: false,
            #[cfg(test)]
            test_time_offset_ms: 0.0,
            #[cfg(test)]
            frames_requested: 0,
        }
    }

    fn now_ms(&self) -> f64 {
        #[cfg(test)]
        {
            self.test_time_offset_ms
        }
        #[cfg(not(test))]
        {
            self.epoch.elapsed().as_secs_f64() * 1000.0
        }
    }

    pub fn is_open(&self) -> bool {
        self.target_open
    }

    pub fn is_mounted(&self) -> bool {
        self.target_open || self.progress > 0.001
    }

    pub fn progress(&self) -> f32 {
        self.progress.clamp(0.0, 1.0)
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus_handle
    }

    pub fn set_previous_focus(&mut self, handle: Option<FocusHandle>) {
        self.previous_focus = handle;
    }

    pub fn take_previous_focus(&mut self) -> Option<FocusHandle> {
        self.previous_focus.take()
    }

    pub fn open(&mut self, reduce_motion: bool) -> bool {
        let now_ms = self.now_ms();
        self.sample(now_ms, reduce_motion);
        if reduce_motion {
            let changed =
                !self.target_open || (self.progress - 1.0).abs() > 0.0001 || self.animating;
            self.target_open = true;
            self.progress = 1.0;
            self.from_progress = 1.0;
            self.duration_ms = 0.0;
            self.animating = false;
            return changed;
        }
        if self.target_open {
            return false;
        }
        self.target_open = true;
        self.from_progress = self.progress;
        let remaining = (1.0 - self.progress).clamp(0.0, 1.0) as f64;
        if remaining <= 0.001 {
            self.progress = 1.0;
            self.from_progress = 1.0;
            self.duration_ms = 0.0;
            self.animating = false;
        } else {
            self.duration_ms = (OVERLAY_ENTER_DURATION_MS * remaining).max(16.0);
            self.started_at_ms = now_ms;
            self.animating = true;
        }
        true
    }

    pub fn close(&mut self, reduce_motion: bool) -> bool {
        let now_ms = self.now_ms();
        self.sample(now_ms, reduce_motion);
        if reduce_motion {
            let changed = self.target_open || self.progress > 0.0001 || self.animating;
            self.target_open = false;
            self.progress = 0.0;
            self.from_progress = 0.0;
            self.duration_ms = 0.0;
            self.animating = false;
            return changed;
        }
        if !self.target_open {
            return false;
        }
        self.target_open = false;
        self.from_progress = self.progress;
        let remaining = self.progress.clamp(0.0, 1.0) as f64;
        if remaining <= 0.001 {
            self.progress = 0.0;
            self.from_progress = 0.0;
            self.duration_ms = 0.0;
            self.animating = false;
        } else {
            self.duration_ms = (OVERLAY_EXIT_DURATION_MS * remaining).max(16.0);
            self.started_at_ms = now_ms;
            self.animating = true;
        }
        true
    }

    pub fn settle_to_target(&mut self) -> bool {
        let target = if self.target_open { 1.0 } else { 0.0 };
        let changed = self.animating || (self.progress - target).abs() > 0.0001;
        self.progress = target;
        self.from_progress = target;
        self.duration_ms = 0.0;
        self.animating = false;
        changed
    }

    fn sample(&mut self, now_ms: f64, reduce_motion: bool) -> bool {
        if reduce_motion {
            self.settle_to_target();
            return false;
        }
        if !self.animating {
            return false;
        }
        let elapsed = (now_ms - self.started_at_ms).max(0.0);
        let t = if self.duration_ms <= 0.0 {
            1.0
        } else {
            (elapsed / self.duration_ms).clamp(0.0, 1.0) as f32
        };
        let target = if self.target_open { 1.0 } else { 0.0 };
        if t >= 1.0 {
            self.progress = target;
            self.from_progress = target;
            self.animating = false;
            return false;
        }
        let eased = if self.target_open {
            ease_out_quint(t)
        } else {
            ease_out_cubic(t)
        };
        self.progress = self.from_progress + (target - self.from_progress) * eased;
        true
    }

    pub fn begin_frame(&mut self, window: &Window, cx: &App) {
        if !window.is_window_active() || cx.reduce_motion() {
            self.settle_to_target();
            return;
        }
        let now_ms = self.now_ms();
        if self.sample(now_ms, false) {
            #[cfg(test)]
            {
                self.frames_requested += 1;
            }
            window.request_animation_frame();
        }
    }

    #[cfg(test)]
    pub(crate) fn advance_test_clock_ms(&mut self, delta_ms: f64) {
        self.test_time_offset_ms += delta_ms;
    }

    #[cfg(test)]
    pub(crate) fn is_animating(&self) -> bool {
        self.animating
    }

    #[cfg(test)]
    pub(crate) fn frames_requested(&self) -> usize {
        self.frames_requested
    }
}

fn overlay_scrim_color(cx: &App, progress: f32) -> Hsla {
    cx.theme().overlay.opacity(progress.clamp(0.0, 1.0))
}

fn floating_card_shadows(cx: &App, progress: f32) -> Vec<BoxShadow> {
    let alpha = progress.clamp(0.0, 1.0);
    let umbra = ink(c::SCRIM, cx);
    let highlight = ink(c::INVERSE, cx);
    if is_dark(cx) {
        vec![
            BoxShadow {
                color: highlight.opacity(0.10 * alpha),
                offset: point(px(0.), px(1.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
            BoxShadow {
                color: umbra.opacity(0.42 * alpha),
                offset: point(px(0.), px(2.)),
                blur_radius: px(8.),
                spread_radius: px(-1.),
                inset: false,
            },
            BoxShadow {
                color: umbra.opacity(0.62 * alpha),
                offset: point(px(0.), px(24.)),
                blur_radius: px(56.),
                spread_radius: px(-12.),
                inset: false,
            },
        ]
    } else {
        vec![
            BoxShadow {
                color: highlight.opacity(0.75 * alpha),
                offset: point(px(0.), px(1.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
            BoxShadow {
                color: umbra.opacity(0.09 * alpha),
                offset: point(px(0.), px(2.)),
                blur_radius: px(6.),
                spread_radius: px(-1.),
                inset: false,
            },
            BoxShadow {
                color: umbra.opacity(0.18 * alpha),
                offset: point(px(0.), px(22.)),
                blur_radius: px(48.),
                spread_radius: px(-10.),
                inset: false,
            },
        ]
    }
}

pub(crate) fn render_overlay(
    view: &MainView,
    window: &Window,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let progress = view.optimization_overlay.progress();
    let slide_x = (1.0 - progress) * OVERLAY_SLIDE_PX;
    let window_width = f32::from(window.bounds().size.width);
    let card_width = (window_width - OVERLAY_MARGIN_PX * 2.0).clamp(0.0, OVERLAY_MAX_WIDTH_PX);

    // Keep the window controls outside the modal backdrop.
    let (overlay_top, card_top) = if crate::view::uses_desktop_titlebar(window) {
        (metrics::DESKTOP_TITLEBAR_HEIGHT, OVERLAY_PANE_GAP_PX)
    } else {
        (0., OVERLAY_MARGIN_PX)
    };
    div()
        .id("optimization-overlay")
        .debug_selector(|| "optimization-overlay".into())
        .absolute()
        .inset_0()
        .top(px(overlay_top))
        .overflow_hidden()
        .child(
            div()
                .id("optimization-overlay-backdrop")
                .debug_selector(|| "optimization-overlay-backdrop".into())
                .absolute()
                .inset_0()
                .occlude()
                .bg(overlay_scrim_color(cx, progress))
                .when(cfg!(target_os = "linux"), |scrim| {
                    let r = px(cell_ui::tokens::radius::SURFACE);
                    scrim.rounded_bl(r).rounded_br(r)
                })
                .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                .on_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if event.button == MouseButton::Left {
                        this.close_optimization(window, cx);
                    }
                }))
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation()),
        )
        .child(
            v_flex()
                .id("optimization-floating-card")
                .debug_selector(|| "optimization-floating-card".into())
                .absolute()
                .top(px(card_top))
                .bottom(px(OVERLAY_MARGIN_PX))
                .right(px(OVERLAY_MARGIN_PX - slide_x))
                .w(px(card_width))
                .occlude()
                .tab_group()
                .opacity(progress)
                .overflow_hidden()
                .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" && this.optimization_overlay.is_open() {
                        this.close_optimization(window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(view.optimization_panel.clone()),
                )
                .focus_trap(
                    "optimization-floating-card-trap",
                    view.optimization_overlay.focus_handle(),
                )
                .surface(
                    Rounding::squircle(radius::SURFACE),
                    Look::new()
                        .fill(ink(c::CARD, cx))
                        .border(line::HAIRLINE, skin::hairline_strong(cx))
                        .shadows(skin::shadows_at(skin::float(cx), progress))
                        .clip(),
                ),
        )
}

#[derive(Clone, Copy, Default, PartialEq)]
enum SubView {
    #[default]
    Main,
    History,
}

pub struct Panel {
    snapshot: Snapshot,
    lang: Lang,
    disconnected: bool,
    pending: bool,
    pub view: Option<WeakEntity<MainView>>,
    pub optimize: bool,
    selected_group: Option<String>,
    subview: SubView,
    local_passed_open: bool,
    details: bool,
    dismissed_error: Option<String>,
    dismissed_plan: Option<String>,
    selected_history: Option<u64>,
    main_scroll: ScrollHandle,
    history_scroll: ScrollHandle,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            snapshot: Snapshot::default(),
            lang: Lang::En,
            disconnected: false,
            pending: false,
            view: None,
            optimize: false,
            selected_group: None,
            subview: SubView::Main,
            local_passed_open: false,
            details: false,
            dismissed_error: None,
            dismissed_plan: None,
            selected_history: None,
            main_scroll: ScrollHandle::new(),
            history_scroll: ScrollHandle::new(),
        }
    }
}

impl Panel {
    pub fn sync(
        &mut self,
        snapshot: Snapshot,
        lang: Lang,
        disconnected: bool,
        pending: bool,
        cx: &mut Context<Self>,
    ) {
        if self.snapshot == snapshot
            && self.lang == lang
            && self.disconnected == disconnected
            && self.pending == pending
        {
            return;
        }
        if self.snapshot.report.as_ref().map(|r| r.id) != snapshot.report.as_ref().map(|r| r.id) {
            self.details = false;
            self.local_passed_open = false;
            self.selected_group = None;
            self.dismissed_plan = None;
        }
        if self.snapshot.error != snapshot.error {
            self.dismissed_error = None;
        }
        if let Some(report) = &snapshot.report
            && self
                .selected_group
                .as_ref()
                .is_none_or(|name| !report.groups.contains(name))
        {
            self.selected_group = None;
        }
        if !sections::allow_manual_replacement(&summarize(&snapshot)) {
            self.optimize = false;
        }
        self.snapshot = snapshot;
        self.lang = lang;
        self.disconnected = disconnected;
        self.pending = pending;
        cx.notify();
    }

    fn disabled(&self) -> bool {
        self.pending || self.snapshot.busy() || self.disconnected
    }

    fn active_error(&self) -> Option<&str> {
        let error = self.snapshot.error.as_deref()?;
        if self.dismissed_error.as_deref() == Some(error) {
            None
        } else {
            Some(error)
        }
    }

    fn active_plan<'a>(&self, report: &'a Report) -> Option<&'a Plan> {
        let plan = report.plan.as_ref()?;
        if self.dismissed_plan.as_deref() == Some(plan.id.as_str()) {
            None
        } else {
            Some(plan)
        }
    }

    fn send(&mut self, command: Command, cx: &mut Context<Self>) {
        if self.disconnected || self.pending {
            return;
        }
        if !matches!(command, Command::Cancel) && self.snapshot.busy() {
            return;
        }
        if let Some(view) = self.view.clone() {
            self.pending = true;
            // Dispatch after this entity update so MainView can safely sync the panel.
            cx.defer(move |cx| {
                let _ = view.update(cx, |view, cx| {
                    view.dispatch(UiAction::Optimization(command), cx);
                    let pending = view.is_pending(&["optimization_write"]);
                    view.optimization_panel.update(cx, |panel, cx| {
                        panel.pending = pending;
                        panel.disconnected = view.state.connection_notice.is_some();
                        cx.notify();
                    });
                });
            });
            cx.notify();
        }
    }

    fn request_check(&mut self, cx: &mut Context<Self>) {
        self.subview = SubView::Main;
        self.optimize = false;
        self.main_scroll.set_offset(point(px(0.), px(0.)));
        self.send(Command::Check, cx);
    }

    pub(super) fn focus_overlay(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.view.as_ref().and_then(|v| v.upgrade()) {
            let handle = view.read(cx).optimization_overlay.focus_handle().clone();
            handle.focus(window, cx);
        }
    }

    fn set_subview(&mut self, subview: SubView, window: &mut Window, cx: &mut Context<Self>) {
        self.subview = subview;
        self.focus_overlay(window, cx);
        cx.notify();
    }

    fn navigate(&self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.view.clone() {
            window.defer(cx, move |window, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.close_optimization(window, cx);
                    if page == Page::Settings {
                        view.navigate_to_settings_category(
                            crate::pages::settings::SettingsCategory::Network,
                            cx,
                        );
                    } else {
                        view.navigate(page, cx);
                    }
                    view.restore_root_focus(window, cx);
                });
            });
        }
    }

    fn navigate_to_automation_settings(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.view.clone() {
            window.defer(cx, move |window, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.close_optimization(window, cx);
                    view.navigate_to_settings_category(
                        crate::pages::settings::SettingsCategory::Automation,
                        cx,
                    );
                    view.restore_root_focus(window, cx);
                });
            });
        }
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.view.clone() {
            window.defer(cx, move |window, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.close_optimization(window, cx);
                });
            });
        }
    }
}

impl MainView {
    pub(crate) fn open_optimization(
        &mut self,
        optimize: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.home_overlay.dismiss_all();
        clear_optimization_error_notification(window, cx);
        let panel = self.optimization_panel.clone();
        let view = cx.entity().downgrade();
        let lang = self.lang();
        let pending = self.is_pending(&["optimization_write"]);
        panel.update(cx, |panel, cx| {
            panel.view = Some(view);
            panel.optimize = optimize;
            panel.selected_group = None;
            panel.subview = SubView::Main;
            panel.dismissed_plan = None;
            panel.main_scroll.set_offset(point(px(0.), px(0.)));
            panel.sync(
                self.state.optimization.clone(),
                lang,
                self.state.connection_notice.is_some(),
                pending,
                cx,
            );
        });
        self.optimization_overlay.open(cx.reduce_motion());
        if !self
            .optimization_overlay
            .focus_handle()
            .contains_focused(window, cx)
        {
            self.optimization_overlay
                .set_previous_focus(window.focused(cx));
        }
        self.optimization_overlay.focus_handle().focus(window, cx);
        cx.notify();
    }

    pub(crate) fn close_optimization(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.optimization_overlay.close(cx.reduce_motion()) {
            let previous_focus = self.optimization_overlay.take_previous_focus();
            if self
                .optimization_overlay
                .focus_handle()
                .contains_focused(window, cx)
            {
                if let Some(previous) = previous_focus {
                    previous.focus(window, cx);
                } else {
                    self.restore_root_focus(window, cx);
                }
            }
            cx.notify();
        }
    }
}

fn state_color(state: VisualState, cx: &App) -> Hsla {
    match state {
        VisualState::Running => cx.theme().primary,
        VisualState::Healthy => ink(c::SUCCESS, cx),
        VisualState::Attention => ink(c::WARNING, cx),
        VisualState::Fault => ink(c::DESTRUCTIVE, cx),
        VisualState::Ready => ink(c::MUTED_FOREGROUND, cx),
    }
}

fn severity_color(severity: Severity, cx: &App) -> Hsla {
    match severity {
        Severity::Pass => ink(c::SUCCESS, cx),
        Severity::Warning => ink(c::DESTRUCTIVE, cx),
        Severity::Notice => ink(c::WARNING, cx),
        Severity::Unknown => ink(c::MUTED_FOREGROUND, cx),
    }
}

fn hero_surface(state: VisualState, cx: &App) -> Hsla {
    let dark = is_dark(cx);
    let base = ink(c::CARD, cx);
    match state {
        VisualState::Healthy => base.blend(ink_alpha(c::SUCCESS, if dark { 0.11 } else { 0.06 }, cx)),
        VisualState::Attention => {
            base.blend(ink_alpha(c::WARNING, if dark { 0.12 } else { 0.07 }, cx))
        }
        VisualState::Fault => {
            base.blend(ink_alpha(c::DESTRUCTIVE, if dark { 0.12 } else { 0.06 }, cx))
        }
        VisualState::Running => base.blend(ink_alpha(c::PRIMARY, if dark { 0.12 } else { 0.06 }, cx)),
        VisualState::Ready => base,
    }
}

fn hero_border(state: VisualState, cx: &App) -> Hsla {
    let dark = is_dark(cx);
    match state {
        VisualState::Healthy => ink_alpha(c::SUCCESS, if dark { 0.30 } else { 0.24 }, cx),
        VisualState::Attention => ink_alpha(c::WARNING, if dark { 0.32 } else { 0.26 }, cx),
        VisualState::Fault => ink_alpha(c::DESTRUCTIVE, if dark { 0.32 } else { 0.25 }, cx),
        VisualState::Running => ink_alpha(c::PRIMARY, if dark { 0.30 } else { 0.24 }, cx),
        VisualState::Ready => skin::hairline(cx),
    }
}

fn card_shell(cx: &App) -> Div {
    v_flex()
        .w_full()
        .min_w_0()
        .rounded(px(CARD_SHELL_RADIUS_PX))
        .bg_card(cx)
        .hairline_border(cx)
        .overflow_hidden()
}

fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .type_style(style::LABEL.in_line(18.))
        .muted_fg(cx)
        .whitespace_normal()
        .child(text.into())
}

fn time_label(timestamp: u64) -> String {
    if timestamp == 0 {
        return String::new();
    }
    chrono::DateTime::from_timestamp(timestamp as i64, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

fn hero_summary(lang: Lang, snapshot: &Snapshot, verdict: &Verdict, pending_start: bool) -> String {
    if pending_start {
        return tr(lang, "health.starting_detail").to_owned();
    }
    if verdict.state == VisualState::Healthy
        && verdict.title == "health.reachable"
        && let Some(report) = &snapshot.report
        && !report.partial
    {
        let stats = probe_stats(report);
        if stats.passed > 0 && stats.failed == 0 {
            let passed = stats.passed.to_string();
            let min = stats.min_ms.unwrap_or(0).to_string();
            let max = stats.max_ms.unwrap_or(0).to_string();
            return i18n::fmt(
                lang,
                "health.summary_probes_passed",
                &[
                    ("passed", passed.as_str()),
                    ("min", min.as_str()),
                    ("max", max.as_str()),
                ],
            );
        }
    }
    tr(lang, verdict.detail).to_owned()
}

pub(crate) struct OptimizationErrorToast;

pub(crate) fn push_optimization_error_notification(
    lang: Lang,
    err_code: &str,
    window: &mut Window,
    cx: &mut App,
) {
    if window
        .root::<gpui_kit::component::Root>()
        .flatten()
        .is_some()
    {
        window.push_notification(
            Notification::error(message(lang, err_code))
                .id::<OptimizationErrorToast>()
                .autohide(false),
            cx,
        );
    }
}

pub(crate) fn clear_optimization_error_notification(window: &mut Window, cx: &mut App) {
    if window
        .root::<gpui_kit::component::Root>()
        .flatten()
        .is_some()
    {
        window.remove_notification::<OptimizationErrorToast>(cx);
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = v_flex()
            .relative()
            .flex_1()
            .min_h_0()
            .size_full()
            .pb(px(OVERLAY_INNER_RADIUS_PX))
            .child(self.topbar(cx));

        if self.subview != SubView::Main
            && let Some(banner) = self.status_notice_strip(cx)
        {
            root = root.child(
                div()
                    .px_4()
                    .py_2()
                    .hairline_b(cx)
                    .child(banner),
            );
        }

        let body = match self.subview {
            SubView::Main => self.main_view(window, cx),
            SubView::History => self.history(cx),
        };
        let scroll = match self.subview {
            SubView::Main => &self.main_scroll,
            SubView::History => &self.history_scroll,
        };
        let card_tone = ink(c::CARD, cx);
        // The scrollbar layer must stay fixed while the inner view moves.
        root.child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(
                    v_flex()
                        .size_full()
                        .id(match self.subview {
                            SubView::Main => "health-results",
                            SubView::History => "health-history",
                        })
                        .debug_selector(|| "optimization-scroll-viewport".into())
                        .overflow_y_scroll()
                        .track_scroll(scroll)
                        .child(body),
                )
                .child(
                    FrostEdge::new(FrostSide::Top, card_tone).size(FrostEdgeSize::Compact),
                )
                .child(FooterFrost::new(card_tone).size(FrostEdgeSize::Compact))
                .vertical_scrollbar(scroll),
        )
        .when_some(self.floating_error_toast(cx), |el, toast| el.child(toast))
    }
}

impl Panel {
    fn topbar(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let weak = cx.entity().downgrade();
        let bar = h_flex()
            .debug_selector(|| "optimization-topbar".into())
            .w_full()
            .flex_shrink_0()
            .h(px(OVERLAY_TOPBAR_HEIGHT_PX))
            .items_center()
            .justify_between()
            .gap_n(space::_8)
            .px_n(space::_16)
            .rounded_t(px(OVERLAY_INNER_RADIUS_PX))
            .bg_card(cx)
            .hairline_b(cx);

        let close_weak = weak.clone();
        let close_button = self.view.is_some().then(|| {
            div()
                .id("optimization-close-wrap")
                .debug_selector(|| "optimization-close".into())
                .tooltip(tip(tr(lang, "common.close")))
                .child(
                    Button::new("optimization-close")
                        .variant(ButtonVariant::Icon)
                        .icon(Icon::Close)
                        .on_click(move |_, window, cx| {
                            if let Some(panel) = close_weak.upgrade() {
                                panel.update(cx, |this, cx| this.close(window, cx));
                            }
                        }),
                )
        });

        let accent = ink(c::ACCENT, cx);
        let pressed = ink(c::ACCENT_PRESSED, cx);
        let ghost_pill = |id: &'static str, label: SharedString| {
            click_row(id, space::_4)
                .debug_selector(move || id.into())
                .h_n(32.)
                .px_n(space::_10)
                .type_style(style::LABEL)
                .muted_fg(cx)
                .whitespace_nowrap()
                .child(label)
                .capsule_look(Look::new().hover(accent).press(pressed))
        };

        match self.subview {
            SubView::Main => {
                let history_count = self.snapshot.history.len().to_string();
                let history_label = i18n::fmt(
                    lang,
                    "health.history_count",
                    &[("count", history_count.as_str())],
                );
                let left = h_flex().min_w_0().items_center().gap_n(space::_8).child(
                    div()
                        .min_w_0()
                        .truncate()
                        .type_style(style::TITLE)
                        .fg(cx)
                        .child(tr(lang, "health.title")),
                );

                let mut right = h_flex()
                    .gap_n(space::_4)
                    .flex_shrink_0()
                    .items_center()
                    .child(
                        ghost_pill("health-subview-history", history_label.into()).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.set_subview(SubView::History, window, cx);
                            }),
                        ),
                    )
                    .child(
                        ghost_pill("health-open-settings", tr(lang, "health.settings_btn").into())
                            .tooltip(tip(tr(lang, "health.open_settings_tooltip")))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.navigate_to_automation_settings(window, cx);
                            })),
                    );
                if let Some(close_btn) = close_button {
                    right = right
                        .child(
                            div()
                                .w(px(line::HAIRLINE))
                                .h_n(14.)
                                .mx_n(space::_2)
                                .bg(skin::hairline(cx)),
                        )
                        .child(close_btn);
                }
                bar.child(left).child(right)
            }
            SubView::History => {
                let subview_title = tr(lang, "health.tab_history");
                let back_weak = weak;
                let left = h_flex()
                    .min_w_0()
                    .items_center()
                    .gap_n(space::_6)
                    .child(
                        div()
                            .id("health-subview-back-wrap")
                            .debug_selector(|| "health-subview-back".into())
                            .tooltip(tip(tr(lang, "health.back_to_main")))
                            .child(
                                Button::new("health-subview-back")
                                    .variant(ButtonVariant::Icon)
                                    .icon(Icon::ArrowLeft)
                                    .on_click(move |_, window, cx| {
                                        if let Some(panel) = back_weak.upgrade() {
                                            panel.update(cx, |this, cx| {
                                                this.set_subview(SubView::Main, window, cx);
                                            });
                                        }
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .w(px(line::HAIRLINE))
                            .h_n(14.)
                            .bg(skin::hairline(cx)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .type_style(style::BASE_MEDIUM)
                            .fg(cx)
                            .child(subview_title),
                    );
                let has_reports =
                    self.snapshot.report.is_some() || !self.snapshot.history.is_empty();
                let disabled = self.disabled();
                let right = h_flex()
                    .items_center()
                    .gap_n(space::_6)
                    .when(has_reports, |row| {
                        row.child(
                            ghost_pill("health-clear", tr(lang, "health.clear_history").into())
                                .when(disabled, |b| b.opacity(0.45).cursor_not_allowed())
                                .when(!disabled, |b| {
                                    b.on_click(cx.listener(|this, _, _, cx| {
                                        this.send(Command::ClearHistory, cx)
                                    }))
                                }),
                        )
                    })
                    .when_some(close_button, |row, btn| row.child(btn));
                bar.child(left).child(right)
            }
        }
    }

    fn status_notice_strip(&self, cx: &mut Context<Self>) -> Option<Div> {
        let lang = self.lang;
        if !self.disconnected {
            return None;
        }
        Some(
            v_flex().gap_n(space::_6).child(
                div()
                    .px_n(space::_10)
                    .py_n(space::_6)
                    .type_style(style::LABEL)
                    .tone_fg(c::DESTRUCTIVE, cx)
                    .whitespace_normal()
                    .child(tr(lang, "health.disconnected"))
                    .squircle_look(
                        radius::MD,
                        Look::new()
                            .fill(ink_alpha(c::DESTRUCTIVE, 0.08, cx))
                            .border(line::HAIRLINE, ink_alpha(c::DESTRUCTIVE, 0.35, cx)),
                    ),
            ),
        )
    }

    /// Floating bottom error card inside the optimization panel (zero layout shift on Main and History).
    fn floating_error_toast(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let lang = self.lang;
        let error = self.active_error()?;
        let error_owned = error.to_owned();
        let danger = ink(c::DESTRUCTIVE, cx);
        let close_weak = cx.entity().downgrade();
        Some(
            h_flex()
                .debug_selector(|| "health-operation-error".into())
                .block_mouse_except_scroll()
                .absolute()
                .bottom(px(16.))
                .left(px(16.))
                .right(px(16.))
                .items_center()
                .justify_between()
                .gap_n(space::_8)
                .px_n(space::_12)
                .py_n(space::_10)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .type_style(style::LABEL)
                        .whitespace_normal()
                        .text_color(danger)
                        .child(message(lang, error)),
                )
                .child(
                    Button::new("health-dismiss-error")
                        .variant(ButtonVariant::Icon)
                        .icon(Icon::Close)
                        .icon_size(I::SM)
                        .on_click(move |_, window, cx| {
                            if let Some(panel) = close_weak.upgrade() {
                                panel.update(cx, |this, cx| {
                                    this.dismissed_error = Some(error_owned.clone());
                                    this.focus_overlay(window, cx);
                                    cx.notify();
                                });
                            }
                        }),
                )
                .squircle_look(
                    radius::CARD,
                    Look::new()
                        .fill(ink(c::CARD, cx))
                        .border(line::HAIRLINE, ink_alpha(c::DESTRUCTIVE, 0.4, cx))
                        .shadows(skin::float(cx)),
                )
                .into_any_element(),
        )
    }

    fn main_view(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut body = v_flex()
            .w_full()
            .min_w_0()
            .px_4()
            .pt_4()
            .pb(px(3.))
            .gap_3()
            .child(self.hero_band(window, cx));
        let Some(report) = &self.snapshot.report else {
            return body.child(
                card_shell(cx)
                    .px(px(14.))
                    .py_3()
                    .child(note(tr(self.lang, "health.awaiting"), cx)),
            );
        };

        let (alerts, passed) = partition_local_checks(report);
        if !alerts.is_empty() {
            body = body.child(self.alerts_section(&alerts, cx));
        }
        if !report.measurements.is_empty() {
            body = body.child(
                card_shell(cx)
                    .debug_selector(|| "health-node-results".into())
                    .child(self.node_results(report, cx)),
            );
        }
        body.child(self.details_card(report, &passed, cx))
    }

    fn hero_band(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let verdict = summarize(&self.snapshot);
        let pending_start = self.pending && !self.snapshot.busy();
        let busy = self.snapshot.busy() || self.pending;
        let visual_state = if pending_start {
            VisualState::Running
        } else {
            verdict.state
        };
        let summary_text = hero_summary(lang, &self.snapshot, &verdict, pending_start);
        let weak = cx.entity().downgrade();

        let mut hero = v_flex()
            .debug_selector(|| "health-hero-card".into())
            .gap_n(space::_12)
            .p_n(space::_16)
            .rounded(px(radius::CARD))
            .bg(hero_surface(visual_state, cx))
            .border_1()
            .border_color(hero_border(visual_state, cx));

        if let Some(strip) = self.status_notice_strip(cx) {
            hero = hero.child(strip);
        }

        let status_variant = match visual_state {
            VisualState::Running => BadgeVariant::Tinted,
            VisualState::Healthy => BadgeVariant::Success,
            VisualState::Attention => BadgeVariant::Warning,
            VisualState::Fault => BadgeVariant::Danger,
            VisualState::Ready => BadgeVariant::Secondary,
        };
        let status_pill = div()
            .debug_selector(|| "health-status-pill".into())
            .flex_shrink_0()
            .child(
                Badge::new(tr(lang, visual_state.label_key()))
                    .variant(status_variant)
                    .dot(true),
            );

        hero = hero.child(
            v_flex()
                .gap_n(space::_6)
                .min_w_0()
                .child(
                    h_flex()
                        .debug_selector(|| "health-headline-row".into())
                        .items_center()
                        .gap_n(space::_8)
                        .min_w_0()
                        .child(status_pill)
                        .child(
                            div()
                                .debug_selector(|| "health-headline-title".into())
                                .flex_1()
                                .min_w_0()
                                .type_style(style::TITLE)
                                .whitespace_normal()
                                .fg(cx)
                                .child(tr(
                                    lang,
                                    if pending_start {
                                        "health.starting"
                                    } else {
                                        verdict.title
                                    },
                                )),
                        ),
                )
                .child(note(summary_text, cx)),
        );

        if busy {
            if self.snapshot.busy()
                && let Some(report) = &self.snapshot.report
                && self.snapshot.phase != Phase::Verifying
            {
                let local = report
                    .findings
                    .iter()
                    .filter(|f| ["profile", "core", "system_proxy"].contains(&f.code.as_str()))
                    .count()
                    .to_string();
                let probes = report.measurements.len().to_string();
                hero = hero.child(note(
                    i18n::fmt(
                        lang,
                        "health.progress",
                        &[("local", &local), ("probes", &probes)],
                    ),
                    cx,
                ));
            }
            let mut actions = h_flex().gap_n(space::_8).items_center().flex_wrap();
            actions = actions.child(
                h_flex()
                    .gap_n(space::_6)
                    .items_center()
                    .child(cell_ui::motion::spinner(
                        "health-busy-spinner",
                        I::SM,
                        cx.theme().primary,
                    ))
                    .child(note(
                        tr(
                            lang,
                            if self.snapshot.phase == Phase::Verifying {
                                "health.verifying_lock"
                            } else {
                                "health.working"
                            },
                        ),
                        cx,
                    )),
            );
            if self.snapshot.phase != Phase::Verifying {
                let cancel_weak = weak;
                let disabled = self.pending || self.disconnected;
                actions = actions.child(
                    div()
                        .debug_selector(|| "health-cancel".into())
                        .child(
                            Button::new("health-cancel")
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .label(tr(lang, "common.cancel"))
                                .disabled(disabled)
                                .on_click(move |_, _, cx| {
                                    if let Some(panel) = cancel_weak.upgrade() {
                                        panel.update(cx, |this, cx| this.send(Command::Cancel, cx));
                                    }
                                }),
                        ),
                );
            }
            return hero.child(actions);
        }

        if let Some(report) = &self.snapshot.report
            && let Some(plan) = self.active_plan(report)
        {
            return hero.child(self.plan_card(report, plan, cx));
        }

        let show_manual_replacement = sections::allow_manual_replacement(&verdict);
        if let Some(report) = &self.snapshot.report
            && show_manual_replacement
            && (verdict.next == Next::Compare || self.optimize)
        {
            return hero.child(self.inline_compare_bar(report, window, cx));
        }

        let mut actions = h_flex().gap_n(space::_8).items_center().flex_wrap();
        let disabled = self.disabled();
        match verdict.next {
            Next::None => {
                let run_weak = weak.clone();
                actions = actions.child(
                    div()
                        .debug_selector(|| "health-primary".into())
                        .child(
                            Button::new("health-run")
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .label(tr(lang, "health.check_again"))
                                .disabled(disabled)
                                .on_click(move |_, _, cx| {
                                    if let Some(panel) = run_weak.upgrade() {
                                        panel.update(cx, |this, cx| this.request_check(cx));
                                    }
                                }),
                        ),
                );
                if show_manual_replacement
                    && self
                        .snapshot
                        .report
                        .as_ref()
                        .is_some_and(|report| !report.groups.is_empty())
                {
                    let compare_weak = weak;
                    actions = actions.child(
                        div()
                            .debug_selector(|| "health-open-compare".into())
                            .child(
                                Button::new("health-open-compare")
                                    .variant(ButtonVariant::Secondary)
                                    .size(ControlSize::Small)
                                    .label(tr(lang, "health.compare"))
                                    .disabled(disabled)
                                    .on_click(move |_, window, cx| {
                                        if let Some(panel) = compare_weak.upgrade() {
                                            panel.update(cx, |this, cx| {
                                                this.optimize = true;
                                                this.focus_overlay(window, cx);
                                                cx.notify();
                                            });
                                        }
                                    }),
                            ),
                    );
                }
            }
            Next::Check | Next::Review => {
                let label = if self.snapshot.report.is_none() {
                    "health.start_diagnostics"
                } else {
                    "health.check_again"
                };
                let check_weak = weak;
                actions = actions.child(
                    div()
                        .debug_selector(|| "health-primary".into())
                        .child(
                            Button::new("health-primary")
                                .variant(ButtonVariant::Primary)
                                .size(ControlSize::Small)
                                .label(tr(lang, label))
                                .disabled(disabled)
                                .on_click(move |_, _, cx| {
                                    if let Some(panel) = check_weak.upgrade() {
                                        panel.update(cx, |this, cx| this.request_check(cx));
                                    }
                                }),
                        ),
                );
            }
            Next::Probe => {
                let probe_weak = weak.clone();
                let run_weak = weak;
                actions = actions
                    .child(
                        div()
                            .debug_selector(|| "health-primary".into())
                            .child(
                                Button::new("health-primary")
                                    .variant(ButtonVariant::Primary)
                                    .size(ControlSize::Small)
                                    .label(tr(lang, "health.enable_and_probe"))
                                    .disabled(disabled)
                                    .on_click(move |_, _, cx| {
                                        if let Some(panel) = probe_weak.upgrade() {
                                            panel.update(cx, |this, cx| {
                                                this.send(Command::AllowProbesAndCheck, cx);
                                            });
                                        }
                                    }),
                            ),
                    )
                    .child(
                        Button::new("health-run")
                            .variant(ButtonVariant::Secondary)
                            .size(ControlSize::Small)
                            .label(tr(lang, "health.check_again"))
                            .disabled(disabled)
                            .on_click(move |_, _, cx| {
                                if let Some(panel) = run_weak.upgrade() {
                                    panel.update(cx, |this, cx| this.request_check(cx));
                                }
                            }),
                    );
            }
            Next::Profiles | Next::Network | Next::Proxies | Next::Logs => {
                let (label, page) = match verdict.next {
                    Next::Profiles => ("health.open_profiles", Page::Profiles),
                    Next::Network => ("health.open_network", Page::Settings),
                    Next::Proxies => ("health.open_proxies", Page::Proxies),
                    Next::Logs => ("health.open_logs", Page::Logs),
                    _ => unreachable!(),
                };
                let action_text = tr(lang, label);
                let run_weak = weak;
                let nav_fg = ink(c::PRIMARY_FOREGROUND, cx);
                actions = actions
                    .child(
                        click_row("health-primary", space::_6)
                            .debug_selector(|| "health-primary".into())
                            .h_n(36.)
                            .px_n(space::_20)
                            .type_style(style::LABEL)
                            .text_color(nav_fg)
                            .aria_label(action_text)
                            .when(disabled, |b| b.opacity(0.45).cursor_not_allowed())
                            .when(!disabled, |b| {
                                b.on_click(cx.listener(move |this, _, window, cx| {
                                    this.navigate(page, window, cx)
                                }))
                            })
                            .child(
                                div()
                                    .debug_selector(|| "health-primary-label".into())
                                    .min_w_0()
                                    .whitespace_nowrap()
                                    .child(action_text),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "health-primary-icon".into())
                                    .flex()
                                    .items_center()
                                    .flex_shrink_0()
                                    .child(Icon::ChevronRight.el(I::XS, nav_fg)),
                            )
                            .capsule_look(skin::primary_button(cx)),
                    )
                    .child(
                        Button::new("health-run")
                            .variant(ButtonVariant::Secondary)
                            .size(ControlSize::Small)
                            .label(tr(lang, "health.check_again"))
                            .disabled(disabled)
                            .on_click(move |_, _, cx| {
                                if let Some(panel) = run_weak.upgrade() {
                                    panel.update(cx, |this, cx| this.request_check(cx));
                                }
                            }),
                    );
            }
            Next::Compare => {
                let check_weak = weak;
                actions = actions.child(
                    div()
                        .debug_selector(|| "health-primary".into())
                        .child(
                            Button::new("health-primary")
                                .variant(ButtonVariant::Primary)
                                .size(ControlSize::Small)
                                .label(tr(lang, "health.check_again"))
                                .disabled(disabled)
                                .on_click(move |_, _, cx| {
                                    if let Some(panel) = check_weak.upgrade() {
                                        panel.update(cx, |this, cx| this.request_check(cx));
                                    }
                                }),
                        ),
                );
            }
        }
        hero.child(actions)
    }

    fn node_results(&self, report: &Report, cx: &App) -> Div {
        let rows = nodes(report);
        let count = rows.len().to_string();
        let total_rows = rows.len();
        let mut body = v_flex().w_full().min_w_0().child(
            h_flex()
                .px_n(space::_14)
                .py_n(space::_10)
                .justify_between()
                .items_center()
                .gap_n(space::_8)
                .rounded_t(px(CARD_SHELL_INNER_RADIUS_PX))
                .bg_muted(cx)
                .hairline_b(cx)
                .child(
                    div()
                        .type_style(style::LABEL_MEDIUM)
                        .fg(cx)
                        .child(i18n::fmt(
                            self.lang,
                            "health.nodes_count",
                            &[("count", &count)],
                        )),
                )
                .child(
                    div()
                        .type_style(style::CAPTION)
                        .muted_fg(cx)
                        .child(tr(self.lang, "health.latest_probe")),
                ),
        );
        body = body.child(
            h_flex()
                .gap_n(space::_8)
                .px_n(space::_14)
                .py_n(space::_6)
                .items_center()
                .hairline_b(cx)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .type_style(style::CAPTION_MEDIUM)
                        .muted_fg(cx)
                        .child(tr(self.lang, "health.col_node")),
                )
                .child(
                    div()
                        .w_n(74.)
                        .flex_shrink_0()
                        .text_right()
                        .type_style(style::CAPTION_MEDIUM)
                        .muted_fg(cx)
                        .child("Google"),
                )
                .child(
                    div()
                        .w_n(80.)
                        .flex_shrink_0()
                        .text_right()
                        .type_style(style::CAPTION_MEDIUM)
                        .muted_fg(cx)
                        .child("Cloudflare"),
                ),
        );
        for (index, (name, samples)) in rows.into_iter().enumerate() {
            let full_name = name.to_owned();
            let mut row = h_flex()
                .gap_n(space::_8)
                .items_center()
                .px_n(space::_14)
                .py_n(9.)
                .when(index + 1 < total_rows, |r| r.hairline_b(cx))
                .child(
                    div()
                        .id(("health-node-name", index))
                        .flex_1()
                        .min_w_0()
                        .type_style(style::LABEL_MEDIUM)
                        .fg(cx)
                        .truncate()
                        .tooltip(tip(full_name.clone()))
                        .child(name.to_owned()),
                );
            for (target_idx, sample) in samples.into_iter().enumerate() {
                let col_w = if target_idx == 0 { 74. } else { 80. };
                let (label, text_color) = match sample {
                    Some(m) => match m.delay_ms {
                        Some(ms) if ms > 0 => (
                            format!("{ms} ms"),
                            match cell_bridge::delay_badge_variant(ms) {
                                BadgeVariant::Danger => ink(c::DESTRUCTIVE, cx),
                                BadgeVariant::Success => ink(c::SUCCESS, cx),
                                BadgeVariant::Warning => ink(c::WARNING, cx),
                                _ => cx.theme().primary,
                            },
                        ),
                        _ => (
                            tr(self.lang, "health.unreachable").into(),
                            ink(c::DESTRUCTIVE, cx),
                        ),
                    },
                    None => ("—".into(), ink(c::MUTED_FOREGROUND, cx)),
                };
                row = row.child(
                    div()
                        .w_n(col_w)
                        .flex_shrink_0()
                        .text_right()
                        .type_style(style::LABEL_MEDIUM.tabular())
                        .mono()
                        .text_color(text_color)
                        .child(label),
                );
            }
            body = body.child(row);
        }
        body
    }
}
pub(crate) fn message(lang: Lang, code: &str) -> String {
    let key = match code {
        "optimization.already_reverted" => "settings.automation.failover.reverted",
        "optimization.probes_required" => "optimization.probes_required",
        "optimization.no_change" => "optimization.no_change",
        "optimization.no_candidate" => "optimization.no_candidate",
        "optimization.inconclusive" => "optimization.inconclusive",
        "optimization.not_applied" => "optimization.not_applied",
        "optimization.applied" => "optimization.applied",
        "optimization.restored" => "optimization.restored",
        "optimization.expired" => "optimization.expired",
        "optimization.stale" => "optimization.stale",
        "optimization.verifying" => "optimization.verifying",
        "optimization.busy" => "optimization.busy",
        "optimization.group_unavailable" => "optimization.group_unavailable",
        "optimization.storage_failed" => "optimization.storage_failed",
        "optimization.network_unknown" => "optimization.network_unknown",
        "optimization.apply_unknown" => "optimization.apply_unknown",
        "optimization.recovery_failed" => "optimization.recovery_failed",
        _ => "optimization.failed",
    };
    tr(lang, key).into()
}
