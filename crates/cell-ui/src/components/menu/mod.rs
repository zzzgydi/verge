// [INPUT]: 依赖 components::scroll 的 ScrollBody（主菜单内层轻阻尼滚动），gpui-kit，primitives::dsl，primitives::skin 的 float（菜单面柔和环境影）、hairline 与 media_glass，primitives::surface 的 Look 与 Rounding，foundation::theme 的 ink，foundation::palette，foundation::tokens，以及子模块 model（MenuItem · MenuSub · SubItem · OnPick）与 render（popup）。
// [OUTPUT]: 提供 Menu、MenuItem、MenuSub、SubItem、OnPick、popup。
// [POS]: components/menu 的模块入口与 Menu 容器实现，web ui/popover.tsx + ui/menu-row.tsx + ui/dropdown.tsx 的桌面同形；分组以留白或 Menu::label 区分。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

mod model;
mod render;

pub use model::{MenuItem, MenuSub, OnPick, SubItem};
pub use render::popup;

use crate::components::scroll::ScrollBody;
use crate::foundation::{palette as c, theme::ink, tokens};
use crate::primitives::{
    dsl::*,
    skin::{float, hairline, media_glass},
    surface::{Look, Rounding},
};
use gpui_kit::*;

// ─── 几何对齐 Figma 3034:405（web popover.tsx + menu-row.tsx）─────────────────
/// 菜单面内距 p-8、行距 gap-2
pub(super) const MENU_PAD: f32 = tokens::space::_8;
pub(super) const MENU_GAP: f32 = tokens::space::_2;
/// 跑道胶囊行最矮 36px（role::control::SMALL）
pub(super) const ROW_H: f32 = tokens::role::control::SMALL;
/// 行首字形 16px
pub(super) const ROW_ICON: f32 = tokens::icon::MD;

/// 菜单的面（对齐 Figma 3034:405）：popover 实底、极轻 hairline 边、radius::_2XL（16px）、float 柔和环境影；滚动交给内层。
pub(super) fn sheet(
    id: impl Into<ElementId>,
    cx: &App,
) -> crate::primitives::surface::Surface<Stateful<Div>> {
    div().id(id).squircle_look(
        tokens::radius::_2XL,
        Look::new()
            .fill(ink(c::POPOVER, cx))
            .border(1., hairline(cx))
            .shadows(float(cx)),
    )
}

/// 菜单分组小标题：无分割线留白，px-12 pt-10 pb-4，XS regular faint-foreground
#[derive(IntoElement)]
struct MenuLabel {
    label: SharedString,
}

impl MenuLabel {
    fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
        }
    }
}

impl RenderOnce for MenuLabel {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        faint_label(self.label, style::CAPTION, cx)
            .fixed_box()
            .px_n(tokens::space::_12)
            .ptb(tokens::space::_10, tokens::space::_4)
    }
}

/// 菜单表面：popover 实底 + 1px hairline + radius::_2XL 16px 圆角 + float 柔和浮影，内距 p=8、行距 gap=2
#[derive(IntoElement)]
pub struct Menu {
    id: ElementId,
    width: f32,
    media: bool,
    children: Vec<AnyElement>,
}

impl Menu {
    /// 以 id 造一张空菜单。
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            width: tokens::role::menu::width::DEFAULT,
            media: false,
            children: Vec::new(),
        }
    }
    /// 媒体皮：坐在查看器里，黑玻璃（skin::media_glass）、白字、日夜同值（倍速菜单）
    pub fn media(mut self) -> Self {
        self.media = true;
        self
    }
    /// 宽，缺省 240。
    pub fn width(mut self, w: f32) -> Self {
        self.width = w;
        self
    }
    /// 追加一项。
    pub fn item(mut self, item: MenuItem) -> Self {
        self.children.push(item.into_any_element());
        self
    }
    /// 追加一项悬停横出的子菜单。
    pub fn submenu(mut self, sub: MenuSub) -> Self {
        self.children.push(sub.into_any_element());
        self
    }
    /// 追加一项分组小标题（无分割线分段）。
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.children.push(MenuLabel::new(label).into_any_element());
        self
    }
    /// 追加任意内容（菜单头、说明）。
    pub fn child(mut self, el: impl IntoElement) -> Self {
        self.children.push(el.into_any_element());
        self
    }
}

impl RenderOnce for Menu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.media {
            return media_glass(Rounding::squircle(tokens::media_viewer::BAR_RADIUS), cx)
                .id(self.id)
                .flex()
                .flex_col()
                .p_n(MENU_PAD)
                .w_n(self.width)
                .child(
                    vstack(tokens::space::_2)
                        .relative()
                        .fixed_box()
                        .children(self.children),
                )
                .into_any_element();
        }
        sheet(self.id, cx)
            .flex()
            .flex_col()
            .w_n(self.width)
            .max_h(window.viewport_size().height - px(tokens::role::menu::GUTTER * 2.))
            .fg(cx)
            .child(
                ScrollBody::new("menu-scroll")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .p_n(MENU_PAD)
                    .child(vstack(MENU_GAP).fixed_box().children(self.children)),
            )
            .into_any_element()
    }
}
