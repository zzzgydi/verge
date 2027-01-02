// [INPUT]: 依赖 cell-ui-fx 的 bake_particle_rays、ParticleRaysParams、PARTICLE_RAYS_DEFAULT_COUNT 与 PARTICLE_RAYS_MAX_WAVES；依赖同层 mod 的唯一暗卡管线（CardDriver、CardRegistry、card_budget、capped_bake_size、card_layout、mount_card_entity、check_card_active、paint_card_surface、spawn_card_bake、spawn_card_wake 与 tone_rgb）；依赖 gpui-kit（Element、IntoElement、Entity、Hitbox、RenderImage、Subscription、Window、App、MouseMoveEvent、MouseDownEvent、MouseUpEvent）；依赖 foundation::{Tone, palette}。
// [OUTPUT]: 提供 ParticleRays（GPUI 原生暗卡粉色光束微尘背景元素，默认 palette::MEDIA_STAGE 暗底 + palette::NEON 光束 + palette::NEON_PALE 微尘）、DEFAULT_PARTICLE_COUNT 与 set_active（显式活动闸，失活即停表并释放离屏 RenderImage）。
// [POS]: effects 层的暗卡光束微尘背景，供桌面端 Lucy 指纹人设卡使用，1:1 对译 iOS Effects/CCParticleRays.swift 与 cell-ui/shaders/glsl/ccparticlerays/。生命周期、可见性、功耗预算与纹理回收全由同层 mod 唯一管线承托；默认非交互零拦截，绝不挡住宿主卡片点击。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 暗卡粉色光束微尘背景（1:1 对译 iOS `CCParticleRays` 与 `cell-ui/shaders/glsl/ccparticlerays/`）。

use std::sync::Arc;
use std::time::Instant;

use cell_ui_fx::{
    PARTICLE_RAYS_DEFAULT_COUNT, PARTICLE_RAYS_MAX_WAVES, ParticleRaysParams, bake_particle_rays,
};
use gpui_kit::*;

use super::{
    CardDriver, CardRegistry, capped_bake_size, card_budget, card_layout, check_card_active,
    mount_card_entity, paint_card_surface, spawn_card_bake, spawn_card_wake, tone_rgb,
};
use crate::foundation::{Tone, palette as c};

/// 桌面暗卡默认微尘粒数（按卡片分辨率与 CPU 功耗预算折算）
pub const DEFAULT_PARTICLE_COUNT: usize = PARTICLE_RAYS_DEFAULT_COUNT;

const MAX_PARTICLES: usize = 16_500;
const ORIGIN_X: f32 = 0.5;
const SPARKLE: f32 = 1.0;
const HOVER_RADIUS: f32 = 0.16;
const RIPPLE_STRENGTH: f32 = 1.0;
const RIPPLE_SPEED: f32 = 1.0;
const INTRO_DURATION: f32 = 1.6;
const MAX_DT: f32 = 0.05;

/// 同步全部光束微尘暗卡的活动状态：`false` 立即停表并释放缓存 `RenderImage`，`true` 唤醒可见卡片
pub fn set_active(active: bool, cx: &mut App) {
    CardRegistry::<ParticleRaysState>::set_active(
        active,
        |state| state.driver.last_tick = None,
        ParticleRaysState::deactivate,
        cx,
    );
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 公开元素构造器：默认暗卡粉色光束微尘，铺满父容器，非交互零拦截
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 原生 GPUI 暗卡粉色光束微尘背景元素（默认 `palette::MEDIA_STAGE` 暗底 + `palette::NEON` / `palette::NEON_PALE`）
pub struct ParticleRays {
    id: ElementId,
    color: Tone,
    particle_color: Tone,
    background: Option<Tone>,
    intensity: f32,
    spread: f32,
    length: f32,
    ray_count: f32,
    particle_count: usize,
    speed: f32,
    intro: bool,
    interactive: bool,
    paused: bool,
}

impl ParticleRays {
    /// 构造一张默认暗卡粉色光束微尘背景（须给稳定 `ElementId` 以绑定挂载态与纹理回收）
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            color: c::NEON,
            particle_color: c::NEON_PALE,
            background: Some(c::MEDIA_STAGE),
            intensity: 1.0,
            spread: 1.0,
            length: 1.0,
            ray_count: 12.0,
            particle_count: DEFAULT_PARTICLE_COUNT,
            speed: 1.0,
            intro: true,
            interactive: false,
            paused: false,
        }
    }

    pub fn paused(mut self, paused: bool) -> Self {
        self.paused = paused;
        self
    }

    pub fn color(mut self, tone: Tone) -> Self {
        self.color = tone;
        self
    }

    pub fn particle_color(mut self, tone: Tone) -> Self {
        self.particle_color = tone;
        self
    }

    /// 覆盖底色令牌（默认 `Some(palette::MEDIA_STAGE)`；`None` 输出透明光束层）
    pub fn background(mut self, background: Option<Tone>) -> Self {
        self.background = background;
        self
    }

    pub fn intensity(mut self, intensity: f32) -> Self {
        self.intensity = intensity.max(0.0);
        self
    }

    pub fn spread(mut self, spread: f32) -> Self {
        self.spread = spread.max(0.01);
        self
    }

    pub fn length(mut self, length: f32) -> Self {
        self.length = length.max(0.01);
        self
    }

    pub fn ray_count(mut self, ray_count: f32) -> Self {
        self.ray_count = ray_count.max(1.0);
        self
    }

    /// 微尘基础粒数（0..=16_500，受设备功耗档位按比例折算）
    pub fn particle_count(mut self, particle_count: usize) -> Self {
        self.particle_count = particle_count.min(MAX_PARTICLES);
        self
    }

    pub fn speed(mut self, speed: f32) -> Self {
        self.speed = speed.max(0.0);
        self
    }

    pub fn intro(mut self, intro: bool) -> Self {
        self.intro = intro;
        self
    }

    /// 被动指针闪烁与点击涟漪（默认 false；开启后亦不拦截宿主卡片点击）
    pub fn interactive(mut self, interactive: bool) -> Self {
        self.interactive = interactive;
        self
    }
}

impl IntoElement for ParticleRays {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 挂载态：光束微尘时钟、开场揭示涟漪与共享 CardDriver
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

#[derive(Clone, PartialEq)]
struct StaticKey {
    width: u32,
    height: u32,
    tint: [u32; 3],
    dust: [u32; 3],
    background: Option<[u32; 3]>,
    intensity_bits: u32,
    spread_bits: u32,
    length_bits: u32,
    ray_count_bits: u32,
    particle_count: usize,
}

impl StaticKey {
    fn from_params(p: &ParticleRaysParams) -> Self {
        Self {
            width: p.width,
            height: p.height,
            tint: [p.tint[0].to_bits(), p.tint[1].to_bits(), p.tint[2].to_bits()],
            dust: [
                p.dust_color[0].to_bits(),
                p.dust_color[1].to_bits(),
                p.dust_color[2].to_bits(),
            ],
            background: p
                .background
                .map(|b| [b[0].to_bits(), b[1].to_bits(), b[2].to_bits()]),
            intensity_bits: p.intensity.to_bits(),
            spread_bits: p.spread.to_bits(),
            length_bits: p.length.to_bits(),
            ray_count_bits: p.ray_count.to_bits(),
            particle_count: p.particle_count,
        }
    }
}

struct ParticleRaysState {
    time: f32,
    clock: f32,
    reveal: f32,
    last_intro_enabled: bool,
    pointer_x: f32,
    pointer_y: f32,
    target_x: f32,
    target_y: f32,
    pointer_active: bool,
    pointer_strength: f32,
    waves: Vec<[f32; 4]>,
    driver: CardDriver<StaticKey>,
}

impl ParticleRaysState {
    fn new(intro_enabled: bool, paused: bool, subs: Vec<Subscription>) -> Self {
        Self {
            time: 0.0,
            clock: 0.0,
            reveal: if intro_enabled && !paused { 0.0 } else { 1.0 },
            last_intro_enabled: intro_enabled,
            pointer_x: 0.0,
            pointer_y: 0.0,
            target_x: 0.0,
            target_y: 0.0,
            pointer_active: false,
            pointer_strength: 0.0,
            waves: Vec::new(),
            driver: CardDriver::new(subs),
        }
    }

    fn driver_mut(&mut self) -> &mut CardDriver<StaticKey> {
        &mut self.driver
    }

    fn deactivate(&mut self) -> Option<Arc<RenderImage>> {
        self.pointer_active = false;
        self.driver.deactivate()
    }

    fn append_ripple(&mut self, x: f32, y: f32, strength: f32) {
        if strength <= 0.0 {
            return;
        }
        if self.waves.len() >= PARTICLE_RAYS_MAX_WAVES {
            self.waves.remove(0);
        }
        self.waves.push([x, y, 0.0, strength]);
    }

    fn touch_down(&mut self, x: f32, y: f32, w: f32, h: f32, static_only: bool) {
        let (safe_w, safe_h) = (w.max(1.0), h.max(1.0));
        let (nx, ny) = (x / safe_w, y / safe_h);
        if !(0.0..=1.0).contains(&nx) || !(0.0..=1.0).contains(&ny) {
            return;
        }
        if !self.pointer_active {
            self.pointer_x = nx;
            self.pointer_y = ny;
        }
        self.target_x = nx;
        self.target_y = ny;
        self.pointer_active = true;
        if !static_only {
            self.append_ripple(nx * (safe_w / safe_h), ny, RIPPLE_STRENGTH);
        }
    }

    fn touch_move(&mut self, x: f32, y: f32, w: f32, h: f32, inside: bool) {
        let (safe_w, safe_h) = (w.max(1.0), h.max(1.0));
        let (nx, ny) = (x / safe_w, y / safe_h);
        if !inside || !(0.0..=1.0).contains(&nx) || !(0.0..=1.0).contains(&ny) {
            self.pointer_active = false;
            return;
        }
        if !self.pointer_active {
            self.pointer_x = nx;
            self.pointer_y = ny;
        }
        self.target_x = nx;
        self.target_y = ny;
        self.pointer_active = true;
    }

    fn touch_end(&mut self) {
        self.pointer_active = false;
    }

    fn step(&mut self, dt: f32, aspect: f32, spec: &ParticleRays, static_only: bool) -> bool {
        let length = spec.length;
        let speed = spec.speed;
        let intro_enabled = spec.intro;
        let interactive = spec.interactive;
        if !intro_enabled {
            self.reveal = 1.0;
        } else if !self.last_intro_enabled {
            self.reveal = 0.0;
        }
        self.last_intro_enabled = intro_enabled;

        if static_only {
            self.reveal = 1.0;
            self.waves.clear();
            self.pointer_strength = 0.0;
            return false;
        }

        let hovering = interactive && self.pointer_active && SPARKLE > 0.0 && HOVER_RADIUS > 0.0;
        self.clock += dt;
        self.time += dt * speed;

        let follow = 1.0 - (-dt * 22.0).exp();
        self.pointer_x += (self.target_x - self.pointer_x) * follow;
        self.pointer_y += (self.target_y - self.pointer_y) * follow;

        let target = if hovering { SPARKLE } else { 0.0 };
        let rate = if target > 0.0 { 18.0 } else { 10.0 };
        self.pointer_strength += (target - self.pointer_strength) * (1.0 - (-dt * rate).exp());

        let step = dt * RIPPLE_SPEED.max(0.01);
        for w in &mut self.waves {
            w[2] += step;
        }
        self.waves.retain(|w| w[2] <= 2.2);

        let previous = self.reveal;
        self.reveal = if intro_enabled {
            (self.reveal + dt / INTRO_DURATION.max(0.1)).min(1.0)
        } else {
            1.0
        };
        if intro_enabled && previous < 0.46 && self.reveal >= 0.46 {
            self.append_ripple(ORIGIN_X * aspect, length * 0.075, RIPPLE_STRENGTH);
        }

        speed > 0.0
            || self.reveal < 1.0
            || !self.waves.is_empty()
            || hovering
            || self.pointer_strength > 0.001
    }

    fn build_params(
        &self,
        spec: &ParticleRays,
        size: (u32, u32),
        colors: ([f32; 3], [f32; 3], Option<[f32; 3]>),
        particle_count: usize,
    ) -> ParticleRaysParams {
        let (bw, bh) = size;
        let (tint, dust_color, background) = colors;
        let aspect = (bw.max(1) as f32) / (bh.max(1) as f32);
        let mut waves = [[0.0; 4]; PARTICLE_RAYS_MAX_WAVES];
        let wave_count = self.waves.len().min(PARTICLE_RAYS_MAX_WAVES);
        for (slot, wave) in waves.iter_mut().zip(self.waves.iter().take(wave_count)) {
            *slot = *wave;
        }
        ParticleRaysParams {
            width: bw,
            height: bh,
            time: self.time,
            clock: self.clock,
            reveal: self.reveal,
            tint,
            dust_color,
            background,
            intensity: spec.intensity,
            spread: spec.spread,
            length: spec.length,
            ray_count: spec.ray_count,
            particle_count,
            light: false,
            pointer: [
                self.pointer_x * aspect,
                self.pointer_y,
                (HOVER_RADIUS * aspect.min(1.0)).max(0.0001),
                self.pointer_strength,
            ],
            waves,
            wave_count,
        }
    }
}

impl Element for ParticleRays {
    type RequestLayoutState = ();
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (card_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        _: &mut App,
    ) -> Self::PrepaintState {
        // 默认不插命中盒，绝不拦宿主卡片点按；开启 interactive 时仅作被动观察
        self.interactive
            .then(|| window.insert_hitbox(bounds, HitboxBehavior::Normal))
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(global_id) = id else {
            return;
        };
        let view = window.current_view();
        let (intro_enabled, initial_paused) = (self.intro, self.paused);
        let entity = mount_card_entity(
            global_id,
            view,
            ParticleRaysState::driver_mut,
            |subs| ParticleRaysState::new(intro_enabled, initial_paused, subs),
            window,
            cx,
        );

        if !check_card_active(
            &entity,
            bounds,
            self.background,
            ParticleRaysState::deactivate,
            window,
            cx,
        ) {
            return;
        }

        let budget = card_budget(self.paused, window, cx);
        let bake_size = capped_bake_size(
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
            window.scale_factor(),
            budget,
        );
        let aspect = (bake_size.0.max(1) as f32) / (bake_size.1.max(1) as f32);
        let budgeted_particles = ((self.particle_count as f32) * budget.particle_scale)
            .round()
            .clamp(0.0, MAX_PARTICLES as f32) as usize;
        let colors = (
            tone_rgb(self.color, cx),
            tone_rgb(self.particle_color, cx),
            self.background.map(|tone| tone_rgb(tone, cx)),
        );

        if self.interactive {
            if let Some(hit) = hitbox.clone() {
                attach_pointer(&entity, hit, bounds, budget.static_only, window);
            }
        }

        let now = Instant::now();
        let (front, bake_job, next_wait) = entity.update(cx, |state, _| {
            let dt = state.driver.tick_dt(now, budget.static_only, MAX_DT);
            let keep_running = state.step(dt, aspect, self, budget.static_only);
            let params = state.build_params(self, bake_size, colors, budgeted_particles);
            let key = StaticKey::from_params(&params);
            let (front, ticket, wait) = state.driver.plan(now, key, budget, keep_running);
            (front, ticket.map(|(k, s)| (params, k, s)), wait)
        });

        paint_card_surface(bounds, front, self.background, window, cx);

        if let Some((params, key, settled)) = bake_job {
            spawn_card_bake(
                &entity,
                view,
                key,
                settled,
                ParticleRaysState::driver_mut,
                move || bake_particle_rays(&params),
                cx,
            );
        }
        if let Some(wait) = next_wait {
            spawn_card_wake(&entity, view, wait, ParticleRaysState::driver_mut, cx);
        }
    }
}

fn attach_pointer(
    entity: &Entity<ParticleRaysState>,
    hit: Hitbox,
    bounds: Bounds<Pixels>,
    static_only: bool,
    window: &mut Window,
) {
    let view = window.current_view();
    let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));

    let weak_move = entity.downgrade();
    let watch_move = hit.clone();
    window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture || static_only {
            return;
        }
        let inside = watch_move.is_hovered(window);
        let lx = f32::from(e.position.x - bounds.origin.x);
        let ly = f32::from(e.position.y - bounds.origin.y);
        let changed = weak_move
            .update(cx, |state, _| {
                let was = state.pointer_active;
                state.touch_move(lx, ly, w, h, inside);
                inside || was
            })
            .unwrap_or(false);
        if changed {
            cx.notify(view);
        }
    });

    let weak_down = entity.downgrade();
    window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture
            || e.button != MouseButton::Left
            || !hit.is_hovered(window)
        {
            return;
        }
        let lx = f32::from(e.position.x - bounds.origin.x);
        let ly = f32::from(e.position.y - bounds.origin.y);
        let _ = weak_down.update(cx, |state, _| {
            state.touch_down(lx, ly, w, h, static_only);
        });
        if !static_only {
            cx.notify(view);
        }
    });

    let weak_up = entity.downgrade();
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture {
            let _ = weak_up.update(cx, |state, _| state.touch_end());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_PARTICLE_COUNT, ParticleRays};
    use crate::foundation::palette as c;
    use core::prelude::v1::test;

    #[test]
    fn particle_rays_defaults_use_dark_stage_and_pink_design_tokens() {
        let el = ParticleRays::new("test-rays");
        assert_eq!(el.color, c::NEON);
        assert_eq!(el.particle_color, c::NEON_PALE);
        assert_eq!(el.background, Some(c::MEDIA_STAGE));
        assert_eq!(el.particle_count, DEFAULT_PARTICLE_COUNT);
        assert!(!el.interactive);
        assert!(!el.paused);
    }

    #[test]
    fn particle_rays_builders_clamp_safe_ranges() {
        let el = ParticleRays::new("test-rays-clamp")
            .paused(true)
            .intensity(-1.0)
            .spread(0.0)
            .length(0.0)
            .ray_count(0.0)
            .particle_count(99_999)
            .speed(-3.0)
            .background(None);
        assert!(el.paused);
        assert_eq!(el.intensity, 0.0);
        assert_eq!(el.spread, 0.01);
        assert_eq!(el.length, 0.01);
        assert_eq!(el.ray_count, 1.0);
        assert_eq!(el.particle_count, 16_500);
        assert_eq!(el.speed, 0.0);
        assert_eq!(el.background, None);
    }
}
