// [INPUT]: 依赖 gpui-kit（gpui 的 div、Stateful），components::button 的 Button、ButtonVariant、OnClick，foundation::control 的 ControlSize，foundation::icons 的 Icon，foundation::palette（card、foreground），foundation::theme 的 ink，foundation::tokens 的 role::ticket、role::control、avatar_size、logo_size、style、radius、space，foundation::weight 的 medium，primitives::soft_edge 的 FrostEdgeSize、FrostStage、HeaderFrost、FooterFrost，primitives::surface 的 Look、Rounding、SurfaceExt。
// [OUTPUT]: 提供 Ticket、TicketTool、Ticket::BAND_TOP、FACE、HEAD、floating_header_height 与 Ticket::face。Ticket 是无边框大圆角侧栏 Panel（CARD + radius::SURFACE），内置透明悬浮页头（可选维度标题 title，缺省 BrandMark + "Cell"，右端 36px 正圆 TicketTool）、可选全宽 secondary small 顶动作胶囊 action 或自定义悬浮子栏 sub_header（同高度槽位，如 Home 玻璃 Segmented）、紧凑档渐进模糊 HeaderFrost / FooterFrost，以及可选沉底固定槽 footer（位于 FooterFrost 之下、不随列表滚动）。
// [POS]: components 层的侧栏面板壳原语，web ui/ticket.tsx 的 GPUI 同形：与主内容区 Panel::window 同构（bg-card + radius::SURFACE、无边框无阴影），承托各带侧栏维度的悬浮页头、快捷主动作、滚动列表体与可选底部固定导航区。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::button::{Button, ButtonVariant, OnClick};
use crate::foundation::{
    control::ControlSize,
    icons::Icon,
    palette as c,
    theme::ink,
    tokens::{
        avatar_size, logo_size, radius,
        role::{control as K, ticket as T},
        space,
    },
};
use crate::primitives::{
    dsl::*,
    soft_edge::{FooterFrost, FrostEdgeSize, FrostStage, HeaderFrost},
};

/// 页头下方可选的全宽快捷动作胶囊（新建会话 / 新建应用 / 官方细胞主动作）
struct TopAction {
    id: ElementId,
    label: SharedString,
    on_click: OnClick,
}

/// 侧栏大圆角面板（web ui/ticket.tsx 同形）：
/// bg-card + radius::SURFACE 无边框无阴影，透明悬浮页头配 compact HeaderFrost，底部配反向同构 compact FooterFrost
#[derive(IntoElement)]
pub struct Ticket {
    id: ElementId,
    title: Option<SharedString>,
    tools: Vec<AnyElement>,
    action: Option<TopAction>,
    sub_header: Option<AnyElement>,
    body: Option<AnyElement>,
    footer: Option<AnyElement>,
    flush_body: bool,
    on_click: Option<OnClick>,
}

impl Ticket {
    /// 内侧横向安全边距
    pub const BAND_TOP: f32 = T::BAND_TOP;
    /// 与页头齐高的头像边长（36px = avatar_size::ACCOUNT）
    pub const FACE: f32 = avatar_size::ACCOUNT;
    /// 页头高度（与 TabBar / PaneHeader 同高）
    pub const HEAD: f32 = T::HEAD;

    /// 悬浮顶区总高（供内部滚动体设置 top_inset，避免首行被页头、顶动作钮或子栏压住）
    pub const fn floating_header_height(has_sub_row: bool) -> f32 {
        if has_sub_row {
            T::HEAD + K::SMALL + space::_10
        } else {
            T::HEAD
        }
    }

    /// 以 id 构造侧栏面板
    pub fn panel(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            title: None,
            tools: Vec::new(),
            action: None,
            sub_header: None,
            body: None,
            footer: None,
            flush_body: false,
            on_click: None,
        }
    }

    /// 维度或细胞页头标题；缺省展示 BrandMark + "Cell"，显式传入非空标题时呈纯排印维度标题（对齐 Web Ticket）
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// 页头右端追加一件 36px 正圆工具钮（TicketTool）
    pub fn tool(mut self, tool: impl IntoElement) -> Self {
        self.tools.push(tool.into_any_element());
        self
    }

    /// 页头下方的全宽 secondary small 快捷动作胶囊（带 Plus 图标）
    pub fn action(
        mut self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some(TopAction {
            id: id.into(),
            label: label.into(),
            on_click: Rc::new(on_click),
        });
        self
    }

    /// 页头下方的自定义悬浮子栏（与 action 共享同高度槽位与悬浮顶区偏移，如消息侧栏的玻璃 Segmented 分类栏）
    pub fn sub_header(mut self, el: impl IntoElement) -> Self {
        self.sub_header = Some(el.into_any_element());
        self
    }

    /// 侧栏主体滚动内容（铺满全高，穿行于透明悬浮页头与底部渐进模糊幕之下）
    pub fn body(mut self, body: impl IntoElement) -> Self {
        self.body = Some(body.into_any_element());
        self
    }

    /// 侧栏沉底固定内容（置于滚动区与 FooterFrost 之下，始终钉在面板底沿，如活动侧栏的主办方入口）
    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    /// 主体容器贴边不设左右安全边距（供会话列表让分割线右侧直顶面板边缘）
    pub fn flush_body(mut self, flush: bool) -> Self {
        self.flush_body = flush;
        self
    }

    /// 面板根点击回调
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }

    /// 侧栏面色（CARD）：内部列表软边与渐进模糊幕的承托色
    pub fn face(cx: &App) -> Hsla {
        ink(c::CARD, cx)
    }
}

impl RenderOnce for Ticket {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let face = Self::face(cx);
        let fg = ink(c::FOREGROUND, cx);

        // 页头：缺省 26px BrandMark + "Cell"；显式设置 title 时仅呈简洁维度标题（对齐 Web ticket.tsx）
        let show_brand = self.title.is_none();
        let heading: SharedString = self
            .title
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "Cell".into());
        let brand = grow_row(space::_8)
            .overflow_hidden()
            .when(show_brand, |d| d.child(Icon::BrandMark.el(logo_size::HEADER, fg)))
            .child(div().truncate().type_style(style::TITLE).text_color(fg).child(heading));

        let tools = (!self.tools.is_empty()).then(|| {
            hstack(T::TOOL_GAP).fixed_box().children(self.tools)
        });

        let header_row = hstack(space::_8)
            .relative()
            .fixed_box()
            .justify_between()
            .h_n(Self::HEAD)
            .pl_n(space::_16)
            .pr_n(space::_10)
            .child(brand)
            .children(tools);

        let sub_row = if let Some(act) = self.action {
            let on_click = act.on_click;
            Some(
                div()
                    .relative()
                    .fixed_box()
                    .px_n(space::_12)
                    .pb_n(space::_10)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Button::new(act.id)
                            .variant(ButtonVariant::Secondary)
                            .size(ControlSize::Small)
                            .full_width()
                            .leading(Icon::Plus)
                            .label(act.label)
                            .on_click(move |ev, window, cx| {
                                cx.stop_propagation();
                                on_click(ev, window, cx);
                            }),
                    ),
            )
        } else {
            self.sub_header.map(|sub| {
                div()
                    .relative()
                    .fixed_box()
                    .px_n(space::_12)
                    .pb_n(space::_10)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(sub)
            })
        };

        // 透明悬浮顶区：背后铺 compact 渐进模糊幕 HeaderFrost，无实底无分割线
        let floating_top = col()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .child(HeaderFrost::new(face).size(FrostEdgeSize::Compact))
            .child(header_row)
            .children(sub_row);

        let body = col()
            .id(ElementId::from((self.id.clone(), "ticket-body")))
            .flex_1()
            .size_full()
            .min_h_0()
            .when(!self.flush_body, |d| d.px_n(T::BAND_TOP))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .children(self.body);

        let scroll_stage = col()
            .relative()
            .flex_1()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .child(
                FrostStage::new()
                    .child(body)
                    .child(floating_top)
                    .child(FooterFrost::new(face).size(FrostEdgeSize::Compact)),
            );

        let footer = self.footer.map(|foot| {
            div()
                .id(ElementId::from((self.id.clone(), "ticket-footer")))
                .relative()
                .flex_none()
                .w_full()
                .bg_tone(c::CARD, cx)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(foot)
        });

        let mut root = col()
            .id(self.id)
            .relative()
            .flex_1()
            .size_full()
            .min_h_0()
            .text_color(fg)
            .child(scroll_stage)
            .children(footer);

        if let Some(f) = self.on_click {
            root = root.on_click(move |ev, window, cx| f(ev, window, cx));
        }

        // 大圆角无边框 Panel（bg-card + radius::SURFACE + clip）
        root.card_surface(radius::SURFACE, cx)
    }
}

/// 侧栏页头右端 36×36 正圆工具钮（web TicketTool 同形）：静止无底，悬停或激活铺 accent 正圆，点击不冒泡
#[derive(IntoElement)]
pub struct TicketTool {
    id: ElementId,
    glyph: Icon,
    pressed: bool,
    on_click: Option<OnClick>,
}

impl TicketTool {
    /// 一枚 36×36 正圆工具钮
    pub fn new(id: impl Into<ElementId>, glyph: Icon) -> Self {
        Self {
            id: id.into(),
            glyph,
            pressed: false,
            on_click: None,
        }
    }

    /// 激活态（关联菜单展开时铺 accent 正圆）
    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = pressed;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for TicketTool {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on_click = self.on_click;
        let mut btn = Button::new(self.id)
            .variant(ButtonVariant::Icon)
            .icon(self.glyph)
            .pressed(self.pressed);
        if let Some(f) = on_click {
            btn = btn.on_click(move |ev, window, cx| {
                cx.stop_propagation();
                f(ev, window, cx);
            });
        }
        btn
    }
}
