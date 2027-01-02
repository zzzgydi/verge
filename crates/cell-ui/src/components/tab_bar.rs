// [INPUT]: 依赖 gpui-kit（gpui 的 div），effects::frosted::card（36px 液态玻璃圆钮），foundation::tokens 的 role::shell（TABBAR_PAD_X、TABBAR_GAP、TABBAR_TITLE、TABBAR_TITLE_PAD_X、TABBAR_CONTROL）、avatar_size::ACCOUNT（36px 齐高页头头像）与 style，foundation::theme 的 ink，foundation::palette 的 card · foreground，foundation::weight 的 medium，primitives::soft_edge 的 HeaderFrost，primitives::surface::Rounding，components::ticket 的 Ticket（HEAD），components::button 的 Button、ButtonVariant 与 OnClick，foundation::icons 的 Icon。
// [OUTPUT]: 提供 TabBar（含 TabBar::AVATAR = 36.、TabBar::center 绝对中轴居中槽、TabBar::button 36px 正圆钮、TabBar::glass_button 36px 磨砂液态玻璃正圆钮、TabBar::toggle 36px 胶囊开关）与 crate 内的 head_row。
// [POS]: components 层的透明悬浮页头条，web ui/tab-bar.tsx 的同形：高 Ticket::HEAD（50.12），背后铺渐进模糊幕 HeaderFrost（可选 fade(false) 关闭、tone(Hsla) 换承托色）。左格 flex_1 min_w_0 排 leading 与截断标题，右格 ml_auto flex_none 按自然宽排 Segmented / 图标钮（不硬劈 50/50 挤压）。页头头像统一齐高 36px（TabBar::AVATAR），右侧图标钮统一 36×36 正圆（TabBar::button）。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::{
    button::{Button, ButtonVariant},
    ticket::Ticket,
};
use crate::effects::frosted::{self, GlassSpec};
use crate::foundation::{
    icons::Icon,
    palette as c,
    theme::ink,
    tokens::{self, avatar_size, role::shell as S},
};
use crate::primitives::{dsl::*, soft_edge::HeaderFrost, surface::Rounding};

/// 页头一行的竖向几何（无底部分割线，透明悬浮，高 Ticket::HEAD）：TabBar 与 PaneHeader 同取
pub(crate) fn head_row() -> Div {
    row().relative().fixed_box().h_n(Ticket::HEAD)
}

/// 窗卡里每页的透明悬浮页头：高 Ticket::HEAD，背后铺渐进模糊幕 HeaderFrost
#[derive(IntoElement)]
pub struct TabBar {
    title: SharedString,
    leading: Vec<AnyElement>,
    center: Option<AnyElement>,
    actions: Vec<AnyElement>,
    fade: bool,
    tone: Option<Hsla>,
}

impl TabBar {
    /// 页头头像标准边长 36px（avatar_size::ACCOUNT），与右侧 36×36 正圆按钮严格齐高
    pub const AVATAR: f32 = avatar_size::ACCOUNT;

    /// 以标题造一条悬浮页头
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            leading: Vec::new(),
            center: None,
            actions: Vec::new(),
            fade: true,
            tone: None,
        }
    }

    /// 标题左边追加一件（返回钮、侧栏钮、36px 头像）
    pub fn leading(mut self, el: impl IntoElement) -> Self {
        self.leading.push(el.into_any_element());
        self
    }

    /// 绝对水平居中的中轴槽位（居中上下叠压式对话顶栏名片），不受左右两侧宽度偏移影响
    pub fn center(mut self, el: impl IntoElement) -> Self {
        self.center = Some(el.into_any_element());
        self
    }

    /// 右格追加一件（分段取 Segmented，36px 正圆钮取 TabBar::button / glass_button，开关取 TabBar::toggle）
    pub fn action(mut self, el: impl IntoElement) -> Self {
        self.actions.push(el.into_any_element());
        self
    }

    /// 栏里的 36×36 正圆液态玻璃图标钮（与 Web GlassIconButton 同源折射透镜、bend=8 bevel=8 与实时追光）
    pub fn glass_button(
        id: impl Into<ElementId>,
        icon: Icon,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        let id = id.into();
        // 先穿液态玻璃再挂图标子元素，确保图标始终画在玻璃层之上
        frosted::surface(
            div().id(id.clone()),
            Rounding::capsule(),
            GlassSpec::button().id((id, "glass")),
            cx,
        )
        .size(px(S::TABBAR_CONTROL))
        .centered()
        .cursor_pointer()
        .child(icon.el(tokens::icon::LG, ink(c::FOREGROUND, cx)))
        .on_click(on_click)
        .into_any_element()
    }

    /// 下沿是否挂渐进模糊幕 HeaderFrost（缺省开启）
    pub fn fade(mut self, on: bool) -> Self {
        self.fade = on;
        self
    }

    /// 渐进模糊承托色（缺省取 CARD）
    pub fn tone(mut self, tone: Hsla) -> Self {
        self.tone = Some(tone);
        self
    }

    /// 栏里的 36×36 正圆图标钮（18px 细字形，悬停铺 accent 正圆）
    pub fn button(id: impl Into<ElementId>, icon: Icon) -> Button {
        Button::new(id).variant(ButtonVariant::Icon).icon(icon)
    }

    /// 栏里的 36px 带字开关胶囊
    pub fn toggle(
        id: impl Into<ElementId>,
        icon: Icon,
        label: impl Into<SharedString>,
        on: bool,
    ) -> Button {
        Button::new(id)
            .variant(ButtonVariant::Ghost)
            .toggle()
            .icon(icon)
            .label(label)
            .pressed(on)
    }
}

fn hold(children: Vec<AnyElement>) -> Div {
    hstack(S::TABBAR_GAP)
        .relative()
        .fixed_box()
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .children(children)
}

impl RenderOnce for TabBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tone = self.tone.unwrap_or_else(|| ink(c::CARD, cx));
        let has_title = !self.title.is_empty();
        let title = row()
            .min_w_0()
            .h_n(S::TABBAR_TITLE)
            .px_n(S::TABBAR_TITLE_PAD_X)
            .child(
                div()
                    .truncate()
                    .min_w_0()
                    .type_style(style::BASE_MEDIUM)
                    .fg(cx)
                    .child(self.title),
            );
        let left = grow_row(S::TABBAR_GAP)
            .relative()
            .when(!self.leading.is_empty(), |d| d.child(hold(self.leading)))
            .when(has_title, |d| d.child(title));
        let mid = self.center.map(|el| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .pt_n(tokens::space::_6)
                .child(el)
        });
        // 右格对齐 web tab-bar.tsx（ml-auto flex shrink-0）：按自然宽排 Segmented / 图标钮，绝不把页头硬劈成 50/50 挤压或溢出
        let right = (!self.actions.is_empty()).then(|| {
            row()
                .relative()
                .ml_auto()
                .fixed_box()
                .child(hold(self.actions))
        });
        head_row()
            .w_full()
            .px_n(S::TABBAR_PAD_X)
            .gap_n(S::TABBAR_GAP)
            .when(self.fade, |d| d.child(HeaderFrost::new(tone)))
            .children(mid)
            .child(left)
            .children(right)
    }
}
