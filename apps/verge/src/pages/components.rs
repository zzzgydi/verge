//! Value-like visual components; retained behavior belongs to feature entities.
use crate::appearance::{self, metrics};
use gpui_kit::component::{
    ActiveTheme as _, InteractiveElementExt as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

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
            window.listener_for(&state, |state, _, _, _| {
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

pub fn panel(cx: &App) -> Div {
    v_flex()
        .p(px(metrics::PANEL_INSET))
        .gap(px(metrics::SECTION_GAP))
        .bg(cx.theme().group_box)
        .border_1()
        .border_color(cx.theme().border)
        .rounded(px(metrics::PANEL_RADIUS))
        .shadow(appearance::panel_shadows(cx))
}

pub fn hero_panel(cx: &App) -> Div {
    v_flex()
        .p(px(metrics::PANEL_INSET))
        .gap(px(metrics::SECTION_GAP))
        .bg(appearance::hero_surface(cx))
        .border_1()
        .border_color(cx.theme().border)
        .rounded(px(metrics::PANEL_RADIUS))
        .shadow(appearance::panel_shadows(cx))
}

pub fn status_pill(color: Hsla, label: impl Into<SharedString>, cx: &App) -> Div {
    let dark = cx.theme().is_dark();
    h_flex()
        .flex_shrink_0()
        .gap_1p5()
        .px_2p5()
        .h(px(22.))
        .rounded_full()
        .bg(color.opacity(if dark { 0.14 } else { 0.08 }))
        .border_1()
        .border_color(color.opacity(if dark { 0.32 } else { 0.22 }))
        .text_xs()
        .font_medium()
        .text_color(color)
        .child(
            div()
                .size(px(6.))
                .rounded_full()
                .bg(color)
                .shadow(vec![BoxShadow {
                    color: color.opacity(if dark { 0.55 } else { 0.3 }),
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(4.),
                    spread_radius: px(0.),
                    inset: false,
                }]),
        )
        .child(label.into())
}

pub fn tag_pill(text: impl Into<SharedString>, accented: bool, cx: &App) -> Div {
    let dark = cx.theme().is_dark();
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(5.))
        .text_size(px(11.))
        .line_height(px(16.))
        .font_medium()
        .border_1()
        .when(accented, |this| {
            this.bg(cx.theme().accent)
                .border_color(
                    cx.theme()
                        .list_active_border
                        .opacity(if dark { 0.55 } else { 0.75 }),
                )
                .text_color(cx.theme().accent_foreground)
        })
        .when(!accented, |this| {
            this.bg(cx.theme().muted.opacity(if dark { 0.85 } else { 0.7 }))
                .border_color(cx.theme().border.opacity(0.6))
                .text_color(cx.theme().muted_foreground)
        })
        .child(text.into())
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
            .gap_2()
            .items_center()
            .child(
                h_flex()
                    .min_w_0()
                    .items_center()
                    .gap_2p5()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(metrics::PAGE_TITLE))
                            .line_height(px(metrics::CONTROL))
                            .font_semibold()
                            .child(self.title),
                    )
                    .when_some(self.title_suffix, |row, suffix| row.child(suffix)),
            )
            .child(
                window_drag_region("page-header-drag", window, cx)
                    .debug_selector(|| "page-header-drag".into())
                    .flex_1()
                    .h_full()
                    .min_w(px(8.)),
            )
            .when(has_actions, |row| {
                row.child(h_flex().flex_shrink_0().gap_2().children(self.actions))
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
    use gpui_kit::component::{
        Disableable as _, Selectable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
    };
    const MODES: [RunMode; 3] = [RunMode::Rule, RunMode::Global, RunMode::Direct];
    let disabled = view.state.mode.is_none() || view.is_pending(&["mode"]);
    h_flex()
        .id("mode-group")
        .when(full_width, |group| group.w_full())
        .h(px(metrics::CONTROL))
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(cx.theme().muted)
        .border_1()
        .border_color(cx.theme().border)
        .children(MODES.map(|mode| {
            let active = view.state.mode == Some(mode);
            Button::new(format!("mode-{mode:?}"))
                .debug_selector(move || format!("mode-{mode:?}"))
                .ghost()
                .small()
                .label(super::home::mode_label(view.lang(), mode))
                .when(full_width, |button| button.flex_1().min_w_0())
                .when(!full_width, |button| button.min_w(px(64.)))
                .h_full()
                .rounded(px(6.))
                .border_1()
                .border_color(gpui_kit::transparent_black())
                .disabled(disabled)
                .selected(active)
                .when(active, |button| {
                    button
                        .bg(cx.theme().group_box)
                        .text_color(cx.theme().accent_foreground)
                        .border_color(cx.theme().list_active_border.opacity(0.75))
                        .shadow(appearance::elevated_pill_shadows(cx))
                        .font_medium()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.dispatch(UiAction::SetMode(mode), cx);
                }))
        }))
}
