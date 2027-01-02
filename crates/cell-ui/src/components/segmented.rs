// [INPUT]: 依赖 gpui-kit（gpui 的 div、ScrollHandle、use_keyed_state），effects::frosted（GlassSpec 与 surface，glass 液态玻璃轨道），foundation::motion 的 spring 与 transition::SEGMENT（滑块四轴 x · y · w · h 的 SEGMENT 范式弹簧）、tween（视野跟随的限时补间，夹在可滚范围内）、spin（Spinner 字形）与 control（每格悬停与选中的两道弹簧），primitives::fade 的 GradientFade::background（横向溢出两端渐隐），foundation::theme 的 ink、ink_alpha 与 is_dark，primitives::skin 的 float（floating 浮托影）与 over（字色混色），primitives::surface 的 Look、Rounding、SurfaceExt（无边平滑胶囊滑块与悬停态），foundation::palette 的 muted、accent、popover、card、foreground、muted-foreground，foundation::tokens 的 home（字形尺寸、间距、渐隐比）、role::control::SMALL（36px 胶囊高）、role::state::DISABLED、style 与 space，components::count_badge 的 CountBadge，foundation::weight 的 regular 与 medium。
// [OUTPUT]: 提供 Segmented 与 SegmentItem。Segmented 的入参是 items、value、full_width、floating、glass、icon_only、disabled、tone、on_change 与 on_reselect。SegmentItem 是 value、label、icon、count、count_muted；icon 排在字前，Spinner 字形一律在转，字为空或 icon_only 即圆形胶囊。
// [POS]: components 层的连续曲率平滑胶囊分段控件，web ui/segmented.tsx 的桌面同形：支持常规透明条、floating 浮托（bg-popover p-4 shadow-float）与 glass 液态玻璃 36px 胶囊轨道（对齐移动端 CCSegmentedView 与 Web glass 模式：外层 frosted::surface 液态玻璃 + 3px 内缩同心平灰滑块 foreground 8%/12%，选中 medium，未选 regular），支持横向溢出居中滚动与两端渐隐。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::count_badge::CountBadge;
use crate::components::lamp::{Lamp, LampState};
use crate::effects::frosted::{self, GlassSpec};
use crate::foundation::{
    icons::Icon,
    motion::{self, transition},
    palette as c,
    theme::{ink, ink_alpha, is_dark},
    tokens::{home as H, role::control as K, role::state::DISABLED, space},
};
use crate::primitives::{
    dsl::*,
    fade::{FadeEdge, GradientFade},
    skin::{float, over},
    surface::{Look, Rounding},
};

/// 分段的一项：值、字样、可选的字前图标、红绿灯状态灯与计数。
#[derive(Clone, Debug)]
pub struct SegmentItem {
    pub value: SharedString,
    pub label: SharedString,
    /// 字前的图标（web items 的 icon）；Spinner 一律在转
    pub icon: Option<Icon>,
    /// 可选的 CrommaCode 5×5 LED 红绿灯状态灯（排在字前）
    pub lamp: Option<LampState>,
    pub count: u64,
    pub count_muted: bool,
    /// 若为 true，计数以安静的等宽数字直接跟随标签，不画红/灰实心角标球
    pub count_plain: bool,
}

impl SegmentItem {
    /// 只有值与字样的一项。
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            icon: None,
            lamp: None,
            count: 0,
            count_muted: false,
            count_plain: false,
        }
    }
    /// 字前的图标。
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    /// 字前的 CrommaCode 红绿灯矩阵指示器。
    pub fn lamp(mut self, state: LampState) -> Self {
        self.lamp = Some(state);
        self
    }
    /// 计数改用轻量等宽数字（与 Lamp 搭配，不画冗余实心球）。
    pub fn plain_count(mut self, count: u64) -> Self {
        self.count = count;
        self.count_plain = true;
        self
    }
}

/// 项里的图标：Spinner 走 motion::spin（与查看器的载入圈同一拍、同一相位），其余静止
fn glyph(id: &SharedString, icon: Icon, size: f32, color: Hsla) -> AnyElement {
    if icon == Icon::Spinner {
        return motion::spin(
            icon.el(size, color),
            ElementId::Name(format!("seg-spin-{id}").into()),
        )
        .into_any_element();
    }
    icon.el(size, color).into_any_element()
}

type OnChange = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

/// 极简无边框平滑胶囊分段控件（Figma 3034:2006，web ui/segmented.tsx 同形）。
#[derive(IntoElement)]
pub struct Segmented {
    id: ElementId,
    items: Vec<SegmentItem>,
    value: SharedString,
    full: bool,
    floating: bool,
    glass: bool,
    icon_only: bool,
    disabled: bool,
    tone: Option<Hsla>,
    on_change: Option<OnChange>,
    on_reselect: Option<OnChange>,
}

impl Segmented {
    /// 以 id、项与选中值造一个分段控件。
    pub fn new(
        id: impl Into<ElementId>,
        items: Vec<SegmentItem>,
        value: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            items,
            value: value.into(),
            full: false,
            floating: false,
            glass: false,
            icon_only: false,
            disabled: false,
            tone: None,
            on_change: None,
            on_reselect: None,
        }
    }
    /// 撑满容器宽（web 的 className="w-full"），项等分宽度
    pub fn full_width(mut self) -> Self {
        self.full = true;
        self
    }
    /// 浮托模式（web floating）：包一层无边框 bg-popover p-4 shadow-float 全胶囊托盘
    pub fn floating(mut self, on: bool) -> Self {
        self.floating = on;
        self
    }
    /// 液态玻璃胶囊轨道（对齐移动端 CCSegmentedView 与 Web glass）：36px 全胶囊液态玻璃轨 + 3px 内缩同心半透明平滑块
    pub fn glass(mut self, on: bool) -> Self {
        self.glass = on;
        self
    }
    /// 仅留图标模式（web iconOnly）：隐藏文字，每格收成 36×36 圆形胶囊
    pub fn icon_only(mut self, on: bool) -> Self {
        self.icon_only = on;
        self
    }
    /// 禁用：不透明度 role::state::DISABLED、不接换选点击。
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
    /// 横向溢出两端渐隐的承托色（缺省 floating 取 POPOVER，常规取 CARD）
    pub fn tone(mut self, tone: Hsla) -> Self {
        self.tone = Some(tone);
        self
    }
    /// 换选。
    pub fn on_change(mut self, f: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }
    /// 再次点击当前已选中的分段（如朋友圈点击当前页签回顶）。
    pub fn on_reselect(
        mut self,
        f: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_reselect = Some(Rc::new(f));
        self
    }
}

// ─── 几何对齐 Figma 3034:2006 & web segmented.tsx ────────────────────────────
/// 单格胶囊高度：36px（K::SMALL，与页头 TabBar::button 36px 严格齐高）
const ITEM_HEIGHT: f32 = K::SMALL;
/// 相邻胶囊间距：6px（web gap-6）
const ITEM_GAP: f32 = space::_6;
/// 带字胶囊左右内距：16px（web px-16）
const PAD_X: f32 = space::_16;
/// floating 浮托模式的外层内距：4px（web p-4）
const FLOAT_PAD: f32 = space::_4;
/// glass 液态玻璃模式的内缩距：3px（web p-3，同心内滑块高 30px）
const GLASS_PAD: f32 = 3.0;
/// glass 模式单格高度：30px（36px 外轨 - 上下各 3px 内缩）
const GLASS_ITEM_HEIGHT: f32 = ITEM_HEIGHT - GLASS_PAD * 2.;
/// glass 模式带字胶囊左右内距：10px（web px-10）
const GLASS_PAD_X: f32 = space::_10;
/// glass 模式相邻项间距：2px（web gap-2）
const GLASS_ITEM_GAP: f32 = space::_2;

/// 一条分类栏跨帧的态：视口的滚动（量项框也靠它）、视野跟不跟选中项、上一次选中、上一次写下的滚动、首帧是否已就位
struct Bar {
    scroll: ScrollHandle,
    follows: bool,
    value: SharedString,
    set_x: f32,
    placed: bool,
}

fn part(id: &ElementId, name: &'static str) -> ElementId {
    ElementId::NamedChild(Arc::new(id.clone()), name.into())
}

/// 滑块量的是上一帧的项框：量不到就请求一次下一帧。只请求一次，量不到的隐藏栏不空转；量到过再量不到时再请求一次
fn remeasure(id: &ElementId, measured: bool, window: &mut Window, cx: &mut App) {
    let asked = window.use_keyed_state(part(id, "asked"), cx, |_, _| false);
    let ask = asked.update(cx, |a, _| {
        let ask = !measured && !*a;
        *a = !measured;
        ask
    });
    if ask {
        window.request_animation_frame();
    }
}

/// 选中项滚进视野（Telegram 文件夹标签条）：滑块居中，夹在内容两端之间——首项贴左、末项贴右
fn focus_offset(mid: f32, viewport: f32, max: f32) -> f32 {
    (mid - viewport / 2.).floor().clamp(0., max.max(0.))
}

impl RenderOnce for Segmented {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let dark = is_dark(cx);
        let glass = self.glass;
        let item_height = if glass { GLASS_ITEM_HEIGHT } else { ITEM_HEIGHT };
        let item_gap = if glass { GLASS_ITEM_GAP } else { ITEM_GAP };
        let pad_x = if glass { GLASS_PAD_X } else { PAD_X };
        let (text, text_on) = if glass {
            (style::LABEL, style::LABEL_MEDIUM)
        } else {
            (style::BASE, style::BASE_MEDIUM)
        };
        let muted_fg = ink(c::MUTED_FOREGROUND, cx);
        let thumb_fill = if glass {
            ink_alpha(c::FOREGROUND, if dark { 0.12 } else { 0.08 }, cx)
        } else {
            ink(c::MUTED, cx)
        };
        // 溢出渐隐承托色：仅横向超出滚动时才画
        let tint = self.tone.unwrap_or_else(|| {
            if self.floating && !glass {
                ink(c::POPOVER, cx)
            } else {
                ink(c::CARD, cx)
            }
        });
        let bar = window.use_keyed_state(part(&self.id, "bar"), cx, |_, _| Bar {
            scroll: ScrollHandle::new(),
            follows: true,
            value: self.value.clone(),
            set_x: 0.,
            placed: false,
        });
        let scroll = bar.read(cx).scroll.clone();
        let selected = self.items.iter().position(|i| i.value == self.value);

        // 上一帧量下的框（项是视口的第 1… 个子，第 0 个是滑块）：视口宽、可滑的余量、选中项在内容里的左沿与宽
        let viewport = scroll.bounds();
        let max = f32::from(scroll.max_offset().x);
        let measured = selected
            .and_then(|i| scroll.bounds_for_item(i + 1))
            .filter(|_| viewport.size.width > px(0.));
        remeasure(
            &self.id,
            selected.is_none() || measured.is_some(),
            window,
            cx,
        );
        let (mut thumb, mut x) = (None, 0.);
        if let Some(b) = measured {
            let left = f32::from(b.origin.x - viewport.origin.x);
            let width = f32::from(b.size.width);
            let placed = bar.read(cx).placed;
            let changed = bar.read(cx).value != self.value;
            // 换选即重新跟；视野被用户拖开（此刻的滚动不是上次写下的）就不再跟
            let current = -f32::from(scroll.offset().x);
            let follows = changed
                || (bar.read(cx).follows
                    && (!placed || (current - bar.read(cx).set_x).abs() < 0.5));
            let top = f32::from(b.origin.y - viewport.origin.y);
            let height = f32::from(b.size.height);
            // 滑块四轴各一根 SEGMENT 弹簧：保速度、带快出初速与微过冲；首次量到即落位，不从 (0,0) 飞入
            let axis = |k: &'static str, to: f32, window: &mut Window, cx: &mut App| {
                motion::spring(
                    part(&self.id, k),
                    to,
                    transition::SEGMENT,
                    placed,
                    window,
                    cx,
                )
            };
            let tx = axis("thumb-x", left, window, cx);
            let ty = axis("thumb-y", top, window, cx);
            let tw = axis("thumb-w", width, window, cx).max(0.);
            let th = axis("thumb-h", height, window, cx).max(0.);
            thumb = Some((tx, ty, tw, th));
            let slide = |k: &'static str, to: f32, window: &mut Window, cx: &mut App| {
                motion::tween(
                    part(&self.id, k),
                    to,
                    transition::SEGMENT,
                    placed,
                    window,
                    cx,
                )
            };
            x = current;
            if follows && max > 0. {
                if changed && !bar.read(cx).follows {
                    // 从用户拖到的地方起步，而不是从上次跟到的地方
                    motion::tween(
                        part(&self.id, "view"),
                        current,
                        transition::SEGMENT,
                        false,
                        window,
                        cx,
                    );
                }
                // SEGMENT 曲线微过冲：视野夹在可滚范围内，不露出轨道外的空
                x = slide(
                    "view",
                    focus_offset(left + width / 2., f32::from(viewport.size.width), max),
                    window,
                    cx,
                )
                .clamp(0., max);
                scroll.set_offset(point(px(-x), px(0.)));
            }
            let value = self.value.clone();
            bar.update(cx, |b, _| {
                b.follows = follows;
                b.value = value;
                b.set_x = x;
                b.placed = true;
            });
        }

        // 视口：透明无边框，放不下即横滑
        let mut strip = row()
            .id(part(&self.id, "viewport"))
            .relative()
            .flex_grow(1.)
            .min_w_0()
            .h_n(item_height)
            .gap_n(item_gap)
            .overflow_x_scroll()
            .track_scroll(&scroll);
        // 选中滑块：常规取 bg-muted，glass 取同心平灰前景淡底 foreground 8%/12%；量到之前由选中项自身兜底
        let has_thumb = thumb.is_some();
        strip = strip.child(match thumb {
            Some((left, top, width, height)) => div()
                .absolute()
                .top(px(top))
                .left(px(left))
                .wh(width, height)
                .capsule_look(Look::new().fill(thumb_fill))
                .into_any_element(),
            None => div().absolute().into_any_element(),
        });
        let live = !self.disabled;
        let tab_ns = Arc::new(part(&self.id, "tab"));
        for item in self.items {
            let on = item.value == self.value;
            let on_change = self.on_change.clone().filter(|_| live);
            let on_reselect = self.on_reselect.clone().filter(|_| live);
            let value = item.value.clone();
            // 悬停与选中的两道弹簧：文字与图标由 muted-foreground 平滑混向 foreground；未选中悬停铺 accent 或 glass 淡底
            let k = motion::control(
                ElementId::NamedChild(Arc::new(self.id.clone()), item.value.clone()),
                on,
                window,
                cx,
            );
            let hover = if live { k.hover } else { 0. };
            let ink_text = over(muted_fg, ink_alpha(c::FOREGROUND, hover.max(k.on), cx));
            let icon = item
                .icon
                .map(|i| glyph(&item.value, i, H::SEG_ICON, ink_text));
            let bare = self.icon_only || item.label.is_empty();
            let item_look = if on {
                if has_thumb {
                    Look::new()
                } else {
                    Look::new().fill(thumb_fill)
                }
            } else if glass {
                let hover_a = if dark { 0.08 } else { 0.04 };
                Look::new().fill(ink_alpha(c::FOREGROUND, hover * hover_a, cx))
            } else {
                Look::new().fill(ink_alpha(c::ACCENT, hover, cx))
            };
            let tab = center()
                .id(ElementId::NamedChild(tab_ns.clone(), item.value.clone()))
                .relative()
                .h_n(item_height)
                .when(bare && !self.full, |d| d.w_n(item_height).fixed_box())
                .when(bare && self.full, |d| {
                    d.flex_basis(px(0.))
                        .flex_grow(1.)
                        .shrink0()
                        .min_w_n(item_height)
                })
                .when(!bare && !self.full, |d| {
                    d.fixed_box().gap_n(H::SEG_ICON_GAP).px_n(pad_x)
                })
                .when(!bare && self.full, |d| {
                    d.flex_basis(px(0.))
                        .flex_grow(1.)
                        .shrink0()
                        .gap_n(H::SEG_ICON_GAP)
                        .px_n(pad_x)
                })
                .type_style(if on { text_on } else { text })
                .whitespace_nowrap()
                .text_color(ink_text)
                .when(live && (!on || on_reselect.is_some()), |d| d.cursor_pointer())
                .when(self.disabled, |d| d.cursor_not_allowed())
                .when_some(item.lamp, |d, state| d.child(Lamp::new(state).size(12.)))
                .children(icon)
                .when(!bare, |d| d.child(item.label.clone()))
                .when(!bare && item.count > 0 && item.count_plain, |d| {
                    d.child(
                        div()
                            .type_style(style::CAPTION.tabular())
                            .mono()
                            .text_color(if on {
                                ink(c::MUTED_FOREGROUND, cx)
                            } else {
                                ink_alpha(c::MUTED_FOREGROUND, 0.78, cx)
                            })
                            .child(item.count.to_string()),
                    )
                })
                .when(!bare && item.count > 0 && !item.count_plain, |d| {
                    d.child(CountBadge::new(Some(item.count)).muted(item.count_muted))
                })
                .when_some(on_change.filter(|_| !on), {
                    let value = value.clone();
                    move |d, f| d.on_click(move |_, w, cx| f(&value, w, cx))
                })
                .when_some(on_reselect.filter(|_| on), move |d, f| {
                    d.on_click(move |_, w, cx| f(&value, w, cx))
                });
            strip = strip.child(k.track(tab).capsule_look(item_look));
        }
        // 横向溢出时两端渐隐（不溢出时 lead == 0 && trail == 0，不画任何遮盖层）
        let fade_w = item_height * H::SEG_FADE;
        let strength = |hidden: f32| {
            if fade_w > 0. {
                (hidden / fade_w).clamp(0., 1.)
            } else {
                0.
            }
        };
        let (lead, trail) = (strength(x), strength((max - x).max(0.)));
        let fade = move |edge: FadeEdge, k: f32| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .w_n(fade_w)
                .bg(GradientFade::background(edge, tint.opacity(k), 0.))
        };
        let fades = [
            (lead > 0.).then(|| fade(FadeEdge::Left, lead).left_0()),
            (trail > 0.).then(|| fade(FadeEdge::Right, trail).right_0()),
        ];
        let inner = row()
            .relative()
            .flex_grow(1.)
            .min_w_0()
            .h_n(item_height)
            .child(strip)
            .children(fades.into_iter().flatten());
        if glass {
            let mut spec = GlassSpec::capsule();
            spec.bend = 14.0;
            spec.bevel = 8.0;
            return frosted::surface(div(), Rounding::capsule(), spec, cx)
                .flex()
                .shrink0()
                .max_w_full()
                .min_w_0()
                .items_center()
                .when(self.full, |d| d.w_full())
                .h_n(ITEM_HEIGHT)
                .p_n(GLASS_PAD)
                .when(self.disabled, |d| d.opacity(DISABLED))
                .child(inner)
                .into_any_element();
        }
        let outer = row()
            .relative()
            .shrink0()
            .max_w_full()
            .min_w_0()
            .when(self.full, |d| d.w_full())
            .when(self.floating, |d| {
                d.h_n(ITEM_HEIGHT + FLOAT_PAD * 2.).p_n(FLOAT_PAD)
            })
            .when(!self.floating, |d| d.h_n(ITEM_HEIGHT))
            .when(self.disabled, |d| d.opacity(DISABLED))
            .child(inner);
        if self.floating {
            outer
                .capsule_look(Look::new().fill(ink(c::POPOVER, cx)).shadows(float(cx)))
                .into_any_element()
        } else {
            outer.into_any_element()
        }
    }
}
