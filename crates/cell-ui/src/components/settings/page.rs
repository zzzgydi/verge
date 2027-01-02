// [INPUT]: 依赖 gpui-kit（Div、Styled、ParentElement、FluentBuilder、RenderOnce、SharedString、AnyElement）、foundation::{palette, theme::ink, tokens::{style, modal_width, radius, space}}、primitives::{dsl::*, surface::Look} 与父模块 non_empty / actions_slot。
// [OUTPUT]: 提供编辑式设置页骨架与色阶底原语：SettingsTone、SettingsPage、SettingsPageHeader 与 SettingsSection。
// [POS]: components/settings 的页面骨架与分节切片，对应 web ui/settings.tsx 的页首与节容器（页首标题 style::PAGE），由 settings/mod.rs 转出。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::foundation::{
    palette as c,
    theme::ink,
    tokens::{modal_width, radius, space},
};
use crate::primitives::{dsl::*, surface::Look};

use super::{actions_slot, non_empty};

/// 设置卡与指标卡的色阶底
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsTone {
    /// 柔和色阶底（c::MUTED，缺省）
    #[default]
    Muted,
    /// 卡面实底（c::CARD）
    Card,
}

impl SettingsTone {
    pub(super) fn fill(self, cx: &App) -> Hsla {
        ink(match self { Self::Muted => c::MUTED, Self::Card => c::CARD }, cx)
    }

    pub(super) fn track_fill(self, cx: &App) -> Hsla {
        ink(match self { Self::Muted => c::CARD, Self::Card => c::MUTED }, cx)
    }
}

/// 单列居中设置页骨架：max-w 720px、gap 24px、pb 40px（web SettingsPage 同形）
#[derive(IntoElement)]
pub struct SettingsPage {
    base: Div,
}

impl SettingsPage {
    pub fn new() -> Self {
        Self {
            base: vstack_full(space::_24)
                .mx_auto()
                .max_w_n(modal_width::_6XL)
                .pb_n(space::_40),
        }
    }
}

impl Default for SettingsPage {
    fn default() -> Self { Self::new() }
}

impl Styled for SettingsPage {
    fn style(&mut self) -> &mut StyleRefinement { self.base.style() }
}

impl ParentElement for SettingsPage {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) { self.base.extend(elements); }
}

impl RenderOnce for SettingsPage {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement { self.base }
}

enum BadgeContent {
    Text(SharedString),
    Custom(AnyElement),
}

/// 编辑式设置页大标题页首：严格 30px 细体（weight::REGULAR）+ 可选徽标、说明、元信息、左导钮与右操作区
#[derive(IntoElement)]
pub struct SettingsPageHeader {
    title: SharedString,
    description: Option<SharedString>,
    badge: Option<BadgeContent>,
    meta: Option<SharedString>,
    leading: Option<AnyElement>,
    actions: Vec<AnyElement>,
}

impl SettingsPageHeader {
    /// 以页首标题造一只大标题页首（字重恒定 weight::REGULAR）
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            description: None,
            badge: None,
            meta: None,
            leading: None,
            actions: Vec::new(),
        }
    }

    pub fn description(mut self, desc: impl Into<SharedString>) -> Self { self.description = Some(desc.into()); self }
    pub fn badge(mut self, text: impl Into<SharedString>) -> Self { self.badge = Some(BadgeContent::Text(text.into())); self }
    pub fn badge_element(mut self, el: impl IntoElement) -> Self { self.badge = Some(BadgeContent::Custom(el.into_any_element())); self }
    pub fn meta(mut self, meta: impl Into<SharedString>) -> Self { self.meta = Some(meta.into()); self }
    pub fn leading(mut self, el: impl IntoElement) -> Self { self.leading = Some(el.into_any_element()); self }
    pub fn action(mut self, el: impl IntoElement) -> Self { self.actions.push(el.into_any_element()); self }
    pub fn actions(self, el: impl IntoElement) -> Self { self.action(el) }
}

impl RenderOnce for SettingsPageHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let badge_el = self.badge.map(|b| match b {
            BadgeContent::Text(text) => row()
                .fixed_box()
                .pxy(space::_8, space::_4)
                .type_style(style::CAPTION_MEDIUM)
                .muted_fg(cx)
                .child(text)
                .squircle_look(radius::SM, Look::new().fill(ink(c::MUTED, cx)))
                .into_any_element(),
            BadgeContent::Custom(el) => el,
        });

        let title_row = hstack(space::_12)
            .justify_between()
            .child(
                wrap_row(space::_12)
                    .min_w_0()
                    .when_some(self.leading, |d, l| d.child(row().fixed_box().child(l)))
                    .child(label(self.title, style::PAGE, cx))
                    .when_some(badge_el, |d, b| d.child(row().fixed_box().child(b))),
            )
            .children(actions_slot(self.actions));

        vstack_full(space::_8)
            .pb_n(space::_4)
            .child(title_row)
            .when_some(non_empty(self.description), |d, desc| {
                d.child(muted_label(desc, style::BODY, cx))
            })
            .when_some(non_empty(self.meta), |d, meta| {
                d.child(faint_label(meta, style::NOTE, cx).pt_n(space::_4))
            })
    }
}

/// 设置页内容节（web SettingsSection 同形）
#[derive(IntoElement, Default)]
pub struct SettingsSection {
    title: Option<SharedString>,
    description: Option<SharedString>,
    actions: Vec<AnyElement>,
    footer: Option<SharedString>,
    children: Vec<AnyElement>,
}

impl SettingsSection {
    pub fn new() -> Self { Self::default() }
    pub fn title(mut self, title: impl Into<SharedString>) -> Self { self.title = Some(title.into()); self }
    pub fn description(mut self, desc: impl Into<SharedString>) -> Self { self.description = Some(desc.into()); self }
    pub fn action(mut self, el: impl IntoElement) -> Self { self.actions.push(el.into_any_element()); self }
    pub fn actions(self, el: impl IntoElement) -> Self { self.action(el) }
    pub fn footer(mut self, footer: impl Into<SharedString>) -> Self { self.footer = Some(footer.into()); self }
}

impl ParentElement for SettingsSection {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) { self.children.extend(elements); }
}

impl RenderOnce for SettingsSection {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let title = non_empty(self.title);
        let desc = non_empty(self.description);
        let actions = actions_slot(self.actions);
        let head = (title.is_some() || desc.is_some() || actions.is_some()).then(|| {
            div()
                .flex()
                .items_end()
                .justify_between()
                .gap_n(space::_12)
                .px_n(space::_4)
                .child(
                    grow_col()
                        .when_some(title, |d, t| {
                            d.child(label(t, style::TITLE, cx))
                        })
                        .when_some(desc, |d, t| {
                            d.child(muted_label(t, style::NOTE, cx).mt_n(space::_4))
                        }),
                )
                .children(actions)
        });

        vstack_full(space::_12)
            .children(head)
            .child(vstack_full(space::_12).children(self.children))
            .when_some(non_empty(self.footer), |d, f| {
                d.child(faint_label(f, style::NOTE, cx).px_n(space::_4))
            })
    }
}
