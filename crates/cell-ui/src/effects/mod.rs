// [INPUT]: 依赖 foundation、geometry 与 primitives 的 paint；依赖子模块 dust、aura、lucy_shimmer、heatwave、particle_rays、frosted 与 kinetic_scroll；暗卡共享管线依赖 gpui-kit（App、AsyncApp、Bounds、Context、Corners、Edges、Entity、EntityId、Global、GlobalElementId、LayoutId、Length、Pixels、Point、Position、RenderImage、Style、Subscription、Task、ThermalState、WeakEntity、Window、fill、px）、image（Frame、RgbaImage）、foundation::motion::still、foundation::theme::ink 与 foundation::Tone（macOS 另借 objc2 缓存读取 NSProcessInfo.isLowPowerModeEnabled）。
// [OUTPUT]: 提供子模块 dust、aura、lucy_shimmer、heatwave、particle_rays、frosted、kinetic_scroll；向同层暗卡特效提供统一渲染管线与预算（RenderBudget、CardDriver、CardRegistry、card_budget、capped_bake_size、card_layout、mount_card_entity、check_card_active、paint_card_surface、spawn_card_bake、spawn_card_wake、frame_to_image 与 tone_rgb）。
// [POS]: cell-ui 的特效层。粉尘与 web effects/、iOS CCDust 同方程；全屏光场与 web effects/aura、iOS CCAura 同方程；lucy_shimmer 是 Lucy 面板输入栏下方粉色流光呼吸层（对译 web effects/lucy-aura.tsx 与 iOS CCLucyAura.metal）；heatwave 与 particle_rays 共用本模块唯一暗卡表面/生命周期/功耗预算管线（对译 cell-ui/shaders/glsl/{ccheatwave,ccparticlerays} 与 iOS CCHeatwave / CCParticleRays）；磨砂玻璃 frosted 是大端四面律的第四面，照 CellCode 的 glass.rs；kinetic_scroll 是一切纵向滚动面的轻阻尼物理，照 CellCode ui/kinetic_scroll。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 特效：粉尘、全屏光场、Lucy 输入栏流光、暗卡热浪与光束微尘、磨砂玻璃与轻阻尼滚动。

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::{
    App, AppContext, AsyncApp, Bounds, Context, Corners, Edges, Entity, EntityId, Global, GlobalElementId,
    LayoutId, Length, Pixels, Point, Position, RenderImage, Style, Subscription, Task,
    ThermalState, WeakEntity, Window, fill, px,
};
use image::{Frame, RgbaImage};

use crate::foundation::{Tone, motion, theme::ink};

pub mod aura;
pub mod dust;
pub mod frosted;
pub mod heatwave;
pub mod kinetic_scroll;
pub mod lucy_shimmer;
pub mod particle_rays;

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 暗卡特效统一渲染预算：可见帧、窗口失活、系统热状态、低电量模式与减弱动效
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 暗卡像素特效的帧率、离屏分辨率与微尘粒数预算
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RenderBudget {
    /// 目标动画节拍（Hz）；0 表示定帧静止、不预约定时器
    pub fps: f32,
    /// 离屏烘焙单边像素上限
    pub max_dim: u32,
    /// 离屏烘焙总像素上限
    pub max_pixels: u32,
    /// 微尘粒子数量缩放系数
    pub particle_scale: f32,
    /// 是否停在单帧静画（减弱动效、显式暂停、窗口失活或高热压力）
    pub static_only: bool,
}

/// 按减弱动效、显式暂停、窗口活跃态、系统热状态与低电量模式决议渲染预算
pub(super) fn resolve_budget(
    reduced_motion: bool,
    paused: bool,
    window_active: bool,
    thermal: ThermalState,
    low_power: bool,
) -> RenderBudget {
    if reduced_motion
        || paused
        || !window_active
        || matches!(thermal, ThermalState::Serious | ThermalState::Critical)
    {
        return RenderBudget {
            fps: 0.0,
            max_dim: 144,
            max_pixels: 20_736,
            particle_scale: 0.65,
            static_only: true,
        };
    }
    if low_power || matches!(thermal, ThermalState::Fair) {
        return RenderBudget {
            fps: 12.0,
            max_dim: 112,
            max_pixels: 12_544,
            particle_scale: 0.45,
            static_only: false,
        };
    }
    RenderBudget {
        fps: 24.0,
        max_dim: 168,
        max_pixels: 28_224,
        particle_scale: 1.0,
        static_only: false,
    }
}

/// 采集此刻窗口与设备的渲染预算
pub(super) fn card_budget(paused: bool, window: &Window, cx: &App) -> RenderBudget {
    resolve_budget(
        motion::still(cx),
        paused,
        window.is_window_active(),
        cx.thermal_state(),
        low_power_mode(),
    )
}

/// 按逻辑宽高、屏显倍率与功耗预算封顶离屏烘焙像素尺寸（保持宽高比）
pub(super) fn capped_bake_size(
    logical_w: f32,
    logical_h: f32,
    scale_factor: f32,
    budget: RenderBudget,
) -> (u32, u32) {
    let w = logical_w.max(1.0);
    let h = logical_h.max(1.0);
    let base = scale_factor.clamp(1.0, 2.0);
    let max_dim = budget.max_dim.max(1);
    let max_pixels = budget.max_pixels.max(1);
    let dim_cap = (max_dim as f32) / w.max(h);
    let pixel_cap = ((max_pixels as f32) / (w * h)).sqrt();
    let scale = base.min(dim_cap).min(pixel_cap);
    let bw = ((w * scale).round() as u32).clamp(1, max_dim);
    let bh = ((h * scale).round() as u32).clamp(1, max_dim);
    (bw, bh)
}

/// 检查元素框在当前裁剪遮罩与窗口视口内是否真正可见
pub(super) fn is_bounds_visible(bounds: Bounds<Pixels>, window: &Window) -> bool {
    if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
        return false;
    }
    let viewport = Bounds {
        origin: Point::default(),
        size: window.viewport_size(),
    };
    let visible = bounds
        .intersect(&window.content_mask().bounds)
        .intersect(&viewport);
    visible.size.width > px(0.) && visible.size.height > px(0.)
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 暗卡共享表面与生命周期管线（按状态类型 T 分槽注册，唯一一套烘焙/停帧/纹理回收逻辑）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

pub(super) struct CardRegistry<T: 'static> {
    active: bool,
    instances: Vec<WeakEntity<T>>,
}

impl<T: 'static> Default for CardRegistry<T> {
    fn default() -> Self {
        Self {
            active: true,
            instances: Vec::new(),
        }
    }
}

impl<T: 'static> Global for CardRegistry<T> {}

impl<T: 'static> CardRegistry<T> {
    pub fn register(entity: &Entity<T>, cx: &mut App) {
        let reg = cx.default_global::<Self>();
        reg.instances.retain(|w| w.upgrade().is_some());
        reg.instances.push(entity.downgrade());
    }

    pub fn is_active(cx: &App) -> bool {
        cx.try_global::<Self>().map_or(true, |reg| reg.active)
    }

    pub fn set_active(
        active: bool,
        on_activate: fn(&mut T),
        on_deactivate: fn(&mut T) -> Option<Arc<RenderImage>>,
        cx: &mut App,
    ) {
        let live: Vec<Entity<T>> = {
            let reg = cx.default_global::<Self>();
            reg.active = active;
            reg.instances.retain(|w| w.upgrade().is_some());
            reg.instances.iter().filter_map(WeakEntity::upgrade).collect()
        };
        let mut dropped = Vec::new();
        for entity in live {
            let img = entity.update(cx, |state, _| {
                if active {
                    on_activate(state);
                    None
                } else {
                    on_deactivate(state)
                }
            });
            if let Some(img) = img {
                dropped.push(img);
            }
        }
        for img in dropped {
            cx.drop_image(img, None);
        }
        cx.refresh_windows();
    }
}

pub(super) struct CardDriver<K> {
    pub front: Option<Arc<RenderImage>>,
    pub baking: bool,
    pub settled: bool,
    pub last_key: Option<K>,
    pub last_tick: Option<Instant>,
    pub last_bake: Option<Instant>,
    pub bake_task: Option<Task<()>>,
    pub wake_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl<K: PartialEq> CardDriver<K> {
    pub fn new(subs: Vec<Subscription>) -> Self {
        Self {
            front: None,
            baking: false,
            settled: false,
            last_key: None,
            last_tick: None,
            last_bake: None,
            bake_task: None,
            wake_task: None,
            _subs: subs,
        }
    }

    pub fn pause_timers(&mut self) {
        self.wake_task = None;
        self.last_tick = None;
    }

    pub fn deactivate(&mut self) -> Option<Arc<RenderImage>> {
        self.wake_task = None;
        self.bake_task = None;
        self.baking = false;
        self.settled = false;
        self.last_key = None;
        self.last_tick = None;
        self.last_bake = None;
        self.front.take()
    }

    pub fn release(&mut self, cx: &mut App) {
        if let Some(img) = self.deactivate() {
            cx.drop_image(img, None);
        }
    }

    pub fn tick_dt(&mut self, now: Instant, static_only: bool, max_dt: f32) -> f32 {
        if static_only {
            self.last_tick = None;
            0.0
        } else {
            let dt = self
                .last_tick
                .map_or(0.0, |prev| now.saturating_duration_since(prev).as_secs_f32())
                .min(max_dt);
            self.last_tick = Some(now);
            dt
        }
    }

    /// 决定本帧贴图、是否派发新烘焙以及是否预约下一拍定时器
    pub fn plan(
        &mut self,
        now: Instant,
        key: K,
        budget: RenderBudget,
        keep_running: bool,
    ) -> (Option<Arc<RenderImage>>, Option<(K, bool)>, Option<Duration>) {
        let interval = if budget.fps > 0.0 {
            Duration::from_secs_f32(1.0 / budget.fps)
        } else {
            Duration::ZERO
        };
        let key_changed = self.last_key.as_ref() != Some(&key);
        let should_bake = if self.baking {
            false
        } else if budget.static_only {
            self.front.is_none() || !self.settled || key_changed
        } else {
            let due = self
                .last_bake
                .is_none_or(|prev| now.saturating_duration_since(prev) >= interval);
            self.front.is_none() || due || key_changed
        };
        let bake_ticket = if should_bake {
            self.baking = true;
            self.last_bake = Some(now);
            Some((key, budget.static_only))
        } else {
            None
        };
        let next_wait = if !keep_running || budget.static_only {
            self.wake_task = None;
            None
        } else if self.baking || self.wake_task.is_some() {
            None
        } else {
            let elapsed = self
                .last_bake
                .map_or(Duration::ZERO, |prev| now.saturating_duration_since(prev));
            Some(interval.saturating_sub(elapsed))
        };
        (self.front.clone(), bake_ticket, next_wait)
    }

    pub fn finish_bake(
        &mut self,
        image: Arc<RenderImage>,
        key: K,
        settled: bool,
        active: bool,
    ) -> (Option<Arc<RenderImage>>, Option<Arc<RenderImage>>) {
        self.baking = false;
        self.bake_task = None;
        if !active {
            (None, Some(image))
        } else {
            self.settled = settled;
            self.last_key = Some(key);
            (self.front.replace(image), None)
        }
    }
}

/// 铺满父容器的绝对定位卡片布局（与 `LiquidGlassLayer` / `dust::layer` 同式）
pub(super) fn card_layout(window: &mut Window, cx: &mut App) -> LayoutId {
    let mut style = Style::default();
    style.position = Position::Absolute;
    style.inset = Edges::all(Length::Definite(px(0.).into()));
    window.request_layout(style, [], cx)
}

/// 绑定卡片挂载态：从 `element_state` 取出或新建 `Entity<T>`，挂卸载回收、窗口活跃、热压与休眠订阅
pub(super) fn mount_card_entity<T: 'static, K: PartialEq + 'static>(
    global_id: &GlobalElementId,
    view: EntityId,
    driver: fn(&mut T) -> &mut CardDriver<K>,
    init: impl FnOnce(Vec<Subscription>) -> T,
    window: &mut Window,
    cx: &mut App,
) -> Entity<T> {
    window.with_element_state::<Entity<T>, _>(global_id, |prev, window| {
        if let Some(entity) = prev {
            (entity.clone(), entity)
        } else {
            let entity = cx.new(|cx| {
                let subs = card_subscriptions(cx, window, view, driver);
                init(subs)
            });
            CardRegistry::<T>::register(&entity, cx);
            (entity.clone(), entity)
        }
    })
}

fn card_subscriptions<T: 'static, K: PartialEq + 'static>(
    cx: &mut Context<T>,
    window: &mut Window,
    view: EntityId,
    driver: fn(&mut T) -> &mut CardDriver<K>,
) -> Vec<Subscription> {
    cx.on_release(move |state: &mut T, cx| {
        driver(state).release(cx);
    })
    .detach();
    let activation = cx.observe_window_activation(window, move |state, window, cx| {
        driver(state).last_tick = None;
        if window.is_window_active() {
            App::notify(cx, view);
        }
    });
    let thermal = cx.on_thermal_state_change(move |cx| {
        cx.notify(view);
    });
    let weak = cx.weak_entity();
    let sleep = cx.on_system_sleep(move |cx| {
        let _ = weak.update(cx, |state, _| {
            driver(state).pause_timers();
        });
    });
    let wake = cx.on_system_wake(move |cx| {
        cx.notify(view);
    });
    vec![activation, thermal, sleep, wake]
}

/// 不可见或全局失活时立即停表并释放 GPU 纹理；可见但失活时铺纯暗底防白闪
pub(super) fn check_card_active<T: 'static>(
    entity: &Entity<T>,
    bounds: Bounds<Pixels>,
    background: Option<Tone>,
    deactivate: fn(&mut T) -> Option<Arc<RenderImage>>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let visible = is_bounds_visible(bounds, window);
    let active = CardRegistry::<T>::is_active(cx);
    if !visible || !active {
        if let Some(old) = entity.update(cx, |state, _| deactivate(state)) {
            cx.drop_image(old, Some(window));
        }
        if visible {
            if let Some(bg) = background {
                window.paint_quad(fill(bounds, ink(bg, cx)));
            }
        }
        return false;
    }
    true
}

/// 绘制本帧离屏位图，首帧尚未烘好前铺纯暗底（外层 `Surface::clip` 负责超椭圆裁切）
pub(super) fn paint_card_surface(
    bounds: Bounds<Pixels>,
    front: Option<Arc<RenderImage>>,
    background: Option<Tone>,
    window: &mut Window,
    cx: &App,
) {
    if let Some(image) = front {
        let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
    } else if let Some(bg) = background {
        window.paint_quad(fill(bounds, ink(bg, cx)));
    }
}

/// 在后台线程池烘焙一帧并安全回写至 `CardDriver`（通过闭包内 `Context<T>` 读活跃态，绝不借外部 `cx`）
pub(super) fn spawn_card_bake<T, K, F>(
    entity: &Entity<T>,
    view: EntityId,
    key: K,
    settled_on_finish: bool,
    driver: fn(&mut T) -> &mut CardDriver<K>,
    bake_fn: F,
    cx: &mut App,
) where
    T: 'static,
    K: PartialEq + 'static,
    F: FnOnce() -> cell_ui_fx::BakedFrame + Send + 'static,
{
    let weak = entity.downgrade();
    let work = cx.background_spawn(async move { frame_to_image(bake_fn()) });
    let task = cx.spawn(async move |cx: &mut AsyncApp| {
        let image = work.await;
        cx.update(|cx| {
            let (old, discard) = if let Some(entity) = weak.upgrade() {
                entity.update(cx, |state, cx| {
                    let active = CardRegistry::<T>::is_active(cx);
                    driver(state).finish_bake(image, key, settled_on_finish, active)
                })
            } else {
                (None, Some(image))
            };
            if let Some(img) = discard {
                cx.drop_image(img, None);
                return;
            }
            if let Some(old) = old {
                cx.drop_image(old, None);
            }
            cx.notify(view);
        });
    });
    entity.update(cx, |state, _| driver(state).bake_task = Some(task));
}

/// 预约单次节拍定时器；实体卸载或失活时自动取消，不空转
pub(super) fn spawn_card_wake<T: 'static, K: PartialEq + 'static>(
    entity: &Entity<T>,
    view: EntityId,
    wait: Duration,
    driver: fn(&mut T) -> &mut CardDriver<K>,
    cx: &mut App,
) {
    let weak = entity.downgrade();
    let task = cx.spawn(async move |cx: &mut AsyncApp| {
        cx.background_executor().timer(wait).await;
        cx.update(|cx| {
            let alive = weak
                .update(cx, |state, _| {
                    driver(state).wake_task = None;
                })
                .is_ok();
            if alive && CardRegistry::<T>::is_active(cx) {
                cx.notify(view);
            }
        });
    });
    entity.update(cx, |state, _| driver(state).wake_task = Some(task));
}

/// 把 `cell-ui-fx` 烘焙的 BGRA 缓冲包装为 GPUI `RenderImage`
pub(super) fn frame_to_image(frame: cell_ui_fx::BakedFrame) -> Arc<RenderImage> {
    let buffer = RgbaImage::from_raw(frame.width, frame.height, frame.bgra)
        .unwrap_or_else(|| RgbaImage::new(frame.width, frame.height));
    Arc::new(RenderImage::new(vec![Frame::new(buffer)]))
}

/// 将设计系统语义色令牌转为线性着色器输入用 sRGB `[r, g, b]`
pub(super) fn tone_rgb(tone: Tone, cx: &App) -> [f32; 3] {
    let rgb = ink(tone, cx).to_rgb();
    [rgb.r, rgb.g, rgb.b]
}

/// macOS 按秒缓存读取 `NSProcessInfo.processInfo.isLowPowerModeEnabled`；其它平台由 `ThermalState` 控频
#[cfg(target_os = "macos")]
fn low_power_mode() -> bool {
    use std::cell::Cell;

    thread_local! {
        static CACHE: Cell<Option<(Instant, bool)>> = const { Cell::new(None) };
    }
    CACHE.with(|cache| match cache.get() {
        Some((at, on)) if at.elapsed() < Duration::from_secs(1) => on,
        _ => {
            let on = query_macos_low_power();
            cache.set(Some((Instant::now(), on)));
            on
        }
    })
}

#[cfg(target_os = "macos")]
fn query_macos_low_power() -> bool {
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::{msg_send, sel};

    autoreleasepool(|_| {
        let Some(cls) = AnyClass::get(c"NSProcessInfo") else {
            return false;
        };
        // SAFETY: `+[NSProcessInfo processInfo]` 返回进程单例；先检 `respondsToSelector:` 再读 Objective-C BOOL 属性
        unsafe {
            let info: Retained<AnyObject> = msg_send![cls, processInfo];
            let supported: Bool =
                msg_send![&*info, respondsToSelector: sel!(isLowPowerModeEnabled)];
            if !supported.as_bool() {
                return false;
            }
            let enabled: Bool = msg_send![&*info, isLowPowerModeEnabled];
            enabled.as_bool()
        }
    })
}

#[cfg(not(target_os = "macos"))]
fn low_power_mode() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::{
        CardDriver, RenderBudget, ThermalState, capped_bake_size, frame_to_image, resolve_budget,
    };
    use cell_ui_fx::BakedFrame;
    use core::prelude::v1::test;
    use std::time::Instant;

    #[test]
    fn budget_pauses_on_reduced_motion_pause_inactive_and_high_thermal() {
        let normal = resolve_budget(false, false, true, ThermalState::Nominal, false);
        assert!(!normal.static_only);
        assert_eq!(normal.fps, 24.0);

        for b in [
            resolve_budget(true, false, true, ThermalState::Nominal, false),
            resolve_budget(false, true, true, ThermalState::Nominal, false),
            resolve_budget(false, false, false, ThermalState::Nominal, false),
            resolve_budget(false, false, true, ThermalState::Serious, false),
            resolve_budget(false, false, true, ThermalState::Critical, false),
        ] {
            assert!(b.static_only);
            assert_eq!(b.fps, 0.0);
        }
    }

    #[test]
    fn budget_throttles_on_low_power_and_fair_thermal() {
        let low = resolve_budget(false, false, true, ThermalState::Nominal, true);
        let fair = resolve_budget(false, false, true, ThermalState::Fair, false);
        assert_eq!(low, fair);
        assert!(!low.static_only);
        assert_eq!(low.fps, 12.0);
        assert!(low.max_pixels < 28_224);
        assert!(low.particle_scale < 1.0);
    }

    #[test]
    fn bake_size_respects_aspect_and_pixel_caps() {
        let budget = RenderBudget {
            fps: 24.0,
            max_dim: 168,
            max_pixels: 28_224,
            particle_scale: 1.0,
            static_only: false,
        };
        assert_eq!(capped_bake_size(175.0, 175.0, 2.0, budget), (168, 168));
        assert_eq!(capped_bake_size(80.0, 80.0, 1.0, budget), (80, 80));
        let (w, h) = capped_bake_size(400.0, 200.0, 2.0, budget);
        assert_eq!((w, h), (168, 84));
        assert!(w * h <= budget.max_pixels);
    }

    #[test]
    fn card_driver_static_mode_bakes_once_and_schedules_no_timers() {
        let mut driver = CardDriver::<u32>::new(Vec::new());
        let static_budget = resolve_budget(true, false, true, ThermalState::Nominal, false);
        let t0 = Instant::now();

        let (front, ticket, wait) = driver.plan(t0, 7, static_budget, false);
        assert!(front.is_none());
        assert_eq!(ticket, Some((7, true)));
        assert!(wait.is_none());

        let img = frame_to_image(BakedFrame {
            width: 1,
            height: 1,
            bgra: vec![0, 0, 0, 255],
        });
        let (old, discard) = driver.finish_bake(img, 7, true, true);
        assert!(old.is_none());
        assert!(discard.is_none());

        let (front2, ticket2, wait2) = driver.plan(t0, 7, static_budget, false);
        assert!(front2.is_some());
        assert!(ticket2.is_none());
        assert!(wait2.is_none());

        let (_, ticket3, wait3) = driver.plan(t0, 8, static_budget, false);
        assert_eq!(ticket3, Some((8, true)));
        assert!(wait3.is_none());
    }
}
