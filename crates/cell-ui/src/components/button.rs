// [INPUT]: 依赖 gpui-kit（gpui 的 div、Stateful、ClickEvent），foundation::control 的 ControlSize、key_focus（Tab 可达与键盘点按），foundation::theme 的 ink 与 ink_alpha，foundation::motion 的 control（透明钮悬停与开着的两道弹簧），primitives::skin 的 primary_button、danger_button、secondary（Cell 按钮三副皮）、photon_button（光学发光钮皮）、hairline_strong、selected、over、focus_ring 与 media_button，primitives::surface 的 Look、Rounding、SurfaceExt，foundation::palette 与 foundation::tokens 的 style、space、icon、media_viewer、role::control、role::shell（TABBAR_CONTROL 36），foundation::icons 的 Icon，foundation::weight 的字重。
// [OUTPUT]: 提供 Button、ButtonVariant；对 crate 提供 OnClick。Button 收 variant（primary | danger | secondary | dashed | glass | photon | ghost | muted | selected | icon | media）、size（ControlSize）、round、capsule、full_width、两副条钮 square · toggle、icon、icon_size、icon_slot、leading、label、disabled、pressed、on_click。Button 实现 Selectable，可作 gpui-kit Popover 的触发器。
// [POS]: components 层唯一的按钮，web ui/button.tsx 的同形：极简奶油胶囊按钮（Rounding::capsule() + regular）。三档文本钮 small 36(px 20 · SM) / medium 40(px 24 · BASE) / large 48(px 28 · BASE)；所有工具/页头/动作图标钮（ButtonVariant::Icon 与 .square()）统一 36×36 正圆（TABBAR_CONTROL）+ 18px 细字形（icon::LG）；toggle 条钮统一 36px 全胶囊（px 16 · SM · icon::MD）。primary · danger · secondary 保留奶油受光微厚度与按压反馈；photon 取 neon 光学发光皮；media 自带黑玻璃几何。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use crate::foundation::tokens::role::control as K;
use crate::foundation::tokens::role::state::DISABLED;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::foundation::{
    Tone,
    control::{self, ControlSize},
    icons::Icon,
    motion, palette as c,
    theme::{ink, ink_alpha},
    tokens,
};
use crate::effects::frosted::{self, GlassSpec};
use crate::primitives::{
    dsl::*,
    skin::{
        danger_button, focus_ring, hairline_strong, media_button, over, photon_button,
        primary_button, secondary, selected,
    },
    surface::{Look, Rounding},
};
use tokens::media_viewer as V;

pub(crate) type OnClick = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// 按钮的皮：奶油主/次/危险钮、光学发光钮、虚线占位钮、透明钮、灰底钮、选中钮、正圆图标钮与媒体白钮。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ButtonVariant {
    #[default]
    /// 墨色奶油主钮（primary 即墨，单色律下唯一的主钮）
    Primary,
    /// 危险确认奶油钮（destructive，恒反相白字）
    Danger,
    /// 白色奶油次钮：一块区域里除了唯一的 primary，其余都是它
    Secondary,
    /// 虚线占位钮：透明底、强发丝框，悬停提亮
    Dashed,
    /// 半透明玻璃胶囊钮（对齐 Web MainButton glass 变体）：半透明卡底 + 发丝框 + 轻抬升影
    Glass,
    /// 光学发光钮（对齐 Web MainButton photon 变体缺省 brand 色系）：品牌情绪与核心入口专属，neon 实底 + neon-ink 字 + 内柔光与 neon 外晕
    Photon,
    /// 工具条与菜单里的无底钮：字形取 glyph，悬停随 control 弹簧铺 accent、按下 accent-pressed
    Ghost,
    /// muted 灰底、无边，悬停 accent 底
    Muted,
    /// sidebar-selected 底加 selected 影、前景字
    Selected,
    /// 标准 36×36 正圆图标钮（TABBAR_CONTROL 36 · Rounding::capsule · icon::LG 18px），平时透明，悬停随 control 弹簧铺 accent 正圆、按下 accent-pressed
    Icon,
    /// 白色质感钮：只坐在媒体查看器的黑玻璃上，色取 media-*（日夜同值）
    Media,
}

/// 一档的字形边长（web ICON_PX）：Small 16 / Medium 18 / Large 20
fn icon_px(s: ControlSize) -> f32 {
    match s {
        ControlSize::Small => tokens::icon::MD,
        ControlSize::Medium => tokens::icon::LG,
        ControlSize::Large => tokens::icon::XL,
    }
}

/// 文本胶囊按钮的几何：(高, 左右内距, 件距, 文字样式)，严格对齐 web TEXT_BUTTON_GEOMETRY
fn text_geometry(s: ControlSize) -> (f32, f32, f32, TypeStyle) {
    use tokens::space;
    match s {
        ControlSize::Small => (K::SMALL, space::_20, space::_6, style::LABEL),
        ControlSize::Medium => (K::MEDIUM, space::_24, space::_8, style::BASE),
        ControlSize::Large => (K::LARGE, space::_28, space::_8, style::BASE),
    }
}

/// 按钮：web ui/button.tsx 的桌面同形，极简奶油平滑胶囊 + 36px 正圆图标底线。
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    variant: ButtonVariant,
    size: ControlSize,
    round: bool,
    full: bool,
    icon: Option<Icon>,
    icon_size: Option<f32>,
    leading: Option<Icon>,
    glyph: Option<AnyElement>,
    label: Option<SharedString>,
    disabled: bool,
    /// 菜单开着或开关激活态
    pressed: bool,
    bar: Option<Bar>,
    on_click: Option<OnClick>,
}

/// 两副条钮（统一 36px 标准高度与正圆/全胶囊，对齐 web BAR_GEOMETRY）
#[derive(Clone, Copy, PartialEq, Eq)]
enum Bar {
    /// 36×36 正圆图标钮（TABBAR_CONTROL · icon::LG 18px）
    Square,
    /// 36px 带字开关胶囊（px 16 · SM · icon::MD 16px）
    Toggle,
}

impl Button {
    /// 以 id 造一颗按钮（缺省 primary 皮、small 档 36px）。
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            variant: ButtonVariant::Primary,
            size: ControlSize::Small,
            round: false,
            full: false,
            icon: None,
            icon_size: None,
            leading: None,
            glyph: None,
            label: None,
            disabled: false,
            pressed: false,
            bar: None,
            on_click: None,
        }
    }

    /// 36×36 正圆图标钮外形（对齐 web bar="square"）
    pub fn square(mut self) -> Self {
        self.bar = Some(Bar::Square);
        self
    }

    /// 36px 带字开关胶囊（对齐 web bar="toggle"）
    pub fn toggle(mut self) -> Self {
        self.bar = Some(Bar::Toggle);
        self
    }

    /// 皮。
    pub fn variant(mut self, v: ButtonVariant) -> Self {
        self.variant = v;
        self
    }

    /// 档：Small 36 / Medium 40 / Large 48。
    pub fn size(mut self, s: ControlSize) -> Self {
        self.size = s;
        self
    }

    /// 正圆的图标钮：直径 = 这一档的高（36 / 40 / 48）
    pub fn round(mut self) -> Self {
        self.round = true;
        self
    }

    /// 撑满容器宽（侧栏顶动作钮、表单主钮）
    pub fn full_width(mut self) -> Self {
        self.full = true;
        self
    }

    /// 只有一枚图标（圆钮的字形）
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }

    /// 字形边长另给；不给按档或条钮默认取
    pub fn icon_size(mut self, s: f32) -> Self {
        self.icon_size = Some(s);
        self
    }

    /// 不在图标表里的字形（停止钮的实心方块），与 icon 同位
    pub fn icon_slot(mut self, el: impl IntoElement) -> Self {
        self.glyph = Some(el.into_any_element());
        self
    }

    /// 字前的图标（leftIcon）
    pub fn leading(mut self, i: Icon) -> Self {
        self.leading = Some(i);
        self
    }

    /// 钮上的字。
    pub fn label(mut self, l: impl Into<SharedString>) -> Self {
        self.label = Some(l.into());
        self
    }

    /// 禁用：整钮不透明度 role::state::DISABLED、不接点按。
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }

    /// 按下/激活态（触发的菜单开着或开关开启）：叠 accent 底
    pub fn pressed(mut self, p: bool) -> Self {
        self.pressed = p;
        self
    }

    /// 点按。
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

/// 可作 gpui-kit 的 Popover / 菜单触发器：开着时按 web 的按下态叠 accent 底
impl gpui_kit::base::Selectable for Button {
    fn selected(mut self, selected: bool) -> Self {
        self.pressed = selected;
        self
    }
    fn is_selected(&self) -> bool {
        self.pressed
    }
}

/// 一种皮的字色：主钮反字、光学钮 neon-ink、媒体钮媒体白、虚线钮次墨，其余主墨
fn fg_of(v: ButtonVariant) -> Tone {
    match v {
        ButtonVariant::Primary => c::PRIMARY_FOREGROUND,
        ButtonVariant::Photon => c::NEON_INK,
        ButtonVariant::Danger | ButtonVariant::Media => c::INVERSE,
        ButtonVariant::Dashed => c::MUTED_FOREGROUND,
        _ => c::FOREGROUND,
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let icon_only_variant = self.variant == ButtonVariant::Icon;
        let bar = if icon_only_variant {
            Some(Bar::Square)
        } else {
            self.bar
        };
        let media = self.variant == ButtonVariant::Media;
        let focus_key = ElementId::from((self.id.clone(), "focus"));
        let has_label = self.label.is_some();
        let live = !self.disabled;

        let soft = matches!(self.variant, ButtonVariant::Ghost | ButtonVariant::Icon);
        let k = soft.then(|| {
            motion::control(
                ElementId::from((self.id.clone(), "control")),
                self.pressed,
                window,
                cx,
            )
        });
        let lit = k
            .as_ref()
            .map_or(0., |k| if live { k.hover.max(k.on) } else { k.on });

        let is_square = bar == Some(Bar::Square);
        let is_toggle = bar == Some(Bar::Toggle);
        let is_circle = icon_only_variant || is_square || self.round || !has_label;

        let (h, pad_x, gap, text) = if media {
            (V::BAR_BUTTON, V::SPEED_PAD_H, tokens::space::_6, style::BASE)
        } else if is_square {
            (tokens::role::shell::TABBAR_CONTROL, 0., 0., style::LABEL)
        } else if is_toggle {
            (K::SMALL, tokens::space::_16, tokens::space::_6, style::LABEL)
        } else if is_circle {
            (self.size.height(window), 0., 0., style::BASE)
        } else {
            text_geometry(self.size)
        };

        let fg = if is_toggle {
            over(
                ink(c::MUTED_FOREGROUND, cx),
                ink_alpha(c::FOREGROUND, lit, cx),
            )
        } else if self.variant == ButtonVariant::Primary {
            cx.theme().primary_foreground
        } else {
            ink(fg_of(self.variant), cx)
        };
        let glyph_fg = if soft { ink(c::GLYPH, cx) } else { fg };

        let default_icon = if media {
            V::BAR_ICON
        } else if is_square {
            tokens::icon::LG
        } else if is_toggle {
            tokens::icon::MD
        } else {
            icon_px(self.size)
        };
        let resolved_icon = self.icon_size.unwrap_or(default_icon);

        if matches!(self.variant, ButtonVariant::Glass) {
            let glass_id = self.id.clone();
            let mut glass = frosted::surface(
                center().id(self.id),
                Rounding::capsule(),
                GlassSpec::button().id((glass_id, "glass")),
                cx,
            )
            .fixed_box()
            .gap_n(gap)
            .h_n(h)
            .type_style(text)
            .whitespace_nowrap()
            .text_color(fg)
            .when(is_circle, |d| d.w_n(h))
            .when(!is_circle, |d| d.px_n(pad_x))
            .when(self.full, |d| d.w_full())
            .map(|d| {
                if self.disabled {
                    d.cursor_not_allowed()
                } else {
                    d.cursor_pointer()
                }
            });
            if let Some(i) = self.leading {
                glass = glass.child(i.el(resolved_icon, glyph_fg));
            }
            if let Some(i) = self.icon {
                glass = glass.child(i.el(resolved_icon, glyph_fg));
            }
            if let Some(g) = self.glyph {
                glass = glass.child(g);
            }
            if let Some(l) = self.label {
                glass = glass.child(l);
            }
            if let Some(f) = self.on_click.filter(|_| live) {
                glass = glass.on_click(move |e, w, cx| {
                    cx.stop_propagation();
                    f(e, w, cx)
                });
            }
            return glass
                .when(self.disabled, |d| d.opacity(DISABLED))
                .into_any_element();
        }

        let mut el = center()
            .id(self.id)
            .fixed_box()
            .gap_n(gap)
            .h_n(h)
            // 全站按钮统一轻盈 regular(400) 字重
            .type_style(text)
            .whitespace_nowrap()
            .text_color(fg)
            .when(is_circle, |d| d.w_n(h))
            .when(!is_circle && media, |d| d.min_w_n(h).px_n(pad_x))
            .when(!is_circle && !media, |d| d.px_n(pad_x))
            .when(self.full, |d| d.w_full())
            .map(|d| {
                if self.disabled {
                    d.cursor_not_allowed()
                } else {
                    d.cursor_pointer()
                }
            });

        let accent = ink(c::ACCENT, cx);
        let pressed = ink(c::ACCENT_PRESSED, cx);
        let still = |look: Look| {
            if live {
                look
            } else {
                Look {
                    hover: None,
                    press: None,
                    ..look
                }
            }
        };
        let mut look = match self.variant {
            ButtonVariant::Primary => still(primary_button(cx)),
            ButtonVariant::Danger => still(danger_button(cx)),
            ButtonVariant::Secondary => still(secondary(cx)),
            ButtonVariant::Photon => still(photon_button(cx)),
            ButtonVariant::Dashed => {
                let base = Look::new().border(1., hairline_strong(cx));
                if live {
                    base.hover(ink_alpha(c::ACCENT, 0.45, cx))
                        .press(ink_alpha(c::ACCENT, 0.7, cx))
                } else {
                    base
                }
            }
            ButtonVariant::Glass => Look::new(),
            ButtonVariant::Ghost | ButtonVariant::Icon if soft => {
                let look = Look::new().fill(ink_alpha(c::ACCENT, lit, cx));
                if live { look.press(pressed) } else { look }
            }
            ButtonVariant::Muted if live => Look::new()
                .fill(ink(c::MUTED, cx))
                .hover(accent)
                .press(pressed),
            ButtonVariant::Muted => Look::new().fill(ink(c::MUTED, cx)),
            ButtonVariant::Selected => Look::new()
                .fill(ink(c::SIDEBAR_SELECTED, cx))
                .shadows(selected(cx)),
            ButtonVariant::Media => media_button(self.disabled, false, cx),
            _ => Look::new(),
        };
        if self.pressed && !soft {
            look.fill = Some(
                if media {
                    ink(c::MEDIA_CONTROL, cx)
                } else {
                    accent
                }
                .into(),
            );
        }

        if let Some(i) = self.leading {
            el = el.child(i.el(resolved_icon, glyph_fg));
        }
        if let Some(i) = self.icon {
            el = el.child(i.el(resolved_icon, glyph_fg));
        }
        if let Some(g) = self.glyph {
            el = el.child(g);
        }
        if let Some(l) = self.label {
            el = el.child(l);
        }
        if let Some(k) = &k {
            el = k.track(el);
        }

        let mut ring = false;
        if let Some(f) = self.on_click.filter(|_| live) {
            el = el.on_click(move |e, w, cx| {
                cx.stop_propagation();
                f(e, w, cx)
            });
            (el, ring) = control::key_focus(el, focus_key, window, cx);
        }
        if ring {
            look.shadows.insert(0, focus_ring(cx));
        }
        el.when(self.disabled, |d| d.opacity(DISABLED))
            .capsule_look(look)
            .into_any_element()
    }
}
