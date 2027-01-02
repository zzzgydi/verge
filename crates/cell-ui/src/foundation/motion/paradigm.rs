// [INPUT]: 依赖 gpui-kit 的 Animation 与 SpringConfig，motion 的 Ease 与 bezier。
// [OUTPUT]: 对 crate 内提供 Spec：一组命名范式的感知秒数、贝塞尔（入场带微过冲）、弹簧三个数与快出初速；secs、ease、ease_clamped、spring、launch、animation。
// [POS]: motion 的范式值类型，CellCode ui/motion/paradigm::Spec 的同形。值只由生成物 tokens::motion::paradigm 建（令牌 motion.paradigm，gen-tokens 过闸并按 bouncy 解出弹簧），Transition 持入场与退场两组。业务看不见它，只写 transition::<名>。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::time::Duration;

use gpui_kit::{Animation, SpringConfig};

use super::{Ease, bezier};

/// 一组动效：感知秒数、曲线、弹簧 [刚度, 阻尼系数, 质量] 与快出初速（行程的倍数）。
/// 三档的转场也落成一组：秒数与弹簧随档，初速为 0，曲线不过冲
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spec {
    secs: f32,
    ease: Ease,
    spring: [f32; 3],
    launch: f32,
}

impl Spec {
    /// 只给生成物与 Transition 建值：数全来自令牌
    pub(crate) const fn new(secs: f32, ease: Ease, spring: [f32; 3], launch: f32) -> Self {
        Self {
            secs,
            ease,
            spring,
            launch,
        }
    }

    /// 限时一程的秒数（范式的感知时长）
    pub(crate) const fn secs(self) -> f32 {
        self.secs
    }

    /// 进度 x 处的值：入场范式在 1 附近微过冲再回落，位移与缩放用它
    pub(crate) fn ease(self, x: f32) -> f32 {
        bezier(self.ease, x)
    }

    /// 进度 x 处的值夹到 0..1：透明度与遮罩用它，永不越界
    pub(crate) fn ease_clamped(self, x: f32) -> f32 {
        self.ease(x).clamp(0., 1.)
    }

    /// 这一组的弹簧：bouncy 解出的欠阻尼（bounce 0 即临界）
    pub(crate) fn spring(self) -> SpringConfig {
        let [stiffness, damping, mass] = self.spring;
        SpringConfig::new(stiffness, damping, mass)
    }

    /// 快出初速：目标一变且静止，弹簧起速 = 行程 × launch
    pub(crate) const fn launch(self) -> f32 {
        self.launch
    }

    /// 限时动画：走满秒数，沿这一组的曲线
    pub(crate) fn animation(self) -> Animation {
        Animation::new(Duration::from_secs_f32(self.secs)).with_easing(move |x| self.ease(x))
    }
}
