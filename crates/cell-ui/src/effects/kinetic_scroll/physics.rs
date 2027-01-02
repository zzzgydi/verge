// [INPUT]: 依赖 gpui-kit（App、AsyncApp、Bounds、EntityId、IntoElement、ListState、Pixels、ScrollDelta、ScrollHandle、ScrollWheelEvent、TouchPhase、UniformListScrollHandle、Window）与 foundation::tokens::motion::kinetic_scroll（物理常量、NESTED_GUARD、BAR_ACTIVE）；依赖同级 view::KineticSurface
// [OUTPUT]: 提供 pub KineticScroll（new、reset、recently_scrolled、wrap、wrap_scroll、wrap_uniform）及模块内 Target、Inner、bar_active、NESTED_EDGE_EPS 与滚轮调度方法
// [POS]: effects::kinetic_scroll 的物理与状态内核，承载滚轮/触控板缓动积分、嵌套防劫持裁决、设备像素对齐步进与活跃窗闹钟
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{
    App, AsyncApp, Bounds, EntityId, IntoElement, ListState, Pixels, ScrollDelta, ScrollHandle,
    ScrollWheelEvent, TouchPhase, UniformListScrollHandle, Window, point, px,
};

use crate::foundation::tokens::motion::kinetic_scroll as ks;

use super::view::KineticSurface;

// 物理常量（由 cell-ui/tokens/big.yaml 唯一真相源生成）
const DECEL_NORMAL: f32 = ks::DECEL_NORMAL;
const MAX_VELOCITY: f32 = ks::MAX_VELOCITY;
const MIN_COAST_VEL: f32 = ks::MIN_COAST_VEL;
const WHEEL_PX_PER_LINE: f32 = ks::WHEEL_PX_PER_LINE;
const WHEEL_DRAIN_RATE: f32 = ks::WHEEL_DRAIN_RATE;

/// 双指离板后过滤 AppKit 桌面惯性的时间窗
const OS_MOMENTUM_GUARD: Duration = Duration::from_millis(1_500);
/// 双指在板上停顿超过此时间再离板，判定为「停住放手」而非轻弹
const FINGER_STALE_MS: u128 = 85;
/// 手指速度 EMA 的时间常数（秒）
const FINGER_EMA_TAU: f32 = 0.028;
/// 滚轮余量小于此即算走完（逻辑 px）
const WHEEL_REST: f32 = 0.05;
/// 边界吃掉的位移超过此即算撞边（逻辑 px）
const EDGE_EPS: f32 = 0.1;
/// 单拍步长上限（秒）：掉帧或窗口不活跃时不一步跳远
const MAX_STEP: f32 = 1.0 / 30.0;
/// 嵌套内层贴边接续的容差（逻辑 px）
pub(super) const NESTED_EDGE_EPS: f32 = 0.5;

/// 嵌套防劫持窗：外层刚滚过时内层不夺滚轮
fn nested_guard() -> Duration {
    Duration::from_secs_f32(ks::NESTED_GUARD)
}

/// 浮动滚动条的活跃窗：刚滚过这么久之内取 scrollbar-active
pub(super) fn bar_active() -> Duration {
    Duration::from_secs_f32(ks::BAR_ACTIVE)
}

// 滚动目标（ListState 与 ScrollHandle 共用同一物理内核）

#[derive(Clone)]
pub(super) enum Target {
    List(ListState),
    Scroll(ScrollHandle),
}

impl Target {
    /// 最近一次布局的视口高（逻辑 px，下限 200）
    fn viewport_height(&self) -> f32 {
        match self {
            Self::List(list) => f32::from(list.viewport_height()).max(200.0),
            Self::Scroll(handle) => f32::from(handle.bounds().size.height).max(200.0),
        }
    }

    /// 纵偏（负数）与最大可滚距离，嵌套裁决读它。列表与 ScrollHandle 同一副口径
    fn scroll_metrics(&self) -> (f32, f32) {
        match self {
            Self::Scroll(handle) => (
                f32::from(handle.offset().y),
                f32::from(handle.max_offset().y),
            ),
            Self::List(list) => (
                f32::from(list.scroll_px_offset_for_scrollbar().y),
                f32::from(list.max_offset_for_scrollbar().y),
            ),
        }
    }

    /// 条的几何来源：视口盒、已滚距离（正数）与最大可滚距离
    pub(super) fn bar_metrics(&self) -> Option<(Bounds<Pixels>, f32, f32)> {
        match self {
            Self::List(list) => Some((
                list.viewport_bounds(),
                -f32::from(list.scroll_px_offset_for_scrollbar().y),
                f32::from(list.max_offset_for_scrollbar().y),
            )),
            Self::Scroll(handle) => Some((
                handle.bounds(),
                -f32::from(handle.offset().y),
                f32::from(handle.max_offset().y),
            )),
        }
    }

    /// 推进整设备像素位移 whole，返回被边界夹住而未消耗的溢出像素
    fn scroll_by(&self, whole: f32, window: &mut Window, cx: &mut App) -> f32 {
        match self {
            Self::List(list) => f32::from(list.scroll_by_kinetic(px(whole), window, cx)),
            Self::Scroll(handle) => {
                let cur = handle.offset();
                let (y, excess) =
                    clamp_scroll_y(f32::from(cur.y), f32::from(handle.max_offset().y), whole);
                handle.set_offset(point(cur.x, px(y)));
                excess
            }
        }
    }

    /// 拖条：把已滚距离直接设成 top（正数）
    pub(super) fn drag_to(&self, top: f32) {
        match self {
            Self::List(list) => list.set_offset_from_scrollbar(point(px(0.), px(-top))),
            Self::Scroll(handle) => {
                let cur = handle.offset();
                handle.set_offset(point(cur.x, px(-top)));
            }
        }
    }
}

/// 夹紧 ScrollHandle 纵偏到 [-max_y, 0]，返回 (新纵偏, 溢出像素)
fn clamp_scroll_y(cur_y: f32, max_y: f32, delta_y: f32) -> (f32, f32) {
    let bound = max_y.max(0.0);
    let raw_y = cur_y + delta_y;
    let clamped_y = raw_y.clamp(-bound, 0.0);
    (clamped_y, raw_y - clamped_y)
}

// 控制器内核状态

#[derive(Default)]
pub(super) struct Inner {
    /// 触控板离板后的滑行速度（逻辑 px/s）
    velocity: f32,
    /// 滚轮累积的待消化位移（逻辑 px）
    wheel_pending: f32,
    /// 还没凑满一个设备像素的位移余量（逻辑 px）
    carry: f32,
    /// 触控板双指是否正贴在板上
    fingers_down: bool,
    /// 是否见过触控板 Start/End 生命周期
    saw_touch_lifecycle: bool,
    /// 上一次双指离板时刻
    last_ended_at: Option<Instant>,
    /// 双指拖动期间估算的瞬时速度 EMA（px/s）
    finger_vel_ema: f32,
    /// 上一次收到输入时刻
    pub(super) last_input_at: Option<Instant>,
    /// 上一次物理步进时刻
    last_tick: Option<Instant>,
    /// 帧回调是否已排着（在着即不叠第二只）
    ticking: bool,
    /// 拖条中：指针按在拇指上的位置（距拇指顶，逻辑 px）
    pub(super) drag: Option<f32>,
    /// 指针是否在条带上
    pub(super) bar_hover: bool,
    /// 活跃窗回落的闹钟是否已定着
    bar_alarm: bool,
}

impl Inner {
    /// 还有没有要靠帧回调走完的位移：滚轮余量，或离板后的滑行
    fn moving(&self) -> bool {
        self.wheel_pending != 0.0 || (!self.fingers_down && self.velocity != 0.0)
    }

    /// 停住：清空动量与余量
    pub(super) fn halt(&mut self) {
        self.velocity = 0.0;
        self.wheel_pending = 0.0;
        self.carry = 0.0;
    }

    /// 事件是否落在双指离板后的系统惯性屏蔽窗内
    fn is_os_momentum(&self, ev: &ScrollWheelEvent, now: Instant) -> bool {
        matches!(ev.delta, ScrollDelta::Pixels(_))
            && ev.touch_phase == TouchPhase::Moved
            && !self.fingers_down
            && self.saw_touch_lifecycle
            && self
                .last_ended_at
                .is_some_and(|t| now.duration_since(t) < OS_MOMENTUM_GUARD)
    }

    /// 走 dt 秒，返回这一段的位移；两条都是指数衰减的闭式积分，与帧率无关
    fn integrate(&mut self, dt: f32) -> f32 {
        let mut dy = 0.0f32;
        if self.wheel_pending != 0.0 {
            let take = self.wheel_pending * (1.0 - (-WHEEL_DRAIN_RATE * dt).exp());
            self.wheel_pending -= take;
            dy += take;
            if self.wheel_pending.abs() < WHEEL_REST {
                self.wheel_pending = 0.0;
            }
        }
        if !self.fingers_down && self.velocity != 0.0 {
            let lambda = DECEL_NORMAL.ln() * 1000.0;
            let k = DECEL_NORMAL.powf(1000.0 * dt);
            dy += self.velocity * (k - 1.0) / lambda;
            self.velocity *= k;
            if self.velocity.abs() < MIN_COAST_VEL {
                self.velocity = 0.0;
            }
        }
        dy
    }
}

/// 滚轮增量换成逻辑像素位移 (dx, dy)
fn wheel_delta(ev: &ScrollWheelEvent) -> (f32, f32) {
    match ev.delta {
        ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
        ScrollDelta::Lines(p) => (p.x * WHEEL_PX_PER_LINE, p.y * WHEEL_PX_PER_LINE),
    }
}

/// 横向为主，或按住 Shift：交还给横滚容器
fn passes_sideways(ev: &ScrollWheelEvent, dx: f32, dy: f32) -> bool {
    ev.modifiers.shift || (dx.abs() > dy.abs() * 1.25 && dx.abs() > 0.5)
}

/// 嵌套内层的去向
#[derive(Clone, Copy, PartialEq, Eq)]
enum NestedRoute {
    Inner,
    YieldToOuter,
}

/// 内层让不让外层：不溢出、外层正按板、外层刚滚过而内层没在滚、或沿输入方向已贴边即让
fn decide_nested_route(
    dy: f32,
    offset_y: f32,
    max_y: f32,
    outer_fingers_down: bool,
    outer_recent: bool,
    inner_recent: bool,
    inner_os_momentum: bool,
) -> NestedRoute {
    if max_y <= NESTED_EDGE_EPS || outer_fingers_down || (outer_recent && !inner_recent) {
        return NestedRoute::YieldToOuter;
    }
    if inner_os_momentum {
        return NestedRoute::Inner;
    }
    let at_top = dy > 0.0 && offset_y >= -NESTED_EDGE_EPS;
    let at_bottom = dy < 0.0 && offset_y <= -max_y + NESTED_EDGE_EPS;
    if at_top || at_bottom {
        NestedRoute::YieldToOuter
    } else {
        NestedRoute::Inner
    }
}

/// 一条滚轮事件的去向
enum Wheel {
    /// 横向为主，不归本件，交还给下面的元素
    Pass,
    /// 吞掉，不动（系统惯性、零位移）
    Swallow,
    /// 立刻跟手走这么多（触控板贴板）
    Drag(f32),
    /// 位移或速度已入账，靠帧回调走完
    Animate,
}

/// 桌面端轻阻尼滚动控制器
#[derive(Clone, Default)]
pub struct KineticScroll(pub(super) Rc<RefCell<Inner>>);

impl KineticScroll {
    /// 造一只静止的控制器。
    pub fn new() -> Self {
        Self::default()
    }

    /// 切换内容时清空残留动量；排着的帧回调下一拍见不动即自己收
    pub fn reset(&self) {
        let mut s = self.0.borrow_mut();
        s.halt();
        s.fingers_down = false;
        s.finger_vel_ema = 0.0;
    }

    /// 仍在滑行、双指贴板、拖着条，或 within 内刚收到输入时为真
    pub fn recently_scrolled(&self, within: Duration) -> bool {
        let s = self.0.borrow();
        s.moving()
            || s.fingers_down
            || s.drag.is_some()
            || s.last_input_at.is_some_and(|t| t.elapsed() < within)
    }

    /// 用轻阻尼容器包住 `List`
    pub fn wrap(&self, list: ListState, child: impl IntoElement) -> KineticSurface {
        self.surface(Target::List(list), child)
    }

    /// 用轻阻尼容器包住挂着 `ScrollHandle` 的纵向滚动盒；在另一只 KineticSurface 里绘制时自动认它为外层
    pub fn wrap_scroll(&self, handle: ScrollHandle, child: impl IntoElement) -> KineticSurface {
        self.surface(Target::Scroll(handle), child)
    }

    /// 用轻阻尼容器包住 `UniformList`（取它底下的 `ScrollHandle`）
    pub fn wrap_uniform(
        &self,
        handle: &UniformListScrollHandle,
        child: impl IntoElement,
    ) -> KineticSurface {
        let base = handle.0.borrow().base_handle.clone();
        self.wrap_scroll(base, child)
    }

    fn surface(&self, target: Target, child: impl IntoElement) -> KineticSurface {
        KineticSurface::new(self.clone(), target, child)
    }

    /// 把一条滚轮事件记进状态，只算不滚：返回它的去向
    fn intake(&self, ev: &ScrollWheelEvent, viewport_h: f32, scale: f32) -> Wheel {
        let (dx, raw_dy) = wheel_delta(ev);
        if passes_sideways(ev, dx, raw_dy) {
            return Wheel::Pass;
        }
        let dy = raw_dy * scale;
        let now = Instant::now();
        let mut s = self.0.borrow_mut();
        let touch = matches!(ev.delta, ScrollDelta::Pixels(_));
        if touch {
            match ev.touch_phase {
                TouchPhase::Started => {
                    s.saw_touch_lifecycle = true;
                    s.fingers_down = true;
                    s.halt();
                    s.finger_vel_ema = 0.0;
                    s.last_input_at = Some(now);
                    return if dy.abs() > 0.001 {
                        Wheel::Drag(dy)
                    } else {
                        Wheel::Swallow
                    };
                }
                TouchPhase::Ended | TouchPhase::Cancelled => {
                    s.saw_touch_lifecycle = true;
                    s.fingers_down = false;
                    s.last_ended_at = Some(now);
                    let stale = s
                        .last_input_at
                        .is_some_and(|t| now.duration_since(t).as_millis() > FINGER_STALE_MS);
                    let v = if stale {
                        0.0
                    } else {
                        s.finger_vel_ema.clamp(-MAX_VELOCITY, MAX_VELOCITY)
                    };
                    s.finger_vel_ema = 0.0;
                    s.velocity = if v.abs() >= MIN_COAST_VEL { v } else { 0.0 };
                    return if s.velocity != 0.0 {
                        Wheel::Animate
                    } else {
                        Wheel::Swallow
                    };
                }
                TouchPhase::Moved if s.fingers_down => {
                    let dt = s
                        .last_input_at
                        .map_or(1.0 / 120.0, |t| now.duration_since(t).as_secs_f32())
                        .clamp(1.0 / 240.0, 0.05);
                    let inst_v = (dy / dt).clamp(-MAX_VELOCITY, MAX_VELOCITY);
                    s.finger_vel_ema +=
                        (inst_v - s.finger_vel_ema) * (1.0 - (-dt / FINGER_EMA_TAU).exp());
                    s.last_input_at = Some(now);
                    return if dy.abs() > 0.001 {
                        Wheel::Drag(dy)
                    } else {
                        Wheel::Swallow
                    };
                }
                TouchPhase::Moved => {
                    // 离板后系统补发的惯性：滑行归本件算，这一窗里的一律吞掉
                    if s.is_os_momentum(ev, now) {
                        return Wheel::Swallow;
                    }
                }
            }
        }
        // 滚轮：Lines，或没有触控相位的像素滚轮（略放大、封顶略低）
        let (gain, cap) = if touch { (1.05, 0.9) } else { (1.0, 1.1) };
        if dy.abs() < 0.01 {
            return Wheel::Swallow;
        }
        if s.wheel_pending * dy < 0.0 {
            s.wheel_pending = 0.0;
            s.carry = 0.0;
        }
        s.velocity = 0.0;
        s.wheel_pending =
            (s.wheel_pending + dy * gain).clamp(-viewport_h * cap, viewport_h * cap);
        s.last_input_at = Some(now);
        Wheel::Animate
    }

    /// 内层让出：清自己的动量与近期标记；双指拖到边时把触控生命周期移交外层
    fn yield_to_outer(&self, outer: &KineticScroll, transfer_touch: bool) {
        let was_down = {
            let mut s = self.0.borrow_mut();
            let down = s.fingers_down;
            s.halt();
            s.fingers_down = false;
            s.finger_vel_ema = 0.0;
            s.last_input_at = None;
            down
        };
        if transfer_touch && was_down {
            let mut o = outer.0.borrow_mut();
            o.saw_touch_lifecycle = true;
            o.fingers_down = true;
            o.halt();
            o.finger_vel_ema = 0.0;
            o.last_input_at = Some(Instant::now());
        }
    }

    /// 嵌套内层的滚轮入口：该让就返回 false，交外层在 Bubble 接管
    pub(super) fn on_nested_wheel(
        &self,
        ev: &ScrollWheelEvent,
        target: &Target,
        outer: &KineticScroll,
        view: EntityId,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let (dx, dy) = wheel_delta(ev);
        if passes_sideways(ev, dx, dy) {
            return false;
        }
        let now = Instant::now();
        let (offset_y, max_y) = target.scroll_metrics();
        let route = decide_nested_route(
            dy,
            offset_y,
            max_y,
            outer.0.borrow().fingers_down,
            outer.recently_scrolled(nested_guard()),
            self.recently_scrolled(nested_guard()),
            self.0.borrow().is_os_momentum(ev, now),
        );
        if route == NestedRoute::YieldToOuter {
            let transfer = matches!(ev.delta, ScrollDelta::Pixels(_))
                && ev.touch_phase == TouchPhase::Moved;
            self.yield_to_outer(outer, transfer);
            return false;
        }
        self.on_wheel(ev, target, view, window, cx)
    }

    /// 处理一条滚轮事件；返回是否归本件（归即拦下，不再传给子滚动盒）
    pub(super) fn on_wheel(
        &self,
        ev: &ScrollWheelEvent,
        target: &Target,
        view: EntityId,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        match self.intake(ev, target.viewport_height(), 1.0) {
            Wheel::Pass => return false,
            Wheel::Swallow => {}
            Wheel::Drag(dy) => {
                self.advance(dy, target, view, window, cx);
            }
            Wheel::Animate => self.arm(target, view, window),
        }
        true
    }

    /// 位移并进余量，按设备缩放取整
    fn take_whole(&self, dy: f32, scale: f32) -> Option<f32> {
        let mut s = self.0.borrow_mut();
        s.carry += dy;
        let whole = (s.carry * scale).round() / scale;
        s.carry -= whole;
        (whole != 0.0).then_some(whole)
    }

    /// 写位置的唯一一处：取整到设备像素再滚；位置真动了才 notify。返回是否撞到边界
    fn advance(
        &self,
        dy: f32,
        target: &Target,
        view: EntityId,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(whole) = self.take_whole(dy, window.scale_factor()) else {
            return false;
        };
        let excess = target.scroll_by(whole, window, cx);
        // 实走 = 想走 − 被边界吃掉的；整段都被吃掉即这一拍画面不变
        if (whole - excess).abs() >= EDGE_EPS {
            cx.notify(view);
        }
        excess.abs() >= EDGE_EPS
    }

    /// 从静止起步：排第一只帧回调；已排着即不叠
    fn arm(&self, target: &Target, view: EntityId, window: &Window) {
        {
            let mut s = self.0.borrow_mut();
            if s.ticking {
                return;
            }
            s.ticking = true;
            s.last_tick = Some(Instant::now());
        }
        self.schedule(target, view, window);
    }

    /// 排下一帧的步进
    fn schedule(&self, target: &Target, view: EntityId, window: &Window) {
        let (this, target) = (self.clone(), target.clone());
        window.on_next_frame(move |window, cx| this.tick(&target, view, window, cx));
    }

    /// 帧回调：在本帧 draw 之前走一拍；撞边即停，还在动才续下一帧
    fn tick(&self, target: &Target, view: EntityId, window: &mut Window, cx: &mut App) {
        let now = Instant::now();
        let dy = {
            let mut s = self.0.borrow_mut();
            let dt = s
                .last_tick
                .map_or(1.0 / 120.0, |t| now.duration_since(t).as_secs_f32())
                .min(MAX_STEP);
            s.last_tick = Some(now);
            s.integrate(dt)
        };
        let hit_edge = self.advance(dy, target, view, window, cx);
        let again = {
            let mut s = self.0.borrow_mut();
            if hit_edge {
                s.halt();
            }
            s.ticking = s.moving();
            if !s.ticking {
                s.carry = 0.0;
                s.last_tick = None;
            }
            s.ticking
        };
        if again {
            self.schedule(target, view, window);
        }
    }

    /// 活跃窗走完时回落一次：只定一只闹钟，不逐帧要帧
    pub(super) fn arm_bar_alarm(&self, view: EntityId, cx: &mut App) {
        let wait = {
            let mut s = self.0.borrow_mut();
            if s.bar_alarm || s.moving() || s.drag.is_some() {
                return;
            }
            let Some(at) = s.last_input_at else { return };
            let left = bar_active().saturating_sub(at.elapsed());
            if left.is_zero() {
                return;
            }
            s.bar_alarm = true;
            left
        };
        let this = self.clone();
        cx.spawn(async move |cx: &mut AsyncApp| {
            cx.background_executor().timer(wait).await;
            cx.update(|cx| {
                this.0.borrow_mut().bar_alarm = false;
                cx.notify(view);
            });
        })
        .detach();
    }
}
