// [INPUT]: 依赖 gpui-kit（Element、Global、canvas、deferred、on_mouse_down_out、MouseMoveEvent、AsyncApp），components::aim 的 Aim 与 GRACE，components::modal 的 Shown 与 Trap，components::popover 的 trigger · at_point · Placement · Side · Align，components::scroll 的 ScrollBody，foundation::{icons::Icon, layer, motion::{self, offset, transition}, palette, theme::ink, tokens}，primitives::dsl、primitives::surface::Look，以及同级 mod · model。
// [OUTPUT]: 提供 RenderOnce for MenuSub（安全三角悬停子菜单展开）与 popup（浮层定位、父子透明度联动与 Esc/点外收起）。
// [POS]: components/menu 的子菜单与浮层编排子模块，由 components/menu/mod.rs 对外转出 popup。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::model::MenuSub;
use super::{MENU_GAP, MENU_PAD, ROW_H, ROW_ICON, sheet};
use crate::components::{
    aim::{self, Aim},
    modal::{Shown, Trap},
    popover::{self, Align, Placement, Side},
    scroll::ScrollBody,
};
use crate::foundation::{
    icons::Icon,
    layer,
    motion::{self, offset, transition},
    palette as c,
    theme::ink,
    tokens,
};
use crate::primitives::{dsl::*, surface::Look};

/// 一项子菜单入口的悬停态：行、子菜单面、安全三角的暂缓（held）与三角本身
#[derive(Default, Clone)]
struct SubHover {
    row: bool,
    sub: bool,
    held: bool,
    aim: Aim,
}

impl SubHover {
    /// 子菜单开着：进了子菜单、在暂缓里，或停在行上且没有兄弟入口持着暂缓
    fn open(&self, other_holding: bool) -> bool {
        self.sub || self.held || (self.row && !other_holding)
    }
}

/// 持着安全三角暂缓的那一个入口：它持着时，兄弟入口的悬停不展开（照 CellCode should_defer 的「暂缓切换」）
#[derive(Default)]
struct AimHold(Option<ElementId>);

impl Global for AimHold {}

/// 放开暂缓：清掉全局的持有者（只清自己的）
fn unhold(id: &ElementId, cx: &mut App) {
    if let Some(h) = cx.try_global::<AimHold>()
        && h.0.as_ref() == Some(id)
    {
        cx.set_global(AimHold(None));
    }
}

/// 暂缓的宽限到点再判：指针还在走廊里推进就续一轮，否则放行并重画
fn release(id: ElementId, hover: Entity<SubHover>, cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor().timer(aim::GRACE).await;
            let keep = cx.update(|cx| {
                let keep = hover.update(cx, |s, cx| {
                    if !s.held {
                        return false;
                    }
                    if s.aim.should_defer() {
                        return true;
                    }
                    s.held = false;
                    cx.notify();
                    false
                });
                if !keep {
                    unhold(&id, cx);
                    cx.refresh_windows();
                }
                keep
            });
            if !keep {
                break;
            }
        }
    })
    .detach();
}

impl RenderOnce for MenuSub {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let PopupState {
            open: parent_open,
            fade: parent_fade,
        } = cx.try_global::<PopupState>().copied().unwrap_or_default();
        let hover = window.use_keyed_state((self.id.clone(), "menu-sub"), cx, |_, _| {
            SubHover::default()
        });
        if !parent_open {
            let s = hover.read(cx);
            if s.row || s.sub || s.held {
                // 父菜单退场当场清零悬停态与三角：防止退场途中重开残留旧悬停
                hover.update(cx, |s, _| *s = SubHover::default());
                unhold(&self.id, cx);
            }
        }
        let other_holding = cx
            .try_global::<AimHold>()
            .and_then(|h| h.0.as_ref())
            .is_some_and(|holder| *holder != self.id);
        let open = parent_open && hover.read(cx).open(other_holding);
        let (sub_fade, rise) = motion::reveal(
            (self.id.clone(), "sub-reveal"),
            open,
            transition::MENU,
            window,
            cx,
        );
        let fade = sub_fade * parent_fade;
        let (fg, glyph, wash) = (
            ink(c::FOREGROUND, cx),
            ink(c::GLYPH, cx),
            ink(c::ACCENT, cx),
        );
        let primary = ink(c::PRIMARY, cx);
        let (h1, h2) = (hover.clone(), hover.clone());
        let row_id = self.id.clone();
        let trigger_row = row_full(tokens::space::_10)
            .id(self.id.clone())
            .min_h_n(ROW_H)
            .pxy(tokens::space::_12, tokens::space::_8)
            .type_style(style::LABEL)
            .text_color(fg)
            .child(self.icon.el(ROW_ICON, glyph))
            .child(div().grow().truncate().child(self.label))
            .child(Icon::ChevronRight.el(tokens::icon::SM, glyph))
            .when(parent_open, |d| {
                d.on_hover(move |on, _, cx| {
                    let on = *on;
                    // 离开入口行时若正斜向奔赴子菜单（安全三角），先不收，宽限到点再判
                    let hold = h1.update(cx, |s, cx| {
                        let was_open = s.sub || s.held || s.row;
                        s.row = on;
                        let hold = !on && was_open && !s.sub && s.aim.should_defer();
                        if hold {
                            s.held = true;
                        } else if on {
                            s.held = false;
                        }
                        cx.notify();
                        hold
                    });
                    if hold {
                        cx.set_global(AimHold(Some(row_id.clone())));
                        release(row_id.clone(), h1.clone(), cx);
                    } else if on {
                        unhold(&row_id, cx);
                    }
                })
            })
            .capsule_look(if open {
                Look::new().fill(wash)
            } else {
                Look::new()
            });
        // 子菜单开着：窗级的指针移动记进安全三角的轨迹（只在开着时挂，闲时零开销）
        let trail = open.then(|| {
            let h = hover.clone();
            canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    let h = h.clone();
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            h.update(cx, |s, _| s.aim.record(e.position));
                        }
                    })
                },
            )
            .absolute()
            .size_0()
        });
        let sub = (parent_fade > 0. && (open || sub_fade > 0.)).then(|| {
            let items = self.items.into_iter().map(|it| {
                let pick = it.on_pick.clone();
                hstack(tokens::space::_10)
                    .id(it.id)
                    .min_h_n(ROW_H)
                    .pxy(tokens::space::_12, tokens::space::_8)
                    .type_style(if it.active { style::LABEL_MEDIUM } else { style::LABEL })
                    .when(open, |d| d.cursor_pointer())
                    .text_color(if it.active { primary } else { fg })
                    .when_some(it.icon, |d, i| {
                        d.child(i.el(ROW_ICON, if it.active { primary } else { glyph }))
                    })
                    .child(div().whitespace_nowrap().child(it.label))
                    .when(open, |d| {
                        d.on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            cx.stop_propagation();
                            pick(w, cx);
                        })
                    })
                    .capsule_look(if open {
                        Look::new().hover(wash)
                    } else {
                        Look::new()
                    })
            });
            let target = hover.read(cx).aim.target();
            // 进场方向随落定的一侧，由 popover 的 slide 取向：落右侧自左横入，翻到左侧自右横入
            let panel = sheet((self.id.clone(), "sheet"), cx)
                .relative()
                .occlude()
                .flex()
                .flex_col()
                .min_w_n(tokens::width::_160)
                .max_h(window.viewport_size().height - px(tokens::role::menu::GUTTER * 2.))
                .when(open, |d| {
                    // 记录子菜单面的窗坐标边界：popup 的 on_mouse_down_out 据此放行点中子菜单的按下事件，安全三角据此围走廊
                    d.child(
                        canvas(
                            move |bounds, _, cx| {
                                target.set(Some(bounds));
                                cx.default_global::<SubMenuBounds>().0.push(bounds)
                            },
                            |_, _, _, _| (),
                        )
                        .absolute()
                        .inset_0(),
                    )
                })
                .child(
                    ScrollBody::new((self.id.clone(), "scroll"))
                        .flex()
                        .flex_col()
                        .min_h_0()
                        .p_n(MENU_PAD)
                        .child(vstack(MENU_GAP).fixed_box().children(items)),
                )
                .opacity(fade);
            // 子菜单单独进 deferred：不被主菜单的滚动裁掉，经 popover 贴着入口行（父盒即行框）求落点，右侧放不下翻到左侧。
            // 左右各垫 subGap 当悬停桥：两侧对称，翻面后桥仍在入口行与子菜单之间；父菜单退场期不挂悬停且透明度乘上 parent_fade
            let content = div()
                .id((self.id.clone(), "panel"))
                .px_n(tokens::role::menu::SUB_GAP)
                .when(parent_open, |d| {
                    d.on_hover(move |on, _, cx| {
                        let on = *on;
                        h2.update(cx, |s, cx| {
                            s.sub = on;
                            if on {
                                s.held = false;
                                s.aim.entered_submenu();
                            }
                            cx.notify();
                        })
                    })
                })
                .child(panel);
            div().absolute().inset_0().child(
                deferred(
                    popover::trigger(Placement::new(Side::Right, Align::Start), content)
                        .slide(rise, offset::SUBMENU),
                )
                .with_priority(layer::MENU),
            )
        });
        if !open && sub_fade <= 0. && hover.read(cx).aim.target().get().is_some() {
            // 子菜单退场放完：三角清零，下次展开从头取轨迹
            hover.update(cx, |s, _| s.aim.reset());
        }
        div()
            .relative()
            .w_full()
            .child(trigger_row)
            .children(trail)
            .children(sub)
    }
}

// ─── 父子浮层上下文：父退场同步子菜单透明度与可点性，登记子菜单边界防点外拦截 ───

/// 当前正在排版的父菜单开合与透明度：popup 经 PopupScope 压入，MenuSub 在 render 时读出
#[derive(Clone, Copy)]
struct PopupState {
    open: bool,
    fade: f32,
}

impl Default for PopupState {
    fn default() -> Self {
        Self {
            open: true,
            fade: 1.,
        }
    }
}

impl Global for PopupState {}

/// 本帧开着的子菜单面在窗口里的边界：MenuSub 借 canvas 登记，popup 的 on_mouse_down_out 据此放行点中子菜单
#[derive(Default)]
struct SubMenuBounds(Vec<Bounds<Pixels>>);

impl Global for SubMenuBounds {}

/// 在 request_layout 包裹子树时压入当前父菜单的 PopupState、排版完毕后恢复旧值；
/// 父菜单开着时顺手清空本帧 SubMenuBounds，交由随后 prepaint 里的 open 子菜单重新登记
struct PopupScope {
    open: bool,
    fade: f32,
    child: Option<AnyElement>,
}

impl PopupScope {
    fn new(open: bool, fade: f32, child: impl IntoElement) -> Self {
        Self {
            open,
            fade,
            child: Some(child.into_any_element()),
        }
    }
}

impl IntoElement for PopupScope {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for PopupScope {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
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
    ) -> (LayoutId, AnyElement) {
        if self.open {
            cx.default_global::<SubMenuBounds>().0.clear();
        }
        let prev = *cx.default_global::<PopupState>();
        *cx.default_global::<PopupState>() = PopupState {
            open: prev.open && self.open,
            fade: prev.fade * self.fade,
        };
        let mut child = self.child.take().expect("PopupScope lays out once per frame");
        let layout_id = child.request_layout(window, cx);
        *cx.default_global::<PopupState>() = prev;
        (layout_id, child)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut AnyElement,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        child.paint(window, cx);
    }
}

/// 把一份菜单浮在锚上（layer::MENU）：position 给了以窗坐标那一点为锚（右键菜单），否则以父盒为锚（父盒即触发框：popup 必须是触发钮那只 relative 盒的直接子元素，偏移写进 Placement 的 gap）；
/// 落位经 popover 视口感知求解，首选方向放不下即翻面，入场位移随落定的一侧取向（落下方自上落下，CellCode pop）。anchor 收 Placement（支持 Anchor 经 From 转换）；
/// 随 Shown 进退，点外或 Esc 即 on_dismiss（Esc 经 Trap：开即交焦点，合上还给开前的那一处；Esc 交出的按下事件是缺省值）。
pub fn popup(
    anchor: impl Into<Placement>,
    position: Option<Point<Pixels>>,
    shown: Shown,
    content: impl IntoElement,
    on_dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let (fade, rise) = shown.present(window, cx);
    let dismiss = Rc::new(on_dismiss);
    let press = dismiss.clone();
    let body = div()
        .id(ElementId::NamedInteger("popup".into(), shown.raised()))
        .relative()
        .opacity(fade)
        .child(PopupScope::new(shown.is_open(), fade, content))
        .when(shown.is_open(), |d| {
            d.occlude().on_mouse_down_out(move |e, w, cx| {
                let in_sub = cx
                    .try_global::<SubMenuBounds>()
                    .is_some_and(|s| s.0.iter().any(|b| b.contains(&e.position)));
                if !in_sub && e.button == MouseButton::Left {
                    cx.stop_propagation();
                }
                press(e, w, cx);
            })
        })
        .when(!shown.is_open(), |d| {
            d.child(div().absolute().inset_0().occlude())
        });
    let trap = Trap::new(
        "popup-trap",
        shown,
        move |w, cx| dismiss(&MouseDownEvent::default(), w, cx),
        body,
    );
    let placement = anchor.into();
    let placed = match position {
        Some(p) => popover::at_point(p, placement, trap),
        None => popover::trigger(placement, trap),
    }
    .slide(rise, offset::MENU);
    deferred(placed).with_priority(layer::MENU).into_any_element()
}
