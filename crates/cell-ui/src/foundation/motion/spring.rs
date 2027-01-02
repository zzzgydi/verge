// [INPUT]: 依赖 gpui-kit 的 keyed state、帧调度、reduce_motion 与 SpringConfig / SpringState（解析步进），motion 的 Transition 与登记表 transition::LAYOUT，tokens 的 motion（SPRING_SETTLE）。
// [OUTPUT]: 提供 Drive（一副弹簧加快出初速：Transition 给范式的，裸 SpringConfig 不带初速）、Spring（字段版弹簧值：new · with_velocity · animate · step_at · snap · nudge · value · velocity · is_settled）、bouncy（SwiftUI 感知时长 + 弹性解出的弹簧）、damped_spring（ω · ζ 弹簧）、spring（keyed 版，态存在宿主视图的 keyed state）、spring_value（按转场名取 keyed 弹簧）与 layout（壳级几何，登记表 layout 的弹簧）。
// [POS]: motion 里来回切的几何，CellCode ui/motion::Spring 的同形：保速度，目标半路变了从此刻的位置与速度续走；换目标且静止时注入初速 = 行程 × launch（范式的快出）。宿主要当字段持就持 Spring，不想加字段就调 spring。兄弟 tween.rs 的 presence 持两根 Spring，control.rs 调 spring。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::time::Instant;

use gpui_kit::{App, ElementId, SpringConfig, SpringState, Window};

use super::{Transition, transition};
use crate::foundation::tokens::motion as M;

/// 一副弹簧加它的快出初速（行程的倍数）。Transition 给这一名入场的弹簧与 launch；裸 SpringConfig 不带初速
#[derive(Clone, Copy, Debug)]
pub struct Drive {
    config: SpringConfig,
    launch: f32,
}

impl From<SpringConfig> for Drive {
    fn from(config: SpringConfig) -> Self {
        Self { config, launch: 0. }
    }
}

impl From<Transition> for Drive {
    fn from(t: Transition) -> Self {
        Self {
            config: t.spring(),
            launch: t.launch(),
        }
    }
}

/// 一个弹簧值，宿主当字段持（FLIP、拖拽、补位）。animate 每帧给目标：目标半路变了从此刻的位置与速度续走，不从零起步。
/// 落定容差 = SPRING_SETTLE × 这一程的行程（至少 1），像素与 0..1 的相位同一把尺
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    drive: Drive,
    state: SpringState,
    target: f32,
    at: Instant,
    settle: f32,
}

impl Spring {
    /// 静止在 value，走 drive 的弹簧（传 transition::<名> 即带这一名的初速）
    pub fn new(value: f32, drive: impl Into<Drive>) -> Self {
        Self::with_velocity(value, 0., drive)
    }

    /// 以初速 velocity 从 value 起步，走 drive 的弹簧（弹道发射与山丘起伏用）
    pub fn with_velocity(value: f32, velocity: f32, drive: impl Into<Drive>) -> Self {
        Self {
            drive: drive.into(),
            state: SpringState {
                position: value,
                velocity,
            },
            target: value,
            at: Instant::now(),
            settle: M::SPRING_SETTLE,
        }
    }

    /// 走到指定时刻 now 并朝 target 步进；返回是否仍在运动（供需要显式时钟的物理驱动如 GlyphMound / LaunchJet 使用）
    pub fn step_at(&mut self, target: f32, now: Instant) -> bool {
        self.step(target, now)
    }

    /// 走向 target，返回这一帧的值；没落定就向窗要下一帧。减弱动效时一步到位
    pub fn animate(&mut self, target: f32, window: &Window, cx: &App) -> f32 {
        if cx.reduce_motion() {
            self.snap(target);
            return target;
        }
        if self.step(target, Instant::now()) {
            window.request_animation_frame();
        }
        self.state.position
    }

    /// 走到 now 并朝 target：先按旧目标走完上一帧到此刻，再换目标（静止即注入初速）。答还在不在走。
    /// 不看减弱动效：presence 的透明度借它照淡
    pub(crate) fn step(&mut self, target: f32, now: Instant) -> bool {
        let dt = now.saturating_duration_since(self.at).as_secs_f32();
        self.state = self.drive.config.step(self.state, self.target, dt);
        self.at = now;
        if (self.target - target).abs() > f32::EPSILON {
            let delta = target - self.state.position;
            if self.drive.launch > 0. && self.state.velocity.abs() < 1e-3 {
                self.state.velocity = delta * self.drive.launch;
            }
            self.settle = M::SPRING_SETTLE * delta.abs().max(1.);
            self.target = target;
        }
        if self
            .drive
            .config
            .is_settled(self.state, self.target, self.settle)
        {
            self.state = SpringState {
                position: self.target,
                velocity: 0.,
            };
            false
        } else {
            true
        }
    }

    /// 不动画地落到 value：首次挂载、拖窗这类连续输入
    pub fn snap(&mut self, value: f32) {
        self.state = SpringState {
            position: value,
            velocity: 0.,
        };
        self.target = value;
        self.at = Instant::now();
    }

    /// 坐标系平移（CellCode Spring::nudge）：先按旧目标走完上一帧到此刻，再把位置挪 by，速度与目标不动。
    /// 拖拽换位的 FLIP 补偿：布局一跳，弹簧从旧位置的视觉处续走回目标，不注初速
    pub fn nudge(&mut self, by: f32) {
        let now = Instant::now();
        let dt = now.saturating_duration_since(self.at).as_secs_f32();
        self.state = self.drive.config.step(self.state, self.target, dt);
        self.at = now;
        self.state.position += by;
        self.settle = M::SPRING_SETTLE * (self.target - self.state.position).abs().max(1.);
    }

    /// 此刻的值（可能过冲）
    pub fn value(&self) -> f32 {
        self.state.position
    }

    /// 此刻的速度
    pub fn velocity(&self) -> f32 {
        self.state.velocity
    }

    /// 落定没有：速度为零且停在目标上
    pub fn is_settled(&self) -> bool {
        self.state.velocity == 0. && self.state.position == self.target
    }
}

/// SwiftUI `.bouncy(duration:, extraBounce:)` 同式弹簧（CellCode motion::bouncy）：
/// ω = 2π / secs，ζ = (1 − bounce).clamp(0.05, 1.0)，质量 1
pub fn bouncy(secs: f32, bounce: f32) -> SpringConfig {
    let w = std::f32::consts::TAU / secs.max(0.02);
    let z = (1.0 - bounce).clamp(0.05, 1.0);
    SpringConfig::new(w * w, 2.0 * z * w, 1.0)
}

/// 给定自然角频率 ω 与阻尼比 ζ 的标准质量 1 弹簧（如 GlyphMound 的 ω=15.5, ζ=0.78）
pub fn damped_spring(omega: f32, zeta: f32) -> SpringConfig {
    let w = omega.max(0.1);
    let z = zeta.clamp(0.05, 2.0);
    SpringConfig::new(w * w, 2.0 * z * w, 1.0)
}

/// 不想加字段时的弹簧：态存在宿主视图的 keyed state 里，首次出现直接落在 target；animated 为假或减弱动效即一步到位。
/// drive 每帧刷新：宿主换了弹簧，下一帧即按新的走
pub fn spring(
    key: impl Into<ElementId>,
    target: f32,
    drive: impl Into<Drive>,
    animated: bool,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let drive = drive.into();
    let state = window.use_keyed_state(key, cx, move |_, _| Spring::new(target, drive));
    let now = Instant::now();
    let animated = animated && !cx.reduce_motion();
    let (value, moving) = state.update(cx, |s, _| {
        s.drive = drive;
        if !animated {
            s.snap(target);
            return (target, false);
        }
        let moving = s.step(target, now);
        (s.value(), moving)
    });
    if moving {
        window.request_animation_frame();
    }
    value
}

/// 壳级几何走登记表 layout 的弹簧（SIDEBAR 范式：主从进退、资料栏开合、列让位）；连续输入（拖窗、拖分栏）给实时几何，不把每个像素变成新目标。
pub fn layout(key: impl Into<ElementId>, target: f32, window: &mut Window, cx: &mut App) -> f32 {
    spring(key, target, transition::LAYOUT, true, window, cx)
}

/// 具名转场的 keyed 弹簧快捷入口（PassCard 开合走 transition::GROW、蜂槽淡入走 transition::FADE_IN）
pub fn spring_value(
    key: impl Into<ElementId>,
    target: f32,
    t: Transition,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    spring(key, target, t, true, window, cx)
}
