//! Value-like visual components aligned with Cell Desktop primitives (`cell_ui`).
use crate::appearance::metrics;
use cell_ui::palette as c;
use cell_ui::theme::ink;
use cell_ui::tokens::{role::line, role::state::DISABLED, space};
use cell_ui::{Badge, BadgeVariant, Look, TwExt as _, TwSurfaceExt as _, style};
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
        .debug_selector(move || debug_id.into())
        .w_full()
        .h(px(metrics::FULL_BLEED_HEADER_HEIGHT))
        .flex_shrink_0()
        .items_center()
        .px(px(metrics::FULL_BLEED_HEADER_PX))
        .border_b_1()
        .border_color(hairline)
}

/// Cell-styled semantic status pill with leading indicator dot.
pub fn status_pill(color: Hsla, label: impl Into<SharedString>, cx: &App) -> Div {
    let dark = cx.theme().is_dark();
    h_flex()
        .flex_shrink_0()
        .gap(px(space::_6))
        .px(px(space::_8))
        .h(px(22.))
        .rounded_full()
        .bg(color.opacity(if dark { 0.14 } else { 0.08 }))
        .border_1()
        .border_color(color.opacity(if dark { 0.30 } else { 0.22 }))
        .type_style(style::CAPTION_MEDIUM)
        .text_color(color)
        .child(div().size(px(6.)).rounded_full().bg(color).flex_shrink_0())
        .child(label.into())
}

/// Cell Badge-aligned pill tag (`Div` return preserves caller `.debug_selector` / `.bg` chains).
pub fn tag_pill(text: impl Into<SharedString>, accented: bool, cx: &App) -> Div {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::_8))
        .py(px(space::_2))
        .rounded_full()
        .type_style(style::CAPTION_MEDIUM)
        .border_1()
        .when(accented, |this| {
            this.bg(cx.theme().primary)
                .border_color(cx.theme().primary)
                .text_color(cx.theme().primary_foreground)
        })
        .when(!accented, |this| {
            this.bg(ink(c::MUTED, cx))
                .border_color(ink(c::HAIRLINE, cx))
                .text_color(ink(c::MUTED_FOREGROUND, cx))
        })
        .child(text.into())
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
            .gap(px(space::_8))
            .items_center()
            .child(
                h_flex()
                    .min_w_0()
                    .items_center()
                    .gap(px(space::_10))
                    .child(
                        div()
                            .flex_shrink_0()
                            .type_style(style::TITLE.in_line(metrics::CONTROL))
                            .fg(cx)
                            .child(self.title),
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

fn mode_selector_sized(
    view: &crate::view::MainView,
    full_width: bool,
    cx: &mut Context<crate::view::MainView>,
) -> impl IntoElement {
    use crate::{domain::RunMode, ui::UiAction};
    const MODES: [RunMode; 3] = [RunMode::Rule, RunMode::Global, RunMode::Direct];
    let disabled = view.state.mode.is_none() || view.is_pending(&["mode"]);
    let track_look = Look::new()
        .fill(ink(c::MUTED, cx))
        .border(line::HAIRLINE, ink(c::HAIRLINE, cx))
        .clip();
    h_flex()
        .id("mode-group")
        .when(full_width, |group| group.w_full())
        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
        .p(px(space::_2))
        .gap(px(space::_2))
        .when(disabled, |group| group.opacity(DISABLED))
        .children(MODES.map(|mode| {
            let active = view.state.mode == Some(mode);
            let item_look = if active {
                Look::new()
                    .fill(ink(c::SEGMENT_THUMB, cx))
                    .border(line::HAIRLINE, ink(c::HAIRLINE, cx))
            } else if disabled {
                Look::new()
            } else {
                Look::new()
                    .hover(ink(c::HOVER, cx))
                    .press(ink(c::ACCENT_PRESSED, cx))
            };
            let item_fg = if active {
                ink(c::FOREGROUND, cx)
            } else {
                ink(c::MUTED_FOREGROUND, cx)
            };
            div()
                .id(SharedString::from(format!("mode-{mode:?}")))
                .debug_selector(move || format!("mode-{mode:?}"))
                .flex()
                .items_center()
                .justify_center()
                .h_full()
                .px(px(space::_10))
                .when(full_width, |el| el.flex_1().min_w_0())
                .when(!full_width, |el| el.min_w(px(64.)))
                .type_style(if active {
                    style::LABEL_MEDIUM
                } else {
                    style::LABEL
                })
                .whitespace_nowrap()
                .text_color(item_fg)
                .when(!disabled, |el| {
                    el.cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dispatch(UiAction::SetMode(mode), cx);
                        }))
                })
                .when(disabled, |el| el.cursor_not_allowed())
                .child(super::home::mode_label(view.lang(), mode))
                .capsule_look(item_look)
        }))
        .capsule_look(track_look)
}
