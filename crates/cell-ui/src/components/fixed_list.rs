// [INPUT]: 依赖 gpui-kit（div、ScrollHandle、AnyElement、Window::viewport_size、RenderOnce），components::scroll 的 ScrollBody（自己滚的盒：轻阻尼物理、浮动滚动条、上下软边与嵌套裁决都经它）。
// [OUTPUT]: 提供 FixedList（定高虚拟列表的元素）与 FixedListState（宿主持有的滚动态：句柄、格高、上下内距；reveal、first_visible、shift_rows）。
// [POS]: components 层的定高虚拟列表，一切行高为常数的长列表的同一个入口（侧栏票里的会话列表）。只给可见区（上下各多一格）造行，一拍的工作量只与可见行数成正比；
//        不量行：格高是宿主给的常数，总高 = 上内距 + 行数 × 格高 + 下内距，内容盒按它定高，可见行 absolute 摆在 上内距 + i × 格高 处。
//        滚动走 ScrollBody::new 挂宿主的 ScrollHandle：位置是像素偏移，kinetic 在帧回调里写好再画，render 读的是本帧的偏移；视口高取上一帧的句柄盒，首帧没有盒即取窗高。
//        与 GPUI list 的分工：list 管不定高（逐行 layout_as_root 量高）；uniform_list 每帧另量一行且不收上下内距；这里两样都不要。
//        行的增删在宿主：first_visible 与 shift_rows 让宿主在行序变了之后把视口钉回原来那一行（按键补丁后滚动位置不丢）。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 定高虚拟列表：只造可见的行。

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::scroll::ScrollBody;

/// 可见区上下各多造几格：滚动的一拍里没走完的半格不露白
const SPARE: usize = 1;

/// 宿主持有的滚动态：句柄与格的几何。可克隆，克隆共享同一只句柄
#[derive(Clone)]
pub struct FixedListState {
    handle: ScrollHandle,
    row: f32,
    pad_top: f32,
    pad_bottom: f32,
}

impl FixedListState {
    /// row 是一格的高（行加行间距，常数）
    pub fn new(row: f32) -> Self {
        Self {
            handle: ScrollHandle::new(),
            row: row.max(1.),
            pad_top: 0.,
            pad_bottom: 0.,
        }
    }

    /// 内容的上下内距（随行一起滚）
    pub fn pad(mut self, top: f32, bottom: f32) -> Self {
        self.pad_top = top.max(0.);
        self.pad_bottom = bottom.max(0.);
        self
    }

    /// 底下的滚动句柄
    pub fn handle(&self) -> &ScrollHandle {
        &self.handle
    }

    /// 已滚过的距离（正数）
    fn top(&self) -> f32 {
        (-f32::from(self.handle.offset().y)).max(0.)
    }

    /// 视口高：上一帧的句柄盒；还没画过即取 fallback
    fn viewport(&self, fallback: f32) -> f32 {
        let h = f32::from(self.handle.bounds().size.height);
        if h > 0. { h } else { fallback }
    }

    /// 视口顶上那一格（滚过上内距才有）：宿主换行序前记下它，换完按它 shift_rows
    pub fn first_visible(&self) -> Option<usize> {
        let top = self.top() - self.pad_top;
        (top > 0.).then(|| (top / self.row) as usize)
    }

    /// 内容整格挪 delta 格（正 = 视口往下走）：行序变了之后把视口钉回原来那一行
    pub fn shift_rows(&self, delta: isize) {
        if delta == 0 {
            return;
        }
        let next = (self.top() + delta as f32 * self.row).max(0.);
        let cur = self.handle.offset();
        self.handle.set_offset(point(cur.x, px(-next)));
    }

    /// 滚到第 ix 格可见：在视口上方即贴顶，在下方即贴底，已可见不动（键盘游标）
    pub fn reveal(&self, ix: usize) {
        let view = f32::from(self.handle.bounds().size.height);
        if view <= 0. {
            return;
        }
        let top = self.top();
        let y0 = self.pad_top + ix as f32 * self.row;
        let y1 = y0 + self.row;
        let next = if y0 < top {
            y0
        } else if y1 > top + view {
            y1 - view
        } else {
            return;
        };
        let cur = self.handle.offset();
        self.handle.set_offset(point(cur.x, px(-next.max(0.))));
    }

    /// 此刻该造的格：可见区上下各多 SPARE 格，夹进 0..count
    fn range(&self, count: usize, fallback: f32) -> Range<usize> {
        let top = self.top() - self.pad_top;
        let view = self.viewport(fallback);
        let first = (top / self.row).floor().max(0.) as usize;
        let last = ((top + view) / self.row).ceil().max(0.) as usize;
        let start = first.saturating_sub(SPARE).min(count);
        let end = (last + SPARE).min(count).max(start);
        start..end
    }
}

/// 造一段格的回调：收格的区间，按序交回每格的元素
type RenderRows = Rc<dyn Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement>>;

/// 定高虚拟列表：只给可见区造行，铺满父盒，自己滚
#[derive(IntoElement)]
pub struct FixedList {
    id: ElementId,
    state: FixedListState,
    count: usize,
    rows: RenderRows,
    rims: Option<Hsla>,
    bar: bool,
}

impl FixedList {
    /// id 存滚动控制器；rows 收格的区间、交回那几格（宿主按 cx.processor 写）
    pub fn new(
        id: impl Into<ElementId>,
        state: &FixedListState,
        count: usize,
        rows: impl Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement> + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            state: state.clone(),
            count,
            rows: Rc::new(rows),
            rims: None,
            bar: false,
        }
    }

    /// 叠上下软边（同 ScrollBody::rims）：tone 取所在层的底
    pub fn rims(mut self, tone: Hsla) -> Self {
        self.rims = Some(tone);
        self
    }

    /// 叠一条浮动滚动条（同 ScrollBody::bar）
    pub fn bar(mut self) -> Self {
        self.bar = true;
        self
    }
}

impl RenderOnce for FixedList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let s = &self.state;
        let range = s.range(self.count, f32::from(window.viewport_size().height));
        let start = range.start;
        let cells = (self.rows)(range, window, cx);
        let total = s.pad_top + self.count as f32 * s.row + s.pad_bottom;
        let (row, pad_top) = (s.row, s.pad_top);
        let content = div().relative().w_full().h(px(total)).children(
            cells.into_iter().enumerate().map(move |(k, cell)| {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(pad_top + (start + k) as f32 * row))
                    .h(px(row))
                    .child(cell)
            }),
        );
        ScrollBody::new(self.id)
            .track_scroll(&self.state.handle)
            .size_full()
            .when_some(self.rims, |b, tone| b.rims(tone))
            .when(self.bar, |b| b.bar())
            .child(content)
    }
}
