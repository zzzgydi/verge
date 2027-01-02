// [INPUT]: 依赖 gpui-kit，foundation::theme 的 ink、palette、tokens（depth、style、role::group、role::row::group、shell_layout、space），components::group_card::frame，components::segmented，primitives::dsl，primitives::soft_edge（HeaderFrost、FrostEdgeSize），primitives::surface 的 SurfaceExt。
// [OUTPUT]: 提供命名空间 prefs：head（透明悬浮 + 紧凑渐进模糊页头）、group（无边框圆角组卡）、row / block / minor、note、choice、value。
// [POS]: components 层的设置版面原语，保持节 → 组 → 行三级层次；左栏的导航行由 SidebarButton 给，页头铺 HeaderFrost 紧凑渐进模糊，组卡走无边框 radius::SURFACE muted 软底。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 设置的版面原语：节 → 组 → 行，照 CellCode preferences/kit.rs。

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::group_card::frame;
use crate::components::segmented::{SegmentItem, Segmented};
use crate::foundation::{
    palette as c,
    theme::ink,
    tokens::{
        depth,
        role::{group as G, row::group as GROUP_ROW},
        shell_layout as L, space,
    },
};
use crate::primitives::{
    dsl::{self, *},
    soft_edge::{FrostEdgeSize, HeaderFrost},
    surface::SurfaceExt,
};

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 页首、组、行
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 一节的悬浮页首（背后铺 compact 渐进模糊幕 HeaderFrost）
pub fn head(title: impl Into<SharedString>, close: impl IntoElement, cx: &App) -> Div {
    let card_bg = ink(c::CARD, cx);
    hstack(space::_12)
        .relative()
        .fixed_box()
        .justify_between()
        .shadow_pad(depth::RAISED, space::_24)
        .ptb(space::_20, space::_12)
        .child(HeaderFrost::new(card_bg).size(FrostEdgeSize::Compact))
        .child(
            div()
                .relative()
                .grow()
                .child(label(title, style::TITLE, cx).pb_n(space::_4)),
        )
        .child(div().relative().fixed_box().child(close))
}

/// 一组：小标题在卡外（为空即不写），行在卡里，行间一道通栏发丝线；组名、卡与行间线的画法即 group_card::frame（与 GroupCard 同一个出处）
pub fn group(title: impl Into<SharedString>, rows: Vec<AnyElement>, cx: &App) -> Div {
    frame(Some(title.into()), rows, None, cx)
}

/// 行的骨架：左栏名与说明，右栏控件
fn line(
    label: SharedString,
    desc: SharedString,
    control: AnyElement,
    minor: bool,
    cx: &App,
) -> AnyElement {
    hstack(space::_16)
        .pxy(G::ROW_INSET, space::_10)
        .min_h_n(GROUP_ROW::HEIGHT)
        .child(
            grow_col_gap(space::_2)
                .child(
                    div()
                        .type_style(if minor { style::BASE } else { style::BASE_MEDIUM })
                        .tone_fg(if minor { c::MUTED_FOREGROUND } else { c::FOREGROUND }, cx)
                        .child(label),
                )
                .when(!desc.is_empty(), |d| {
                    d.child(faint_label(desc, style::NOTE, cx))
                }),
        )
        .child(
            div()
                .flex()
                .fixed_box()
                .justify_end()
                .min_w_n(L::SETTINGS_CONTROL)
                .child(control),
        )
        .into_any_element()
}

/// 一行：名、一句说明（为空即不写）、右侧控件
pub fn row(
    label: impl Into<SharedString>,
    desc: impl Into<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> AnyElement {
    line(
        label.into(),
        desc.into(),
        control.into_any_element(),
        false,
        cx,
    )
}

/// 次要的一行：名淡一档、不加粗。只读的信息与空态用它
pub fn minor(
    label: impl Into<SharedString>,
    desc: impl Into<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> AnyElement {
    line(
        label.into(),
        desc.into(),
        control.into_any_element(),
        true,
        cx,
    )
}

/// 宽控件的一行：名与说明在上，控件在下铺开
pub fn block(
    label: impl Into<SharedString>,
    desc: impl Into<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let desc: SharedString = desc.into();
    vstack(space::_8)
        .pxy(G::ROW_INSET, space::_10)
        .child(
            vstack(space::_2)
                .child(dsl::label(label, style::BASE_MEDIUM, cx))
                .when(!desc.is_empty(), |d| {
                    d.child(faint_label(desc, style::NOTE, cx))
                }),
        )
        .child(control)
        .into_any_element()
}

/// 组下的一句注：小字、淡色
pub fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    faint_label(text, style::NOTE, cx).px_n(space::_4)
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 控件
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 分段选一（CellCode segment_track + segment）：大端唯一的分段 Segmented，一项一格，选中的浮成小卡
pub fn choice(
    id: impl Into<ElementId>,
    items: Vec<SegmentItem>,
    value: impl Into<SharedString>,
    on_change: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
) -> Segmented {
    Segmented::new(id, items, value).on_change(on_change)
}

/// 只读的值：muted 字
pub fn value(text: impl Into<SharedString>, cx: &App) -> Div {
    muted_label(text, style::BODY, cx)
}
