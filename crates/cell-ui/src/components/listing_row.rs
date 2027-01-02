// [INPUT]: 依赖 std::rc::Rc，gpui-kit（AnyElement、App、ClickEvent、Div、ElementId、FluentBuilder、IntoElement、ParentElement、RenderOnce、SharedString、InteractiveElement、Styled、Window、div、px），components::badge::{Badge, BadgeVariant}，components::button::OnClick，components::plan_coin::{PlanCoin, PlanCoinSize, PlanCoinTone}，foundation::{icons::Icon, palette, theme::{ink, ink_alpha}, tokens::{style, icon, radius, role::{control, line}, space}}，primitives::{dsl::*, skin::hairline, surface::Look}。
// [OUTPUT]: 提供 ListingHeader、ListingRow 与 ListingCard（上架列表节头、卡内列表行与白底超椭圆分组卡）。
// [POS]: components 层的细胞上架列表条目原语（对齐 web ui/listing-row.tsx 与 iOS CCListingHeader / CCListingRow）。节名摆在白底 ListingCard 上方，标题、认证章与状态签独占整行宽，其下一行是简介与来源，右侧立动作胶囊与 ⋯ 槽位；整行可点，动作与槽位各自挡下鼠标、独立触发；action_quiet 用于已预约等静默完成态；行间发丝线从图标右缘文字起始处内缩。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::{
    badge::{Badge, BadgeVariant},
    button::OnClick,
    plan_coin::{PlanCoin, PlanCoinSize, PlanCoinTone},
};
use crate::foundation::{
    icons::Icon,
    palette as c,
    theme::{ink, ink_alpha},
    tokens::{
        icon as I, radius,
        role::{control as K, line},
        space,
    },
};
use crate::primitives::{
    dsl::*,
    skin::hairline,
    surface::{Look, Rounding, SurfaceExt},
};

/// 行间发丝线左缩：pl-20 + 图标 40 + 间距 12
const ROW_DIVIDER_LEFT: f32 = space::_20 + space::_40 + space::_12;

/// 列表节头：灰色单行节名 + 可选右侧「查看全部 ›」动作
#[derive(IntoElement)]
pub struct ListingHeader {
    title: SharedString,
    action: Option<(ElementId, SharedString, OnClick)>,
}

impl ListingHeader {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            action: None,
        }
    }

    /// 右侧动作文案与回调（如「查看全部」）
    pub fn action(
        mut self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some((id.into(), label.into(), Rc::new(f)));
        self
    }
}

impl RenderOnce for ListingHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let action_el = self.action.map(|(id, text, on_click)| {
            click_row(id, space::_4)
                .fixed_box()
                .child(label(text, style::BASE, cx))
                .child(Icon::ChevronRight.el(I::SM, ink(c::FOREGROUND, cx)))
                .on_click(move |e, w, cx| {
                    cx.stop_propagation();
                    on_click(e, w, cx);
                })
        });
        row_between_gap(space::_8)
            .min_h_n(K::SMALL)
            .px_n(space::_20)
            .child(muted_label(self.title, style::BASE, cx).truncate_line())
            .children(action_el)
    }
}

/// 灰底白卡容器（对齐 web `<GroupCard tone="card">`）
#[derive(IntoElement)]
pub struct ListingCard {
    children: Vec<AnyElement>,
}

impl ListingCard {
    pub fn new() -> Self {
        Self {
            children: Vec::new(),
        }
    }
}

impl Default for ListingCard {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for ListingCard {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for ListingCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        col_full()
            .children(self.children)
            .card_surface(radius::SURFACE, cx)
    }
}

/// 卡内上架列表行（对齐 web ui/listing-row.tsx）：左 40×40 图标 + 独占整行宽的标题/认证章/状态签 + 其下两行简介/来源元信息与右侧动作胶囊、可选 ⋯ 槽位
#[derive(IntoElement)]
pub struct ListingRow {
    id: ElementId,
    leading: AnyElement,
    title: SharedString,
    coin: Option<PlanCoinTone>,
    badge: Option<SharedString>,
    description: Option<SharedString>,
    meta: SharedString,
    action_title: SharedString,
    action_quiet: bool,
    on_action: Option<OnClick>,
    on_click: Option<OnClick>,
    trailing: Option<AnyElement>,
    divider: bool,
}

impl ListingRow {
    pub fn new(
        id: impl Into<ElementId>,
        leading: impl IntoElement,
        title: impl Into<SharedString>,
        meta: impl Into<SharedString>,
        action_title: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            leading: leading.into_any_element(),
            title: title.into(),
            coin: None,
            badge: None,
            description: None,
            meta: meta.into(),
            action_title: action_title.into(),
            action_quiet: false,
            on_action: None,
            on_click: None,
            trailing: None,
            divider: true,
        }
    }

    /// 标题右侧认证章
    pub fn coin(mut self, tone: PlanCoinTone) -> Self {
        self.coin = Some(tone);
        self
    }

    /// 标题右侧轻量状态签（如「官方」）
    pub fn badge(mut self, label: impl Into<SharedString>) -> Self {
        let s: SharedString = label.into();
        if !s.is_empty() {
            self.badge = Some(s);
        }
        self
    }

    /// 最多两行简介
    pub fn description(mut self, desc: impl Into<SharedString>) -> Self {
        let s: SharedString = desc.into();
        if !s.is_empty() {
            self.description = Some(s);
        }
        self
    }

    /// 右侧胶囊按钮采用静默完成态（muted 文字色，如「已预约」）
    pub fn action_quiet(mut self, quiet: bool) -> Self {
        self.action_quiet = quiet;
        self
    }

    /// 点击右侧动作胶囊
    pub fn on_action(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_action = Some(Rc::new(f));
        self
    }

    /// 点击行身（与右侧动作胶囊独立触发）
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }

    /// 右侧附加槽（如 ⋯ 菜单按钮及浮层）
    pub fn trailing(mut self, el: impl IntoElement) -> Self {
        self.trailing = Some(el.into_any_element());
        self
    }

    /// 是否绘制底沿内缩发丝线（末行传 false）
    pub fn divider(mut self, show: bool) -> Self {
        self.divider = show;
        self
    }
}

/// 行内自带点按的件：挡住身下整行的悬停、按下与点击，滚轮照常落到列表
fn own_hit(el: impl IntoElement) -> Div {
    div().fixed_box().block_mouse_except_scroll().child(el)
}

impl RenderOnce for ListingRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let has_trailing = self.trailing.is_some();
        let row_hover = Look::new()
            .hover(ink_alpha(c::FOREGROUND, 0.05, cx))
            .press(ink_alpha(c::FOREGROUND, 0.10, cx));

        let title_row = hstack(space::_6)
            .min_h_n(space::_24)
            .pr_n(space::_20)
            .child(
                label(self.title, style::BASE, cx)
                    .min_w_0()
                    .line_clamp(2),
            )
            .when_some(self.coin, |d, tone| {
                d.child(PlanCoin::new(tone).size(PlanCoinSize::Inline))
            })
            .when_some(self.badge, |d, text| {
                d.child(Badge::new(text).variant(BadgeVariant::Secondary))
            });

        let details = grow_col_gap(space::_4)
            .pr_n(space::_12)
            .when_some(self.description, |d, desc| {
                d.child(
                    muted_label(desc, style::NOTE, cx)
                        .line_clamp(2),
                )
            })
            .child(
                faint_label(self.meta, style::NOTE, cx)
                    .truncate_line(),
            );

        let action_id = ElementId::from((self.id.clone(), "action"));
        let action_fg = if self.action_quiet {
            ink(c::MUTED_FOREGROUND, cx)
        } else {
            ink(c::FOREGROUND, cx)
        };
        let action_look = Look::new()
            .fill(ink(c::MUTED, cx))
            .hover(ink(c::ACCENT, cx))
            .press(ink(c::ACCENT_PRESSED, cx));
        let mut action_btn = center()
            .id(action_id)
            .fixed_box()
            .h_n(space::_32)
            .px_n(space::_14)
            .type_style(style::LABEL_MEDIUM)
            .whitespace_nowrap()
            .text_color(action_fg)
            .cursor_pointer()
            .child(self.action_title);
        if let Some(on_action) = self.on_action {
            action_btn = action_btn.on_click(move |e, w, cx| {
                cx.stop_propagation();
                on_action(e, w, cx);
            });
        }

        let controls = hstack(space::_4)
            .fixed_box()
            .pr_n(if has_trailing { space::_8 } else { space::_20 })
            .child(own_hit(action_btn.capsule_look(action_look)))
            .children(self.trailing.map(own_hit));

        let divider = self.divider.then(|| {
            div()
                .absolute()
                .bottom_0()
                .left(px(ROW_DIVIDER_LEFT))
                .right(px(space::_20))
                .h_n(line::HAIRLINE)
                .bg(hairline(cx))
        });

        let mut row_el = div()
            .id(self.id)
            .relative()
            .flex()
            .w_full()
            .items_start()
            .gap_n(space::_12)
            .py_n(space::_16)
            .pl_n(space::_20)
            .child(center_sq(space::_40).child(self.leading))
            .child(
                grow_col_gap(space::_4)
                    .child(title_row)
                    .child(row().w_full().child(details).child(controls)),
            )
            .children(divider);
        if let Some(on_click) = self.on_click {
            row_el = row_el.cursor_pointer().on_click(move |e, w, cx| on_click(e, w, cx));
        }
        row_el.surface(Rounding::SQUARE, row_hover)
    }
}
