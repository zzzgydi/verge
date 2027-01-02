// [INPUT]: 依赖 gpui-kit（gpui 的 div、RenderOnce、ParentElement），foundation::tokens 的 role::page（内容列几何，与 web --page-* 同名同值），foundation 的 palette 与 theme::ink，components::scroll 的 ScrollBody。
// [OUTPUT]: 提供 PageContent 与 page_column。PageContent 是 dashboard 的可滚内容列（支持 top_inset 让出悬浮页头、gap 控制列项间距）；page_column 是只管水平几何的那一段（最宽 CONTENT_MAX、在父盒里居中、左右 CONTENT_PAD_X）。
// [POS]: components 层大端页面范式的后一段，web ui/page.tsx 的同形：无论窗多宽，内容恒在 dashboard 里水平居中；滚动盒铺满父宽、PAGE_COLUMN 置于内部，避免外层窄容器裁切卡片远影。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::scroll::ScrollBody;
use crate::foundation::{palette as c, theme::ink, tokens::role::page as R};
use crate::primitives::dsl::*;

/// 内容列的水平几何：最宽 CONTENT_MAX，在父盒里居中，左右 CONTENT_PAD_X；纵向由调用方排
pub fn page_column() -> Div {
    col_full()
        .max_w_n(R::CONTENT_MAX)
        .mx_auto()
        .px_n(R::CONTENT_PAD_X)
}

/// dashboard 的内容：外层是占满余高与全宽的滚动盒，里面一列居中的定宽内容，上 top_inset + CONTENT_PAD_TOP、下 CONTENT_PAD_BOTTOM
#[derive(IntoElement)]
pub struct PageContent {
    id: ElementId,
    top_inset: f32,
    gap: Option<f32>,
    top_edge: bool,
    children: Vec<AnyElement>,
}

impl PageContent {
    /// 以 id 造一列（滚动位置按 id 存在元素状态里）。
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            top_inset: 0.,
            gap: None,
            top_edge: false,
            children: Vec::new(),
        }
    }

    /// 顶部额外净空（当外层挂透明悬浮页头如 TabBar 时传 Ticket::HEAD）
    pub fn top_inset(mut self, inset: f32) -> Self {
        self.top_inset = inset;
        self
    }

    /// 内容列子元素之间的纵向间距
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = Some(gap);
        self
    }

    /// 是否叠随滚动长出的页顶软边（缺省关闭，避免与悬浮 TabBar 的 HeaderFrost 叠双层模糊）
    pub fn top_edge(mut self, on: bool) -> Self {
        self.top_edge = on;
        self
    }
}

impl ParentElement for PageContent {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements)
    }
}

impl RenderOnce for PageContent {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut scroll = ScrollBody::new(self.id).size_full();
        if self.top_edge {
            scroll = scroll.top_edge(ink(c::CARD, cx));
        }
        let inner = page_column()
            .ptb(self.top_inset + R::CONTENT_PAD_TOP, R::CONTENT_PAD_BOTTOM)
            .when_some(self.gap, |d, g| d.gap_n(g))
            .children(self.children);
        col().flex_1().min_h_0().size_full().child(scroll.child(inner))
    }
}
