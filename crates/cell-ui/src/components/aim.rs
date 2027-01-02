// [INPUT]: 依赖 gpui-kit 的 Bounds、Pixels、Point；std 的 Cell、VecDeque、Rc 与 Duration、Instant；foundation::timing 的 MENU_AIM_TRAIL_MS（轨迹窗）与 MENU_AIM_GRACE_MS（宽限），foundation::tokens 的 role::menu 的 AIM_EDGE（面对边外扩）与 AIM_BRIDGE（贴边桥）。
// [OUTPUT]: 对 crate 提供 Aim（级联菜单的安全三角：target、record、should_defer、entered_submenu、reset）、GRACE 与纯函数 point_in_triangle。
// [POS]: components 层级联子菜单共用的安全三角，CellCode ui/aim.rs 的逐式同构（Ben Kamens / Amazon Mega-Menu / Radix Safe-Triangle）。
//        指针从母菜单的入口行斜向奔赴已展开的子菜单时，以轨迹起点与子菜单面对母菜单那条竖边的上下两角围成走廊；指针在走廊里推进，就暂缓切到途中掠过的兄弟行。
//        停在兄弟行上满 GRACE 即放行，绝不卡死。读者只有 menu.rs 的 MenuSub：它把 Aim 放在自己的 keyed state 里，子菜单面的 canvas 写 target，窗级的指针移动写 record。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{Bounds, Pixels, Point};

use crate::foundation::{timing, tokens::role::menu as M};

/// 取轨迹的时间窗与点数上限
const TRAIL_WINDOW: Duration = Duration::from_millis(timing::MENU_AIM_TRAIL_MS);
const TRAIL_CAP: usize = 8;
/// 停在兄弟行上的宽限：过了即放行切换
pub(crate) const GRACE: Duration = Duration::from_millis(timing::MENU_AIM_GRACE_MS);

/// 一对母子菜单之间的安全三角。
#[derive(Clone, Default)]
pub(crate) struct Aim {
    /// 展开着的子菜单面在窗口里的框（子菜单面的 canvas 每帧写）
    target: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// 母菜单里最近的指针轨迹（三角的顶点出自这里）
    trail: VecDeque<(Point<Pixels>, Instant)>,
    /// 本轮瞄准锁定的顶点与宽限截止时刻
    anchor: Option<Point<Pixels>>,
    locked_until: Option<Instant>,
}

impl Aim {
    /// 子菜单面的框的写口：交给子菜单面里的 canvas
    pub(crate) fn target(&self) -> Rc<Cell<Option<Bounds<Pixels>>>> {
        self.target.clone()
    }

    /// 记一点指针轨迹；指针在走廊里推进即刷新宽限
    pub(crate) fn record(&mut self, pos: Point<Pixels>) {
        self.record_at(pos, Instant::now());
    }

    fn record_at(&mut self, pos: Point<Pixels>, now: Instant) {
        while let Some(&(_, t)) = self.trail.front() {
            if now.saturating_duration_since(t) > TRAIL_WINDOW || self.trail.len() >= TRAIL_CAP {
                self.trail.pop_front();
            } else {
                break;
            }
        }
        self.trail.push_back((pos, now));
        if self.in_corridor(pos) {
            self.locked_until = Some(now + GRACE);
        }
    }

    /// 指针真进了子菜单：清轨迹与锁定
    pub(crate) fn entered_submenu(&mut self) {
        self.trail.clear();
        self.anchor = None;
        self.locked_until = None;
    }

    /// 子菜单合上或整张菜单收起：全部清零
    pub(crate) fn reset(&mut self) {
        self.target.set(None);
        self.entered_submenu();
    }

    /// 指针离开入口行、落到兄弟行时：是否因正斜向奔赴子菜单而暂缓切换
    pub(crate) fn should_defer(&mut self) -> bool {
        self.should_defer_at(Instant::now())
    }

    fn should_defer_at(&mut self, now: Instant) -> bool {
        let Some(pos) = self.trail.back().map(|(p, _)| *p) else {
            return false;
        };
        if self.in_corridor(pos) {
            // 宽限已过（停在兄弟行上不再动）：放行
            if let Some(until) = self.locked_until
                && now >= until
            {
                self.anchor = None;
                self.locked_until = None;
                return false;
            }
            if self.locked_until.is_none() {
                self.locked_until = Some(now + GRACE);
            }
            return true;
        }
        self.anchor = None;
        self.locked_until = None;
        false
    }

    /// 指针是否在「起点 → 子菜单面对边」的走廊里
    fn in_corridor(&mut self, pos: Point<Pixels>) -> bool {
        let Some(rect) = self.target.get() else {
            return false;
        };
        let (rx, ry, rw, rh) = (
            f32::from(rect.origin.x),
            f32::from(rect.origin.y),
            f32::from(rect.size.width),
            f32::from(rect.size.height),
        );
        if rw <= 0. || rh <= 0. {
            return false;
        }
        let p = (f32::from(pos.x), f32::from(pos.y));
        // 已落进子菜单或贴边桥：恒保护
        if p.0 >= rx - M::AIM_BRIDGE
            && p.0 <= rx + rw + M::AIM_BRIDGE
            && p.1 >= ry - M::AIM_EDGE
            && p.1 <= ry + rh + M::AIM_EDGE
        {
            return true;
        }
        let Some(origin) = self.anchor.or_else(|| self.trail.front().map(|(pt, _)| *pt)) else {
            return false;
        };
        let o = (f32::from(origin.x), f32::from(origin.y));
        // 子菜单在起点的右侧还是左侧：取面对母菜单的那条竖边（子菜单翻到左侧时同样成立）
        let (edge_x, dir) = if o.0 <= rx {
            (rx, 1.)
        } else if o.0 >= rx + rw {
            (rx + rw, -1.)
        } else {
            return false;
        };
        // 须朝子菜单方向有推进（纯竖直扫过兄弟行不算）
        let dx = (p.0 - o.0) * dir;
        let dy = (p.1 - o.1).abs();
        if dx < 1.5 || (dx < 4. && dy > 24.) {
            return false;
        }
        let v1 = (edge_x, ry - M::AIM_EDGE);
        let v2 = (edge_x, ry + rh + M::AIM_EDGE);
        if point_in_triangle(p, o, v1, v2) {
            if self.anchor.is_none() {
                self.anchor = Some(origin);
            }
            return true;
        }
        false
    }
}

/// 点是否在三角 (a, b, c) 里或边上（叉积同号）
pub(crate) fn point_in_triangle(p: (f32, f32), a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> bool {
    let cross = |u: (f32, f32), v: (f32, f32), w: (f32, f32)| {
        (u.0 - w.0) * (v.1 - w.1) - (v.0 - w.0) * (u.1 - w.1)
    };
    let d1 = cross(p, a, b);
    let d2 = cross(p, b, c);
    let d3 = cross(p, c, a);
    let neg = d1 < 0. || d2 < 0. || d3 < 0.;
    let pos = d1 > 0. || d2 > 0. || d3 > 0.;
    !(neg && pos)
}
