//! Value-like visual components aligned with Cell Desktop primitives (`cell_ui`).
use crate::appearance::metrics;
use crate::cell_bridge;
use cell_ui::palette as c;
use cell_ui::theme::ink;
use cell_ui::tokens::space;
use cell_ui::{Badge, BadgeVariant, SegmentItem, Segmented, TwExt as _, style};
use gpui_kit::component::{ActiveTheme as _, InteractiveElementExt as _, h_flex};
use gpui_kit::{prelude::FluentBuilder as _, *};

/// Keep the switch at its confirmed value until macOS has applied the change.
pub(super) fn proxy_switch_progress(cx: &App) -> Div {
    div()
        .debug_selector(|| "system-proxy-progress".into())
        .size(px(14.))
        .flex_shrink_0()
        .child(cell_ui::motion::spinner(
            "system-proxy-progress-spin",
            14.,
            ink(c::PRIMARY, cx),
        ))
}

struct WindowDragState {
    should_move: bool,
}

impl Render for WindowDragState {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

pub fn window_drag_region(
    id: impl Into<ElementId>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id = id.into();
    let state = window.use_keyed_state(id.clone(), cx, |_, _| WindowDragState {
        should_move: false,
    });
    div()
        .id(id)
        .window_control_area(WindowControlArea::Drag)
        .when(cfg!(target_os = "macos"), |this| {
            this.on_double_click(|_, window, _| window.titlebar_double_click())
        })
        .when(cfg!(target_os = "linux"), |this| {
            this.on_double_click(|_, window, _| window.zoom_window())
        })
        .on_mouse_down_out(window.listener_for(&state, |state, _, _, _| {
            state.should_move = false;
        }))
        .on_mouse_down(
            MouseButton::Left,
            window.listener_for(&state, |state, _event: &MouseDownEvent, _window, _cx| {
                #[cfg(target_os = "macos")]
                if _event.click_count == 2 || crate::gui::start_window_drag(_window, _cx) {
                    state.should_move = false;
                    return;
                }
                state.should_move = true;
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            window.listener_for(&state, |state, _, _, _| {
                state.should_move = false;
            }),
        )
        .on_mouse_move(window.listener_for(&state, |state, _, window, _| {
            if state.should_move {
                state.should_move = false;
                window.start_window_move();
            }
        }))
}

/// Zero-paint marker retained for layout selector compatibility now that `content-pane`
/// uses GPU squircle clipping via `cell_ui::Surface` (`Rounding::squircle` + `Look::clip`).
pub fn content_pane_corner_mask(_mask_color: Hsla, _outer_radius: Pixels) -> impl IntoElement {
    div()
        .debug_selector(|| "content-pane-corner-mask".into())
        .absolute()
        .inset_0()
}

pub fn full_bleed_topbar(debug_id: &'static str, hairline: Hsla) -> Div {
    h_flex()
        .relative()
        .debug_selector(move || debug_id.into())
        .w_full()
        .h(px(metrics::FULL_BLEED_HEADER_HEIGHT))
        .flex_shrink_0()
        .items_center()
        .px(px(metrics::FULL_BLEED_HEADER_PX))
        .border_b_1()
        .border_color(hairline)
}

/// Frosted sticky variant of `full_bleed_topbar` wearing `cell_bridge::top_frost`
/// so content scrolling beneath melts smoothly under the header without harsh cuts.
#[allow(dead_code)]
pub fn full_bleed_topbar_frosted(
    debug_id: &'static str,
    tone: Hsla,
    scrolled: f32,
    hairline: Hsla,
    cx: &App,
) -> Div {
    let active = scrolled > 0.5;
    h_flex()
        .relative()
        .debug_selector(move || debug_id.into())
        .w_full()
        .h(px(metrics::FULL_BLEED_HEADER_HEIGHT))
        .flex_shrink_0()
        .items_center()
        .px(px(metrics::FULL_BLEED_HEADER_PX))
        .bg(if active { tone.opacity(0.92) } else { tone })
        .border_b_1()
        .border_color(if active { hairline } else { hairline.opacity(0.6) })
        .child(cell_bridge::top_frost(tone, scrolled, cx))
}

fn badge_variant_for_status_color(color: Hsla, cx: &App) -> BadgeVariant {
    let theme = cx.theme();
    if color == theme.success || color == ink(c::SUCCESS, cx) {
        BadgeVariant::Success
    } else if color == theme.warning || color == ink(c::WARNING, cx) {
        BadgeVariant::Warning
    } else if color == theme.danger
        || color == ink(c::DESTRUCTIVE, cx)
        || color == ink(c::DESTRUCTIVE_TEXT, cx)
    {
        BadgeVariant::Danger
    } else if color == ink(c::INFO, cx) || color == theme.chart_2 {
        BadgeVariant::Info
    } else if color == theme.primary || color == ink(c::PRIMARY, cx) {
        BadgeVariant::Tinted
    } else {
        BadgeVariant::Secondary
    }
}

/// Cell-styled semantic status badge with crisp 6px leading dot (`Div` wrapper preserves caller chains).
pub fn status_pill(color: Hsla, label: impl Into<SharedString>, cx: &App) -> Div {
    let variant = badge_variant_for_status_color(color, cx);
    div()
        .flex_shrink_0()
        .child(status_badge(variant, label))
}

/// Direct constructor for Cell quiet status `Badge` with 6px semantic indicator dot.
pub fn status_badge(variant: BadgeVariant, label: impl Into<SharedString>) -> Badge {
    Badge::new(label).variant(variant).dot(true)
}

/// Direct constructor for canonical Cell `Badge` components.
#[allow(dead_code)]
pub fn cell_badge(label: impl Into<SharedString>, variant: BadgeVariant) -> Badge {
    Badge::new(label).variant(variant)
}

/// Single-line title with optional trailing actions. No reserved subtitle space.
#[derive(IntoElement)]
pub struct PageHeader {
    title: SharedString,
    title_suffix: Option<AnyElement>,
    actions: Vec<AnyElement>,
}

impl PageHeader {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            title_suffix: None,
            actions: Vec::new(),
        }
    }

    pub fn title_suffix(mut self, suffix: impl IntoElement) -> Self {
        self.title_suffix = Some(suffix.into_any_element());
        self
    }
}

impl ParentElement for PageHeader {
    fn extend(&mut self, children: impl IntoIterator<Item = AnyElement>) {
        self.actions.extend(children);
    }
}

impl RenderOnce for PageHeader {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let has_actions = !self.actions.is_empty();
        h_flex()
            .debug_selector(|| "page-header".into())
            .w_full()
            .h(px(metrics::CONTROL))
            .flex_shrink_0()
            .gap(px(space::_12))
            .items_center()
            .child(
                h_flex()
                    .min_w_0()
                    .items_center()
                    .gap(px(space::_10))
                    .child(
                        cell_bridge::fade_text(
                            self.title,
                            style::PROSE.in_line(metrics::CONTROL),
                            false,
                            ink(c::FOREGROUND, cx),
                            cx,
                        )
                        .flex_shrink_1()
                        .pr(px(space::_4)),
                    )
                    .when_some(self.title_suffix, |row, suffix| row.child(suffix)),
            )
            .child(
                window_drag_region("page-header-drag", window, cx)
                    .debug_selector(|| "page-header-drag".into())
                    .flex_1()
                    .h_full()
                    .min_w(px(space::_8)),
            )
            .when(has_actions, |row| {
                row.child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(space::_8))
                        .children(self.actions),
                )
            })
    }
}

pub fn mode_selector(
    view: &crate::view::MainView,
    cx: &mut Context<crate::view::MainView>,
) -> impl IntoElement {
    mode_selector_sized(view, false, cx)
}

pub fn mode_selector_full_width(
    view: &crate::view::MainView,
    cx: &mut Context<crate::view::MainView>,
) -> impl IntoElement {
    mode_selector_sized(view, true, cx)
}

fn mode_key(mode: crate::domain::RunMode) -> &'static str {
    match mode {
        crate::domain::RunMode::Rule => "rule",
        crate::domain::RunMode::Global => "global",
        crate::domain::RunMode::Direct => "direct",
    }
}

fn mode_selector_sized(
    view: &crate::view::MainView,
    full_width: bool,
    cx: &mut Context<crate::view::MainView>,
) -> impl IntoElement {
    use crate::{domain::RunMode, ui::UiAction};
    const MODES: [RunMode; 3] = [RunMode::Rule, RunMode::Global, RunMode::Direct];
    let lang = view.lang();
    let disabled = view.state.mode.is_none() || view.is_pending(&["mode"]);
    let current = view.state.mode.map_or("", mode_key);
    let items: Vec<SegmentItem> = MODES
        .into_iter()
        .map(|mode| SegmentItem::new(mode_key(mode), super::home::mode_label(lang, mode)))
        .collect();
    let entity = cx.entity();
    let seg_id = if full_width {
        "mode-group-full-segmented"
    } else {
        "mode-group-segmented"
    };
    let segmented = Segmented::new(seg_id, items, current)
        .glass(true)
        .full_width()
        .disabled(disabled)
        .on_change(move |value, _, cx| {
            let next = match value.as_ref() {
                "global" => RunMode::Global,
                "direct" => RunMode::Direct,
                _ => RunMode::Rule,
            };
            entity.update(cx, |this, cx| {
                this.dispatch(UiAction::SetMode(next), cx);
            });
        });

    div()
        .id("mode-group")
        .debug_selector(|| "mode-group".into())
        .relative()
        .when(full_width, |el| el.w_full())
        .when(!full_width, |el| el.flex_shrink_0().w(px(204.)))
        .child(segmented)
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_row()
                .children(MODES.map(|mode| {
                    div()
                        .flex_1()
                        .h_full()
                        .debug_selector(move || format!("mode-{mode:?}"))
                })),
        )
}
