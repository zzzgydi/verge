// [INPUT]: 依赖 gpui-kit（gpui 的 div），foundation::theme 的 ink，foundation::palette 的 muted 与 muted-foreground，foundation::tokens 的 space、style 与 radius，primitives::surface 的 Look、Rounding、Surface、SurfaceExt。
// [OUTPUT]: 提供 tag（一枚静音小签）。
// [POS]: components 层的静音小签，CellCode ui/surface.rs 的 tag 的同形：muted 底、radius.sm 平滑角、左右 space.6 上下 space.2、SM 字 muted-foreground、不折行。资料页回忆卡片的场、状态与约定进度用它。
//        CellCode 的 icon_tag（蜂蜜底的字形签，只给 git 的未推送提交）与蓝签 blue_tag 不搬：Cell 没有那一处宿主。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::{
    palette as c,
    theme::ink,
    tokens::{radius, space},
};
use crate::primitives::{
    dsl::*,
    surface::{Look, Surface},
};

/// 一枚静音小签（CellCode surface::tag）：muted 底、radius.sm 平滑角、左右 space.6 上下 space.2、SM 字静音色
pub fn tag(text: impl Into<SharedString>, cx: &App) -> Surface<Div> {
    row()
        .fixed_box()
        .pxy(space::_6, space::_2)
        .whitespace_nowrap()
        .type_style(style::LABEL)
        .muted_fg(cx)
        .child(text.into())
        .squircle_look(radius::SM, Look::new().fill(ink(c::MUTED, cx)))
}
