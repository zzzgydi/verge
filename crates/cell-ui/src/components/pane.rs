// [INPUT]: 依赖 components::scroll 的 ScrollBody（PaneBody 的滚动盒，轻阻尼滚动），gpui-kit（gpui 的 div、Stateful、RenderOnce、ParentElement、ScrollHandle），foundation::theme 的 ink，foundation::palette 与 foundation::tokens 的 role::line、role::pane、role::row::item、role::shell、space、style、icon，foundation::icons 的 Icon，primitives::dsl，primitives::skin 的 hairline_subtle 与 selected，primitives::surface 的 Look，primitives::soft_edge 的 FooterFrost 与 HeaderFrost，components::button 的 Button、ButtonVariant 与 OnClick，components::tab_bar 的 head_row。
// [OUTPUT]: 提供 PagePane、PaneHeader、PaneTitle、PaneBody、PaneSection、PaneRule、pane_row_look 与 list_row、pane_action。PagePane 顶行绝对悬浮 + 底部 FooterFrost；PaneHeader 透明悬浮 + HeaderFrost；PaneBody 支持 top_inset / bottom_inset 穿行悬浮页头背后；PaneSection 提供轻盈小标题。
// [POS]: components 层的大端页面侧栏，web ui/pane.tsx 的同形：极简胶囊侧边栏与渐进模糊页头页脚（PaneBody 不自叠 rims，由外层 Ticket / PagePane 的 HeaderFrost / FooterFrost 统一承托，保持 Metal 跨帧模糊缓存命中）。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::{
    button::{Button, ButtonVariant, OnClick},
    scroll::ScrollBody,
    tab_bar::head_row,
};
use crate::foundation::{
    icons::Icon,
    palette as c,
    theme::ink,
    tokens::{
        icon as I,
        role::{line as LINE, pane as R, row::item as ITEM, shell as S},
        space,
    },
};
use crate::primitives::{
    dsl::*,
    skin::{hairline_subtle, selected},
    soft_edge::{FooterFrost, HeaderFrost},
    surface::Look,
};

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 侧栏的面与悬浮顶行
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 页面侧栏：页头绝对悬浮于顶部，正文铺满全高穿行其下，底部铺反向同构 FooterFrost
#[derive(IntoElement)]
pub struct PagePane {
    header: Option<AnyElement>,
    tone: Option<Hsla>,
    children: Vec<AnyElement>,
}

impl PagePane {
    /// 一只空侧栏。
    pub fn new() -> Self {
        Self {
            header: None,
            tone: None,
            children: Vec::new(),
        }
    }

    /// 顶上悬浮的一行（PaneHeader）
    pub fn header(mut self, el: impl IntoElement) -> Self {
        self.header = Some(el.into_any_element());
        self
    }

    /// 底部渐进模糊承托色（缺省 PANE）
    pub fn tone(mut self, tone: Hsla) -> Self {
        self.tone = Some(tone);
        self
    }
}

impl Default for PagePane {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for PagePane {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements)
    }
}

impl RenderOnce for PagePane {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tone = self.tone.unwrap_or_else(|| ink(c::PANE, cx));
        let floating_header = self
            .header
            .map(|h| col().absolute().top_0().left_0().right_0().child(h));
        col()
            .relative()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .fg(cx)
            .children(self.children)
            .children(floating_header)
            .child(FooterFrost::new(tone))
    }
}

/// 侧栏顶上悬浮一行：与 TabBar 同高，背后铺渐进模糊幕 HeaderFrost
#[derive(IntoElement)]
pub struct PaneHeader {
    fade: bool,
    tone: Option<Hsla>,
    children: Vec<AnyElement>,
}

impl PaneHeader {
    /// 一行空的悬浮顶行。
    pub fn new() -> Self {
        Self {
            fade: true,
            tone: None,
            children: Vec::new(),
        }
    }

    /// 是否开启渐进模糊幕（缺省开启）
    pub fn fade(mut self, on: bool) -> Self {
        self.fade = on;
        self
    }

    /// 渐进模糊承托色（缺省 PANE）
    pub fn tone(mut self, tone: Hsla) -> Self {
        self.tone = Some(tone);
        self
    }
}

impl Default for PaneHeader {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for PaneHeader {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements)
    }
}

impl RenderOnce for PaneHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tone = self.tone.unwrap_or_else(|| ink(c::PANE, cx));
        head_row()
            .gap_n(S::TABBAR_GAP)
            .px_n(R::PAD_X)
            .when(self.fade, |d| d.child(HeaderFrost::new(tone)))
            .child(grow_row(S::TABBAR_GAP).relative().children(self.children))
    }
}

/// 顶行里的页名：BASE medium；leading 放脸或返回钮，trailing 放行尾钮
#[derive(IntoElement)]
pub struct PaneTitle {
    title: SharedString,
    leading: Option<AnyElement>,
    trailing: Option<AnyElement>,
}

impl PaneTitle {
    /// 以页名造一行。
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            leading: None,
            trailing: None,
        }
    }

    /// 页名前的一枚脸或字形。
    pub fn leading(mut self, el: impl IntoElement) -> Self {
        self.leading = Some(el.into_any_element());
        self
    }

    /// 行尾的钮。
    pub fn trailing(mut self, el: impl IntoElement) -> Self {
        self.trailing = Some(el.into_any_element());
        self
    }
}

impl RenderOnce for PaneTitle {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        grow_row(ITEM::GAP)
            .px_n(ITEM::PAD_X)
            .when_some(self.leading, |d, l| d.child(row().fixed_box().child(l)))
            .child(label(self.title, style::BASE_MEDIUM, cx).grow().truncate())
            .when_some(self.trailing, |d, t| d.child(row().fixed_box().child(t)))
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 滚动体、组与发丝
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 侧栏的滚动体（对齐 Figma 3034:1373）：左右 8px、行距 2px，支持 top_inset / bottom_inset 穿行悬浮页头与底部渐进模糊幕
#[derive(IntoElement)]
pub struct PaneBody {
    id: ElementId,
    scroll: Option<ScrollHandle>,
    top_inset: f32,
    bottom_inset: f32,
    children: Vec<AnyElement>,
}

impl PaneBody {
    /// 以 id 造一只滚动体。
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            scroll: None,
            top_inset: 0.,
            bottom_inset: space::_40,
            children: Vec::new(),
        }
    }

    /// 挂宿主的滚动句柄
    pub fn track_scroll(mut self, handle: &ScrollHandle) -> Self {
        self.scroll = Some(handle.clone());
        self
    }

    /// 顶部额外净空（用于让出悬浮页头高度，如 Ticket::floating_header_height(has_action) 或 Ticket::HEAD）
    pub fn top_inset(mut self, inset: f32) -> Self {
        self.top_inset = inset;
        self
    }

    /// 底部额外净空（缺省 40px 避开底部 FooterFrost）
    pub fn bottom_inset(mut self, inset: f32) -> Self {
        self.bottom_inset = inset;
        self
    }
}

impl ParentElement for PaneBody {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements)
    }
}

impl RenderOnce for PaneBody {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let mut scroll = ScrollBody::new(self.id).size_full();
        if let Some(handle) = &self.scroll {
            scroll = scroll.track_scroll(handle);
        }
        let scroll = scroll.child(
            vstack_full(space::_2)
                .px_n(R::PAD_X)
                .ptb(self.top_inset + R::PAD_TOP, self.bottom_inset)
                .children(self.children),
        );
        div().flex_1().min_h_0().child(scroll)
    }
}

struct Fold {
    id: ElementId,
    open: bool,
    on_toggle: OnClick,
}

/// 一组：Figma 3034:1373 小标题（高 32px、pl-12 pr-6、SM regular faint-foreground，组间 mt-12）+ 一列胶囊行（gap-2）
#[derive(IntoElement)]
pub struct PaneSection {
    label: Option<SharedString>,
    trailing: Option<AnyElement>,
    first: bool,
    fold: Option<Fold>,
    children: Vec<AnyElement>,
}

impl PaneSection {
    /// 没有小标题的一组。
    pub fn new() -> Self {
        Self {
            label: None,
            trailing: None,
            first: false,
            fold: None,
            children: Vec::new(),
        }
    }

    /// 小标题（高 32px、pl-12 pr-6、SM regular faint-foreground）
    pub fn label(mut self, l: impl Into<SharedString>) -> Self {
        self.label = Some(l.into());
        self
    }

    /// 小标题行尾
    pub fn trailing(mut self, el: impl IntoElement) -> Self {
        self.trailing = Some(el.into_any_element());
        self
    }

    /// 侧栏的第一组：小标题不给上距
    pub fn first(mut self, f: bool) -> Self {
        self.first = f;
        self
    }

    /// 可收起：点小标题回调 on_toggle，收起箭头向右、展开箭头向下
    pub fn collapsible(
        mut self,
        id: impl Into<ElementId>,
        open: bool,
        on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.fold = Some(Fold {
            id: id.into(),
            open,
            on_toggle: Rc::new(on_toggle),
        });
        self
    }
}

impl Default for PaneSection {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for PaneSection {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements)
    }
}

impl RenderOnce for PaneSection {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let first = self.first;
        let (faint, fg, chevron_ink) = (
            ink(c::FAINT_FOREGROUND, cx),
            ink(c::FOREGROUND, cx),
            ink(c::GLYPH_OFF, cx),
        );
        let open = self.label.is_none() || self.fold.as_ref().is_none_or(|f| f.open);
        let fold = self.fold;
        let header_label = self.label.map(|l| {
            let name = div().truncate_line().child(l);
            let head = match fold {
                Some(f) => {
                    let chevron = if f.open {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    };
                    let toggle = f.on_toggle;
                    click_row(f.id, space::_4)
                        .grow()
                        .hover(move |s| s.text_color(fg))
                        .child(name)
                        .child(chevron.el(I::SM, chevron_ink))
                        .on_click(move |e, w, cx| toggle(e, w, cx))
                        .into_any_element()
                }
                None => div().grow().child(name).into_any_element(),
            };
            row_full(space::_4)
                .fixed_box()
                .h_n(space::_32)
                .pl_n(space::_12)
                .pr_n(space::_6)
                .when(!first, |d| d.mt_n(R::LABEL_PAD_TOP))
                .type_style(style::LABEL)
                .text_color(faint)
                .child(head)
                .when_some(self.trailing, |d, t| d.child(row().fixed_box().child(t)))
        });
        let rows = open.then(|| vstack_full(R::LIST_GAP).children(self.children));
        col_full()
            .fixed_box()
            .children(header_label)
            .children(rows)
    }
}

/// GPUI 列表行占满宽的根包装
pub fn list_row(el: impl IntoElement) -> AnyElement {
    div().w_full().child(el).into_any_element()
}

/// 组与组之间的极淡发丝（对齐会话侧栏范式：浅灰 hairline_subtle、左侧对齐文字/小标题 pl_n(12)、右侧零内距抵消 PaneBody 右边距顶死侧栏右沿）
pub struct PaneRule;

impl PaneRule {
    pub fn new(cx: &App) -> Div {
        div()
            .fixed_box()
            .ml_n(space::_12)
            .mr_n(-R::PAD_X)
            .my_n(R::LABEL_PAD_BOTTOM)
            .h_n(LINE::HAIRLINE)
            .bg(hairline_subtle(cx))
    }
}

/// 小标题行尾的 36px 正圆透明钮
pub fn pane_action(id: impl Into<ElementId>, icon: Icon) -> Button {
    Button::new(id).variant(ButtonVariant::Icon).icon(icon)
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 行的皮：选中与键盘游标
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 行的皮：选中铺 sidebar-selected；键盘游标与悬停铺 hover
pub fn pane_row_look(active: bool, cursor: bool, cx: &App) -> Look {
    let accent = ink(c::HOVER, cx);
    match (active, cursor) {
        (true, _) => Look::new()
            .fill(ink(c::SIDEBAR_SELECTED, cx))
            .shadows(selected(cx)),
        (false, true) => Look::new().fill(accent),
        (false, false) => Look::new().hover(accent),
    }
}


