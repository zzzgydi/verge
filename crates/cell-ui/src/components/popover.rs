// [INPUT]: 依赖 gpui-kit（gpui 的 Element、AnyElement、Anchor、Bounds、Size、Point、AvailableSpace、Style、Window 与 client_inset），foundation::tokens 的 role::menu::GUTTER（离窗沿的余量，CellCode size.gutter）。
// [OUTPUT]: 提供 Side（Above · Below · Right · Left）、Align（Start · Center · End）与 Placement（首选方向、副轴对齐、与锚的间隔，支持 From<Anchor>）；对 crate 提供 Popover 元素（slide 收入场位移）与两个入口 trigger、at_point，及纯函数 place_in_viewport。
// [POS]: components 层唯一的视口感知定位，CellCode ui/popover.rs 的逐式同构。popup 的主菜单、MenuSub 的子菜单与 Select 的列表经它按真实视口排布并避让触发钮。
//        prepaint 里按真实视口（扣 client_inset 与 GUTTER）与子元素的自然尺寸求落点：首选方向放不下即按四向级联翻面（上→下→右→左 · 下→上→右→左 · 右→左→下→上 · 左→右→下→上），副轴夹紧；四向都放不下取可见面积最大的一向并夹回视口，绝不裁出窗外。
//        trigger 形贴着父盒（absolute inset 0，父盒即触发框，所以浮层必须是触发钮那只 relative 盒的直接子元素，不包零尺寸槽）；at_point 形钉在窗坐标的一点（右键菜单）。
//        入场位移随落定的一侧取向（slide）：落下方自上落下、落上方自下升起、落右侧自左来、落左侧自右来，求解按到位的框算，位移只挪画的位置、不迟一帧。透明度、遮挡与浮层次序归调用方的 deferred。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::tokens;

/// 浮层相对锚的首选方向。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// 锚的上方
    Above,
    /// 锚的下方
    Below,
    /// 锚的右侧
    Right,
    /// 锚的左侧
    Left,
}

/// 浮层沿副轴与锚的对齐。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    /// 起边对齐（横向是左沿，竖向是上沿）
    Start,
    /// 居中
    Center,
    /// 末边对齐（横向是右沿，竖向是下沿）
    End,
}

/// 浮层的落位：首选方向、副轴对齐与离锚的间隔（px）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// 首选方向
    pub side: Side,
    /// 副轴对齐
    pub align: Align,
    /// 离锚的间隔
    pub gap: f32,
}

impl Placement {
    /// 以方向与对齐造一个落位，间隔 0。
    pub const fn new(side: Side, align: Align) -> Self {
        Self {
            side,
            align,
            gap: 0.,
        }
    }

    /// 离锚的间隔。
    pub const fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }
}

/// 角锚转为落位：浮层贴锚的一角向对侧展开（TopRight 即向下、右沿对齐）。
impl From<Anchor> for Placement {
    fn from(anchor: Anchor) -> Self {
        let (side, align) = match anchor {
            Anchor::TopLeft => (Side::Below, Align::Start),
            Anchor::TopRight => (Side::Below, Align::End),
            Anchor::TopCenter => (Side::Below, Align::Center),
            Anchor::BottomLeft => (Side::Above, Align::Start),
            Anchor::BottomRight => (Side::Above, Align::End),
            Anchor::BottomCenter => (Side::Above, Align::Center),
            Anchor::LeftCenter => (Side::Right, Align::Center),
            Anchor::RightCenter => (Side::Left, Align::Center),
        };
        Self::new(side, align)
    }
}

/// 锚的形：贴着父盒（触发框），或钉在窗坐标的一点
enum Mode {
    Trigger,
    Point(Point<Pixels>),
}

/// 视口感知的浮层元素：量子元素的自然尺寸，四向翻面，副轴夹紧。
pub(crate) struct Popover {
    mode: Mode,
    placement: Placement,
    slide: Option<(f32, f32)>,
    child: AnyElement,
}

impl Popover {
    /// 入场位移随落定的一侧取向（CellCode pop 的方向）：落下方自上落下，落上方自下升起，落右侧自左来，落左侧自右来。
    /// rise 是位移进度（1 即到位，可微过冲），distance 是满程位移
    pub(crate) fn slide(mut self, rise: f32, distance: f32) -> Self {
        self.slide = Some((rise, distance));
        self
    }
}

/// 贴着父盒的浮层：放在 relative 触发框的 deferred(...) 里，父盒即触发框
pub(crate) fn trigger(placement: Placement, child: impl IntoElement) -> Popover {
    Popover {
        mode: Mode::Trigger,
        placement,
        slide: None,
        child: child.into_any_element(),
    }
}

/// 钉在窗坐标一点的浮层：右键菜单
pub(crate) fn at_point(pos: Point<Pixels>, placement: Placement, child: impl IntoElement) -> Popover {
    Popover {
        mode: Mode::Point(pos),
        placement,
        slide: None,
        child: child.into_any_element(),
    }
}

// ─── 纯几何的四向级联求解（CellCode popover.rs 逐式） ─────────────────

/// 首选方向的四向试探次序
fn cascade(preferred: Side) -> [Side; 4] {
    match preferred {
        Side::Above => [Side::Above, Side::Below, Side::Right, Side::Left],
        Side::Below => [Side::Below, Side::Above, Side::Right, Side::Left],
        Side::Right => [Side::Right, Side::Left, Side::Below, Side::Above],
        Side::Left => [Side::Left, Side::Right, Side::Below, Side::Above],
    }
}

/// 沿副轴按 Align 对齐并夹进视口区间（浮层比视口宽时钉在起点）
fn align_axis(t_min: f32, t_size: f32, m_size: f32, v_min: f32, v_max: f32, align: Align) -> f32 {
    let raw = match align {
        Align::Start => t_min,
        Align::Center => t_min + (t_size - m_size) * 0.5,
        Align::End => t_min + t_size - m_size,
    };
    let hi = (v_max - m_size).max(v_min);
    raw.clamp(v_min, hi)
}

/// 一个候选方向的左上角（副轴已夹紧）
fn candidate(t: Bounds<f32>, m: Size<f32>, vp: Bounds<f32>, side: Side, align: Align, gap: f32) -> Point<f32> {
    let (vx0, vx1, vy0, vy1) = (vp.left(), vp.right(), vp.top(), vp.bottom());
    match side {
        Side::Above => point(
            align_axis(t.left(), t.size.width, m.width, vx0, vx1, align),
            t.top() - gap - m.height,
        ),
        Side::Below => point(
            align_axis(t.left(), t.size.width, m.width, vx0, vx1, align),
            t.bottom() + gap,
        ),
        Side::Right => point(
            t.right() + gap,
            align_axis(t.top(), t.size.height, m.height, vy0, vy1, align),
        ),
        Side::Left => point(
            t.left() - gap - m.width,
            align_axis(t.top(), t.size.height, m.height, vy0, vy1, align),
        ),
    }
}

/// 候选矩形是否整个落在视口里
fn fits(o: Point<f32>, m: Size<f32>, vp: Bounds<f32>) -> bool {
    const EPS: f32 = 1e-3;
    o.x >= vp.left() - EPS
        && o.y >= vp.top() - EPS
        && o.x + m.width <= vp.right() + EPS
        && o.y + m.height <= vp.bottom() + EPS
}

/// 候选矩形与视口的交集面积
fn visible(o: Point<f32>, m: Size<f32>, vp: Bounds<f32>) -> f32 {
    let iw = (o.x + m.width).min(vp.right()) - o.x.max(vp.left());
    let ih = (o.y + m.height).min(vp.bottom()) - o.y.max(vp.top());
    iw.max(0.) * ih.max(0.)
}

/// 视口感知的落点与落定的那一侧（入场位移据此取向）：依次试四向，第一个整个放得下的即用；都放不下取可见面积最大的一向并夹进视口
pub(crate) fn place_in_viewport(
    trigger: Bounds<f32>,
    menu: Size<f32>,
    viewport: Bounds<f32>,
    preferred: Side,
    align: Align,
    gap: f32,
) -> (Point<f32>, Side) {
    let sides = cascade(preferred);
    let mut best = (candidate(trigger, menu, viewport, sides[0], align, gap), sides[0]);
    let mut best_area = -1.;
    for side in sides {
        let o = candidate(trigger, menu, viewport, side, align, gap);
        if fits(o, menu, viewport) {
            return (o, side);
        }
        let area = visible(o, menu, viewport);
        if area > best_area {
            best_area = area;
            best = (o, side);
        }
    }
    let (o, side) = best;
    (
        point(
            o.x.clamp(viewport.left(), (viewport.right() - menu.width).max(viewport.left())),
            o.y.clamp(viewport.top(), (viewport.bottom() - menu.height).max(viewport.top())),
        ),
        side,
    )
}

/// 入场位移：朝落定那一侧的反方向退 (1 − rise) × distance，到位即零
fn slide_offset(side: Side, rise: f32, distance: f32) -> Point<f32> {
    let d = (1. - rise) * distance;
    match side {
        Side::Below => point(0., -d),
        Side::Above => point(0., d),
        Side::Right => point(-d, 0.),
        Side::Left => point(d, 0.),
    }
}

/// 像素框换成纯数框
fn plain(b: Bounds<Pixels>) -> Bounds<f32> {
    Bounds::new(
        point(f32::from(b.origin.x), f32::from(b.origin.y)),
        size(f32::from(b.size.width), f32::from(b.size.height)),
    )
}

// ─── GPUI 元素 ───────────────────────────────────────────────

impl Element for Popover {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = match self.mode {
            Mode::Trigger => Style {
                position: Position::Absolute,
                inset: Edges::all(Length::Definite(px(0.).into())),
                ..Style::default()
            },
            Mode::Point(_) => Style {
                position: Position::Absolute,
                ..Style::default()
            },
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let anchor = match self.mode {
            Mode::Trigger => bounds,
            Mode::Point(pos) => Bounds::new(pos, size(px(0.), px(0.))),
        };
        let vp = window.viewport_size();
        let inset = window.client_inset().unwrap_or(px(0.)) + px(tokens::role::menu::GUTTER);
        let viewport = Bounds::new(
            point(inset, inset),
            size(
                (vp.width - inset * 2.).max(px(0.)),
                (vp.height - inset * 2.).max(px(0.)),
            ),
        );
        let natural = self.child.layout_as_root(
            size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
            window,
            cx,
        );
        let Placement { side, align, gap } = self.placement;
        let (at, landed) = place_in_viewport(
            plain(anchor),
            size(f32::from(natural.width), f32::from(natural.height)),
            plain(viewport),
            side,
            align,
            gap,
        );
        // 入场位移只挪画的位置，不进求解：翻面判据按到位的框算，位移收尽即落在求得的点
        let shift = self
            .slide
            .map_or(point(0., 0.), |(rise, distance)| slide_offset(landed, rise, distance));
        self.child.prepaint_at(
            point(px((at.x + shift.x).round()), px((at.y + shift.y).round())),
            window,
            cx,
        );
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

impl IntoElement for Popover {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}
