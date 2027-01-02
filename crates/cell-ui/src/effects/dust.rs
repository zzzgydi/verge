// [INPUT]: 依赖 Instant、GPUI 截帧与绘制接口、motion::still 和 dust 令牌。
// [OUTPUT]: 提供区域采集、DustBurst、DustStage 和 layer。TOTAL_DURATION、active_phase 与 particle_age 定义批次和逐列计时。
// [POS]: effects 粉尘舞台。消息从 GPU 截帧取色。Lucy 画布按相同的起飞窗采样时间。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 粉尘溶解（纯 GPU 截帧 + 无状态解析式实例粒，与 iOS CCDust.metal 同构）。

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use gpui_kit::*;

use crate::foundation::motion;
use crate::foundation::tokens::dust as D;

/// 桌面是否具备 GPU 粉尘管线（Metal / DirectX 11）；Linux 跳过动画直接落定业务回调
const GPU_DUST_SUPPORTED: bool = cfg!(any(target_os = "macos", target_os = "windows"));
/// 整批必尽的秒数：最右列在 sweep 秒内起飞完毕，再经 lifetime_max / time_scale 燃尽
pub const TOTAL_DURATION: f32 = D::SWEEP_SECONDS + D::LIFETIME_MAX / D::TIME_SCALE;

/// 每批粉尘独立采样。超时批次在恢复绘制的首帧释放。
pub fn active_phase(start: Instant, now: Instant) -> Option<f32> {
    let elapsed = now.saturating_duration_since(start).as_secs_f32();
    (elapsed < TOTAL_DURATION).then_some(elapsed)
}

/// 起飞窗内速度线性递增。column 是当前块的列号除以列数。
pub fn particle_age(phase: f32, column: f32) -> f32 {
    const SWEEP: f32 = D::SWEEP_SECONDS / (1.0 + D::SWEEP_WINDOW);
    const RAMP: f32 = SWEEP * D::SWEEP_WINDOW;
    let elapsed = (phase - SWEEP * column).max(0.0);
    if elapsed < RAMP {
        D::TIME_SCALE * 0.5 * elapsed * elapsed / RAMP
    } else {
        D::TIME_SCALE * (elapsed - 0.5 * RAMP)
    }
}

/// 粉尘飘向：删除向上飘，撤回向下沉。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DustDirection {
    /// 删除：向上飘散（Y 朝下坐标系里重力取正，公式 -0.5 * g * τ² 向上）
    Up,
    /// 撤回：向下沉落（公式 -0.5 * (-g) * τ² 向下）
    Down,
}

impl DustDirection {
    /// 着色器 motion.w 的有符号重力：Up 为 +GRAVITY（向上加速），Down 为 -GRAVITY（向下加速）
    fn gravity(self) -> f32 {
        match self {
            Self::Up => D::GRAVITY,
            Self::Down => -D::GRAVITY,
        }
    }
}

/// 屏上一块可化粉尘的区域：紧贴内容外沿的逻辑像素框与四角圆角半径（tl · tr · br · bl）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DustRegion {
    pub bounds: Bounds<Pixels>,
    pub corner_radii: [f32; 4],
}

impl DustRegion {
    /// 四角同圆角的区域（媒体相册、文件卡、任务卡等）
    pub fn uniform(bounds: Bounds<Pixels>, radius: f32) -> Self {
        let r = radius.max(0.0);
        Self {
            bounds,
            corner_radii: [r, r, r, r],
        }
    }
}

/// 宿主每帧维护的区域簿：按消息行键存 1..N 个槽位（槽号区分同条消息内的头气泡、相册、语音、文件、正文气泡）
pub type DustTraces = Rc<RefCell<HashMap<SharedString, Vec<(u8, DustRegion)>>>>;

/// 写入或更新一条消息某个槽位的屏上区域；框与圆角未变时不重写。
pub fn record_trace(traces: &DustTraces, key: &SharedString, slot: u8, region: DustRegion) {
    if region.bounds.size.width <= px(0.) || region.bounds.size.height <= px(0.) {
        return;
    }
    let mut map = traces.borrow_mut();
    let entry = map.entry(key.clone()).or_default();
    if let Some((_, existing)) = entry.iter_mut().find(|(s, _)| *s == slot) {
        if *existing != region {
            *existing = region;
        }
    } else {
        entry.push((slot, region));
    }
}

/// 取出一条消息的全部屏上区域（按槽号排序并移除记录）。
pub fn take_traces(traces: &DustTraces, key: &str) -> Vec<DustRegion> {
    let Some(mut slots) = traces.borrow_mut().remove(key) else {
        return Vec::new();
    };
    slots.sort_by_key(|(s, _)| *s);
    slots.into_iter().map(|(_, r)| r).collect()
}

/// 按逻辑宽高求不超 `max_particles` 的网格 `(cols, rows)`：常态 1pt 一格，超大元素自动按 √(area/max) 放大格距。
pub fn dust_grid(width: f32, height: f32, max_particles: u32) -> (u32, u32) {
    let w = width.max(1.0);
    let h = height.max(1.0);
    let cap = max_particles.max(1) as u64;
    let mut pitch = D::PITCH.max(0.5);
    let area = w * h;
    if area / (pitch * pitch) > cap as f32 {
        pitch = (area / cap as f32).sqrt();
    }
    loop {
        let cols = ((w / pitch).ceil() as u32).max(1);
        let rows = ((h / pitch).ceil() as u32).max(1);
        if (cols as u64) * (rows as u64) <= cap {
            return (cols, rows);
        }
        pitch *= 1.02;
    }
}

/// 裁切后的四角圆角：上沿被滚动裁掉时清零顶角，下沿被裁掉时清零底角，左右同理。
fn clipped_corner_radii(
    orig: Bounds<Pixels>,
    captured: Bounds<Pixels>,
    radii: [f32; 4],
) -> [f32; 4] {
    let eps = 0.5;
    let ox: f32 = orig.origin.x.into();
    let oy: f32 = orig.origin.y.into();
    let ow: f32 = orig.size.width.into();
    let oh: f32 = orig.size.height.into();
    let cx: f32 = captured.origin.x.into();
    let cy: f32 = captured.origin.y.into();
    let cw: f32 = captured.size.width.into();
    let ch: f32 = captured.size.height.into();
    let top_cut = (cy - oy) > eps;
    let left_cut = (cx - ox) > eps;
    let bottom_cut = ((oy + oh) - (cy + ch)) > eps;
    let right_cut = ((ox + ow) - (cx + cw)) > eps;
    [
        if top_cut || left_cut { 0.0 } else { radii[0] },
        if top_cut || right_cut { 0.0 } else { radii[1] },
        if bottom_cut || right_cut {
            0.0
        } else {
            radii[2]
        },
        if bottom_cut || left_cut {
            0.0
        } else {
            radii[3]
        },
    ]
}

fn next_seed() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(0xC311_D057);
    let s = NEXT.fetch_add(0x9E37_79B9, Ordering::Relaxed);
    s ^ (s >> 16)
}

type FrameHook = Box<dyn FnOnce(&mut Window, &mut App) + 'static>;

/// 单块已截取的 GPU 纹理切片：持 Arc<DustToken> 期间渲染器保留该局部纹理，落下即自动回收
struct DustSlice {
    token: Arc<DustToken>,
    rect: Bounds<Pixels>,
    corner_radii: [f32; 4],
    cols: u32,
    rows: u32,
    seed: u32,
}

enum BurstState {
    /// 首帧：消息仍在屏上，执行纯 GPU blit 截帧并排程次帧落定删除/撤回
    Capture {
        regions: Vec<DustRegion>,
        on_captured: Option<FrameHook>,
    },
    /// 播放帧：消息已隐藏，120Hz 无状态解析式实例粒飞散
    Playing {
        slices: Vec<DustSlice>,
        started_at: Instant,
    },
}

/// 一批飞散的粉尘（一条消息的 1..N 个块共享同一条扫过节拍与方向）。
pub struct DustBurst {
    direction: DustDirection,
    state: BurstState,
    on_finished: Option<FrameHook>,
}

impl DustBurst {
    /// 构造一批待首帧 GPU 截帧的粉尘。
    pub fn capture(
        regions: Vec<DustRegion>,
        direction: DustDirection,
        on_captured: Option<FrameHook>,
        on_finished: Option<FrameHook>,
    ) -> Self {
        Self {
            direction,
            state: BurstState::Capture {
                regions,
                on_captured,
            },
            on_finished,
        }
    }

    /// 推进并绘制本帧；返回 true 表示仍需下一帧，返回 false 表示已走完可移除。
    fn paint(&mut self, host_bounds: Bounds<Pixels>, window: &mut Window) -> bool {
        match &mut self.state {
            BurstState::Capture {
                regions,
                on_captured,
            } => {
                let mut slices = Vec::with_capacity(regions.len());
                // 每块预算均分 MAX_PARTICLES，保证多块消息合计数不越上限
                let per_slice_cap = (D::MAX_PARTICLES / (regions.len().max(1) as u32)).max(1);
                for region in regions.iter() {
                    let mut target = region.bounds;
                    if f32::from(target.size.height) > D::MAX_HEIGHT {
                        target.size.height = px(D::MAX_HEIGHT);
                    }
                    let token = DustToken::new();
                    if let Some(captured) = window.paint_dust_capture(token.clone(), target) {
                        let (cols, rows) = dust_grid(
                            f32::from(captured.size.width),
                            f32::from(captured.size.height),
                            per_slice_cap,
                        );
                        let corner_radii =
                            clipped_corner_radii(region.bounds, captured, region.corner_radii);
                        slices.push(DustSlice {
                            token,
                            rect: captured,
                            corner_radii,
                            cols,
                            rows,
                            seed: next_seed(),
                        });
                    }
                }
                if let Some(hook) = on_captured.take() {
                    window.on_next_frame(hook);
                }
                if slices.is_empty() {
                    if let Some(hook) = self.on_finished.take() {
                        window.on_next_frame(hook);
                    }
                    return false;
                }
                self.state = BurstState::Playing {
                    slices,
                    started_at: Instant::now(),
                };
                true
            }
            BurstState::Playing { slices, started_at } => {
                let Some(phase) = active_phase(*started_at, Instant::now()) else {
                    if let Some(hook) = self.on_finished.take() {
                        window.on_next_frame(hook);
                    }
                    return false;
                };
                let gravity = self.direction.gravity();
                for slice in slices.iter() {
                    let uniform = DustUniform {
                        rect: [
                            f32::from(slice.rect.origin.x),
                            f32::from(slice.rect.origin.y),
                            f32::from(slice.rect.size.width),
                            f32::from(slice.rect.size.height),
                        ],
                        clip: [0.0; 4],
                        view: [0.0; 4],
                        grid: [slice.cols, slice.rows, slice.seed, 0],
                        timing: [phase, D::SWEEP_SECONDS, D::SWEEP_WINDOW, D::TIME_SCALE],
                        motion: [D::SPEED_MIN, D::SPEED_MAX, D::SPEED_SCALE, gravity],
                        life: [D::LIFETIME_MIN, D::LIFETIME_MAX, D::FADE, 0.0],
                        corner_radii: slice.corner_radii,
                    };
                    window.paint_dust_draw(slice.token.clone(), host_bounds, uniform, 1.0);
                }
                true
            }
        }
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 舞台：一个宿主一份，几批同画，走完即收
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 宿主挂的一层粉尘舞台：管理多批并行的 GPU 截帧与 120Hz 溶解。
#[derive(Default)]
pub struct DustStage {
    bursts: Vec<DustBurst>,
}

impl DustStage {
    /// 入队一批待首帧 GPU 截帧的粉尘：
    /// - 减弱动效、无可见区域或非 Metal/DX11 平台时立刻执行 `on_captured` 与 `on_finished`，零延迟落定业务删除/撤回。
    /// - 否则在下一帧（Frame 0）对仍在屏上的元素做纯 GPU blit 截帧，随后在 Frame 1 触发 `on_captured` 隐藏原行并无缝起飞。
    pub fn dissolve(
        &mut self,
        regions: Vec<DustRegion>,
        direction: DustDirection,
        on_captured: impl FnOnce(&mut Window, &mut App) + 'static,
        on_finished: impl FnOnce(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !GPU_DUST_SUPPORTED || motion::still(cx) || regions.is_empty() {
            on_captured(window, cx);
            on_finished(window, cx);
            return;
        }
        self.bursts.push(DustBurst::capture(
            regions,
            direction,
            Some(Box::new(on_captured)),
            Some(Box::new(on_finished)),
        ));
        window.request_animation_frame();
    }

    /// 舞台上没有在飞的粉尘。
    pub fn is_empty(&self) -> bool {
        self.bursts.is_empty()
    }

    /// 画这一帧：还有在走的就要下一帧
    pub fn paint(&mut self, host_bounds: Bounds<Pixels>, window: &mut Window) {
        self.bursts.retain_mut(|b| b.paint(host_bounds, window));
        if !self.bursts.is_empty() {
            window.request_animation_frame();
        }
    }
}

/// 宿主挂的一层画布：铺满宿主，不挡点；截帧与粒按窗口坐标画，宿主的裁剪框即粉尘的边界
pub fn layer(stage: Entity<DustStage>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| stage.update(cx, |s, _| s.paint(bounds, window)),
    )
    .absolute()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::{D, TOTAL_DURATION, active_phase, particle_age};
    use std::time::{Duration, Instant};

    #[test]
    fn each_column_accelerates_then_runs_at_the_token_rate() {
        let sweep = D::SWEEP_SECONDS / (1.0 + D::SWEEP_WINDOW);
        let ramp = sweep * D::SWEEP_WINDOW;
        for column in [0.0, 0.5, 1.0] {
            let at = |elapsed| particle_age(column * sweep + elapsed, column);
            assert_eq!(at(-0.01), 0.0);
            assert_eq!(at(0.0), 0.0);
            assert!((at(ramp / 2.0) - D::TIME_SCALE * ramp / 8.0).abs() < 1e-6);
            assert!((at(ramp) - D::TIME_SCALE * ramp / 2.0).abs() < 1e-6);
            assert!((at(ramp + 0.1) - at(ramp) - D::TIME_SCALE * 0.1).abs() < 1e-6);
            assert!(particle_age(TOTAL_DURATION, column) >= D::LIFETIME_MAX);
        }
    }

    #[test]
    fn batches_expire_by_age_after_an_interrupted_paint() {
        let first = Instant::now();
        let deadline = first + Duration::from_secs_f32(TOTAL_DURATION);
        let second = deadline - Duration::from_millis(25);
        assert_eq!(active_phase(first, first), Some(0.0));
        assert_eq!(
            active_phase(first, first + Duration::from_millis(375)),
            Some(0.375)
        );
        assert_eq!(active_phase(second, first), Some(0.0));
        assert_eq!(active_phase(first, deadline), None);
        assert_eq!(active_phase(second, deadline), Some(0.025));
        assert_eq!(
            active_phase(second, deadline + Duration::from_secs(3)),
            None
        );
    }
}
