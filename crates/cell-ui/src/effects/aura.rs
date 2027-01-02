// [INPUT]: 依赖 cell-ui-fx 的 bake_aura（1/8 分辨率逐像素 BGRA 烘焙核），foundation::motion 的 Clip、still（减弱动效持续效果通道）与例外转场 transition::AURA_IN · AURA_OUT（秒数即 auth 的 auraIn · auraOut，曲线 ease::AURA），gpui-kit（Global、EntityId、RenderImage、canvas、Window::current_view、AppContext::background_spawn、AsyncApp 与后台定时器、drop_image），image 的 Frame、RgbaImage（GPUI 自己那一份），foundation 的 palette 四色与 theme 的 ink。
// [OUTPUT]: 提供 rise、fall 与 layer。rise 让全屏光场自底向上铺开，fall 收起；layer 是壳每帧挂在根上的一层，不在场即 None。
// [POS]: effects 层的全屏光场，问 Lucy 的呼出光效，web effects/aura 与 iOS CCAura 的桌面一端。GPUI 没有自定义着色器：后台执行器委托 cell-ui-fx 按 1/8 分辨率逐像素算光场帧（三团解析高斯绕各自抖动的中心转，四层依次盖色，自底向上铺开），包成位图；主线程只贴上一帧并放大到铺满（双缓冲）。24fps：不逐 vsync 要帧，新帧烘好即 notify，没在烘时定一只闹钟到下一拍；减弱动效且入退走完即零帧。入退是一段 Clip：时间归模型，rise · fall 从此刻值起走满一段，曲线由转场带的 ease::AURA 经 bezier 求。用完即停：进度到 0 即卸下位图、不再续帧，色团时钟归零。开合态是进程级一份，壳只挂 layer；换一份根视图即从头来。减弱动效时色团定格，只走进度。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 全屏光场：问 Lucy 的呼出光效，与 iOS CCAura、GLSL aura.frag 同配方。

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::*;
use image::{Frame, RgbaImage};

use crate::foundation::motion::{self, Clip, transition};
use crate::foundation::{palette as c, theme::ink};

// 后台烘焙光场的节拍，不是界面帧率
const FPS: f32 = 24.;

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 开合态：进程级一份。壳只挂 layer，入口只调 rise / fall
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 光场的跨帧态：入退的片段、色团时钟的零点、贴着的那一帧、是否有一帧在算、上一拍起烘的时刻
struct AuraState {
    /// 铺开的进度 0..1：rise 走向 1，fall 走向 0
    clip: Clip,
    /// 第一次升起时定；收起走完即归零，下一次从头转
    epoch: Option<Instant>,
    front: Option<Arc<RenderImage>>,
    baking: bool,
    last: Option<Instant>,
    /// 已定了一只到下一拍的闹钟：不叠第二只
    waking: bool,
    /// 贴着的那一帧烘于入退走完之后：减弱动效时它即终态，不再要帧
    settled: bool,
    /// 挂它的那一份根视图：壳换一份（登出再登录）即从头来，不沿用上一份的铺开态
    view: Option<EntityId>,
}

impl Default for AuraState {
    fn default() -> Self {
        Self {
            clip: Clip::settled(0.),
            epoch: None,
            front: None,
            baking: false,
            last: None,
            waking: false,
            settled: false,
            view: None,
        }
    }
}

impl Global for AuraState {}

/// 此刻在不在场（动着或还没收尽）。收尽即归零色团时钟：片段停在 0 且不动，下一次升起从头转
fn advance(state: &mut AuraState, now: Instant) -> bool {
    let shown = state.clip.moving(now) || state.clip.at(now) > 0.;
    if !shown {
        state.epoch = None;
    }
    shown
}

/// 铺开：从此刻的进度走向 1，走 transition::AURA_IN。已经铺满再叫只续命
pub fn rise(cx: &mut App) {
    let state = cx.default_global::<AuraState>();
    let now = Instant::now();
    if state.clip.at(now) >= 1. && !state.clip.moving(now) {
        return;
    }
    state.epoch.get_or_insert(now);
    state.clip.to(1., transition::AURA_IN, now);
    cx.refresh_windows();
}

/// 收起：从此刻的进度走向 0，走 transition::AURA_OUT。已经收起再叫不做
pub fn fall(cx: &mut App) {
    let state = cx.default_global::<AuraState>();
    let now = Instant::now();
    if state.clip.at(now) <= 0. && !state.clip.moving(now) {
        return;
    }
    state.clip.to(0., transition::AURA_OUT, now);
    cx.refresh_windows();
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 烘焙：委托零依赖叶 crate cell-ui-fx 在后台执行器算像素缓冲，再包装成 GPUI 的位图
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 按（宽高、时刻、进度、四色）算一帧光场，包装为 GPUI RenderImage
fn bake(size: (f32, f32), time: f32, progress: f32, colors: [[f32; 3]; 4]) -> Arc<RenderImage> {
    let frame = cell_ui_fx::bake_aura(size, time, progress, colors);
    let buffer = RgbaImage::from_raw(frame.width, frame.height, frame.bgra)
        .unwrap_or_else(|| RgbaImage::new(frame.width, frame.height));
    Arc::new(RenderImage::new(vec![Frame::new(buffer)]))
}

/// 四色：天空 · 蓝 · 紫 · 金（令牌源的 palette aura 四色）
fn colors(cx: &App) -> [[f32; 3]; 4] {
    [c::AURA_SKY, c::AURA_PINK, c::AURA_MINT, c::AURA_GOLD].map(|tone| {
        let rgb = ink(tone, cx).to_rgb();
        [rgb.r, rgb.g, rgb.b]
    })
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 贴帧：主线程只把上一帧放大到铺满，同时至多一帧在算
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 壳根上的一层：不在场即 None。在场的帧往上贴图、按 24fps 起烘，并在还有进度时续下一帧
pub fn layer(window: &Window, cx: &mut App) -> Option<AnyElement> {
    let view = window.current_view();
    let active = {
        let now = Instant::now();
        let state = cx.default_global::<AuraState>();
        // 换了一份根视图（登出再登录）：没有正在走的入退就归零，不把上一份的铺开态带过来
        if state.view != Some(view) {
            state.view = Some(view);
            if !state.clip.moving(now) {
                state.clip = Clip::settled(0.);
                state.epoch = None;
            }
        }
        advance(state, now)
    };
    if !active {
        let old = cx.default_global::<AuraState>().front.take();
        if let Some(image) = old {
            cx.drop_image(image, None);
        }
        return None;
    }
    Some(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| paint(bounds, window, cx),
        )
        .absolute()
        .size_full()
        .into_any_element(),
    )
}

fn paint(bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    if w <= 0. || h <= 0. {
        return;
    }
    let now = Instant::now();
    let reduced = motion::still(cx);
    let active = {
        let state = cx.default_global::<AuraState>();
        advance(state, now)
    };
    if !active {
        // 收起走完：卸下位图，不再续帧
        let old = cx.default_global::<AuraState>().front.take();
        if let Some(image) = old {
            cx.drop_image(image, None);
        }
        return;
    }
    let (progress, time) = {
        let state = cx.default_global::<AuraState>();
        let time = if reduced {
            0.
        } else {
            state.epoch.map_or(0., |e| (now - e).as_secs_f32())
        };
        (state.clip.at(now), time)
    };
    // 贴上一帧：形对得上（整窗）即放大铺满；新帧没到就继续贴旧的（落后一拍）
    if let Some(image) = cx.default_global::<AuraState>().front.clone() {
        let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
    }
    // 1/24 秒到且没有在烘，就烘下一帧
    let start = {
        let state = cx.default_global::<AuraState>();
        let due = state
            .last
            .is_none_or(|t| (now - t).as_secs_f32() >= 1. / FPS);
        if !state.baking && due {
            state.baking = true;
            state.last = Some(now);
            state.settled = !state.clip.moving(now);
            true
        } else {
            false
        }
    };
    if start {
        let view = window.current_view();
        let tones = colors(cx);
        let work = cx.background_spawn(async move { bake((w, h), time, progress, tones) });
        cx.spawn(async move |cx: &mut AsyncApp| {
            let image = work.await;
            let (old, discarded) = cx.update(|cx| {
                let state = cx.default_global::<AuraState>();
                state.baking = false;
                // 烘的这几帧里可能已经收尽：这一帧不要了
                if !advance(state, Instant::now()) {
                    (None, Some(image))
                } else {
                    (state.front.replace(image), None)
                }
            });
            if let Some(image) = discarded {
                cx.update(|cx| cx.drop_image(image, None));
            }
            if let Some(image) = old {
                cx.update(|cx| cx.drop_image(image, None));
            }
            cx.update(|cx| cx.notify(view));
        })
        .detach();
    }
    // 画面只在新帧到时变：不逐 vsync 要帧。新帧到即 notify（上面）；没在烘而画面还会变（入退在走、色团在转）就定一只闹钟到下一拍。
    // 减弱动效且贴着的已是走完后烘的那一帧：画面定格，零帧
    let view = window.current_view();
    let wait = {
        let state = cx.default_global::<AuraState>();
        let still = reduced && !state.clip.moving(now) && state.settled && state.front.is_some();
        if state.baking || state.waking || still {
            None
        } else {
            state.waking = true;
            let since = state.last.map_or(0., |t| (now - t).as_secs_f32());
            Some(Duration::from_secs_f32((1. / FPS - since).max(0.)))
        }
    };
    if let Some(wait) = wait {
        cx.spawn(async move |cx: &mut AsyncApp| {
            cx.background_executor().timer(wait).await;
            cx.update(|cx| {
                cx.default_global::<AuraState>().waking = false;
                cx.notify(view);
            });
        })
        .detach();
    }
}
