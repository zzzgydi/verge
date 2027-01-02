// [INPUT]: 依赖 gpui-kit 的 Animation、SpringConfig 与 gpui_base 的 apply_system_reduce_motion，foundation::tokens 的 motion（三档秒数、三档弹簧、曲线表 ease、命名范式 paradigm、转场登记表 transition、位移 offset、光标动画 motion::caret）。
// [OUTPUT]: 提供 Ease、Transition（具名转场：入场与退场两组 Spec，各带秒数、曲线、弹簧与快出初速；secs · ease · ease_clamped · close · spring · animation）、tier（CellCode 范式与三档别名 QUICK · FADE_IN · GROW · PANEL · CONTROL · MENU · MODAL · MODAL_CLOSE · PAGE · SIDEBAR）、bezier、cycle（全应用同相位）、elapsed_secs（全局单调时钟秒数）、STEP_FPS、follow_system、shifts（几何通道）、still（持续效果通道）；转出令牌的 ease · transition · offset，pace 的 request_paced_frame · paced_interval，spring 的 Spring · Drive · bouncy · damped_spring · spring · spring_value · layout，tween 的 tween · fade · reveal · presence · Push · Layer · settling，clip 的 Clip 与 since，control 的 Control 与 control，recipes 的 MotionExt、Recipe、Enter、spin、spinner、shine、shimmer、spring_chevron；对 crate 内给 Tier 三档与 paradigm 的 Spec，转出 caret 的 CaretMotion、CaretViewport（光标动画的四角弹簧）。
// [POS]: foundation 层唯一的动效入口。三档地基 + 命名范式：令牌给具名转场，入口给五个动词，减弱动效按通道生效。只有 motion 读系统减弱动效设置，业务只问 shifts / still。生成的登记表以 Transition::tier、Transition::paradigm 与 Transition::exempt 建值，业务只写 transition::<名>、tier::<名>、offset::<名> 与配方名，不写秒数、档、范式与曲线。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 动效：令牌给具名转场，入口给五个动词，减弱动效按通道生效。
//!
//! 五个动词按「时间归谁」选：
//! - 元素的 keyed state 持时间：[`tween`]（目标会变、曲线由登记表定）、[`fade`]（显隐的透明度）、[`reveal`]（浮层的进与退：不透明度与位移进度）、[`spring`]（来回切的几何，保速度）、[`presence`]（换页，退场保身份）。
//! - 挂载持时间：[`MotionExt`] 的配方（入场、抖、呼吸），与循环 [`cycle`]、[`spinner`]。
//! - 模型持时间：值类型 [`Clip`] 或 [`since`]（光场、点赞迸发）。

mod caret;
mod clip;
mod control;
mod pace;
mod paradigm;
mod recipes;
mod spring;
mod tween;

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui_kit::{Animation, App, SpringConfig};

use crate::foundation::tokens::motion as M;

/// 曲线表（ease::<名>）、大端转场登记表（transition::<名>，令牌源 motion.transitions 与 motion.exceptions）与位移（offset::<名>，motion.offset）
pub use crate::foundation::tokens::motion::{ease, offset, transition};
pub(crate) use caret::{CaretMotion, CaretViewport};
pub use clip::{Clip, since};
pub use control::{Control, control};
pub use pace::{paced_interval, request_paced_frame};
pub(crate) use paradigm::Spec;
pub use recipes::{Enter, MotionExt, Recipe, shimmer, shine, spin, spinner, spring_chevron};
pub use spring::{Drive, Spring, bouncy, damped_spring, layout, spring, spring_value};
pub use tween::{Layer, Push, fade, presence, reveal, settling, tween};

/// CellCode 动效三档与命名范式直引别名：所有值均源自生成的 transition 登记表
pub mod tier {
    use super::{Transition, transition};

    pub const QUICK: Transition = transition::QUICK;
    pub const FADE_IN: Transition = transition::FADE_IN;
    pub const GROW: Transition = transition::GROW;
    pub const PANEL: Transition = transition::PANEL;
    pub const CONTROL: Transition = transition::CONTROL;
    pub const MENU: Transition = transition::MENU;
    pub const MODAL: Transition = transition::MODAL;
    pub const MODAL_CLOSE: Transition = transition::MODAL.close();
    pub const PAGE: Transition = transition::PAGE;
    pub const SIDEBAR: Transition = transition::LAYOUT;
}

/// 全应用共享的单调时钟秒数（条纹滚动、三点波动、着色器相位同源，避免各自持有独立起点）
pub fn elapsed_secs() -> f32 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_secs_f32()
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 三档：web 的 quick · base · panel，同值的令牌 motion.web 与 motion.spring
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 动效的档：档定时长与弹簧。只在 motion 与生成的登记表里可见，业务以 transition::<名> 取转场
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tier {
    Quick,
    Base,
    Panel,
}

impl Tier {
    /// 这一档的秒数（motion.web × speed）
    pub(crate) const fn secs(self) -> f32 {
        match self {
            Tier::Quick => M::QUICK,
            Tier::Base => M::BASE,
            Tier::Panel => M::PANEL,
        }
    }

    /// 这一档的弹簧 [刚度, 阻尼系数, 质量]：临界阻尼，从静止走单位一步恰在档的秒数里落定（motion.spring 解出的三个数）
    pub(crate) const fn spring(self) -> [f32; 3] {
        match self {
            Tier::Quick => M::SPRING_QUICK,
            Tier::Base => M::SPRING_BASE,
            Tier::Panel => M::SPRING_PANEL,
        }
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 转场：一个名字 = 一档（或登记的例外秒数）+ 一条曲线，或入场与退场两组命名范式
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 三次贝塞尔曲线的四个数（CSS cubic-bezier 的 x1, y1, x2, y2），只以名取 ease::<名>
pub type Ease = [f32; 4];

/// 具名转场：入场 open 与退场 close 两组 Spec（秒数、曲线、弹簧、快出初速）。值只由生成的登记表建，业务以 transition::<名> 取。
/// 落档与例外的两组相同、零初速、曲线不过冲；挂范式的入场带微过冲，退场是 bounce 0 的那组（CellCode Slot 的进退两名）
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transition {
    open: Spec,
    close: Spec,
}

impl Transition {
    /// 落档的转场（motion.transitions）：秒数与弹簧随档
    #[allow(private_interfaces)] // Tier 只给生成物用，业务拿不到也不必拿到
    pub const fn tier(tier: Tier, ease: Ease) -> Self {
        let leg = Spec::new(tier.secs(), ease, tier.spring(), 0.);
        Self {
            open: leg,
            close: leg,
        }
    }

    /// 挂范式的转场（motion.transitions 的 paradigm 与 close）：入场走 open，退场走 close
    pub(crate) const fn paradigm(open: Spec, close: Spec) -> Self {
        Self { open, close }
    }

    /// 不落档的例外（motion.exceptions）：登记的具名秒数，弹簧回退 base 档
    pub const fn exempt(secs: f32, ease: Ease) -> Self {
        let leg = Spec::new(secs, ease, Tier::Base.spring(), 0.);
        Self {
            open: leg,
            close: leg,
        }
    }

    /// 退场那一程：两组都换成 close。浮层合上、页退出时取它（reveal 已按开合自取）
    pub const fn close(self) -> Self {
        Self {
            open: self.close,
            close: self.close,
        }
    }

    /// 走满这一名（入场）的秒数
    pub const fn secs(self) -> f32 {
        self.open.secs()
    }

    /// 进度 x（0..1）处的值：挂范式的入场在 1 附近微过冲，位移与缩放用它
    pub fn ease(self, x: f32) -> f32 {
        self.open.ease(x)
    }

    /// 进度 x 处的值夹到 0..1：透明度与遮罩用它，过冲永不让它越界
    pub fn ease_clamped(self, x: f32) -> f32 {
        self.open.ease_clamped(x)
    }

    /// 这一名的弹簧：落档的取档的临界弹簧，挂范式的取范式的 bouncy 弹簧，例外项回退 base 档
    pub fn spring(self) -> SpringConfig {
        self.open.spring()
    }

    /// 快出初速：目标一变且静止，弹簧起速 = 行程 × launch；落档与例外为 0
    pub(crate) const fn launch(self) -> f32 {
        self.open.launch()
    }

    /// 这一名的限时动画：走满秒数，曲线随名（配方用）
    pub fn animation(self) -> Animation {
        self.open.animation()
    }
}

impl From<Transition> for SpringConfig {
    fn from(t: Transition) -> Self {
        t.spring()
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 循环：周期读各自的令牌，帧率封顶 STEP_FPS
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 循环与分步动效的帧率上限（帧率与画面变化相称）。
/// 呼吸、起伏、转圈、涟漪与骨架扫光都是缓变的透明度或小位移，30 帧看不出台阶；不逐 vsync 重画整窗。
pub const STEP_FPS: f32 = 30.;

/// 循环一趟 secs 秒、全应用同一相位的动画（GPUI repeat_synced）：同屏几处一起转、一起扫，不各闪各的。帧率封顶 STEP_FPS
pub fn cycle(secs: f32) -> Animation {
    Animation::new(Duration::from_secs_f32(secs))
        .repeat_synced()
        .with_max_fps(STEP_FPS)
}

/// 重读系统的「减弱动态效果」。gpui-kit 启动时读一次，不订阅变化；macOS 改了由 NSWorkspace 通知中心发通知，access 的订阅收到即调它
pub fn follow_system(cx: &mut App) {
    gpui_kit::base::apply_system_reduce_motion(cx);
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 减弱动效的通道：只有 motion 读系统设置，件与页只问这两个通道（ast-grep motion-reduce-entry-rust 守着）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 几何通道：位移、缩放、拖尾与镜头滑行这一帧走不走。减弱动效时答 false，宿主一步到位
pub fn shifts(cx: &App) -> bool {
    !cx.reduce_motion()
}

/// 持续效果通道：循环、舞台、粉尘与逐段长字停不停。减弱动效时答 true，宿主画静止态
pub fn still(cx: &App) -> bool {
    cx.reduce_motion()
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 曲线
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// CSS cubic-bezier(x1, y1, x2, y2) 的 y(x)：牛顿法解 t（与 web segmented 的 bezier 同式）
pub fn bezier(e: Ease, x: f32) -> f32 {
    let [x1, y1, x2, y2] = e;
    if x <= 0. {
        return 0.;
    }
    if x >= 1. {
        return 1.;
    }
    let at = |t: f32, a: f32, b: f32| {
        ((1. - 3. * b + 3. * a) * t + (3. * b - 6. * a)) * t * t + 3. * a * t
    };
    let slope = |t: f32, a: f32, b: f32| {
        3. * (1. - 3. * b + 3. * a) * t * t + 2. * (3. * b - 6. * a) * t + 3. * a
    };
    let mut t = x;
    for _ in 0..8 {
        let dx = at(t, x1, x2) - x;
        let d = slope(t, x1, x2);
        if dx.abs() < 1e-6 || d.abs() < 1e-6 {
            break;
        }
        t -= dx / d;
    }
    at(t.clamp(0., 1.), y1, y2)
}
