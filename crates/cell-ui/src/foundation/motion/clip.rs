// [INPUT]: 依赖 gpui-kit 的 App（reduce_motion）与 Window（帧调度），motion 的 Transition 与曲线表 ease。
// [OUTPUT]: 提供 Clip（一段可打断的限时过渡的值类型：from · to · 起步时刻 · Transition）与 since（从某刻起走一名转场的线性进度）。
// [POS]: motion 里时间归模型的原语。兄弟 tween.rs 的 tween、fade 与 presence 把 Clip 存进 keyed state；光场、点赞迸发与模态开合把 Clip 存进自己的模型，或只记起步时刻调 since。Clip 不读减弱动效，规矩由持有者按通道定。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::time::Instant;

use gpui_kit::{App, Window};

use super::{Transition, ease};

/// 一段可打断的限时过渡：起点值、终点值、起步时刻与转场；没起步即停在 to。
/// 值类型，持有者决定它住哪（keyed state 或模型），每帧以 at 取值、以 moving 决定要不要下一帧
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clip {
    from: f32,
    to: f32,
    start: Option<Instant>,
    t: Transition,
}

impl Clip {
    /// 停在 v 的一段：不动，不要帧
    pub fn settled(v: f32) -> Self {
        // 停着时转场不参与取值；to 起步时换成调用方给的那一名
        Self {
            from: v,
            to: v,
            start: None,
            t: Transition::exempt(0., ease::LINEAR),
        }
    }

    /// 目标变了就从此刻所在处起步，走满 t 的秒数；目标没变则原样续走
    pub fn to(&mut self, target: f32, t: Transition, now: Instant) {
        if (self.to - target).abs() > f32::EPSILON {
            *self = Self {
                from: self.at(now),
                to: target,
                start: Some(now),
                t,
            };
        }
    }

    /// now 处的值：走完即 to
    pub fn at(&self, now: Instant) -> f32 {
        match self.progress(now) {
            Some(x) => self.from + (self.to - self.from) * self.t.ease(x),
            None => self.to,
        }
    }

    /// now 处还在走
    pub fn moving(&self, now: Instant) -> bool {
        self.progress(now).is_some()
    }

    /// 在走时的线性进度 0..1；没起步或走完即 None
    fn progress(&self, now: Instant) -> Option<f32> {
        let start = self.start?;
        let x = now.duration_since(start).as_secs_f32() / self.t.secs().max(1e-3);
        (x < 1.).then_some(x)
    }
}

/// 从 start 起取一名转场 0..1 的线性进度，在走即向窗要下一帧；走完或减弱动效即 None。
pub fn since(start: Instant, t: Transition, window: &mut Window, cx: &App) -> Option<f32> {
    if cx.reduce_motion() {
        return None;
    }
    let x = start.elapsed().as_secs_f32() / t.secs().max(1e-3);
    if x >= 1. {
        return None;
    }
    window.request_animation_frame();
    Some(x)
}
