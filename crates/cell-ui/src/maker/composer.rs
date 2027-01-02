// [INPUT]: 依赖 std::rc::Rc，gpui-kit（div、Entity、KeyDownEvent、MouseButton、Bounds、Pixels、SharedString、AnyElement、Window、App、px），gpui_kit::component::input::TextareaState，components::button::OnClick，components::input::area，components::paper::probe，components::pass_band::{self, Swatch}，components::tip::tip，foundation::icons::Icon，foundation::palette（CARD · FOREGROUND · PRIMARY · PRIMARY_FOREGROUND · MUTED · MUTED_FOREGROUND · FAINT_FOREGROUND · GLYPH · HOVER · EXCITE · EXCITE_INK · DESTRUCTIVE · DESTRUCTIVE_FOREGROUND · RING · INVERSE），foundation::theme::{ink, ink_alpha}，foundation::tokens::{self, chat as C, role::line as L, role::maker as MK, role::pass_card as PC, role::state::DISABLED}，primitives::{dsl, skin::{field, well}, surface::Look}，maker::meter::Meter。
// [OUTPUT]: 提供 ComposerAttachment（56×56 骑行附件瓦片数据）与 MakerComposer（顶部 32pt 慢速 0.923s 理发店跑马灯架 + 56×56 骑行附件排 + r=14pt 聚焦环容器 pl12 pr10 pt12 pb10 gap10 + components::input::area 自长文本区含 Enter/⇧Enter/两段 Esc/↑↓ 历史按键回调 + 四态 24×24 圆钮 Send/Stop/Queue/Steer + 底部 Meter 上下文用量条 + LaunchJet 起飞框探针）。
// [POS]: maker/ 的主输入区原语，照 CellCode agent/composer（view.rs · gauge.rs · toolbar.rs）1:1 移植。编辑器经 components::input::area 取（严格遵守 desktop-input-only-cell）。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::component::input::TextareaState;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::button::OnClick;
use crate::components::input::area;
use crate::components::paper;
use crate::components::pass_band::{self, Swatch};
use crate::components::tip::tip;
use crate::foundation::{
    icons::Icon,
    palette as c,
    theme::{ink, ink_alpha},
    tokens::{self, chat as C, role::line as L, role::maker as MK, role::pass_card as PC},
};
use crate::maker::meter::Meter;
use crate::primitives::{dsl::*, skin, surface::Look};

/// 骑在输入卡上方的 56×56 附件缩略瓦片数据
#[derive(Clone, Debug)]
pub struct ComposerAttachment {
    pub id: SharedString,
    pub name: SharedString,
    pub icon: Icon,
}

/// 附件移除回调（传出附件 id）
pub type OnRemoveAttachment = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
/// 历史记录上下翻回调（-1 上一条，+1 下一条）
pub type OnHistoryStep = Rc<dyn Fn(isize, &mut Window, &mut App)>;

/// Maker 浮空输入区（顶 32pt 慢速跑马灯架 + 骑行附件 + 聚焦环输入卡 + 四态 24×24 动作钮 + 底部 Meter）
#[derive(IntoElement)]
pub struct MakerComposer {
    id: ElementId,
    state: Entity<TextareaState>,
    busy: bool,
    disabled: bool,
    swatch: Swatch,
    shelf_label: Option<SharedString>,
    shelf_badge: Option<SharedString>,
    attachments: Vec<ComposerAttachment>,
    tools: Vec<AnyElement>,
    meter: Option<Meter>,
    send_tip: SharedString,
    stop_tip: SharedString,
    queue_tip: SharedString,
    steer_tip: SharedString,
    attach_tip: Option<SharedString>,
    on_send: Option<OnClick>,
    on_stop: Option<OnClick>,
    on_queue: Option<OnClick>,
    on_steer: Option<OnClick>,
    on_attach: Option<OnClick>,
    on_remove_attachment: Option<OnRemoveAttachment>,
    on_history: Option<OnHistoryStep>,
    on_bounds: Option<Rc<dyn Fn(Bounds<Pixels>)>>,
}

impl MakerComposer {
    pub fn new(id: impl Into<ElementId>, state: &Entity<TextareaState>) -> Self {
        Self {
            id: id.into(),
            state: state.clone(),
            busy: false,
            disabled: false,
            swatch: Swatch::apps(),
            shelf_label: None,
            shelf_badge: None,
            attachments: Vec::new(),
            tools: Vec::new(),
            meter: None,
            send_tip: "Send".into(),
            stop_tip: "Stop".into(),
            queue_tip: "Queue".into(),
            steer_tip: "Steer".into(),
            attach_tip: None,
            on_send: None,
            on_stop: None,
            on_queue: None,
            on_steer: None,
            on_attach: None,
            on_remove_attachment: None,
            on_history: None,
            on_bounds: None,
        }
    }

    /// 回合忙态：顶架开启 0.923s 慢速理发店斜条纹；空输入显示 Stop，有字时展示 Queue/Steer
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn swatch(mut self, swatch: Swatch) -> Self {
        self.swatch = swatch;
        self
    }

    /// 顶部 32pt 跑马灯架文案（如模型 / 应用状态）与右侧胶囊徽章
    pub fn shelf(mut self, label: impl Into<SharedString>, badge: Option<SharedString>) -> Self {
        self.shelf_label = Some(label.into());
        self.shelf_badge = badge;
        self
    }

    pub fn attachments(mut self, items: Vec<ComposerAttachment>) -> Self {
        self.attachments = items;
        self
    }

    /// 工具条左段额外自定义控件（如权限 / 模型选择器胶囊）
    pub fn tool(mut self, el: impl IntoElement) -> Self {
        self.tools.push(el.into_any_element());
        self
    }

    /// 底部上下文用量 Meter
    pub fn meter(mut self, meter: Meter) -> Self {
        self.meter = Some(meter);
        self
    }

    /// 本地化四态动作提示文案
    pub fn action_tips(
        mut self,
        send: impl Into<SharedString>,
        stop: impl Into<SharedString>,
        queue: impl Into<SharedString>,
        steer: impl Into<SharedString>,
    ) -> Self {
        self.send_tip = send.into();
        self.stop_tip = stop.into();
        self.queue_tip = queue.into();
        self.steer_tip = steer.into();
        self
    }

    pub fn on_send(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_send = Some(Rc::new(f));
        self
    }

    pub fn on_stop(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_stop = Some(Rc::new(f));
        self
    }

    pub fn on_queue(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_queue = Some(Rc::new(f));
        self
    }

    pub fn on_steer(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_steer = Some(Rc::new(f));
        self
    }

    pub fn on_attach(
        mut self,
        tooltip: impl Into<SharedString>,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.attach_tip = Some(tooltip.into());
        self.on_attach = Some(Rc::new(f));
        self
    }

    pub fn on_remove_attachment(
        mut self,
        f: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_remove_attachment = Some(Rc::new(f));
        self
    }

    /// ↑ / ↓ 切换发送历史回调
    pub fn on_history(mut self, f: impl Fn(isize, &mut Window, &mut App) + 'static) -> Self {
        self.on_history = Some(Rc::new(f));
        self
    }

    /// 汇报输入卡外框，供 LaunchJet 起飞起点使用
    pub fn on_bounds(mut self, f: impl Fn(Bounds<Pixels>) + 'static) -> Self {
        self.on_bounds = Some(Rc::new(f));
        self
    }
}

/// 24×24 圆形主动作钮（Send / Stop / Queue / Steer 四态共用）
fn action_circle(
    id: ElementId,
    icon: Icon,
    tooltip_label: SharedString,
    bg: Hsla,
    fg: Hsla,
    disabled: bool,
    on_click: Option<OnClick>,
) -> AnyElement {
    let mut btn = center_sq(MK::COMPOSER_ACTION)
        .id(id)
        .tooltip(tip(tooltip_label))
        .child(icon.el(tokens::icon::SM, fg));
    if disabled {
        btn = btn.opacity(tokens::role::state::DISABLED);
    } else if let Some(f) = on_click {
        btn = btn
            .cursor_pointer()
            .on_click(move |ev, window, cx| f(ev, window, cx));
    }
    btn.capsule_look(Look::new().fill(bg)).into_any_element()
}

impl RenderOnce for MakerComposer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let text_val = self.state.read(cx).value();
        let has_text = !text_val.trim().is_empty();
        let focused = self.state.read(cx).focus_handle(cx).is_focused(window);
        let disabled = self.disabled;

        // 两段 Esc 状态：第一次失焦，第二次（或已失焦忙态）触发停止
        let esc_armed = window.use_keyed_state((self.id.clone(), "esc-armed"), cx, |_, _| false);

        // ━━━ 1. 顶部 32pt 慢速理发店跑马灯架（busy 时 0.923s 慢斜条纹） ━━━
        let shelf = self.shelf_label.map(|text| {
            let (band_bg, stripe_col, band_fg) =
                pass_band::band_tones(self.swatch, self.busy, self.busy, cx);
            let marquee = pass_band::marquee_layer(
                ElementId::from((self.id.clone(), "composer-shelf-marquee")),
                band_bg,
                stripe_col,
                PC::BAND_RADIUS,
                true,
                self.busy,
                window,
                cx,
            );
            row_between_gap(tokens::space::_8)
                .relative()
                .h_n(MK::COMPOSER_SHELF_HEIGHT)
                .px_n(tokens::space::_12)
                .mb_n(tokens::space::_6)
                .child(marquee)
                .child(
                    div()
                        .relative()
                        .grow()
                        .truncate()
                        .type_style(style::LABEL_MEDIUM)
                        .text_color(band_fg)
                        .child(text),
                )
                .when_some(self.shelf_badge, |d, badge| {
                    d.child(
                        div()
                            .relative()
                            .fixed_box()
                            .pxy(tokens::space::_6, tokens::space::_2)
                            .type_style(style::CAPTION_MEDIUM)
                            .text_color(band_fg)
                            .child(badge)
                            .capsule_look(Look::new().fill(ink_alpha(c::INVERSE, 0.18, cx))),
                    )
                })
        });

        // ━━━ 2. 骑在输入卡上沿的 56×56 附件缩略瓦片排 ━━━
        let attach_row = (!self.attachments.is_empty()).then(|| {
            let on_rem = self.on_remove_attachment.clone();
            wrap_row(tokens::space::_6)
                .w_full()
                .mb_n(tokens::space::_6)
                .children(self.attachments.into_iter().enumerate().map(|(i, att)| {
                    let remove_cb = on_rem.clone();
                    let att_id = att.id.clone();
                    center_col()
                        .relative()
                        .wh(MK::COMPOSER_ATTACH, MK::COMPOSER_ATTACH)
                        .p_n(tokens::space::_6)
                        .gap_n(tokens::space::_2)
                        .child(att.icon.el(tokens::icon::MD, ink(c::GLYPH, cx)))
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .text_center()
                                .type_style(style::CAPTION)
                                .muted_fg(cx)
                                .child(att.name),
                        )
                        .when_some(remove_cb, |d, cb| {
                            d.child(
                                center()
                                    .id(ElementId::from((self.id.clone(), format!("att-rm-{i}"))))
                                    .absolute()
                                    .top(px(tokens::space::_2))
                                    .right(px(tokens::space::_2))
                                    .wh(tokens::space::_16, tokens::space::_16)
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(move |_, window, cx| {
                                        cb(att_id.clone(), window, cx);
                                    })
                                    .child(Icon::Close.el(tokens::icon::XS, ink(c::FOREGROUND, cx)))
                                    .capsule_look(Look::new().fill(ink(c::CARD, cx))),
                            )
                        })
                        .squircle_look(tokens::radius::MD, skin::well(cx))
                }))
        });

        // ━━━ 3. 工具条左段（附件钮 + 宿主附加工具）与右段（四态 24×24 圆钮） ━━━
        let attach_btn = self.on_attach.map(|cb| {
            let mut b = click_center_sq(
                ElementId::from((self.id.clone(), "composer-attach")),
                MK::COMPOSER_ACTION,
            )
            .child(Icon::Paperclip.el(tokens::icon::SM, ink(c::GLYPH, cx)))
            .on_click(move |ev, window, cx| cb(ev, window, cx));
            if let Some(lbl) = self.attach_tip {
                b = b.tooltip(tip(lbl));
            }
            b.squircle_look(tokens::radius::MD, Look::new().hover(ink(c::HOVER, cx)))
        });

        let mut right_actions: Vec<AnyElement> = Vec::new();
        if self.busy {
            // 忙态有字：露出 Queue + Steer + Stop；忙态无字：露出 Stop
            if has_text {
                if let Some(q) = self.on_queue.clone() {
                    right_actions.push(action_circle(
                        ElementId::from((self.id.clone(), "act-queue")),
                        Icon::Plus,
                        self.queue_tip,
                        ink(c::MUTED, cx),
                        ink(c::FOREGROUND, cx),
                        disabled,
                        Some(q),
                    ));
                }
                if let Some(st) = self.on_steer.clone() {
                    right_actions.push(action_circle(
                        ElementId::from((self.id.clone(), "act-steer")),
                        Icon::Bolt,
                        self.steer_tip,
                        ink(c::EXCITE, cx),
                        ink(c::EXCITE_INK, cx),
                        disabled,
                        Some(st),
                    ));
                }
            }
            right_actions.push(action_circle(
                ElementId::from((self.id.clone(), "act-stop")),
                Icon::Stop,
                self.stop_tip,
                ink(c::DESTRUCTIVE, cx),
                ink(c::DESTRUCTIVE_FOREGROUND, cx),
                disabled,
                self.on_stop.clone(),
            ));
        } else {
            let bg = if has_text && !disabled {
                ink(c::PRIMARY, cx)
            } else {
                ink(c::MUTED, cx)
            };
            let fg = if has_text && !disabled {
                ink(c::PRIMARY_FOREGROUND, cx)
            } else {
                ink(c::FAINT_FOREGROUND, cx)
            };
            right_actions.push(action_circle(
                ElementId::from((self.id.clone(), "act-send")),
                Icon::ArrowUp,
                self.send_tip,
                bg,
                fg,
                disabled || !has_text,
                self.on_send.clone(),
            ));
        }

        let toolbar = row_between_gap(tokens::space::_8)
            .child(hstack(tokens::space::_6).children(attach_btn).children(self.tools))
            .child(hstack(tokens::space::_6).children(right_actions));

        // ━━━ 4. 克制聚焦容器（r=14pt, pl12 pr10 pt12 pb10 gap10）+ 键盘交互（Enter/⇧Enter/两段 Esc/↑↓） ━━━
        let mut card_look = skin::field(cx);
        if focused {
            card_look = card_look.border(L::FRAME, ink_alpha(c::RING, 0.55, cx));
        }

        let editor_area = area(&self.state, style::CHAT, disabled);
        let key_steer = self.on_steer.clone();
        let key_stop = self.on_stop.clone();
        let key_hist = self.on_history.clone();
        let key_busy = self.busy;
        let key_esc = esc_armed.clone();
        let key_state = self.state.clone();

        let container = col_full()
            .id(ElementId::from((self.id.clone(), "composer-box")))
            .relative()
            .pl_n(C::CARD_PAD_L)
            .pr_n(C::CARD_PAD_R)
            .ptb(C::CARD_PAD_TOP, C::CARD_PAD_BOTTOM)
            .gap_n(C::CARD_GAP)
            .when_some(self.on_bounds, |d, cb| {
                d.child(paper::probe(move |b| cb(b)))
            })
            .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                let key = ev.keystroke.key.as_str();
                let mods = &ev.keystroke.modifiers;
                if key == "enter" && mods.shift && (mods.platform || mods.control) {
                    key_esc.update(cx, |v, _| *v = false);
                    if !key_state.read(cx).value().trim().is_empty()
                        && let Some(st) = &key_steer
                    {
                        cx.stop_propagation();
                        st(&ClickEvent::default(), window, cx);
                    }
                } else if key == "escape" {
                    let has_draft = !key_state.read(cx).value().trim().is_empty();
                    if has_draft {
                        key_state.update(cx, |s, cx| s.set_value("", window, cx));
                        key_esc.update(cx, |v, _| *v = false);
                        cx.stop_propagation();
                    } else if key_busy && key_stop.is_some() {
                        let was_armed = *key_esc.read(cx);
                        if !was_armed {
                            key_esc.update(cx, |v, _| *v = true);
                        } else {
                            key_esc.update(cx, |v, _| *v = false);
                            if let Some(sp) = &key_stop {
                                sp(&ClickEvent::default(), window, cx);
                            }
                        }
                        cx.stop_propagation();
                    } else {
                        key_esc.update(cx, |v, _| *v = false);
                        window.blur(cx);
                    }
                } else if (key == "up" || key == "down") && !mods.shift && !mods.platform {
                    key_esc.update(cx, |v, _| *v = false);
                    let val = key_state.read(cx).value();
                    if !val.contains('\n')
                        && let Some(hist) = &key_hist
                    {
                        cx.stop_propagation();
                        hist(if key == "up" { -1 } else { 1 }, window, cx);
                    }
                } else {
                    key_esc.update(cx, |v, _| *v = false);
                }
            })
            .child(editor_area)
            .child(toolbar)
            .when_some(self.meter, |d, m| {
                d.child(div().w_full().pt_n(tokens::space::_6).hairline_t(cx).child(m))
            })
            .squircle_look(MK::COMPOSER_RADIUS, card_look);

        col_full()
            .id(self.id)
            .max_w_n(MK::COLUMN)
            .children(shelf)
            .children(attach_row)
            .child(container)
    }
}
