// [INPUT]: 依赖 components::scroll 的 ScrollBody（键帽滚动层，轻阻尼滚动），gpui-kit（gpui 的 div、canvas、use_keyed_state、spawn 与定时器），components::tip 的 ink_tip_layer（墨色胶囊的浮层，浮在 foundation::layer 的 OVERLAY）与 tip（更新钮的悬停签），components::button 的 OnClick，foundation::motion 的 spring、still、reveal 与转场登记表 transition::TIP，foundation::theme 的 ink、ink_alpha，foundation::palette（rail-glyph、rail-key、foreground、window、destructive、muted-foreground、azure、azure-ink），foundation::tokens 的 role::shell::TABBAR_CONTROL（36px 正圆/胶囊高度）、rail（navWidth、navPadH、navHoverFill、navTipOffset、itemGap）、icon（LG 18px 细字形），foundation::timing 的 TIP_RAIL_DELAY_MS 与 TIP_RAIL_SKIP_MS，foundation::icons 的 Icon，primitives::skin 的 raised，primitives::surface 的 Look、Rounding。
// [OUTPUT]: 提供 NavRail、NavRailButton 与 UpdateButton。NavRail 是图标导航轨（head、foot、window_frame、keys）。NavRailButton 是 36×36 正圆导航钮（Rounding::capsule()、18px 细线字形、RAIL_KEY 选中底、8px 未读红点 + 1.5px 宿主环）。UpdateButton 是顶栏纯文字蓝色染色液态玻璃更新胶囊钮（无图标、静默下载就绪后显现）。
// [POS]: 大端图标导航轨，web ui/nav-rail.tsx 的 GPUI 同形：所有导航钮统一为 36×36 正圆图标钮（icon::LG 18px 细线字形），选中铺 RAIL_KEY 满底 + FOREGROUND 字形，未选 RAIL_GLYPH 字形 + 悬停铺 RAIL_KEY 60% 淡底并提亮字形；未读点 8px bg-destructive（全在免打扰里为 bg-muted-foreground）外包 1.5px 环（选中 RAIL_KEY / 未选 WINDOW）。名字只经右侧墨色胶囊。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::{
    button::OnClick,
    scroll::ScrollBody,
    tip::{ink_tip_layer, tip},
};
use crate::foundation::{
    icons::Icon,
    motion, palette as c,
    theme::{ink, ink_alpha},
    timing,
    tokens::{self, icon as I, rail as R, role::shell as S},
};
use crate::primitives::{dsl::*, skin, surface::Look};

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 提示节拍：首次悬停等 TIP_DELAY；收起后 TIP_SKIP 内换到邻钮即出（architecture/truth/timing）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

const TIP_DELAY: Duration = Duration::from_millis(timing::TIP_RAIL_DELAY_MS);
const TIP_SKIP: Duration = Duration::from_millis(timing::TIP_RAIL_SKIP_MS);

/// 未读红点直径与描边环宽（8px bg-destructive + 1.5px 描边环）
const UNREAD_DOT: f32 = tokens::home::BADGE_DOT;
const UNREAD_RING: f32 = 1.5;
const DOT_OFFSET: f32 = -tokens::space::_2;

thread_local! {
    /// 上一枚墨色提示收起的时刻：连看相邻键帽即出，全轨共用一份（GPUI 只在主线程画）
    static TIP_LEFT: Cell<Option<Instant>> = const { Cell::new(None) };
}

fn tip_warm() -> bool {
    TIP_LEFT.with(|t| t.get().is_some_and(|at| at.elapsed() < TIP_SKIP))
}

/// 轨：顶上钉一摞宿主的件，其下一列 36×36 正圆键帽，自上而下、溢出可滚；底上钉一摞宿主的件。无底、无竖线，底随窗口
#[derive(IntoElement)]
pub struct NavRail {
    head: Vec<AnyElement>,
    keys: Vec<AnyElement>,
    foot: Vec<AnyElement>,
    frame: (f32, f32),
}

impl NavRail {
    /// 以一列键帽造轨。
    pub fn new(keys: impl IntoIterator<Item = impl IntoElement>) -> Self {
        Self {
            head: Vec::new(),
            keys: keys
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect(),
            foot: Vec::new(),
            frame: (0., 0.),
        }
    }

    /// 轨顶追加一件（自上而下），钉在轨顶、不随键帽滚
    pub fn head(mut self, el: impl IntoElement) -> Self {
        self.head.push(el.into_any_element());
        self
    }

    /// 轨底追加一件（自上而下），钉在轨底、不随键帽滚
    pub fn foot(mut self, el: impl IntoElement) -> Self {
        self.foot.push(el.into_any_element());
        self
    }

    /// 轨之上、之下在窗里各让的高：键帽一摞居中在整窗高的正中，head 与 foot 不挤占它
    pub fn window_frame(mut self, above: f32, below: f32) -> Self {
        self.frame = (above, below);
        self
    }
}

impl RenderOnce for NavRail {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let keys = vstack_full(R::ITEM_GAP)
            .my_auto()
            .items_center()
            .children(self.keys);
        let (above, below) = self.frame;
        let head = (!self.head.is_empty()).then(|| {
            vstack_full(R::ITEM_GAP)
                .absolute()
                .top_0()
                .left_0()
                .items_center()
                .px_n(R::NAV_PAD_H)
                .children(self.head)
        });
        let foot = (!self.foot.is_empty()).then(|| {
            vstack_full(R::ITEM_GAP)
                .absolute()
                .bottom_0()
                .left_0()
                .items_center()
                .px_n(R::NAV_PAD_H)
                .children(self.foot)
        });
        let scroll = ScrollBody::new("nav-sidebar-selecteds")
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .ptb((below - above).max(0.), (above - below).max(0.))
            .px_n(R::NAV_PAD_H)
            .child(keys);
        div()
            .id("nav-rail")
            .relative()
            .fixed_box()
            .h_full()
            .w_n(R::NAV_WIDTH)
            .child(scroll)
            .children(head)
            .children(foot)
    }
}

/// 轨上的一颗正圆导航钮：36×36 正圆（Rounding::capsule）+ 18px 细线字形；名字只经右侧墨色胶囊
#[derive(IntoElement)]
pub struct NavRailButton {
    id: ElementId,
    glyph: Icon,
    label: SharedString,
    active: bool,
    count: u64,
    count_muted: bool,
    on_click: Option<OnClick>,
}

impl NavRailButton {
    /// 键帽直径：36px（与 Header 图标钮 TABBAR_CONTROL 严格齐高）
    pub const WIDTH: f32 = S::TABBAR_CONTROL;

    /// 以 id、细线字形与名字造一颗正圆导航钮。
    pub fn new(id: impl Into<ElementId>, icon: Icon, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            glyph: icon,
            label: label.into(),
            active: false,
            count: 0,
            count_muted: false,
            on_click: None,
        }
    }

    /// 选中态：铺 RAIL_KEY 满底、字形转 FOREGROUND。
    pub fn active(mut self, a: bool) -> Self {
        self.active = a;
        self
    }

    /// 未读计数：大于 0 时在图标右上角挂 8px 红点 + 1.5px 宿主描边环
    pub fn count(mut self, n: u64) -> Self {
        self.count = n;
        self
    }

    /// 未读点转灰：未读全在免打扰里
    pub fn count_muted(mut self, m: bool) -> Self {
        self.count_muted = m;
        self
    }

    /// 点按。
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

/// 键帽的指针态：悬停、按下、提示开着；ticket 让过期的延时出提示作废
#[derive(Default, Clone, Copy)]
struct Touch {
    hover: bool,
    press: bool,
    tip: bool,
    ticket: u64,
}

fn part(id: &ElementId, name: &'static str) -> ElementId {
    ElementId::NamedChild(Arc::new(id.clone()), name.into())
}

fn hover(touch: &Entity<Touch>, on: bool, cx: &mut App) {
    let warm = tip_warm();
    let ticket = touch.update(cx, |t, cx| {
        if !on && t.tip {
            TIP_LEFT.with(|left| left.set(Some(Instant::now())));
        }
        t.hover = on;
        t.press &= on;
        t.tip = on && warm;
        t.ticket += 1;
        cx.notify();
        t.ticket
    });
    if on && !warm {
        let touch = touch.downgrade();
        cx.spawn(async move |cx: &mut AsyncApp| {
            cx.background_executor().timer(TIP_DELAY).await;
            cx.update(|cx| {
                let _ = touch.update(cx, |t, cx| {
                    if t.ticket == ticket && t.hover && !t.press {
                        t.tip = true;
                        cx.notify();
                    }
                });
            });
        })
        .detach();
    }
}

impl RenderOnce for NavRailButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let touch = window.use_keyed_state(part(&self.id, "touch"), cx, |_, _| Touch::default());
        let now = *touch.read(cx);
        let (tip_fade, _) = motion::reveal(
            part(&self.id, "ink-tip"),
            now.tip,
            motion::transition::TIP,
            window,
            cx,
        );
        let hover_k = motion::spring(
            part(&self.id, "hover"),
            if now.hover { 1. } else { 0. },
            motion::transition::CONTROL,
            true,
            window,
            cx,
        )
        .clamp(0., 1.);
        let on_k = motion::spring(
            part(&self.id, "on"),
            if self.active { 1. } else { 0. },
            motion::transition::CONTROL,
            true,
            window,
            cx,
        )
        .clamp(0., 1.);

        // 选中铺 RAIL_KEY 满底，悬停铺 RAIL_KEY 60%，按下铺 RAIL_KEY 满底；字形由 RAIL_GLYPH 随悬停/选中混向 FOREGROUND
        let fill = if now.press {
            ink(c::RAIL_KEY, cx)
        } else {
            skin::over(
                ink_alpha(c::RAIL_KEY, R::NAV_HOVER_FILL * hover_k, cx),
                ink_alpha(c::RAIL_KEY, on_k, cx),
            )
        };
        let glyph_lit = on_k.max(hover_k);
        let tone = skin::over(
            ink(c::RAIL_GLYPH, cx),
            ink_alpha(c::FOREGROUND, glyph_lit, cx),
        );

        // 未读点：8px bg-destructive（全在免打扰里为 bg-muted-foreground）+ 1.5px 描边环（选中 ring-rail-key / 未选 ring-window）
        let ring_tone = if self.active { c::RAIL_KEY } else { c::WINDOW };
        let dot_tone = if self.count_muted { c::MUTED_FOREGROUND } else { c::DESTRUCTIVE };
        let dot = (self.count > 0).then(|| {
            let outer = UNREAD_DOT + UNREAD_RING * 2.;
            center()
                .absolute()
                .top(px(DOT_OFFSET - UNREAD_RING))
                .right(px(DOT_OFFSET - UNREAD_RING))
                .size(px(outer))
                .round_full()
                .bg_tone(ring_tone, cx)
                .child(div().size(px(UNREAD_DOT)).round_full().bg_tone(dot_tone, cx))
        });

        let glyph = center_sq(I::LG)
            .relative()
            .child(self.glyph.el(I::LG, tone))
            .children(dot);

        let (t_hover, t_down, t_up) = (touch.clone(), touch.clone(), touch);
        let key = click_center_sq(self.id, Self::WIDTH)
            .child(glyph)
            .on_hover(move |on, _, cx| hover(&t_hover, *on, cx))
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                t_down.update(cx, |t, cx| {
                    t.press = true;
                    t.tip = false;
                    cx.notify();
                })
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                t_up.update(cx, |t, cx| {
                    t.press = false;
                    cx.notify();
                })
            })
            .when_some(self.on_click, |d, f| {
                d.on_click(move |e, w, cx| f(e, w, cx))
            })
            .capsule_look(Look::new().fill(fill));

        let tip = (now.tip || tip_fade > 0.).then(|| {
            div()
                .absolute()
                .top(px(Self::WIDTH / 2.))
                .left(px(Self::WIDTH + R::NAV_TIP_OFFSET))
                .child(ink_tip_layer(self.label.clone(), tip_fade, cx))
        });
        center_sq(Self::WIDTH).relative().child(key).children(tip)
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 顶栏更新胶囊钮（纯文字蓝色染色液态玻璃 · 无图标 · 静默下载就绪后显现）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 顶栏蓝色染色液态玻璃纯文字更新胶囊钮（36px 与相邻圆形工具钮齐高，零图标；下载过程静默隐藏，就绪后显现）
#[derive(IntoElement)]
pub struct UpdateButton {
    id: ElementId,
    label: SharedString,
    tip_text: Option<SharedString>,
    on_click: Option<OnClick>,
}

impl UpdateButton {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            tip_text: None,
            on_click: None,
        }
    }

    /// 悬停提示文案（缺省复用 label）
    pub fn tooltip_text(mut self, text: impl Into<SharedString>) -> Self {
        self.tip_text = Some(text.into());
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for UpdateButton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tip_label = self.tip_text.unwrap_or_else(|| self.label.clone());
        let text_color = ink(c::AZURE_INK, cx);
        let spec = crate::effects::frosted::GlassSpec::capsule()
            .interactive(true)
            .tint(c::AZURE)
            .id(part(&self.id, "glass"));
        let fallback_look = Look::new()
            .fill(ink_alpha(c::AZURE, 0.86, cx))
            .border(1., ink_alpha(c::AZURE_INK, 0.28, cx))
            .shadows(skin::raised(cx));

        let content = center()
            .px_n(tokens::space::_14)
            .h_n(S::TABBAR_CONTROL)
            .type_style(style::LABEL_MEDIUM)
            .whitespace_nowrap()
            .text_color(text_color)
            .child(self.label);

        let mut pill = crate::effects::frosted::dress_with(
            div().id(self.id).flex_none().overflow_hidden(),
            crate::primitives::surface::Rounding::capsule(),
            fallback_look,
            spec,
            cx,
        )
        .tooltip(tip(tip_label))
        .child(content);

        if let Some(f) = self.on_click {
            pill = pill
                .cursor_pointer()
                .on_click(move |ev, window, cx| {
                    cx.stop_propagation();
                    f(ev, window, cx)
                });
        }
        pill.into_any_element()
    }
}
