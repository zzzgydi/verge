// [INPUT]: 依赖 gpui-kit（gpui 的 div、Stateful、ScrollHandle、ListState、UniformListScrollHandle、use_keyed_state、Styled、ParentElement、InteractiveElement，与 Element、AnyElement::prepaint_as_root），effects::kinetic_scroll 的 KineticScroll（物理、嵌套防劫持与浮动滚动条），primitives::soft_edge 的 rims 与 top_scrolled（随滚动的软边）。
// [OUTPUT]: 提供 ScrollBody：业务唯一的纵向滚动入口。new 是自己滚的盒（overflow_y_scroll，可挂宿主的 ScrollHandle），list 与 uniform 包住宿主的 GPUI 虚拟列表；bar 叠浮动滚动条；rims 叠上下软边、top_edge 叠页头下沿的软边。
// [POS]: components 层的滚动体，照 CellCode 的 wrap / wrap_scroll / wrap_uniform 用法。控制器与缺省的 ScrollHandle 按 id 存在元素状态里，调用点不持状态。
//        样式、子元素与交互原样转给里面那只盒，链式写法同 div().id(..)。嵌套时外层自动认出（见 kinetic_scroll），调用点不分内外。
//        要清动量（换会话即 reset）的宿主自己持 KineticScroll 直接 wrap，对话时间线就是。
//        软边是滚动量的唯一读者：三种轨在件里各读一次（ScrollHandle 的 offset · max_offset，ListState 的 scrollbar 两量，uniform 取底下的 ScrollHandle），
//        在子盒 prepaint 之后按本帧的量造软边，以子盒的 bounds 作根排版、画在子盒之上。不另包盒，不改排版；调用点不持句柄算数。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 纵向滚动体：一切滚动盒的同一个入口。

use gpui_kit::*;

use crate::effects::kinetic_scroll::KineticScroll;
use crate::primitives::soft_edge;

/// 滚的是谁
enum Track {
    /// 盒自己滚；None 即用元素状态里那只句柄
    Own(Option<ScrollHandle>),
    /// 宿主的 GPUI 列表
    List(ListState),
    /// 宿主的 uniform_list
    Uniform(UniformListScrollHandle),
}

/// 叠哪种软边，承托色取所在层的底
#[derive(Clone, Copy)]
enum Edge {
    /// 上下两道（CellCode edge::rims）
    Rims(Hsla),
    /// 只有页头下沿一道（CellCode edge::top_scrolled）
    Top(Hsla),
}

/// 纵向滚动体：滚轮与触控板走轻阻尼物理，可叠浮动滚动条与随滚动的软边
#[derive(IntoElement)]
pub struct ScrollBody {
    id: ElementId,
    base: Stateful<Div>,
    track: Track,
    bar: bool,
    edge: Option<Edge>,
}

impl ScrollBody {
    /// 自己滚的盒：以 id 存控制器与滚动位置
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self::with(id.into(), Track::Own(None))
    }

    /// 包住宿主的 `list(..)`：盒不滚，列表作子元素放进来
    pub fn list(id: impl Into<ElementId>, list: &ListState) -> Self {
        Self::with(id.into(), Track::List(list.clone()))
    }

    /// 包住宿主的 `uniform_list(..)`：盒不滚，列表作子元素放进来
    pub fn uniform(id: impl Into<ElementId>, handle: &UniformListScrollHandle) -> Self {
        Self::with(id.into(), Track::Uniform(handle.clone()))
    }

    fn with(id: ElementId, track: Track) -> Self {
        Self {
            base: div().id(id.clone()),
            id,
            track,
            bar: false,
            edge: None,
        }
    }

    /// 挂宿主的滚动句柄：宿主据它读写滚动位置（滚到列尾翻页、回顶、标题随滚淡入）
    pub fn track_scroll(mut self, handle: &ScrollHandle) -> Self {
        if let Track::Own(own) = &mut self.track {
            *own = Some(handle.clone());
        }
        self
    }

    /// 叠一条浮动滚动条
    pub fn bar(mut self) -> Self {
        self.bar = true;
        self
    }

    /// 叠上下软边（CellCode edge::rims）：高随那一侧藏着的内容长到 EDGE_BLUR_LIST，贴边静止不画；tone 取所在层的底
    pub fn rims(mut self, tone: Hsla) -> Self {
        self.edge = Some(Edge::Rims(tone));
        self
    }

    /// 叠页头下沿的软边（CellCode edge::top_scrolled）：没滚不画，高随滚过的距离长到 SUBPAGE_EDGE_FADE；tone 取所在层的底
    pub fn top_edge(mut self, tone: Hsla) -> Self {
        self.edge = Some(Edge::Top(tone));
        self
    }
}

impl Styled for ScrollBody {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl ParentElement for ScrollBody {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements)
    }
}

impl InteractiveElement for ScrollBody {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }
}

impl StatefulInteractiveElement for ScrollBody {}

impl RenderOnce for ScrollBody {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (kinetic, own) = window
            .use_keyed_state((self.id.clone(), "kinetic"), cx, |_, _| {
                (KineticScroll::new(), ScrollHandle::new())
            })
            .read(cx)
            .clone();
        let (surface, gauge) = match self.track {
            Track::Own(handle) => {
                let handle = handle.unwrap_or(own);
                let body = self.base.overflow_y_scroll().track_scroll(&handle);
                (kinetic.wrap_scroll(handle.clone(), body), Gauge::Scroll(handle))
            }
            Track::List(list) => (kinetic.wrap(list.clone(), self.base), Gauge::List(list)),
            Track::Uniform(handle) => {
                let base = handle.0.borrow().base_handle.clone();
                (kinetic.wrap_uniform(&handle, self.base), Gauge::Scroll(base))
            }
        };
        let surface = if self.bar { surface.bar() } else { surface };
        match self.edge {
            Some(edge) => Edged {
                child: surface.into_any_element(),
                gauge,
                edge,
            }
            .into_any_element(),
            None => surface.into_any_element(),
        }
    }
}

// ━━━ 软边：读本帧的滚动量，叠在子盒之上 ━━━

/// 滚动量从哪读
enum Gauge {
    Scroll(ScrollHandle),
    List(ListState),
}

impl Gauge {
    /// 顶上已滚过的点与底下还藏着的点
    fn read(&self) -> (f32, f32) {
        let (above, max) = match self {
            Self::Scroll(h) => (-f32::from(h.offset().y), f32::from(h.max_offset().y)),
            Self::List(l) => (
                -f32::from(l.scroll_px_offset_for_scrollbar().y),
                f32::from(l.max_offset_for_scrollbar().y),
            ),
        };
        (above.max(0.), (max - above).max(0.))
    }
}

/// 子盒加软边：排版只认子盒，软边以子盒的 bounds 作根排版，画在子盒（与它的浮动滚动条）之后
struct Edged {
    child: AnyElement,
    gauge: Gauge,
    edge: Edge,
}

impl IntoElement for Edged {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for Edged {
    type RequestLayoutState = ();
    type PrepaintState = AnyElement;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.child.prepaint(window, cx);
        // 量在子盒 prepaint 之后：ScrollHandle 与 ListState 的偏移这时才是本帧的
        let (above, rest) = self.gauge.read();
        let edge = match self.edge {
            Edge::Rims(tone) => soft_edge::rims(tone, above, rest, cx),
            Edge::Top(tone) => soft_edge::top_scrolled(tone, above, cx),
        };
        // 软边是 absolute inset_0：外包一只占满可用空间的根，百分比才有参照
        let mut overlay = div().size_full().child(edge).into_any_element();
        overlay.prepaint_as_root(bounds.origin, bounds.size.map(AvailableSpace::Definite), window, cx);
        overlay
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        overlay: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        overlay.paint(window, cx);
    }
}
