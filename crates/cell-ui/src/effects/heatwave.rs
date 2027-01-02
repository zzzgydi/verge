// [INPUT]: 依赖 cell-ui-fx 的 bake_heatwave、HeatwaveParams、HeatwaveSource、heatwave_source_placement、HEATWAVE_MAX_COLORS 与 HEATWAVE_MAX_WAVES；依赖同层 mod 的唯一暗卡管线（CardDriver、CardRegistry、card_budget、capped_bake_size、card_layout、mount_card_entity、check_card_active、paint_card_surface、spawn_card_bake、spawn_card_wake 与 tone_rgb）；依赖 gpui-kit（Element、IntoElement、Entity、Hitbox、RenderImage、Subscription、Window、App、MouseMoveEvent、MouseDownEvent、MouseUpEvent）；依赖 foundation::{Tone, palette}。
// [OUTPUT]: 提供 Heatwave（GPUI 原生暗卡粉色热浪背景元素，默认 palette::MEDIA_STAGE 暗底 + 五档粉色令牌色带）、HeatwaveSource 与 set_active（显式活动闸，失活即停表并释放离屏 RenderImage）。
// [POS]: effects 层的暗卡热浪背景，供桌面端 Lucy 指纹记忆卡使用，1:1 对译 iOS Effects/CCHeatwave.swift 与 cell-ui/shaders/glsl/ccheatwave/。生命周期、可见性、功耗预算与纹理回收全由同层 mod 唯一管线承托；默认非交互零拦截，绝不挡住宿主卡片点击。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 暗卡粉色热浪背景（1:1 对译 iOS `CCHeatwave` 与 `cell-ui/shaders/glsl/ccheatwave/`）。

use std::sync::Arc;
use std::time::Instant;

use cell_ui_fx::{
    HEATWAVE_MAX_COLORS, HEATWAVE_MAX_WAVES, HeatwaveParams, bake_heatwave,
    heatwave_source_placement,
};
use gpui_kit::*;

use super::{
    CardDriver, CardRegistry, capped_bake_size, card_budget, card_layout, check_card_active,
    mount_card_entity, paint_card_surface, spawn_card_bake, spawn_card_wake, tone_rgb,
};
use crate::foundation::{Tone, palette as c};

pub use cell_ui_fx::HeatwaveSource;

const INTRO_SECONDS: f32 = 3.4;
const WAVE_SECONDS: f32 = 2.8;
const MAX_DT: f32 = 0.05;
const MOUSE_STRENGTH: f32 = 1.0;

/// Heatwave 默认粉色五档色带（深 → 亮，与 iOS `CCEffectColor.pinkHeatwaveRamp` 同源）
const DEFAULT_PINK_RAMP: [Tone; 5] = [
    c::NEON_DEEP,
    c::NEON_SHADE,
    c::NEON,
    c::NEON_LIGHT,
    c::NEON_PALE,
];

/// 同步全部热浪暗卡的活动状态：`false` 立即停表并释放缓存 `RenderImage`，`true` 唤醒可见卡片
pub fn set_active(active: bool, cx: &mut App) {
    CardRegistry::<HeatwaveState>::set_active(
        active,
        |state| state.driver.last_tick = None,
        HeatwaveState::deactivate,
        cx,
    );
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 公开元素构造器：默认暗卡粉色热浪，铺满父容器，非交互零拦截
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 原生 GPUI 暗卡粉色热浪背景元素（默认 `palette::MEDIA_STAGE` 暗底 + 五档粉色令牌）
pub struct Heatwave {
    id: ElementId,
    colors: Vec<Tone>,
    background: Option<Tone>,
    source: HeatwaveSource,
    spacing: f32,
    spread: f32,
    heat: f32,
    speed: f32,
    intro: bool,
    interactive: bool,
    click_wave: bool,
    paused: bool,
}

impl Heatwave {
    /// 构造一张默认暗卡粉色热浪背景（须给稳定 `ElementId` 以绑定挂载态与纹理回收）
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            colors: Vec::new(),
            background: Some(c::MEDIA_STAGE),
            source: HeatwaveSource::Bottom,
            spacing: 1.0,
            spread: 1.0,
            heat: 1.0,
            speed: 1.0,
            intro: true,
            interactive: false,
            click_wave: true,
            paused: false,
        }
    }

    pub fn paused(mut self, paused: bool) -> Self {
        self.paused = paused;
        self
    }

    pub fn source(mut self, source: HeatwaveSource) -> Self {
        self.source = source;
        self
    }

    pub fn spacing(mut self, spacing: f32) -> Self {
        self.spacing = spacing.clamp(0.2, 4.0);
        self
    }

    pub fn spread(mut self, spread: f32) -> Self {
        self.spread = spread.clamp(0.1, 6.0);
        self
    }

    pub fn heat(mut self, heat: f32) -> Self {
        self.heat = heat.clamp(0.0, 4.0);
        self
    }

    pub fn speed(mut self, speed: f32) -> Self {
        self.speed = speed.clamp(-10.0, 10.0);
        self
    }

    pub fn intro(mut self, intro: bool) -> Self {
        self.intro = intro;
        self
    }

    /// 被动指针暖流与点击波（默认 false；开启后亦不拦截宿主卡片点击）
    pub fn interactive(mut self, interactive: bool) -> Self {
        self.interactive = interactive;
        self
    }

    pub fn click_wave(mut self, click_wave: bool) -> Self {
        self.click_wave = click_wave;
        self
    }

    /// 覆盖色带令牌（空列表自动回退默认五档粉色色带）
    pub fn colors(mut self, colors: Vec<Tone>) -> Self {
        self.colors = colors;
        self
    }

    /// 覆盖底色令牌（默认 `Some(palette::MEDIA_STAGE)`；`None` 输出透明热浪层）
    pub fn background(mut self, background: Option<Tone>) -> Self {
        self.background = background;
        self
    }

    fn resolve_ramp(&self, cx: &App) -> ([[f32; 3]; HEATWAVE_MAX_COLORS], usize) {
        let mut ramp = [[0.0; 3]; HEATWAVE_MAX_COLORS];
        let src: &[Tone] = if self.colors.is_empty() {
            &DEFAULT_PINK_RAMP
        } else {
            &self.colors
        };
        let count = src.len().min(HEATWAVE_MAX_COLORS);
        for (slot, tone) in ramp.iter_mut().zip(src.iter().take(count)) {
            *slot = tone_rgb(*tone, cx);
        }
        (ramp, count)
    }
}

impl IntoElement for Heatwave {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 挂载态：热浪波形物理与共享 CardDriver
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

#[derive(Clone, Copy)]
struct Pulse {
    start: f32,
    strength: f32,
}

#[derive(Clone, PartialEq)]
struct StaticKey {
    width: u32,
    height: u32,
    source: HeatwaveSource,
    spacing_bits: u32,
    spread_bits: u32,
    heat_bits: u32,
    colors: [[u32; 3]; HEATWAVE_MAX_COLORS],
    color_count: usize,
    background: Option<[u32; 3]>,
}

impl StaticKey {
    fn from_params(p: &HeatwaveParams) -> Self {
        Self {
            width: p.width,
            height: p.height,
            source: p.source,
            spacing_bits: p.spacing.to_bits(),
            spread_bits: p.spread.to_bits(),
            heat_bits: p.heat.to_bits(),
            colors: p.colors.map(|c| [c[0].to_bits(), c[1].to_bits(), c[2].to_bits()]),
            color_count: p.color_count,
            background: p
                .background
                .map(|b| [b[0].to_bits(), b[1].to_bits(), b[2].to_bits()]),
        }
    }
}

struct HeatwaveState {
    time: f32,
    flow: f32,
    clock: f32,
    frame: u32,
    surge: f32,
    intro: f32,
    last_intro_enabled: bool,
    pointer_x: f32,
    pointer_y: f32,
    pointer_inside: bool,
    pointer_placed: bool,
    cursor_x: f32,
    cursor_y: f32,
    cursor_glow: f32,
    cursor_energy: f32,
    trail_x: f32,
    trail_y: f32,
    drag_x: f32,
    drag_y: f32,
    waves: Vec<Pulse>,
    driver: CardDriver<StaticKey>,
}

impl HeatwaveState {
    fn new(intro_enabled: bool, paused: bool, subs: Vec<Subscription>) -> Self {
        Self {
            time: 0.0,
            flow: 0.0,
            clock: 0.0,
            frame: 0,
            surge: 0.0,
            intro: if intro_enabled && !paused {
                0.0
            } else {
                INTRO_SECONDS + 1.0
            },
            last_intro_enabled: intro_enabled,
            pointer_x: 0.0,
            pointer_y: 0.0,
            pointer_inside: false,
            pointer_placed: false,
            cursor_x: 0.5,
            cursor_y: 0.5,
            cursor_glow: 0.0,
            cursor_energy: 0.0,
            trail_x: 0.5,
            trail_y: 0.5,
            drag_x: 0.0,
            drag_y: 0.0,
            waves: Vec::new(),
            driver: CardDriver::new(subs),
        }
    }

    fn driver_mut(&mut self) -> &mut CardDriver<StaticKey> {
        &mut self.driver
    }

    fn deactivate(&mut self) -> Option<Arc<RenderImage>> {
        self.pointer_inside = false;
        self.pointer_placed = false;
        self.driver.deactivate()
    }

    fn touch_down(&mut self, x: f32, y: f32, w: f32, h: f32, click_wave: bool, static_only: bool) {
        let (safe_w, safe_h) = (w.max(1.0), h.max(1.0));
        if !self.pointer_placed && self.cursor_glow < 0.05 {
            self.cursor_x = x / safe_w;
            self.cursor_y = 1.0 - y / safe_h;
            self.trail_x = self.cursor_x;
            self.trail_y = self.cursor_y;
        }
        self.pointer_x = x;
        self.pointer_y = y;
        self.pointer_inside = true;
        self.pointer_placed = true;
        if click_wave && !static_only {
            self.surge = (self.surge + 1.0).min(1.5);
            self.waves.push(Pulse {
                start: self.clock,
                strength: (0.5 + 0.5 * MOUSE_STRENGTH).min(1.5),
            });
            while self.waves.len() > HEATWAVE_MAX_WAVES {
                self.waves.remove(0);
            }
        }
    }

    fn touch_move(&mut self, x: f32, y: f32, w: f32, h: f32, inside: bool) {
        let (safe_w, safe_h) = (w.max(1.0), h.max(1.0));
        if inside && !self.pointer_placed && self.cursor_glow < 0.05 {
            self.cursor_x = x / safe_w;
            self.cursor_y = 1.0 - y / safe_h;
            self.trail_x = self.cursor_x;
            self.trail_y = self.cursor_y;
        }
        self.pointer_x = x;
        self.pointer_y = y;
        self.pointer_inside = inside;
        self.pointer_placed = inside;
    }

    fn touch_end(&mut self) {
        self.pointer_inside = false;
        self.pointer_placed = false;
    }

    fn step(&mut self, dt: f32, view_size: (f32, f32), spec: &Heatwave, static_only: bool) -> bool {
        let (view_w, view_h) = view_size;
        let speed = spec.speed;
        let intro_enabled = spec.intro;
        let interactive = spec.interactive;
        if !intro_enabled {
            self.intro = INTRO_SECONDS + 1.0;
        } else if !self.last_intro_enabled {
            self.intro = 0.0;
        }
        self.last_intro_enabled = intro_enabled;

        if static_only {
            if self.intro < INTRO_SECONDS {
                self.intro = INTRO_SECONDS + 1.0;
            }
            self.waves.clear();
            self.surge = 0.0;
            self.cursor_glow = 0.0;
            self.cursor_energy = 0.0;
            self.drag_x = 0.0;
            self.drag_y = 0.0;
            self.trail_x = self.cursor_x;
            self.trail_y = self.cursor_y;
            return false;
        }

        let aspect = view_w.max(1.0) / view_h.max(1.0);
        self.clock += dt;
        self.frame = (self.frame + 1) % 4096;
        self.intro += dt;
        self.surge *= (-dt / 0.6).exp();
        self.time += dt * speed * (1.0 + self.surge * 2.5);
        self.flow += dt * (0.7 + speed.abs() * 0.3);
        let clock = self.clock;
        self.waves.retain(|p| clock - p.start < WAVE_SECONDS);

        let active_ptr = interactive && self.pointer_inside;
        let glow_goal = if active_ptr { 1.0 } else { 0.0 };
        if dt > 0.0 {
            if active_ptr {
                let px = self.pointer_x / view_w.max(1.0);
                let py = 1.0 - self.pointer_y / view_h.max(1.0);
                let follow = 1.0 - (-dt / 0.06).exp();
                let step_x = (px - self.cursor_x) * follow;
                let step_y = (py - self.cursor_y) * follow;
                self.cursor_x += step_x;
                self.cursor_y += step_y;
                let pace = (step_x * aspect).hypot(step_y) / dt;
                self.cursor_energy +=
                    ((pace * 0.8).min(1.0) - self.cursor_energy) * (1.0 - (-dt / 0.25).exp());
            } else {
                self.cursor_energy *= (-dt / 0.4).exp();
            }
            let lag = 1.0 - (-dt / 0.22).exp();
            self.trail_x += (self.cursor_x - self.trail_x) * lag;
            self.trail_y += (self.cursor_y - self.trail_y) * lag;
            let limit = 0.035 * MOUSE_STRENGTH.min(2.0) * self.cursor_glow;
            let pull_x = (self.cursor_x - self.trail_x) * 0.7;
            let pull_y = (self.cursor_y - self.trail_y) * 0.7;
            let pull = (pull_x * aspect).hypot(pull_y);
            let scale = if pull > limit && pull > 0.0 {
                limit / pull
            } else {
                1.0
            };
            self.drag_x = pull_x * scale;
            self.drag_y = pull_y * scale;
            let tau = if active_ptr { 0.3 } else { 0.55 };
            self.cursor_glow += (glow_goal - self.cursor_glow) * (1.0 - (-dt / tau).exp());
        }

        let settling = (self.cursor_x - self.trail_x).hypot(self.cursor_y - self.trail_y) > 0.0005
            || self.cursor_energy > 0.002
            || (glow_goal - self.cursor_glow).abs() > 0.002;
        speed.abs() > 1e-4 || self.intro < INTRO_SECONDS || !self.waves.is_empty() || settling
    }

    fn build_params(
        &self,
        spec: &Heatwave,
        size: (u32, u32),
        palette: ([[f32; 3]; HEATWAVE_MAX_COLORS], usize),
        background: Option<[f32; 3]>,
    ) -> HeatwaveParams {
        let (bw, bh) = size;
        let (colors, color_count) = palette;
        let aspect = (bw.max(1) as f32) / (bh.max(1) as f32);
        let (ox, oy, _, scale) = heatwave_source_placement(spec.source, aspect);
        let lens = self.cursor_glow * (0.1 * MOUSE_STRENGTH).min(0.3);
        let warmth = self.cursor_glow * MOUSE_STRENGTH * (0.28 + 0.5 * self.cursor_energy);

        let ramp = (self.intro / INTRO_SECONDS).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - ramp) * (1.0 - ramp);
        let intro_x = if ramp >= 1.0 { 1000.0 } else { -0.6 + eased * 10.6 };
        let intro_y = if ramp >= 1.0 { 0.0 } else { 1.0 - eased };

        let mut waves = [[0.0; 2]; HEATWAVE_MAX_WAVES];
        for (slot, pulse) in waves.iter_mut().zip(self.waves.iter()) {
            let age = (self.clock - pulse.start).max(0.0);
            let life = (1.0 - age / WAVE_SECONDS).clamp(0.0, 1.0);
            *slot = [-0.4 + age * 3.8, 0.7 * life.powf(1.6) * pulse.strength];
        }

        HeatwaveParams {
            width: bw,
            height: bh,
            time: self.time,
            seed: self.frame,
            colors,
            color_count,
            background,
            source: spec.source,
            spacing: spec.spacing,
            spread: spec.spread,
            heat: spec.heat,
            shimmer: 0.0,
            flow: self.flow,
            fade: 0.0,
            opacity: 1.0,
            cursor: [
                (self.cursor_x - ox) * aspect * scale,
                (self.cursor_y - oy) * scale,
                warmth,
                lens,
            ],
            drag: [self.drag_x * aspect * scale, self.drag_y * scale],
            intro: [intro_x, intro_y],
            waves,
        }
    }
}

impl Element for Heatwave {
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
            HeatwaveState::driver_mut,
            |subs| HeatwaveState::new(intro_enabled, initial_paused, subs),
            window,
            cx,
        );

        if !check_card_active(&entity, bounds, self.background, HeatwaveState::deactivate, window, cx)
        {
            return;
        }

        let budget = card_budget(self.paused, window, cx);
        let view_size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let bake_size = capped_bake_size(view_size.0, view_size.1, window.scale_factor(), budget);
        let ramp = self.resolve_ramp(cx);
        let bg_rgb = self.background.map(|tone| tone_rgb(tone, cx));

        if self.interactive {
            if let Some(hit) = hitbox.clone() {
                self.attach_pointer(&entity, hit, bounds, budget.static_only, window);
            }
        }

        let now = Instant::now();
        let (front, bake_job, next_wait) = entity.update(cx, |state, _| {
            let dt = state.driver.tick_dt(now, budget.static_only, MAX_DT);
            let keep_running = state.step(dt, view_size, self, budget.static_only);
            let params = state.build_params(self, bake_size, ramp, bg_rgb);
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
                HeatwaveState::driver_mut,
                move || bake_heatwave(&params),
                cx,
            );
        }
        if let Some(wait) = next_wait {
            spawn_card_wake(&entity, view, wait, HeatwaveState::driver_mut, cx);
        }
    }
}

impl Heatwave {
    fn attach_pointer(
        &self,
        entity: &Entity<HeatwaveState>,
        hit: Hitbox,
        bounds: Bounds<Pixels>,
        static_only: bool,
        window: &mut Window,
    ) {
        let view = window.current_view();
        let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let click_wave = self.click_wave;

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
                    let was = state.pointer_inside;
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
                state.touch_down(lx, ly, w, h, click_wave, static_only);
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
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_PINK_RAMP, Heatwave, HeatwaveSource};
    use crate::foundation::palette as c;
    use core::prelude::v1::test;

    #[test]
    fn heatwave_defaults_use_dark_stage_and_pink_design_tokens() {
        let el = Heatwave::new("test-heatwave");
        assert_eq!(el.background, Some(c::MEDIA_STAGE));
        assert_eq!(el.source, HeatwaveSource::Bottom);
        assert!(!el.interactive);
        assert!(!el.paused);
        assert_eq!(
            DEFAULT_PINK_RAMP,
            [c::NEON_DEEP, c::NEON_SHADE, c::NEON, c::NEON_LIGHT, c::NEON_PALE]
        );
    }

    #[test]
    fn heatwave_builders_clamp_safe_ranges() {
        let el = Heatwave::new("test-heatwave-clamp")
            .paused(true)
            .spacing(0.0)
            .spread(99.0)
            .heat(-2.0)
            .speed(42.0)
            .background(None);
        assert!(el.paused);
        assert_eq!(el.spacing, 0.2);
        assert_eq!(el.spread, 6.0);
        assert_eq!(el.heat, 0.0);
        assert_eq!(el.speed, 10.0);
        assert_eq!(el.background, None);
    }
}
