//! Value-like visual components; retained behavior belongs to feature entities.
use crate::appearance::{self, metrics};
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{prelude::FluentBuilder as _, *};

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

pub fn inset_well(cx: &App) -> Div {
    v_flex()
        .bg(appearance::well_background(cx))
        .border_1()
        .border_color(cx.theme().border.opacity(0.75))
        .rounded(px(8.))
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
    actions: Vec<AnyElement>,
}

impl PageHeader {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            actions: Vec::new(),
        }
    }
}

impl ParentElement for PageHeader {
    fn extend(&mut self, children: impl IntoIterator<Item = AnyElement>) {
        self.actions.extend(children);
    }
}

impl RenderOnce for PageHeader {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        h_flex()
            .debug_selector(|| "page-header".into())
            .w_full()
            .h(px(metrics::CONTROL))
            .flex_shrink_0()
            .gap_4()
            .justify_between()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(metrics::PAGE_TITLE))
                    .line_height(px(metrics::CONTROL))
                    .font_semibold()
                    .child(self.title),
            )
            .child(h_flex().flex_shrink_0().gap_2().children(self.actions))
    }
}

pub fn mode_selector(
    view: &crate::view::MainView,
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
                .min_w(px(64.))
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
