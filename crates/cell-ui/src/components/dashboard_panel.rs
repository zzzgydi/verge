// [INPUT]: 依赖 gpui-kit（gpui 的 div、Styled、ParentElement、FluentBuilder），components::button 的 Button，components::tab_bar 的 TabBar（36px 正圆页头钮与液态玻璃圆钮），foundation::icons 的 Icon，foundation::palette（card、foreground），foundation::theme 的 ink，foundation::tokens 的 style、role::control、role::header、role::shell（TABBAR_PAD_X、TABBAR_GAP、TABBAR_TITLE、TABBAR_TITLE_PAD_X）与 space，foundation::weight 的 medium，primitives::soft_edge 的 FooterFrost、FrostEdgeSize、FrostStage、HeaderFrost。
// [OUTPUT]: 提供 DashboardPanel（含 DashboardPanel::HEAD = 48.0、SUB_HEADER_HEIGHT、floating_header_height、button 与 glass_button）。DashboardPanel 是桌面端全部内容面板的统一容器壳：紧贴面板边缘的 48px 透明悬浮页头（TABBAR_PAD_X 左右贴边、TABBAR_GAP 件距、leading / title / center / actions 槽与可选 sub_header 槽），背后恒铺 HeaderFrost 渐进模糊幕，底部恒铺反向同构 FooterFrost。
// [POS]: components 层的核心内容面板容器范式，对齐 Web DashboardPanel 与桌面 TabBar 紧凑贴边几何。账号中心、资料页、编辑资料、新建群聊、搜索与收藏等所有桌面内容面板均挂载其内，使全部页头按钮与对话页一样紧贴面板边缘。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::{button::Button, tab_bar::TabBar};
use crate::foundation::{
    icons::Icon,
    palette as c,
    theme::ink,
    tokens::{
        role::{control as K, header as H, shell as S},
        space,
    },
};
use crate::primitives::{
    dsl::*,
    soft_edge::{FooterFrost, FrostEdgeSize, FrostStage, HeaderFrost},
};

/// 桌面端内容面板统一壳：48px 紧贴边缘透明悬浮页头（HeaderFrost）+ 可选子栏 + 全高穿行正文 + 底部 FooterFrost。
#[derive(IntoElement)]
pub struct DashboardPanel {
    base: Div,
    leading: Vec<AnyElement>,
    title: Option<SharedString>,
    title_opacity: f32,
    center: Option<AnyElement>,
    actions: Vec<AnyElement>,
    sub_header: Option<AnyElement>,
    tone: Option<Hsla>,
    frost_size: FrostEdgeSize,
    header_frost: bool,
    footer_frost: bool,
    children: Vec<AnyElement>,
}

impl DashboardPanel {
    /// 悬浮页头行高：48px（role::header::PANEL），使 36px 圆钮与面板三边等距 6px 紧贴
    pub const HEAD: f32 = H::PANEL;

    /// 子栏槽参考高度（36px 控件 + 10px 底部间距）
    pub const SUB_HEADER_HEIGHT: f32 = K::SMALL + space::_10;

    /// 悬浮顶区总高（供内部滚动体设置 top_inset，避免首行被页头或子栏压住）
    pub const fn floating_header_height(has_sub_header: bool) -> f32 {
        if has_sub_header {
            Self::HEAD + Self::SUB_HEADER_HEIGHT
        } else {
            Self::HEAD
        }
    }

    /// 构造一只空的内容面板容器。
    pub fn new() -> Self {
        Self {
            base: grow_col()
                .relative()
                .size_full()
                .min_h_0()
                .overflow_hidden(),
            leading: Vec::new(),
            title: None,
            title_opacity: 1.,
            center: None,
            actions: Vec::new(),
            sub_header: None,
            tone: None,
            frost_size: FrostEdgeSize::Default,
            header_frost: true,
            footer_frost: true,
            children: Vec::new(),
        }
    }

    /// 页头左端追加一件（返回钮、关闭钮、侧栏开关或 36px 头像）
    pub fn leading(mut self, el: impl IntoElement) -> Self {
        self.leading.push(el.into_any_element());
        self
    }

    /// 页头左段标题（BASE medium foreground，单行截断）
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// 页头标题的不透明度（用于随正文滚动淡入）
    pub fn title_opacity(mut self, opacity: f32) -> Self {
        self.title_opacity = opacity.clamp(0., 1.);
        self
    }

    /// 页头绝对水平居中的中轴槽位（不受左右两侧宽度偏移影响）
    pub fn center(mut self, el: impl IntoElement) -> Self {
        self.center = Some(el.into_any_element());
        self
    }

    /// 页头右端追加一件动作（36px 正圆钮取 DashboardPanel::button / glass_button）
    pub fn action(mut self, el: impl IntoElement) -> Self {
        self.actions.push(el.into_any_element());
        self
    }

    /// 页头右端追加动作区（与 action 等价，便于直接传入单个按钮或组合容器）
    pub fn actions(mut self, el: impl IntoElement) -> Self {
        self.actions.push(el.into_any_element());
        self
    }

    /// 页头下方的悬浮子栏（如筛选胶囊、搜索条或液态玻璃分段条），与页头共享同一片 HeaderFrost
    pub fn sub_header(mut self, el: impl IntoElement) -> Self {
        self.sub_header = Some(el.into_any_element());
        self
    }

    /// 顶底渐进模糊承托色（缺省取 CARD）
    pub fn tone(mut self, tone: Hsla) -> Self {
        self.tone = Some(tone);
        self
    }

    /// 顶底渐进模糊羽化深度档位（缺省 Default）
    pub fn frost_size(mut self, size: FrostEdgeSize) -> Self {
        self.frost_size = size;
        self
    }

    /// 是否绘制顶部 HeaderFrost（缺省开启）
    pub fn header_frost(mut self, on: bool) -> Self {
        self.header_frost = on;
        self
    }

    /// 是否绘制底部 FooterFrost（缺省开启）
    pub fn footer_frost(mut self, on: bool) -> Self {
        self.footer_frost = on;
        self
    }

    /// 页头 36×36 正圆图标钮（与 TabBar::button 同源）
    pub fn button(id: impl Into<ElementId>, icon: Icon) -> Button {
        TabBar::button(id, icon)
    }

    /// 页头 36×36 正圆液态玻璃图标钮（与 TabBar::glass_button 同源）
    pub fn glass_button(
        id: impl Into<ElementId>,
        icon: Icon,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        TabBar::glass_button(id, icon, on_click, cx)
    }
}

impl Default for DashboardPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for DashboardPanel {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl ParentElement for DashboardPanel {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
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

impl RenderOnce for DashboardPanel {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tone = self.tone.unwrap_or_else(|| ink(c::CARD, cx));
        let fg = ink(c::FOREGROUND, cx);

        let has_title = self.title.as_ref().is_some_and(|t| !t.is_empty());
        let has_header = !self.leading.is_empty()
            || has_title
            || self.center.is_some()
            || !self.actions.is_empty()
            || self.sub_header.is_some();

        let title_el = self.title.filter(|t| !t.is_empty()).map(|t| {
            row()
                .min_w_0()
                .h_n(S::TABBAR_TITLE)
                .px_n(S::TABBAR_TITLE_PAD_X)
                .opacity(self.title_opacity)
                .child(
                    div()
                        .truncate()
                        .min_w_0()
                        .type_style(style::BASE_MEDIUM)
                        .text_color(fg)
                        .child(t),
                )
        });

        let left = grow_row(S::TABBAR_GAP)
            .relative()
            .when(!self.leading.is_empty(), |d| d.child(hold(self.leading)))
            .children(title_el);

        let mid = self
            .center
            .map(|el| center().absolute().inset_0().child(el));

        let right = (!self.actions.is_empty()).then(|| {
            row()
                .relative()
                .ml_auto()
                .fixed_box()
                .child(hold(self.actions))
        });

        let header_row = row_full(S::TABBAR_GAP)
            .relative()
            .fixed_box()
            .h_n(Self::HEAD)
            .px_n(S::TABBAR_PAD_X)
            .children(mid)
            .child(left)
            .children(right);

        let sub_row = self.sub_header.map(|sub| {
            div()
                .relative()
                .fixed_box()
                .w_full()
                .px_n(space::_12)
                .pb_n(space::_10)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(sub)
        });

        let floating_top = has_header.then(|| {
            col()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .when(self.header_frost, |d| {
                    d.child(HeaderFrost::new(tone).size(self.frost_size))
                })
                .child(header_row)
                .children(sub_row)
        });

        let body = grow_col().size_full().min_h_0().children(self.children);

        let stage = FrostStage::new()
            .child(body)
            .children(floating_top)
            .when(self.footer_frost, |d| {
                d.child(FooterFrost::new(tone).size(self.frost_size))
            });

        self.base.text_color(fg).child(stage)
    }
}
