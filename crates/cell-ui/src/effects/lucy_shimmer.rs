// [INPUT]: 依赖 cell-ui-fx 的 bake_lucy_shimmer（1/4 分辨率逐像素 BGRA 烘焙核），foundation::motion 的 still（减弱动效通道），gpui-kit（Global、RenderImage、canvas、AppContext::background_spawn、AsyncApp、drop_image、Window::is_window_active），image 的 Frame、RgbaImage，foundation 的 palette（NEON_PALE · NEON · NEON_LIGHT · AURA_PINK）与 theme::ink。
// [OUTPUT]: 提供 replay、set_active、set_calm、animating 与 layer。replay 每次打开 Lucy 面板时从 elapsed=0 重播 0→2.75s 粉色涌起与 45° 菱格微符流光；set_active 同步面板开合并在收起时卸载位图归零 CPU/GPU；set_calm 在输入打字态切至更短更弱的平静微光；animating 告知壳的 board_cache 在入场绽放期间不锁死缓存；layer 挂在 Lucy 输入栏背后。
// [POS]: effects 层的 Lucy 面板输入栏下方入场流光呼吸光效，1:1 对译 web effects/lucy-aura.tsx（INPUT_SHIMMER_FRAG）与 iOS Shaders/CCLucyAura.metal。后台委托 cell-ui-fx 按 1/4 分辨率逐像素烘焙：0→0.52s 涌起、0.52→1.45s 峰值绽放、1.45→2.75s 落定为 0.24 轻柔常驻底光（3.2s 后自动静止定帧放行视图缓存，0% 闲置占用）；打字平静态缩高降强、窗失焦或减弱动效停帧省电。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! Lucy 输入栏下方入场粉色流光与 45° 菱格微符绽放（1:1 对译 iOS CCLucyAura.metal / web INPUT_SHIMMER_FRAG）。

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::*;
use image::{Frame, RgbaImage};

use crate::foundation::{motion, palette as c, theme::ink};

/// 入场绽放期帧率（0..3.2s 顺滑 24fps）
const ACTIVE_FPS: f32 = 24.;
/// 入场绽放总时长（秒）：0→0.52s 涌起，0.52→1.45s 峰值，1.45→2.75s 落定，3.2s 定帧进入 0% 闲置缓存态
const BURST_SECS: f32 = 3.2;
/// 常规入场绽放层高（逻辑像素）
const BURST_HEIGHT: f32 = 184.;
/// 打字平静态缩短后的层高（逻辑像素）
const CALM_HEIGHT: f32 = 112.;
/// 打字平静态削弱后的不透明度
const CALM_OPACITY: f32 = 0.55;

#[derive(Clone, Copy, Debug, PartialEq)]
struct ShimmerMetrics {
    visible: bool,
    height: f32,
    opacity: f32,
    animating: bool,
    should_wake: bool,
    bake_elapsed: f32,
    done_burst: bool,
}

fn shimmer_metrics(
    active: bool,
    calm: bool,
    still: bool,
    window_active: bool,
    elapsed_secs: f32,
    settled: bool,
) -> ShimmerMetrics {
    if !active {
        return ShimmerMetrics {
            visible: false,
            height: 0.,
            opacity: 0.,
            animating: false,
            should_wake: false,
            bake_elapsed: BURST_SECS,
            done_burst: true,
        };
    }
    let elapsed = elapsed_secs.max(0.);
    let done_burst = still || calm || elapsed >= BURST_SECS;
    let animating = !still && !calm && (!settled || elapsed < BURST_SECS);
    let should_wake = window_active && !done_burst;
    ShimmerMetrics {
        visible: true,
        height: if calm { CALM_HEIGHT } else { BURST_HEIGHT },
        opacity: if calm { CALM_OPACITY } else { 1.0 },
        animating,
        should_wake,
        bake_elapsed: if done_burst { BURST_SECS } else { elapsed },
        done_burst,
    }
}

struct LucyShimmerState {
    active: bool,
    calm: bool,
    epoch: Option<Instant>,
    front: Option<Arc<RenderImage>>,
    baking: bool,
    last: Option<Instant>,
    waking: bool,
    settled: bool,
    last_dark: Option<bool>,
    last_calm: Option<bool>,
}

impl Default for LucyShimmerState {
    fn default() -> Self {
        Self {
            active: true,
            calm: false,
            epoch: None,
            front: None,
            baking: false,
            last: None,
            waking: false,
            settled: false,
            last_dark: None,
            last_calm: None,
        }
    }
}

impl Global for LucyShimmerState {}

/// 每次打开 Lucy 面板时调用：从 elapsed=0 完整重播 0→2.75s 粉色入场涌起与微符绽放
pub fn replay(cx: &mut App) {
    let state = cx.default_global::<LucyShimmerState>();
    state.active = true;
    state.epoch = Some(Instant::now());
    state.settled = false;
    state.last = None;
    cx.refresh_windows();
}

/// 同步 Lucy 面板开合态：从关切开自动 replay；关闭时释放位图归零内存与帧率
pub fn set_active(active: bool, cx: &mut App) {
    let state = cx.default_global::<LucyShimmerState>();
    let was_active = state.active;
    state.active = active;
    if active {
        if !was_active || state.epoch.is_none() {
            state.epoch = Some(Instant::now());
            state.settled = false;
            state.last = None;
            cx.refresh_windows();
        }
    } else {
        state.epoch = None;
        state.settled = false;
        state.waking = false;
        if let Some(old) = state.front.take() {
            cx.drop_image(old, None);
        }
    }
}

/// 切换打字平静态：平静态缩高降强且不播涌动帧，离开后保持静息态不重播爆发
pub fn set_calm(calm: bool, cx: &mut App) {
    let state = cx.default_global::<LucyShimmerState>();
    if state.calm == calm {
        return;
    }
    state.calm = calm;
    state.settled = false;
    cx.refresh_windows();
}

/// 入场绽放是否仍在播帧：壳的 board_cache 在此期间暂停锁定 Lucy 面板视图缓存，3.2s 落定或进入平静态后自动恢复缓存
pub fn animating(cx: &App) -> bool {
    let still = motion::still(cx);
    let Some(state) = cx.try_global::<LucyShimmerState>() else {
        return false;
    };
    let elapsed = state
        .epoch
        .map_or(0., |t0| t0.elapsed().as_secs_f32());
    shimmer_metrics(state.active, state.calm, still, true, elapsed, state.settled).animating
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 烘焙：委托零依赖叶 crate cell-ui-fx 逐像素算缓冲，再包装为 GPUI RenderImage
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

fn bake(
    size: (f32, f32),
    elapsed: f32,
    dark: bool,
    still: bool,
    tones: [[f32; 3]; 4],
) -> Arc<RenderImage> {
    let frame = cell_ui_fx::bake_lucy_shimmer(size, elapsed, dark, still, tones);
    let buffer = RgbaImage::from_raw(frame.width, frame.height, frame.bgra)
        .unwrap_or_else(|| RgbaImage::new(frame.width, frame.height));
    Arc::new(RenderImage::new(vec![Frame::new(buffer)]))
}

fn tones(cx: &App) -> [[f32; 3]; 4] {
    [c::NEON_PALE, c::NEON, c::NEON_LIGHT, c::AURA_PINK].map(|tone| {
        let rgb = ink(tone, cx).to_rgb();
        [rgb.r, rgb.g, rgb.b]
    })
}

/// Lucy 面板输入栏背后的粉色入场流光呼吸层（绝对贴底，不拦指针）
pub fn layer(cx: &mut App) -> Option<AnyElement> {
    let (active, calm) = {
        let state = cx.default_global::<LucyShimmerState>();
        (state.active, state.calm)
    };
    if !active {
        return None;
    }
    let metrics = shimmer_metrics(active, calm, motion::still(cx), true, 0., false);
    Some(
        div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(px(metrics.height))
            .opacity(metrics.opacity)
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| paint(bounds, window, cx),
                )
                .size_full(),
            )
            .into_any_element(),
    )
}

fn paint(bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    if w <= 0. || h <= 0. {
        return;
    }
    let now = Instant::now();
    let still = motion::still(cx);
    let window_active = window.is_window_active();
    let dark = matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    let tone_set = tones(cx);

    let (front, should_bake, metrics) = {
        let state = cx.default_global::<LucyShimmerState>();
        if !state.active {
            return;
        }
        if state.last_dark != Some(dark) || state.last_calm != Some(state.calm) {
            state.last_dark = Some(dark);
            state.last_calm = Some(state.calm);
            state.settled = false;
        }
        let epoch = *state.epoch.get_or_insert(now);
        let elapsed = epoch.elapsed().as_secs_f32();
        let metrics = shimmer_metrics(
            state.active,
            state.calm,
            still,
            window_active,
            elapsed,
            state.settled,
        );
        let interval = Duration::from_secs_f32(1. / ACTIVE_FPS);
        let due = state
            .last
            .is_none_or(|prev| now.saturating_duration_since(prev) >= interval);
        let need_frame = state.front.is_none() || !state.settled;
        let allow_bake = window_active || state.front.is_none();
        let should_bake = allow_bake && !state.baking && need_frame && (due || metrics.done_burst);
        if should_bake {
            state.baking = true;
            state.last = Some(now);
        }
        (state.front.clone(), should_bake, metrics)
    };

    if let Some(img) = front {
        let _ = window.paint_image(bounds, bounds, Corners::default(), img, 0, false);
    }

    if should_bake {
        let view = window.current_view();
        let bake_elapsed = metrics.bake_elapsed;
        let done_burst = metrics.done_burst;
        let bake_still = still || metrics.done_burst;
        let task = cx.background_spawn(async move {
            bake((w, h), bake_elapsed, dark, bake_still, tone_set)
        });
        cx.spawn(async move |cx: &mut AsyncApp| {
            let image = task.await;
            let _ = cx.update(|cx| {
                let (old, discard) = {
                    let state = cx.default_global::<LucyShimmerState>();
                    state.baking = false;
                    if !state.active {
                        (None, Some(image))
                    } else {
                        if done_burst {
                            state.settled = true;
                        }
                        (state.front.replace(image), None)
                    }
                };
                if let Some(img) = discard {
                    cx.drop_image(img, None);
                    return;
                }
                if let Some(old) = old {
                    cx.drop_image(old, None);
                }
                cx.notify(view);
                cx.refresh_windows();
            });
        })
        .detach();
    }

    if metrics.should_wake {
        let view = window.current_view();
        let state = cx.default_global::<LucyShimmerState>();
        if !state.waking {
            state.waking = true;
            let wait = Duration::from_secs_f32(1. / ACTIVE_FPS);
            cx.spawn(async move |cx: &mut AsyncApp| {
                cx.background_executor().timer(wait).await;
                let _ = cx.update(|cx| {
                    let state = cx.default_global::<LucyShimmerState>();
                    state.waking = false;
                    if state.active {
                        cx.notify(view);
                        cx.refresh_windows();
                    }
                });
            })
            .detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BURST_SECS, shimmer_metrics};

    #[test]
    fn inactive_state_hides_and_halts_animation() {
        let m = shimmer_metrics(false, false, false, true, 0.2, false);
        assert!(!m.visible);
        assert!(!m.animating);
        assert!(!m.should_wake);
        assert_eq!(m.height, 0.);
        assert_eq!(m.opacity, 0.);
    }

    #[test]
    fn calm_typing_mode_is_shorter_weaker_and_settled() {
        let burst = shimmer_metrics(true, false, false, true, 0.8, false);
        let calm = shimmer_metrics(true, true, false, true, 0.8, false);
        assert!(burst.visible && calm.visible);
        assert!(calm.height < burst.height);
        assert!(calm.opacity < burst.opacity);
        assert!(burst.animating && burst.should_wake);
        assert!(!calm.animating && !calm.should_wake);
        assert!(calm.done_burst);
        assert_eq!(calm.bake_elapsed, BURST_SECS);
    }

    #[test]
    fn reduced_motion_and_background_window_pause_waking() {
        let reduced = shimmer_metrics(true, false, true, true, 0.5, false);
        assert!(reduced.visible);
        assert!(!reduced.animating);
        assert!(!reduced.should_wake);
        assert!(reduced.done_burst);

        let unfocused = shimmer_metrics(true, false, false, false, 0.5, false);
        assert!(unfocused.visible);
        assert!(!unfocused.should_wake);

        let settled = shimmer_metrics(true, false, false, true, BURST_SECS + 0.1, true);
        assert!(settled.visible);
        assert!(!settled.animating);
        assert!(!settled.should_wake);
    }
}
