// [INPUT]: 依赖 gpui-kit（gpui 的 div、Styled、ParentElement，component 的 InputState），components::input 的 editor，components::button 的 Button，components::segmented 的 SegmentItem 与 Segmented（搜索页头单轨液态玻璃筛选分段），components::tab_bar 的 TabBar（36px 正圆页头钮），primitives::dsl，primitives::skin 的 hairline，primitives::soft_edge 的 HeaderFrost 与 FrostEdgeSize，primitives::surface 的 Look，foundation::icons 的 Icon，foundation::theme 的 ink，foundation::palette 与 foundation::tokens 的 panel、role::modal、role::shell、shell_layout、radius、space、style。
// [OUTPUT]: 提供 Panel、PanelHeader、FloatHeader、SearchPanelHeader 与 SearchPanelFilter。Panel 四形以无边框纯色阶分层：缺省卡与 window 取 CARD + radius::SURFACE 无边框无影；sheet 取 MUTED（lit 取 ACCENT）+ radius::SURFACE 无边无影；flat 透明平铺；PanelHeader / FloatHeader / SearchPanelHeader 为透明悬浮页头 + 渐进模糊幕 HeaderFrost。
// [POS]: components 层无边框面板壳的唯一出处，web ui/panel.tsx 的同形：以纯色阶（window → card → muted）和大圆角 radius::SURFACE（24px）分离界面层次。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use crate::foundation::tokens::space;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::{
    button::Button,
    input::editor,
    segmented::{SegmentItem, Segmented},
    tab_bar::TabBar,
};
use crate::foundation::{
    icons::Icon,
    palette as c,
    theme::ink,
    tokens::{
        panel as p, radius,
        role::{modal as M, shell as S},
        shell_layout,
    },
};
use crate::primitives::{
    dsl::*,
    skin::hairline,
    soft_edge::{FrostEdgeSize, HeaderFrost},
    surface::Look,
};
use gpui_kit::component::input::InputState;

/// 面的四形：卡、栏、单、窗卡（全面无边框纯色阶分层）
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Card,
    Flat,
    Sheet,
    Window,
}

/// 极简无边框面板面：window 与缺省卡取 CARD + radius::SURFACE（24px），sheet 取 MUTED（lit 取 ACCENT）+ radius::SURFACE，flat 透明平铺。
#[derive(IntoElement)]
pub struct Panel {
    base: Div,
    form: Form,
    lit: bool,
}

impl Panel {
    /// 一块空面板（卡）：CARD 实底、radius::SURFACE 大圆角、无边框无影。
    pub fn new() -> Self {
        Self {
            base: col().min_h_0().overflow_hidden(),
            form: Form::Card,
            lit: false,
        }
    }

    /// 栏：窗卡里的一栏，无底、无边、无圆角、无影；栏间由 Panel::rule 分隔
    pub fn flat(mut self) -> Self {
        self.form = Form::Flat;
        self
    }

    /// 单：柔和色阶 MUTED 底 + radius::SURFACE 大圆角、无边无影；lit 时换 ACCENT
    pub fn sheet(mut self) -> Self {
        self.form = Form::Sheet;
        self
    }

    /// 单的点亮态：ACCENT 色阶
    pub fn lit(mut self, on: bool) -> Self {
        self.lit = on;
        self
    }

    /// 窗卡：CARD 纯白/深卡面、radius::SURFACE 大圆角、无边框无影、子元素裁进卡角
    pub fn window(mut self) -> Self {
        self.form = Form::Window;
        self
    }

    /// 栏间的发丝竖线：shellLayout.divider 宽、hairline 色、撑满高
    pub fn rule(cx: &App) -> Div {
        div()
            .fixed_box()
            .h_full()
            .w_n(shell_layout::DIVIDER)
            .bg(hairline(cx))
    }

    /// 卡的长相：无边框 CARD 实底
    pub fn look(cx: &App) -> Look {
        Look::new().fill(ink(c::CARD, cx))
    }
}

impl Default for Panel {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for Panel {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl ParentElement for Panel {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements)
    }
}

impl RenderOnce for Panel {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        match self.form {
            Form::Card => self
                .base
                .squircle_look(radius::SURFACE, Self::look(cx))
                .into_any_element(),
            Form::Flat => self.base.into_any_element(),
            Form::Sheet => {
                let fill = if self.lit { c::ACCENT } else { c::MUTED };
                self.base
                    .squircle_look(radius::SURFACE, Look::new().fill(ink(fill, cx)))
                    .into_any_element()
            }
            Form::Window => self
                .base
                .card_surface(radius::SURFACE, cx)
                .into_any_element(),
        }
    }
}

/// 面板悬浮页头（web PanelHeader 同形）：透明无实底，背后铺渐进模糊幕 HeaderFrost；
/// 高 role::modal::HEADER_HEIGHT 48、左 20 右 12、件距 8，克制细体标题 BASE regular foreground
#[derive(IntoElement)]
pub struct PanelHeader {
    title: SharedString,
    subtitle: Option<SharedString>,
    title_opacity: f32,
    leading: Vec<AnyElement>,
    actions: Vec<AnyElement>,
    tone: Option<Hsla>,
}

impl PanelHeader {
    /// 以标题造一条悬浮页头。
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            subtitle: None,
            title_opacity: 1.,
            leading: Vec::new(),
            actions: Vec::new(),
            tone: None,
        }
    }

    /// 标题下一行灰字
    pub fn subtitle(mut self, s: impl Into<SharedString>) -> Self {
        self.subtitle = Some(s.into());
        self
    }

    /// 标题左边的钮（返回 / 关闭）
    pub fn leading(mut self, el: impl IntoElement) -> Self {
        self.leading.push(el.into_any_element());
        self
    }

    /// 标题的不透明度（名字滚过才淡入）
    pub fn title_opacity(mut self, o: f32) -> Self {
        self.title_opacity = o.clamp(0., 1.);
        self
    }

    /// 右侧追加一件动作（形取 PanelHeader::button，36px 正圆）。
    pub fn action(mut self, el: impl IntoElement) -> Self {
        self.actions.push(el.into_any_element());
        self
    }

    /// 渐进模糊承托色（缺省取 CARD）
    pub fn tone(mut self, tone: Hsla) -> Self {
        self.tone = Some(tone);
        self
    }

    /// 页头 36px 正圆图标钮：即 TabBar::button
    pub fn button(id: impl Into<ElementId>, icon: Icon) -> Button {
        TabBar::button(id, icon)
    }
}

impl RenderOnce for PanelHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tone = self.tone.unwrap_or_else(|| ink(c::CARD, cx));
        let title = grow_col_gap(space::_2)
            .opacity(self.title_opacity)
            .child(label(self.title, style::BASE, cx).truncate())
            .when_some(self.subtitle, |d, s| {
                d.child(muted_label(s, style::LABEL, cx).truncate())
            });
        let left = grow_row(space::_8)
            .relative()
            .children(self.leading)
            .child(title);
        let right = hstack(space::_4)
            .relative()
            .fixed_box()
            .children(self.actions);
        row_full(space::_8)
            .relative()
            .fixed_box()
            .h_n(M::HEADER_HEIGHT)
            .pl_n(space::_20)
            .pr_n(M::HEADER_PAD_R)
            .child(HeaderFrost::new(tone))
            .child(left)
            .child(right)
    }
}

/// 浮卡悬浮头（背后铺 compact 渐进模糊幕）
#[derive(IntoElement)]
pub struct FloatHeader {
    title: SharedString,
    title_opacity: f32,
    leading: Vec<AnyElement>,
    actions: Vec<AnyElement>,
    tone: Option<Hsla>,
}

impl FloatHeader {
    /// 以标题造一条浮卡头。
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            title_opacity: 1.,
            leading: Vec::new(),
            actions: Vec::new(),
            tone: None,
        }
    }

    /// 标题左边追加一件
    pub fn leading(mut self, el: impl IntoElement) -> Self {
        self.leading.push(el.into_any_element());
        self
    }

    /// 右侧追加一件
    pub fn action(mut self, el: impl IntoElement) -> Self {
        self.actions.push(el.into_any_element());
        self
    }

    /// 标题的不透明度
    pub fn title_opacity(mut self, o: f32) -> Self {
        self.title_opacity = o.clamp(0., 1.);
        self
    }

    /// 渐进模糊承托色（缺省 CARD）
    pub fn tone(mut self, tone: Hsla) -> Self {
        self.tone = Some(tone);
        self
    }

    /// 浮卡头的 36px 正圆钮：即 TabBar::button
    pub fn button(id: impl Into<ElementId>, icon: Icon) -> Button {
        TabBar::button(id, icon)
    }
}

impl RenderOnce for FloatHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tone = self.tone.unwrap_or_else(|| ink(c::CARD, cx));
        let title = muted_label(self.title, style::LABEL, cx)
            .relative()
            .grow()
            .truncate()
            .opacity(self.title_opacity);
        hstack(S::TABBAR_GAP)
            .relative()
            .fixed_box()
            .h_n(S::FLOAT_HEAD)
            .pl_n(S::FLOAT_HEAD_PAD_L)
            .pr_n(S::FLOAT_HEAD_PAD_R)
            .child(HeaderFrost::new(tone).size(FrostEdgeSize::Compact))
            .children(self.leading)
            .child(title)
            .children(self.actions)
    }
}

/// 筛选分段的一项：值与字
#[derive(Clone)]
pub struct SearchPanelFilter {
    /// 选中时回给宿主的值
    pub value: SharedString,
    /// 分段项上的字
    pub label: SharedString,
}

type OnFilter = std::rc::Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

/// 搜索页悬浮页头（背后铺渐进模糊幕 HeaderFrost）：
/// 左放大镜 + 无边编辑器占满余宽 + 右端 actions；其下一条单轨液态玻璃筛选分段（Segmented glass）
#[derive(IntoElement)]
pub struct SearchPanelHeader {
    state: Entity<InputState>,
    actions: Vec<AnyElement>,
    filters: Vec<SearchPanelFilter>,
    filter: SharedString,
    on_filter: Option<OnFilter>,
    tone: Option<Hsla>,
}

impl SearchPanelHeader {
    /// 以宿主的编辑器状态造一条搜索页头。
    pub fn new(state: &Entity<InputState>) -> Self {
        Self {
            state: state.clone(),
            actions: Vec::new(),
            filters: Vec::new(),
            filter: SharedString::default(),
            on_filter: None,
            tone: None,
        }
    }

    /// 右侧追加一件动作（形取 PanelHeader::button）。
    pub fn action(mut self, el: impl IntoElement) -> Self {
        self.actions.push(el.into_any_element());
        self
    }

    /// 页头下一条单轨液态玻璃筛选分段与选中的那一项；不给不画
    pub fn filters(
        mut self,
        filters: Vec<SearchPanelFilter>,
        selected: impl Into<SharedString>,
    ) -> Self {
        self.filters = filters;
        self.filter = selected.into();
        self
    }

    /// 切换筛选分段项。
    pub fn on_filter(mut self, f: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_filter = Some(std::rc::Rc::new(f));
        self
    }

    /// 渐进模糊承托色（缺省 CARD）
    pub fn tone(mut self, tone: Hsla) -> Self {
        self.tone = Some(tone);
        self
    }
}

impl RenderOnce for SearchPanelHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tone = self.tone.unwrap_or_else(|| ink(c::CARD, cx));
        let state = self.state.clone();
        let field = grow_row(space::_8)
            .id("search-panel-field")
            .relative()
            .h_full()
            .cursor_text()
            .child(Icon::Search.el(p::ACTION_ICON, ink(c::MUTED_FOREGROUND, cx)))
            .child(
                row()
                    .grow()
                    .h_full()
                    .fg(cx)
                    .child(editor(&self.state, style::BASE, false)),
            )
            .on_click(move |_, window, cx| state.update(cx, |s, cx| s.focus(window, cx)));
        let header_row = row_full(space::_8)
            .relative()
            .fixed_box()
            .h_n(M::HEADER_HEIGHT)
            .pl_n(space::_20)
            .pr_n(M::HEADER_PAD_R)
            .child(field)
            .when(!self.actions.is_empty(), |d| {
                d.child(
                    hstack(space::_4)
                        .relative()
                        .fixed_box()
                        .children(self.actions),
                )
            });
        let (selected, on_filter) = (self.filter, self.on_filter);
        let chips = (!self.filters.is_empty()).then(|| {
            let selected = if selected.is_empty() {
                self.filters[0].value.clone()
            } else {
                selected
            };
            let items = self
                .filters
                .into_iter()
                .map(|f| SegmentItem::new(f.value, f.label))
                .collect();
            let bar = Segmented::new("search-filters", items, selected)
                .glass(true)
                .tone(tone)
                .when_some(on_filter, |s, pick| {
                    s.on_change(move |v, window, cx| pick(v, window, cx))
                });
            div()
                .relative()
                .flex()
                .fixed_box()
                .w_full()
                .min_w_0()
                .pl_n(M::HEADER_PAD_L)
                .pr_n(M::HEADER_PAD_R)
                .ptb(p::LIST_TOP, space::_8)
                .child(bar)
        });
        col()
            .relative()
            .fixed_box()
            .child(HeaderFrost::new(tone))
            .child(header_row)
            .children(chips)
    }
}
