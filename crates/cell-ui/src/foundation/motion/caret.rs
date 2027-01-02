// [INPUT]: 依赖 gpui-kit 的 Bounds、Pixels、Point，foundation::tokens 的 motion::caret（Zed cursor_animation 的物理常量）。
// [OUTPUT]: 对 crate 内提供 CaretMotion（一枚光标的四角弹簧态）与 CaretViewport。
// [POS]: motion 的光标物理内核，不画、不认编辑器。components::caret 每帧喂它目标矩形与视口，取回四角画多边形。与 web caret/physics.ts 逐式同构。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md
//
// 物理移植自 Zed 的 crates/editor/src/cursor_animation.rs，Zed 又取自 vscode-neovide-cursor：
// https://github.com/LengineerC/vscode-neovide-cursor
// Copyright (c) 2025 LengineerC. Licensed under the MIT License:
// https://github.com/LengineerC/vscode-neovide-cursor/blob/main/LICENSE

use std::time::{Duration, Instant};

use gpui_kit::{Bounds, Pixels, Point, point, px};

use crate::foundation::tokens::motion::caret as C;

/// 视口：排版（编辑器的宽、行高）变了即直接到位；shift 是内容在窗口里的位移（编辑器原点 + 滚动偏移），
/// 滚动与整框挪动只平移四角、不丢速度。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CaretViewport {
    pub width: Pixels,
    pub line_height: Pixels,
    pub shift: Point<Pixels>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Vec2 {
    x: f32,
    y: f32,
}

impl Vec2 {
    fn unit(self) -> Self {
        let len = self.x.hypot(self.y);
        if len == 0.0 || !len.is_finite() {
            Self::default()
        } else {
            Self {
                x: self.x / len,
                y: self.y / len,
            }
        }
    }
    fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    origin: Vec2,
    width: f32,
    height: f32,
}

impl Rect {
    fn of(b: Bounds<Pixels>) -> Self {
        Self {
            origin: Vec2 {
                x: b.origin.x.into(),
                y: b.origin.y.into(),
            },
            width: b.size.width.into(),
            height: b.size.height.into(),
        }
    }
    fn finite(self) -> bool {
        self.origin.x.is_finite()
            && self.origin.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0
    }
    fn same(self, o: Self) -> bool {
        near(self.origin.x, o.origin.x)
            && near(self.origin.y, o.origin.y)
            && near(self.width, o.width)
            && near(self.height, o.height)
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= C::EPSILON_GEOMETRY
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 一轴一副临界阻尼弹簧：x(t) = (x0 + (v0 + ω·x0)·t)·e^(−ω·t)，ω = 4 / 时长
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

#[derive(Clone, Copy, Debug, Default)]
struct Spring {
    position: f32,
    velocity: f32,
}

impl Spring {
    fn update(&mut self, dt: f32, length: f32) -> bool {
        if !dt.is_finite()
            || dt < 0.0
            || !length.is_finite()
            || length <= dt
            || self.position.abs() < C::EPSILON_RESET
        {
            self.reset();
            return false;
        }
        if dt == 0.0 {
            return self.position.abs() >= C::EPSILON_ACTIVE;
        }
        let omega = 4.0 / length;
        let x0 = self.position;
        let combined = x0 * omega + self.velocity;
        let decay = (-omega * dt).exp();
        self.position = (x0 + combined * dt) * decay;
        self.velocity = decay * (-x0 * omega - combined * dt * omega + combined);
        if !self.position.is_finite()
            || !self.velocity.is_finite()
            || self.position.abs() < C::EPSILON_RESET
        {
            self.reset();
            return false;
        }
        self.position.abs() >= C::EPSILON_ACTIVE
    }

    fn reset(&mut self) {
        *self = Self::default();
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 一角：相对中心的方位 + 两轴弹簧；弹簧位移是「离目标还差多少」
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

#[derive(Clone, Copy, Debug)]
struct Corner {
    relative: Vec2,
    current: Vec2,
    target: Vec2,
    h: Spring,
    v: Spring,
    length: f32,
}

impl Corner {
    const fn new(x: f32, y: f32) -> Self {
        let zero = Vec2 { x: 0.0, y: 0.0 };
        let still = Spring {
            position: 0.0,
            velocity: 0.0,
        };
        Self {
            relative: Vec2 { x, y },
            current: zero,
            target: zero,
            h: still,
            v: still,
            length: 0.0,
        }
    }

    fn destination(&self, r: Rect) -> Vec2 {
        Vec2 {
            x: r.origin.x + r.width / 2.0 + self.relative.x * r.width,
            y: r.origin.y + r.height / 2.0 + self.relative.y * r.height,
        }
    }

    fn alignment(&self, r: Rect) -> f32 {
        let d = self.destination(r);
        Vec2 {
            x: d.x - self.current.x,
            y: d.y - self.current.y,
        }
        .unit()
        .dot(self.relative.unit())
    }

    fn snap(&mut self, r: Rect) {
        let d = self.destination(r);
        self.current = d;
        self.target = d;
        self.h.reset();
        self.v.reset();
    }

    fn retarget(&mut self, r: Rect, rank: usize) {
        let d = self.destination(r);
        // 跳距按光标的宽与高归一：竖条横跳一格即一个光标宽
        let jump_x = (d.x - self.target.x) / r.width.max(f32::EPSILON);
        let jump_y = (d.y - self.target.y) / r.height.max(f32::EPSILON);
        let leading = Vec2 {
            x: jump_x,
            y: jump_y,
        }
        .unit()
        .dot(self.relative.unit());
        let short = jump_x.abs() <= C::SHORT_MOVE_CELLS && jump_y.abs() <= C::EPSILON_RESET;
        let base = if short {
            C::LENGTH.min(C::SHORT_LENGTH)
        } else {
            C::LENGTH
        };
        let reference = if leading > C::LEADING_ALIGNMENT {
            C::SNAP_LENGTH
        } else {
            base * C::RANK_FACTORS[rank.min(3)]
        };
        self.length = base + (reference - base) * C::TRAIL_SIZE;
        if self.length > C::RESET_THRESHOLD {
            self.h.reset();
            self.v.reset();
        }
        self.target = d;
        self.h.position = d.x - self.current.x;
        self.v.position = d.y - self.current.y;
    }

    fn update(&mut self, dt: f32, max_trail: f32) -> bool {
        self.h.update(dt, self.length);
        self.v.update(dt, self.length);
        self.h.position = self.h.position.clamp(-max_trail, max_trail);
        self.v.position = self.v.position.clamp(-max_trail, max_trail);
        self.current = Vec2 {
            x: self.target.x - self.h.position,
            y: self.target.y - self.v.position,
        };
        self.h.position.abs() > C::EPSILON_CORNER || self.v.position.abs() > C::EPSILON_CORNER
    }

    fn translate(&mut self, d: Vec2) {
        self.current = Vec2 {
            x: self.current.x + d.x,
            y: self.current.y + d.y,
        };
        self.target = Vec2 {
            x: self.target.x + d.x,
            y: self.target.y + d.y,
        };
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 一枚光标：Zed CursorAnimationState 的单光标版
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 一枚光标的四角弹簧态：左上、右上、右下、左下，顺时针。
#[derive(Clone, Debug)]
pub(crate) struct CaretMotion {
    corners: [Corner; 4],
    geometry: Option<Rect>,
    logical: Option<(usize, usize)>,
    viewport: Option<CaretViewport>,
    last_frame: Option<Instant>,
    /// 四角还在追目标
    pub active: bool,
}

impl Default for CaretMotion {
    fn default() -> Self {
        Self {
            corners: [
                Corner::new(-0.5, -0.5),
                Corner::new(0.5, -0.5),
                Corner::new(0.5, 0.5),
                Corner::new(-0.5, 0.5),
            ],
            geometry: None,
            logical: None,
            viewport: None,
            last_frame: None,
            active: false,
        }
    }
}

impl CaretMotion {
    /// 喂一帧：logical 是光标字节位与全文长，target 是目标矩形；返回四角，首帧或排版变化直接到位。
    pub fn update(
        &mut self,
        logical: (usize, usize),
        target: Bounds<Pixels>,
        viewport: CaretViewport,
        now: Instant,
    ) -> Option<[Point<Pixels>; 4]> {
        let rect = Rect::of(target);
        let shift_ok =
            f32::from(viewport.shift.x).is_finite() && f32::from(viewport.shift.y).is_finite();
        if !rect.finite() || !shift_ok {
            self.reset();
            return None;
        }
        let (Some(mut previous), Some(last)) = (self.geometry, self.viewport) else {
            return Some(self.snap(logical, rect, viewport, now));
        };
        if last.width != viewport.width || last.line_height != viewport.line_height {
            return Some(self.snap(logical, rect, viewport, now));
        }
        if last.shift != viewport.shift {
            self.translate(Vec2 {
                x: (viewport.shift.x - last.shift.x).into(),
                y: (viewport.shift.y - last.shift.y).into(),
            });
            previous = self.geometry.unwrap_or(previous);
        }

        let moved = self.logical != Some(logical);
        let changed = !previous.same(rect);
        if !moved && changed {
            return Some(self.snap(logical, rect, viewport, now));
        }

        self.logical = Some(logical);
        self.viewport = Some(viewport);
        self.geometry = Some(rect);
        if moved && changed {
            let dt = if self.active {
                self.elapsed(now)
            } else {
                Duration::ZERO
            };
            self.retarget(rect);
            self.advance(dt);
            self.last_frame = Some(now);
        } else if self.active {
            let dt = self.elapsed(now);
            self.advance(dt);
            self.last_frame = Some(now);
        }
        Some(self.points())
    }

    /// 忘掉位置：下一帧直接到位（失焦、减弱动态效果）。
    pub fn reset(&mut self) {
        self.geometry = None;
        self.logical = None;
        self.viewport = None;
        self.last_frame = None;
        self.active = false;
        for c in &mut self.corners {
            c.h.reset();
            c.v.reset();
        }
    }

    fn points(&self) -> [Point<Pixels>; 4] {
        self.corners
            .map(|c| point(px(c.current.x), px(c.current.y)))
    }

    fn snap(
        &mut self,
        logical: (usize, usize),
        rect: Rect,
        viewport: CaretViewport,
        now: Instant,
    ) -> [Point<Pixels>; 4] {
        for c in &mut self.corners {
            c.snap(rect);
        }
        self.geometry = Some(rect);
        self.logical = Some(logical);
        self.viewport = Some(viewport);
        self.last_frame = Some(now);
        self.active = false;
        self.points()
    }

    fn translate(&mut self, d: Vec2) {
        for c in &mut self.corners {
            c.translate(d);
        }
        if let Some(g) = &mut self.geometry {
            g.origin = Vec2 {
                x: g.origin.x + d.x,
                y: g.origin.y + d.y,
            };
        }
    }

    /// 按与行进方向的对齐度给四角排名：对齐越差名次越前、时长越长，拖尾由此而来
    fn retarget(&mut self, rect: Rect) {
        let mut ranked: [(usize, f32); 4] =
            std::array::from_fn(|i| (i, self.corners[i].alignment(rect)));
        ranked.sort_by(|l, r| l.1.total_cmp(&r.1));
        let mut ranks = [0; 4];
        for (rank, (i, _)) in ranked.into_iter().enumerate() {
            ranks[i] = rank;
        }
        for (i, c) in self.corners.iter_mut().enumerate() {
            c.retarget(rect, ranks[i]);
        }
        self.active = self
            .corners
            .iter()
            .any(|c| c.h.position != 0.0 || c.v.position != 0.0);
    }

    fn elapsed(&self, now: Instant) -> Duration {
        self.last_frame
            .and_then(|t| now.checked_duration_since(t))
            .unwrap_or_default()
            .min(Duration::from_secs_f32(C::MAX_FRAME))
    }

    fn advance(&mut self, dt: Duration) {
        let dt = dt.as_secs_f32();
        let max_trail = self
            .geometry
            .map(|g| g.width.max(g.height) * C::MAX_TRAIL)
            .unwrap_or_default();
        self.active = self
            .corners
            .iter_mut()
            .fold(false, |active, c| c.update(dt, max_trail) || active);
        if !self.active
            && let Some(g) = self.geometry
        {
            for c in &mut self.corners {
                c.snap(g);
            }
        }
    }
}
