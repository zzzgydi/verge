// [INPUT]: 依赖 gpui-kit（Div、Stateful、Styled、ParentElement、FluentBuilder、ClickEvent）、components::button::OnClick、foundation::{icons::Icon, palette, theme::ink, tokens::{style, icon, radius, role::state::DISABLED, space}}、primitives::{dsl::*, surface::Look} 与父模块 SettingsTone / non_empty / subtle_press_look / apply_focus_ring。
// [OUTPUT]: 提供无边框色阶功能卡与行原语：SettingsCard、SettingsRow 与 SettingsDivider。
// [POS]: components/settings 的功能卡与设置行切片（对齐 Figma 3034:1354 与 3122:441），承载开关卡、导航卡、复合卡行与发丝线，由 settings/mod.rs 转出。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::button::OnClick;
use crate::foundation::{
    icons::Icon,
    palette as c,
    theme::ink,
    tokens::{icon as I, radius, role::state::DISABLED, space},
    };
use crate::primitives::{dsl::*, surface::Look};

use super::{SettingsTone, apply_focus_ring, non_empty, subtle_press_look};

fn chevron_icon(cx: &App) -> impl IntoElement {
    Icon::ChevronRight.el(I::MD, ink(c::FAINT_FOREGROUND, cx))
}

fn show_chevron(explicit: Option<bool>, has_click: bool, has_control: bool) -> bool {
    explicit.unwrap_or(has_click && !has_control)
}

enum CardIcon {
    Glyph(Icon),
    Custom(AnyElement),
}

/// 编辑式无边框色阶功能卡（c::MUTED + radius::SURFACE）：支持开关卡、整卡导航卡、底角操作卡与多行复合卡
#[derive(IntoElement)]
pub struct SettingsCard {
    id: ElementId,
    base: Stateful<Div>,
    icon: Option<CardIcon>,
    title: Option<SharedString>,
    description: Option<SharedString>,
    control: Option<AnyElement>,
    footer: Option<AnyElement>,
    tone: SettingsTone,
    interactive: bool,
    chevron: Option<bool>,
    disabled: bool,
    on_click: Option<OnClick>,
    children: Vec<AnyElement>,
}

impl SettingsCard {
    pub fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            base: col_full().id(id.clone()),
            id,
            icon: None,
            title: None,
            description: None,
            control: None,
            footer: None,
            tone: SettingsTone::Muted,
            interactive: false,
            chevron: None,
            disabled: false,
            on_click: None,
            children: Vec::new(),
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self { self.icon = Some(CardIcon::Glyph(icon)); self }
    pub fn icon_element(mut self, el: impl IntoElement) -> Self { self.icon = Some(CardIcon::Custom(el.into_any_element())); self }
    pub fn title(mut self, title: impl Into<SharedString>) -> Self { self.title = Some(title.into()); self }
    pub fn description(mut self, desc: impl Into<SharedString>) -> Self { self.description = Some(desc.into()); self }
    pub fn control(mut self, el: impl IntoElement) -> Self { self.control = Some(el.into_any_element()); self }
    pub fn footer(mut self, el: impl IntoElement) -> Self { self.footer = Some(el.into_any_element()); self }
    pub fn tone(mut self, tone: SettingsTone) -> Self { self.tone = tone; self }
    pub fn interactive(mut self, on: bool) -> Self { self.interactive = on; self }
    pub fn chevron(mut self, on: bool) -> Self { self.chevron = Some(on); self }
    pub fn disabled(mut self, d: bool) -> Self { self.disabled = d; self }
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl Styled for SettingsCard {
    fn style(&mut self) -> &mut StyleRefinement { self.base.style() }
}

impl ParentElement for SettingsCard {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) { self.children.extend(elements); }
}

impl RenderOnce for SettingsCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let fg = ink(c::FOREGROUND, cx);
        let chevron = show_chevron(self.chevron, self.on_click.is_some(), self.control.is_some());
        let has_top = self.icon.is_some() || self.control.is_some() || chevron;
        let clickable = self.on_click.is_some() || self.interactive;

        let top_bar = has_top.then(|| {
            let icon_slot = match self.icon {
                Some(CardIcon::Glyph(glyph)) => center_sq(space::_28).child(glyph.el(I::_2XL, fg)),
                Some(CardIcon::Custom(el)) => center_sq(space::_28).child(el),
                None => div(),
            };
            let right_slot = (self.control.is_some() || chevron).then(|| {
                hstack(space::_8)
                    .fixed_box()
                    .children(self.control)
                    .when(chevron, |d| d.child(chevron_icon(cx)))
            });
            hstack(space::_16)
                .min_h_n(space::_32)
                .justify_between()
                .child(icon_slot)
                .children(right_slot)
        });

        let title = non_empty(self.title);
        let desc = non_empty(self.description);
        let text_block = (title.is_some() || desc.is_some()).then(|| {
            vstack(space::_6)
                .when(has_top, |d| d.pt_n(space::_4))
                .when_some(title, |d, t| d.child(label(t, style::TITLE, cx)))
                .when_some(desc, |d, t| d.child(muted_label(t, style::BODY, cx)))
        });

        let footer = self
            .footer
            .map(|f| wrap_row(space::_8).justify_end().pt_n(space::_4).child(f));

        let mut look = Look::new().fill(self.tone.fill(cx));
        if clickable && !self.disabled {
            look = look
                .hover(ink(c::ACCENT, cx))
                .press(ink(c::ACCENT_PRESSED, cx));
        }

        let mut el = self
            .base
            .gap_n(space::_12)
            .p_n(space::_20)
            .text_color(fg)
            .children(top_bar)
            .children(text_block)
            .children(self.children)
            .children(footer);

        if self.disabled {
            el = el.opacity(DISABLED).cursor_not_allowed();
        } else if clickable {
            el = el.cursor_pointer();
            if let Some(f) = self.on_click {
                el = el.on_click(move |e, w, cx| f(e, w, cx));
                el = apply_focus_ring(el, self.id, &mut look, window, cx);
            }
        }

        el.squircle_look(radius::SURFACE, look)
    }
}

/// 设置卡内的通栏或缩进发丝分割线（web SettingsDivider 同形）
pub struct SettingsDivider;

impl SettingsDivider {
    /// 通栏 1px 极淡发丝线（hairline-subtle）
    pub fn new(cx: &App) -> Div { hrule_subtle(cx).fixed_box() }

    /// 左右缩进 20px 的极淡发丝线（hairline-subtle，用于卡片内行间分隔）
    pub fn inset(cx: &App) -> Div { hrule_subtle_inset(space::_20, cx).fixed_box() }
}

/// 复合卡内或开放画布设置行（web SettingsRow 同形）：左图标、标题说明，右现值、控件与导航箭头
#[derive(IntoElement)]
pub struct SettingsRow {
    id: ElementId,
    icon: Option<Icon>,
    title: SharedString,
    description: Option<SharedString>,
    value: Option<SharedString>,
    control: Option<AnyElement>,
    destructive: bool,
    minor: bool,
    align_start: bool,
    chevron: Option<bool>,
    disabled: bool,
    on_click: Option<OnClick>,
}

impl SettingsRow {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            icon: None,
            title: title.into(),
            description: None,
            value: None,
            control: None,
            destructive: false,
            minor: false,
            align_start: false,
            chevron: None,
            disabled: false,
            on_click: None,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self { self.icon = Some(icon); self }
    pub fn description(mut self, desc: impl Into<SharedString>) -> Self { self.description = Some(desc.into()); self }
    pub fn value(mut self, value: impl Into<SharedString>) -> Self { self.value = Some(value.into()); self }
    pub fn control(mut self, el: impl IntoElement) -> Self { self.control = Some(el.into_any_element()); self }
    pub fn destructive(mut self, on: bool) -> Self { self.destructive = on; self }
    pub fn minor(mut self, on: bool) -> Self { self.minor = on; self }
    pub fn align_start(mut self, on: bool) -> Self { self.align_start = on; self }
    pub fn chevron(mut self, on: bool) -> Self { self.chevron = Some(on); self }
    pub fn disabled(mut self, d: bool) -> Self { self.disabled = d; self }
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for SettingsRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let chevron = show_chevron(self.chevron, self.on_click.is_some(), self.control.is_some());
        let clickable = self.on_click.is_some();
        let title_tone = if self.destructive {
            c::DESTRUCTIVE
        } else if self.minor {
            c::MUTED_FOREGROUND
        } else {
            c::FOREGROUND
        };
        let title_style = if self.minor && !self.destructive {
            style::BASE
        } else {
            style::BASE_MEDIUM
        };
        let icon_color = ink(if self.destructive { c::DESTRUCTIVE } else { c::FOREGROUND }, cx);

        let item = div()
            .id(self.id)
            .flex()
            .min_h_n(space::_48)
            .gap_n(space::_16)
            .py_n(space::_8)
            .map(|d| if self.align_start { d.items_start() } else { d.items_center() })
            .when(clickable, |d| d.mx_n(-space::_12).px_n(space::_12))
            .when_some(self.icon, |d, glyph| {
                d.child(
                    center_sq(space::_20)
                        .when(self.align_start, |i| i.mt_n(space::_2))
                        .child(glyph.el(I::XL, icon_color)),
                )
            })
            .child(
                grow_col_gap(space::_4)
                    .child(tone_label(self.title, title_style, title_tone, cx))
                    .when_some(non_empty(self.description), |d, desc| {
                        d.child(muted_label(desc, style::NOTE, cx))
                    }),
            )
            .when_some(non_empty(self.value), |d, v| {
                d.child(muted_label(v, style::BASE.tabular(), cx).fixed_box().truncate())
            })
            .when_some(self.control, |d, ctrl| d.child(hstack(space::_8).fixed_box().child(ctrl)))
            .when(chevron, |d| d.child(chevron_icon(cx)));

        if self.disabled {
            item.opacity(DISABLED).cursor_not_allowed().into_any_element()
        } else if let Some(f) = self.on_click {
            item.cursor_pointer()
                .on_click(move |e, w, cx| f(e, w, cx))
                .squircle_look(radius::XL, subtle_press_look(cx))
                .into_any_element()
        } else {
            item.into_any_element()
        }
    }
}
