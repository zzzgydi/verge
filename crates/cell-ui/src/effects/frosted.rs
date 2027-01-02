// [INPUT]: 依赖 gpui-kit（gpui 的 Element、Hitbox、Window::paint_liquid_glass、paint_cutout_drop_shadows、paint_inset_shadows、LiquidGlass、BoxShadow、MouseMoveEvent/MouseDownEvent/MouseUpEvent），foundation 的 palette（CARD、FOREGROUND、INVERSE、AZURE、SCRIM、MEDIA_STAGE）、theme（ink、ink_alpha、is_dark）、tokens（role::material、role::line::HAIRLINE、depth::BTN_GLASS_HOVER、depth::BTN_GLASS_ACTIVE）、access::Access（降低透明度、减弱动效），primitives 的 surface（Look、Rounding、Surface、SurfaceExt）与 skin（floating）。
// [OUTPUT]: 提供 GlassSpec（液态玻璃光学与交互规格：capsule / button / card）、layers / layers_with（液态玻璃底层元素）、reduced（无障碍与 Linux 实心退路）、look（玻璃卡宿主面）、card / dress / surface（把任意容器穿成 Web 同源液态玻璃）。
// [POS]: cell-ui 桌面端唯一的液态玻璃材质实现，逐公式同构移植 cell-ui/web 的 glass-optics.ts + glass.tsx + glass.css：
//        一块液态玻璃在 GPU 单趟片元内完成：物理径向折射位移（超椭圆 L4 / 圆弧）+ blur(8px) + saturate(150%) + 三层体色渐变（144° 线性 + 底部 50% 118% 压暗 + 顶部 76% -20% 天光反射）+ 倒角高光焦散蒙版 ::before（8 段锥面反光 + 鼠标实时追光斑 + 115° 扫光带）+ 1px 切面环绕反光边 ::after；外配镂空外影（绝不透暗玻璃）与玻璃厚度内影。
//        系统开启「降低透明度」或 Linux（wgpu 无 backdrop）时整体退回实心卡 skin::floating；开启「减弱动效」时锁定静态 30° 入射光与 (72%, -16%) 高光落点。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 液态玻璃：与 Web `.cell-liquid-glass`（`glass-optics.ts + glass.tsx + glass.css`）逐公式同构的 GPUI Metal / DirectX 原生材质。

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::*;

use crate::foundation::access::Access;
use crate::foundation::Tone;
use crate::foundation::motion;
use crate::foundation::palette as c;
use crate::foundation::theme::{ink, ink_alpha, is_dark};
use crate::foundation::tokens::{depth as D, role::line, role::material as M};
use crate::primitives::skin;
use crate::primitives::surface::{Look, Rounding, Surface, SurfaceExt};

/// Web `glass.css`: `blur(var(--blur-8))`（逻辑像素）
const LIQUID_BLUR: f32 = 8.0;
/// Web `glass.css`: `saturate(150%)`
const LIQUID_SATURATION: f32 = 1.5;
/// Web `glass.css`: 静止态默认反光角 `30deg`
const REST_ANGLE_RAD: f32 = std::f32::consts::FRAC_PI_6;
/// Web `glass.css`: 静止态默认高光落点 `72% -16%`
const REST_SPOT: [f32; 2] = [0.72, -0.16];
/// Web `glass.css`: `--glass-light: 128%`
const DEFAULT_LIGHT_POS: f32 = 1.28;

/// 液态玻璃光学与交互规格（对齐 Web `GlassSurface` / `GlassIconButton` 的 `bend` / `bevel` / `interactive`）
#[derive(Clone, Debug)]
pub struct GlassSpec {
    /// 折射弯曲系数（逻辑像素：圆钮 8、胶囊 10、大卡 14）
    pub bend: f32,
    /// 倒角深度（逻辑像素：圆钮 8、胶囊 10、大卡 12）
    pub bevel: f32,
    /// 是否启用悬停/按压态抬亮与深度影切换（对应 `.cell-liquid-glass-interactive`）
    pub interactive: bool,
    /// 可选激活态（对应 `[aria-pressed='true']`）
    pub active: bool,
    /// 供交互按压态跨帧记忆的元素 id（可选；无 id 仍支持悬停与实时追光）
    pub id: Option<ElementId>,
    /// 可选染色玻璃色调（如 `palette::AZURE` 蓝色染色液态玻璃）
    pub tint: Option<Tone>,
}

impl GlassSpec {
    /// 标准胶囊 / 对话顶栏名片（Web `GlassSurface` 缺省：`bend = 10, bevel = 10`）
    pub fn capsule() -> Self {
        Self {
            bend: 10.0,
            bevel: 10.0,
            interactive: false,
            active: false,
            id: None,
            tint: None,
        }
    }

    /// 36×36 正圆液态玻璃图标钮（Web `GlassIconButton`：`bend = 8, bevel = 8, interactive = true`）
    pub fn button() -> Self {
        Self {
            bend: 8.0,
            bevel: 8.0,
            interactive: true,
            active: false,
            id: None,
            tint: None,
        }
    }

    /// 浮层大卡（Web 大卡与 `DEFAULT_BEVEL`：`bend = 14, bevel = 12`）
    pub fn card() -> Self {
        Self {
            bend: 14.0,
            bevel: 12.0,
            interactive: false,
            active: false,
            id: None,
            tint: None,
        }
    }

    /// 按角形推断缺省光学档位：超椭圆大卡取 `card()`，胶囊/正圆取 `capsule()`
    pub fn for_rounding(rounding: Rounding) -> Self {
        if rounding.smoothing > 0.0 {
            Self::card()
        } else {
            Self::capsule()
        }
    }

    /// 开启或关闭交互态（悬停与按压提亮 + 投影切换）
    pub fn interactive(mut self, on: bool) -> Self {
        self.interactive = on;
        self
    }

    /// 标记激活态（`aria-pressed='true'`）
    pub fn active(mut self, on: bool) -> Self {
        self.active = on;
        self
    }

    /// 绑定按压状态存储键
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// 染色玻璃（如 `palette::AZURE` 蓝色染色液态玻璃）
    pub fn tint(mut self, tone: Tone) -> Self {
        self.tint = Some(tone);
        self
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 液态玻璃底层元素：实时指针追光 + 折射模糊合成 + 镂空外影 + 厚度内影
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 按住状态跨帧记忆（同 primitives::surface::element）
type Pressed = Rc<Cell<bool>>;

struct LiquidGlassLayer {
    rounding: Rounding,
    spec: GlassSpec,
}

impl IntoElement for LiquidGlassLayer {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for LiquidGlassLayer {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        self.spec.id.clone()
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
        let mut style = Style::default();
        style.position = Position::Absolute;
        style.inset = Edges::all(Length::Definite(px(0.).into()));
        (window.request_layout(style, [], cx), ())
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
        // 垫在内容之下：只感知悬停与鼠标坐标，绝不拦截按钮点击
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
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
        if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
            return;
        }
        let reduce_motion = motion::still(cx);
        let hovered = hitbox.is_hovered(window);

        // 仅在光标进入/离开或悬停追光时局部通知当前视图，零多余重绘
        let view = window.current_view();
        let watch = hitbox.clone();
        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                let now = watch.is_hovered(window);
                if now != hovered || (!reduce_motion && now) {
                    cx.notify(view);
                }
            }
        });

        // 交互按压态跟踪（仅 interactive 且有 id 时挂载）
        let pressed = match (self.spec.interactive, id) {
            (true, Some(id)) => {
                let state = window.with_element_state::<Pressed, _>(id, |s, _| {
                    let s = s.unwrap_or_default();
                    (s.clone(), s)
                });
                let (down, target) = (state.clone(), hitbox.clone());
                window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture
                        && e.button == MouseButton::Left
                        && target.is_hovered(window)
                    {
                        down.set(true);
                        cx.notify(view);
                    }
                });
                let up = state.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && up.replace(false) {
                        cx.notify(view);
                    }
                });
                state.get()
            }
            _ => false,
        };

        // 实时指针追光（glass.tsx:58-61）：仅在悬停且未开启减弱动效时跟随鼠标
        let (spot, angle) = if !reduce_motion && hovered {
            let m = window.mouse_position();
            let x = ((m.x - bounds.origin.x) / bounds.size.width).clamp(0.0, 1.0);
            let y = ((m.y - bounds.origin.y) / bounds.size.height).clamp(0.0, 1.0);
            ([x, y], (x - 0.5).atan2(0.5 - y))
        } else {
            (REST_SPOT, REST_ANGLE_RAD)
        };

        let is_hover = self.spec.interactive && hovered;
        let is_active = self.spec.active || (self.spec.interactive && pressed);
        let liquid = build_liquid_params(&self.spec, spot, angle, is_hover, is_active, cx);
        let (drops, insets) = glass_shadows(is_hover, self.spec.interactive && pressed, cx);
        let (corners, shape) = self.rounding.quad(bounds.size);

        window.with_corner_shape(shape, |window| {
            // 1. 单趟液态玻璃合成：物理折射 + blur(8px) + saturate(150%) + 三层体色 + 倒角高光 + 1px 切面环绕边
            window.paint_liquid_glass(
                bounds,
                corners,
                shape.unwrap_or(0.0),
                px(LIQUID_BLUR),
                LIQUID_SATURATION,
                liquid,
            );
            // 2. 镂空外影（精确对齐 CSS 外层 box-shadow，只在 SDF 外部绘制，绝不透暗玻璃内部）
            if !drops.is_empty() {
                window.paint_cutout_drop_shadows(bounds, corners, &drops);
            }
            // 3. 玻璃厚度内影（--shadow-glass + --shadow-frosted / hover / active）
            if !insets.is_empty() {
                window.paint_inset_shadows(bounds, corners, &insets);
            }
        });
    }
}

/// 按 Web `glass.css` 明暗与交互态拼出 5 组精确 sRGB RGBA 与光学参数
fn build_liquid_params(
    spec: &GlassSpec,
    spot: [f32; 2],
    angle: f32,
    hovered: bool,
    active: bool,
    cx: &App,
) -> LiquidGlass {
    let dark = is_dark(cx);
    let card = Rgba::from(ink(c::CARD, cx));
    let fg = Rgba::from(ink(c::FOREGROUND, cx));
    let inv = Rgba::from(ink(c::INVERSE, cx));
    let azure = Rgba::from(ink(c::AZURE, cx));

    let (high, tint, edge, ray, reflection) = if let Some(tone) = spec.tint {
        let t = Rgba::from(ink(tone, cx));
        let (hi_a, body_a) = if active {
            (0.92, 0.78)
        } else if hovered {
            (0.88, 0.72)
        } else {
            (0.82, 0.64)
        };
        (
            [t.r, t.g, t.b, hi_a],
            [t.r, t.g, t.b, body_a],
            [inv.r, inv.g, inv.b, 0.34],
            [inv.r, inv.g, inv.b, 0.90],
            [inv.r, inv.g, inv.b, 0.85],
        )
    } else {
        let (high_a, tint_a) = if active {
            (0.94, 0.58)
        } else if hovered {
            if dark { (0.84, 0.54) } else { (0.90, 0.46) }
        } else if dark {
            (0.74, 0.42)
        } else {
            (0.82, 0.34)
        };
        let edge = if dark {
            [fg.r, fg.g, fg.b, 0.16]
        } else {
            [fg.r, fg.g, fg.b, 0.12]
        };
        let ray = if dark {
            [fg.r, fg.g, fg.b, 0.34]
        } else {
            [inv.r, inv.g, inv.b, 0.92]
        };
        (
            [card.r, card.g, card.b, high_a],
            [card.r, card.g, card.b, tint_a],
            edge,
            ray,
            [azure.r, azure.g, azure.b, 1.0],
        )
    };

    LiquidGlass {
        enabled: 1.0,
        bend: spec.bend,
        bevel: spec.bevel,
        angle,
        spot,
        light_pos: DEFAULT_LIGHT_POS,
        hairline: line::HAIRLINE,
        high,
        tint,
        edge,
        ray,
        reflection,
        scale_factor: 1.0,
    }
}

/// 把 CSS 阴影转为 GPUI BoxShadow（blur 传 CSS 2σ，交 GPU 时折半为 σ）
fn box_shadow(x: f32, y: f32, blur_css: f32, spread: f32, color: Hsla, inset: bool) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(x), px(y)),
        blur_radius: px(blur_css * 0.5),
        spread_radius: px(spread),
        inset,
    }
}

/// 展开令牌 `tokens::depth::Depth` 到 (外影, 内影)
fn push_depth(d: D::Depth, cx: &App, drops: &mut Vec<BoxShadow>, insets: &mut Vec<BoxShadow>) {
    let layers = if is_dark(cx) { d.dark } else { d.light };
    for l in layers {
        let color = match l.tint {
            D::Tint::Ink => ink_alpha(c::FOREGROUND, l.alpha, cx),
            D::Tint::Black => ink_alpha(c::MEDIA_STAGE, l.alpha, cx),
            D::Tint::White => ink_alpha(c::INVERSE, l.alpha, cx),
            D::Tint::Card => ink_alpha(c::CARD, l.alpha, cx),
        };
        let s = box_shadow(l.x, l.y, l.blur, l.spread, color, l.inset);
        if l.inset {
            insets.push(s);
        } else {
            drops.push(s);
        }
    }
}

/// 按 Web `glass.css` 生成 (镂空外影, 厚度内影)：
/// - 静止：`--shadow-glass` + `--shadow-frosted`
/// - 悬停：`--shadow-glass` + `--shadow-btn-glass-hover`
/// - 按压：`--shadow-btn-glass-active`
fn glass_shadows(hovered: bool, pressed: bool, cx: &App) -> (Vec<BoxShadow>, Vec<BoxShadow>) {
    let mut drops = Vec::new();
    let mut insets = Vec::new();
    if pressed {
        push_depth(D::BTN_GLASS_ACTIVE, cx, &mut drops, &mut insets);
        return (drops, insets);
    }

    // --shadow-glass：顶边白高光 + 底边压暗
    let (light, shade) = if is_dark(cx) {
        (M::HIGHLIGHT_DARK, M::SHADE_DARK)
    } else {
        (M::HIGHLIGHT_LIGHT, M::SHADE_LIGHT)
    };
    insets.push(box_shadow(0., 1., 0., 0., ink_alpha(c::INVERSE, light, cx), true));
    insets.push(box_shadow(0., -1., 0., 0., ink_alpha(c::SCRIM, shade, cx), true));

    if hovered {
        push_depth(D::BTN_GLASS_HOVER, cx, &mut drops, &mut insets);
    } else {
        // --shadow-frosted（tokens.css:175）
        insets.push(box_shadow(0., 1., 0., 0., ink_alpha(c::INVERSE, 0.50, cx), true));
        insets.push(box_shadow(0., -1., 1., 0., ink_alpha(c::SCRIM, 0.05, cx), true));
        drops.push(box_shadow(0., 3., 10., 0., ink_alpha(c::SCRIM, 0.07, cx), false));
    }
    (drops, insets)
}

/// 铺满父元素的液态玻璃层（按角形自动选用 capsule / card 光学规格）
pub fn layers(rounding: Rounding, cx: &App) -> AnyElement {
    layers_with(rounding, GlassSpec::for_rounding(rounding), cx)
}

/// 铺满父元素的液态玻璃层，允许显式指定 `GlassSpec`
pub fn layers_with(rounding: Rounding, spec: GlassSpec, _: &App) -> AnyElement {
    LiquidGlassLayer { rounding, spec }.into_any_element()
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 退路：降低透明度、或渲染器不画模糊
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 该退回实心卡：macOS 读「降低透明度」，Windows 读「透明效果」，Linux 恒真（wgpu 丢模糊）。
pub fn reduced(cx: &App) -> bool {
    if cfg!(any(target_os = "macos", target_os = "windows")) {
        Access::of(cx).reduce_transparency
    } else {
        true
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 玻璃卡：浮在内容上的液态玻璃容器
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 液态玻璃卡的宿主面：开启液态玻璃时由 GPU 1px 切面环绕边充当轮廓，不再叠不透明灰发丝；
/// 降低透明度时退回实心浮卡 `skin::floating`（对齐 Web `@media (prefers-reduced-transparency: reduce)`）。
pub fn look(cx: &App) -> Look {
    if reduced(cx) {
        skin::floating(cx)
    } else {
        Look::new()
    }
}

/// 把 `el` 穿成液态玻璃卡（按角形自动选用 capsule / card 光学档位）
pub fn card<E: Element + Styled + ParentElement>(
    el: E,
    rounding: Rounding,
    cx: &App,
) -> Surface<E> {
    surface(el, rounding, GlassSpec::for_rounding(rounding), cx)
}

/// 把 `el` 穿成指定 `GlassSpec` 的液态玻璃表面（如 `GlassSpec::button()` / 交互式胶囊）
pub fn surface<E: Element + Styled + ParentElement>(
    el: E,
    rounding: Rounding,
    spec: GlassSpec,
    cx: &App,
) -> Surface<E> {
    dress_with(el, rounding, look(cx), spec, cx)
}

/// 同 `card`，面由宿主给（通常是 `look(cx).clip()`）。降低透明度时不垫玻璃，面自己是实心的
pub fn dress<E: Element + Styled + ParentElement>(
    el: E,
    rounding: Rounding,
    face: Look,
    cx: &App,
) -> Surface<E> {
    dress_with(el, rounding, face, GlassSpec::for_rounding(rounding), cx)
}

/// 同 `dress`，可显式指定 `GlassSpec`
pub fn dress_with<E: Element + Styled + ParentElement>(
    el: E,
    rounding: Rounding,
    face: Look,
    spec: GlassSpec,
    cx: &App,
) -> Surface<E> {
    if reduced(cx) {
        return el.surface(rounding, face);
    }
    el.relative()
        .child(layers_with(rounding, spec, cx))
        .surface(rounding, face)
}
