// [INPUT]: 依赖 gpui-kit（gpui 的 div、linear_gradient、use_keyed_state），components::button 的 OnClick，foundation::control 的 key_focus，foundation::icons 的 Icon，foundation::palette（neon、neon-light、neon-deep、neon-pale、azure、azure-pale、sol、sol-pale、destructive、inverse、scrim、foreground），foundation::theme 的 ink、ink_alpha、is_dark、mix，foundation::tokens 的 radius::CARD、role::row::item::FACE，primitives::skin 的 focus_ring、cell_bevel、cell_shadows，primitives::surface 的 Look、Rounding、SurfaceExt。
// [OUTPUT]: 提供 CellUnitTone（Neon / Azure / Sol / Deep / Neutral）与 CellUnit（44×44 1:1 立体厚度发光图标原语，支持 icon / custom_icon / size / on_click）；对 crate 内提供 CellUnitBrandColor（自定义外部品牌色）。
// [POS]: components 层的细胞应用 1:1 厚度发光图标原语（web ui/cell-unit.tsx 同形）：全色系统一拥有三段立体受光渐变、顶面光学柔光、GPU 贴边内发光 / 顶倒角高光 / 底压暗唇边、1px 实体外轮廓环与外围柔和同色光晕（全程 GPU Quad + Shadow，零 CPU 路径细分）；图标内仅放居中符号、不放文字与按钮。BrandTile 复用 crate 内 brand_color 通道。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::button::OnClick;
use crate::foundation::{
    control::key_focus,
    icons::Icon,
    palette as c,
    theme::{ink, ink_alpha, is_dark, mix},
    tokens::{radius, role::row::item as ITEM},
};
use crate::primitives::{
    dsl::*,
    skin::{focus_ring, cell_bevel, cell_shadows},
    surface::Look,
};

/// 细胞内置 5 套光学色调
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CellUnitTone {
    /// 主题粉
    #[default]
    Neon,
    /// 星海蓝
    Azure,
    /// 琥珀金流光（质感基准色）
    Sol,
    /// 深绯红
    Deep,
    /// 中性墨银 / 暗场恒白
    Neutral,
}

/// 外部品牌自定义色（crate 内供 BrandTile 复用同款厚度与外围光晕）
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CellUnitBrandColor {
    pub bg: Hsla,
    pub ink: Hsla,
}

impl CellUnitBrandColor {
    pub(crate) fn new(bg: Hsla, ink: Hsla) -> Self {
        Self { bg, ink }
    }
}

/// 计算后的材质全套色表
#[derive(Clone, Copy)]
struct Material {
    base: Hsla,
    ink: Hsla,
    halo: Hsla,
    top_stop: Hsla,
    bottom_stop: Hsla,
    glow: Hsla,
    ring: Hsla,
}

fn resolve_material(
    tone: CellUnitTone,
    brand: Option<CellUnitBrandColor>,
    cx: &App,
) -> Material {
    let inverse = ink(c::INVERSE, cx);
    let scrim = ink(c::SCRIM, cx);
    if let Some(bc) = brand {
        let mut glow = mix(bc.bg, inverse, 0.55);
        glow.a *= 0.78;
        return Material {
            base: bc.bg,
            ink: bc.ink,
            halo: bc.bg,
            top_stop: mix(bc.bg, inverse, 0.30),
            bottom_stop: mix(bc.bg, scrim, 0.24),
            glow,
            ring: mix(bc.bg, scrim, 0.32),
        };
    }
    match tone {
        CellUnitTone::Neon => {
            let base = ink(c::NEON, cx);
            Material {
                base,
                ink: scrim,
                halo: base,
                top_stop: mix(base, inverse, 0.34),
                bottom_stop: mix(base, ink(c::NEON_DEEP, cx), 0.24),
                glow: ink_alpha(c::NEON_PALE, 0.80, cx),
                ring: mix(base, scrim, 0.32),
            }
        }
        CellUnitTone::Azure => {
            let base = ink(c::AZURE, cx);
            Material {
                base,
                ink: inverse,
                halo: base,
                top_stop: mix(base, inverse, 0.32),
                bottom_stop: mix(base, scrim, 0.24),
                glow: ink_alpha(c::AZURE_PALE, 0.82, cx),
                ring: mix(base, scrim, 0.32),
            }
        }
        CellUnitTone::Sol => {
            let base = ink(c::SOL, cx);
            Material {
                base,
                ink: scrim,
                halo: base,
                top_stop: mix(base, inverse, 0.32),
                bottom_stop: mix(base, scrim, 0.18),
                glow: ink_alpha(c::SOL_PALE, 0.82, cx),
                ring: mix(base, scrim, 0.30),
            }
        }
        CellUnitTone::Deep => {
            let base = ink(c::DESTRUCTIVE, cx);
            Material {
                base,
                ink: inverse,
                halo: base,
                top_stop: mix(base, ink(c::NEON_LIGHT, cx), 0.28),
                bottom_stop: mix(base, scrim, 0.36),
                glow: ink_alpha(c::NEON_PALE, 0.68, cx),
                ring: mix(base, scrim, 0.38),
            }
        }
        CellUnitTone::Neutral => {
            if is_dark(cx) {
                Material {
                    base: inverse,
                    ink: scrim,
                    halo: inverse,
                    top_stop: inverse,
                    bottom_stop: mix(inverse, scrim, 0.20),
                    glow: ink_alpha(c::INVERSE, 0.72, cx),
                    ring: mix(inverse, scrim, 0.26),
                }
            } else {
                let base = mix(scrim, inverse, 0.16);
                Material {
                    base,
                    ink: inverse,
                    halo: ink(c::FOREGROUND, cx),
                    top_stop: mix(scrim, inverse, 0.32),
                    bottom_stop: scrim,
                    glow: ink_alpha(c::INVERSE, 0.38, cx),
                    ring: ink_alpha(c::SCRIM, 0.85, cx),
                }
            }
        }
    }
}

#[derive(Default, Clone, Copy)]
struct UnitTouch {
    hover: bool,
    press: bool,
}

/// 细胞应用 1:1 厚度发光图标（缺省 44×44，内仅放居中纯符号，零文字零按钮）
#[derive(IntoElement)]
pub struct CellUnit {
    id: ElementId,
    tone: CellUnitTone,
    brand_color: Option<CellUnitBrandColor>,
    size: f32,
    icon: Option<Icon>,
    custom_icon: Option<AnyElement>,
    on_click: Option<OnClick>,
}

impl CellUnit {
    /// 缺省 44×44 边长（role::row::item::FACE）
    pub const DEFAULT_SIZE: f32 = ITEM::FACE;

    /// 以 id 造一枚 44×44 1:1 发光厚度图标（缺省 Neon 色调）。
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            tone: CellUnitTone::Neon,
            brand_color: None,
            size: Self::DEFAULT_SIZE,
            icon: None,
            custom_icon: None,
            on_click: None,
        }
    }

    /// 内置 5 套光学色调
    pub fn tone(mut self, tone: CellUnitTone) -> Self {
        self.tone = tone;
        self
    }

    /// 自定义外部品牌色（crate 内：设置后优先于 tone，复用同款厚度与外晕）
    pub(crate) fn brand_color(mut self, color: CellUnitBrandColor) -> Self {
        self.brand_color = Some(color);
        self
    }

    /// 1:1 图标边长（缺省 44）
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    /// 居中单色 Icon 字形（自动按 size × 0.45 取整并着材质前景色 ink）
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// 居中自定义符号槽（如 SocialBrandGlyph）
    pub fn custom_icon(mut self, el: impl IntoElement) -> Self {
        self.custom_icon = Some(el.into_any_element());
        self
    }

    /// 可选点击回调（传入时启用按压微沉与键盘聚焦）
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for CellUnit {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mat = resolve_material(self.tone, self.brand_color, cx);
        let touch = window.use_keyed_state(
            ElementId::from((self.id.clone(), "se-touch")),
            cx,
            |_, _| UnitTouch::default(),
        );
        let now = *touch.read(cx);
        let interactive = self.on_click.is_some();
        let pressed = interactive && now.press;
        let side = if pressed {
            (self.size * 0.96).round()
        } else {
            self.size
        };

        let bloom_top = ink_alpha(c::INVERSE, 0.32, cx);
        let bloom_end = ink_alpha(c::INVERSE, 0.0, cx);

        // 1. 三段立体受光渐变（上半 top_stop → base，下半 base → bottom_stop）
        let grad_top = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h_n(side * 0.54)
            .bg(linear_gradient(
                180.,
                linear_color_stop(mat.top_stop, 0.),
                linear_color_stop(mat.base, 1.),
            ));
        let grad_bottom = div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h_n(side * 0.48)
            .bg(linear_gradient(
                180.,
                linear_color_stop(mat.base, 0.),
                linear_color_stop(mat.bottom_stop, 1.),
            ));

        // 2. 顶面轻度光学柔光（上亮中实下压立体曲面）
        let bloom = (!pressed).then(|| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h_n(side * 0.58)
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(bloom_top, 0.),
                    linear_color_stop(bloom_end, 1.),
                ))
        });

        // 3. 居中纯符号（无文字、无按钮；内置 Icon 叠 1px scrim 18% 轻压暗色衬影）
        let glyph_size = (self.size * 0.45).round().max(12.);
        let glyph_shadow = ink_alpha(c::SCRIM, 0.18, cx);
        let glyph = if let Some(custom) = self.custom_icon {
            Some(
                center()
                    .relative()
                    .text_color(mat.ink)
                    .child(custom)
                    .into_any_element(),
            )
        } else {
            self.icon.map(|icon| {
                center()
                    .relative()
                    .child(
                        div()
                            .absolute()
                            .top(px(1.0))
                            .left_0()
                            .child(icon.el(glyph_size, glyph_shadow)),
                    )
                    .child(div().relative().child(icon.el(glyph_size, mat.ink)))
                    .into_any_element()
            })
        };

        // 4. 内层裁切进超椭圆角，GPU Surface 统一画 1px 外环与内发光/顶倒角/底厚度唇边
        let body_look = Look::new()
            .border(1., mat.ring)
            .shadows(cell_bevel(mat.glow, pressed, cx))
            .clip();
        let body = center()
            .relative()
            .size(px(side))
            .bg(mat.base)
            .child(grad_top)
            .child(grad_bottom)
            .children(bloom)
            .children(glyph)
            .squircle_look(radius::CARD, body_look);

        let (t_hover, t_down, t_up) = (touch.clone(), touch.clone(), touch);
        let focus_key = ElementId::from((self.id.clone(), "focus"));
        let mut shell_look =
            Look::new().shadows(cell_shadows(mat.halo, now.hover, pressed, cx));

        let mut shell = center_sq(side)
            .id(self.id)
            .relative()
            .when(pressed, |d| d.top(px(1.)))
            .on_hover(move |on, _, cx| {
                t_hover.update(cx, |t, cx| {
                    t.hover = *on;
                    if !*on {
                        t.press = false;
                    }
                    cx.notify();
                });
            })
            .child(body);

        if let Some(f) = self.on_click {
            shell = shell
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    t_down.update(cx, |t, cx| {
                        t.press = true;
                        cx.notify();
                    });
                })
                .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                    t_up.update(cx, |t, cx| {
                        t.press = false;
                        cx.notify();
                    });
                })
                .on_click(move |ev, window, cx| {
                    cx.stop_propagation();
                    f(ev, window, cx);
                });
            let (focused, ring) = key_focus(shell, focus_key, window, cx);
            shell = focused;
            if ring {
                shell_look.shadows.insert(0, focus_ring(cx));
            }
        }

        // 外盒锁死 self.size，按下微缩不抖动邻居布局
        center_sq(self.size)
            .relative()
            .child(shell.squircle_look(radius::CARD, shell_look))
    }
}
