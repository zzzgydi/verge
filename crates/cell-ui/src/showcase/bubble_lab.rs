// [INPUT]: 依赖分区状态、生产消息行、气泡主题、选区与 specimen、panels。
// [OUTPUT]: 提供气泡实验室的参数面板、实景预览和复位入口。
// [POS]: 展台气泡分区。内容、形状和宽度共用同一组选择。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

mod panels;
mod specimen;

use std::ops::Range;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::chat::{
    BubbleTheme, BubbleThemePreset, ChatRow, GroupChatRow, bubble_colors_in, clear_chat_selection,
    copy_chat_selection, has_chat_selection, sender_label,
};
use crate::components::avatar::{Avatar, AvatarKind};
use crate::components::badge::{Badge, BadgeVariant};
use crate::components::button::{Button, ButtonVariant};
use crate::components::segmented::{SegmentItem, Segmented};
use crate::components::switch::{Switch, SwitchSize};
use crate::components::toast::ToastKind;
use crate::foundation::control::ControlSize;
use crate::foundation::icons::Icon;
use crate::foundation::palette as c;
use crate::foundation::theme::{ink, is_dark};
use crate::foundation::tokens::{avatar_size, radius, space, width};
use crate::geometry::bubble::{BubbleForm, BubbleSide, bubble_drop};
use crate::primitives::dsl::*;
use crate::primitives::skin;
use crate::primitives::surface::Look;

use super::{ShowcaseCallbacks, ShowcaseState, section_header};

pub(super) const F_TOP: BubbleForm = BubbleForm::Capsule {
    tail: false,
    joined: false,
};
pub(super) const F_MID: BubbleForm = BubbleForm::Capsule {
    tail: false,
    joined: true,
};
pub(super) const F_BOT: BubbleForm = BubbleForm::Capsule {
    tail: true,
    joined: true,
};
pub(super) const F_ONE: BubbleForm = BubbleForm::Capsule {
    tail: true,
    joined: false,
};
pub(super) const G_TOP: BubbleForm = BubbleForm::GroupCapsule {
    tail: false,
    joined: false,
};
pub(super) const G_BOT: BubbleForm = BubbleForm::GroupCapsule {
    tail: true,
    joined: true,
};
const G_ONE: BubbleForm = BubbleForm::GroupCapsule {
    tail: true,
    joined: false,
};

const VARIANTS: [&str; 8] = [
    "纯文本",
    "Markdown",
    "语音",
    "音频",
    "文件",
    "任务卡",
    "相册",
    "长文折叠",
];
pub(super) const FORMS: [(BubbleForm, &str, bool); 6] = [
    (F_ONE, "私聊单条", false),
    (F_TOP, "私聊组首", false),
    (F_MID, "私聊组中", false),
    (F_BOT, "私聊组尾", false),
    (G_ONE, "群聊单条", true),
    (G_BOT, "群聊组尾", true),
];
const LANES: [(Option<f32>, &str); 5] = [
    (Some(width::_320), "320px · 极窄"),
    (Some(width::_380), "380px · 窄栏"),
    (Some(width::_480), "480px · 标准"),
    (Some(width::_640), "640px · 宽栏"),
    (None, "自适应 · 100%"),
];
const QUOTES: [(&str, Option<(&str, &str)>); 4] = [
    ("无引用", None),
    (
        "1 行引用",
        Some(("林远", "今晚七点在 studio 同步下一版气泡几何与交互规范")),
    ),
    (
        "超 2 行截断",
        Some((
            "Lucy",
            "CELL-NET/1.0 加密客户端与消息网关之间的每一条记录：握手与密钥派生都在内核层完成，原生直连 TCP 与 WebSocket 承载同一种二进制 Protobuf 信封，此处验证副胶囊严格截断至 2 行。",
        )),
    ),
    ("原消息已删", Some(("陈默", "原消息已删除"))),
];
const PRESETS: [(BubbleThemePreset, &str); 8] = [
    (BubbleThemePreset::Blue, "蔚蓝"),
    (BubbleThemePreset::Green, "青翠"),
    (BubbleThemePreset::Yellow, "暖阳"),
    (BubbleThemePreset::Indigo, "星海蓝"),
    (BubbleThemePreset::Violet, "星云紫"),
    (BubbleThemePreset::Rose, "绯粉"),
    (BubbleThemePreset::Teal, "碧青"),
    (BubbleThemePreset::Coral, "珊瑚"),
];
#[derive(Clone, Debug)]
pub(super) struct LabLocal {
    pub(super) form_idx: usize,
    pub(super) quote_idx: usize,
    pub(super) theme_idx: usize,
    pub(super) lane_idx: usize,
    pub(super) zoom_5x: bool,
    pub(super) show_grid: bool,
    pub(super) show_guides: bool,
    pub(super) forwarded: bool,
    pub(super) read: bool,
    pub(super) sending: bool,
    pub(super) dim: bool,
    pub(super) failed: bool,
    pub(super) search_hl: bool,
    pub(super) voice_playing: bool,
    pub(super) voice_rate_idx: usize,
    pub(super) file_step: u8,
    pub(super) task_step: u8,
    pub(super) media_step: u8,
}

impl Default for LabLocal {
    fn default() -> Self {
        Self {
            form_idx: 0,
            quote_idx: 1,
            theme_idx: 0,
            lane_idx: 2,
            zoom_5x: false,
            show_grid: true,
            show_guides: true,
            forwarded: false,
            read: true,
            sending: false,
            dim: false,
            failed: false,
            search_hl: false,
            voice_playing: false,
            voice_rate_idx: 0,
            file_step: 1,
            task_step: 0,
            media_step: 1,
        }
    }
}

impl Global for LabLocal {}

type SwitchRow = (
    &'static str,
    &'static str,
    fn(&LabLocal) -> bool,
    fn(&mut LabLocal, bool),
);
const LAB_SWITCHES: [SwitchRow; 6] = [
    (
        "ds-blab-sw-fwd",
        "转发",
        |s| s.forwarded,
        |s, v| s.forwarded = v,
    ),
    ("ds-blab-sw-read", "已读眼珠", |s| s.read, |s, v| s.read = v),
    (
        "ds-blab-sw-send",
        "发送扫光",
        |s| s.sending,
        |s, v| s.sending = v,
    ),
    (
        "ds-blab-sw-fail",
        "发送失败",
        |s| s.failed,
        |s, v| s.failed = v,
    ),
    ("ds-blab-sw-dim", "淡化兜底", |s| s.dim, |s, v| s.dim = v),
    (
        "ds-blab-sw-hl",
        "关键词高亮",
        |s| s.search_hl,
        |s, v| s.search_hl = v,
    ),
];

pub(super) fn resolve_theme(idx: usize) -> (BubbleTheme, &'static str) {
    let safe = idx % (PRESETS.len() + 1);
    if safe == 0 {
        (BubbleTheme::Default, "Cell Default")
    } else {
        let (p, n) = PRESETS[safe - 1];
        (BubbleTheme::Preset(p), n)
    }
}

pub(super) fn marks(text: &str, needles: &[&str]) -> Vec<Range<usize>> {
    let mut out: Vec<_> = needles
        .iter()
        .filter_map(|n| text.find(n).map(|s| s..s + n.len()))
        .collect();
    out.sort_by_key(|r| r.start);
    out
}

pub(super) fn switch_chip(
    id: &'static str,
    title: &'static str,
    on: bool,
    f: impl Fn(bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    hstack(space::_6)
        .fixed_box()
        .pxy(space::_10, space::_6)
        .child(Switch::new(id, on).size(SwitchSize::Small).on_change(f))
        .child(label(title, style::CAPTION_MEDIUM, cx))
        .capsule_look(
            Look::new()
                .fill(ink(c::CARD, cx))
                .border(1.0, skin::hairline(cx)),
        )
}

fn seg_idx(
    id: &'static str,
    title: &'static str,
    items: Vec<&'static str>,
    active: usize,
    on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let seg = Segmented::new(
        id,
        items
            .into_iter()
            .enumerate()
            .map(|(i, l)| SegmentItem::new(i.to_string(), l))
            .collect(),
        active.to_string(),
    )
    .on_change(move |v, w, cx| {
        if let Ok(n) = v.parse::<usize>() {
            on_pick(n, w, cx);
        }
    });
    vstack(space::_6)
        .min_w_0()
        .max_w_full()
        .child(muted_label(title, style::CAPTION_MEDIUM, cx))
        .child(seg)
}

fn render_controls(
    state: &ShowcaseState,
    local: &LabLocal,
    cb: &ShowcaseCallbacks,
    cx: &App,
) -> impl IntoElement {
    let (u_var, u_side, u_form, u_q, u_lane, u_lit) = (
        cb.on_update_state.clone(),
        cb.on_update_state.clone(),
        cb.on_update_state.clone(),
        cb.on_update_state.clone(),
        cb.on_update_state.clone(),
        cb.on_update_state.clone(),
    );
    let side_seg = Segmented::new(
        "ds-blab-side",
        vec![
            SegmentItem::new("in", "对方 Incoming"),
            SegmentItem::new("out", "我方 Outgoing"),
        ],
        if state.bubble_outgoing { "out" } else { "in" },
    )
    .on_change(move |v, w, cx| {
        let out = v.as_ref() == "out";
        u_side(Box::new(move |s| s.bubble_outgoing = out), w, cx);
    });

    let active_t = local.theme_idx % (PRESETS.len() + 1);
    let themes = (0..=PRESETS.len()).map(|idx| {
        let (theme, name) = resolve_theme(idx);
        let on = idx == active_t;
        let col = bubble_colors_in(BubbleSide::Outgoing, &theme, cx);
        let upd = cb.on_update_state.clone();
        let look = if on {
            Look::new()
                .fill(ink(c::CARD, cx))
                .border(1.0, skin::hairline_strong(cx))
                .shadows(skin::raised(cx))
        } else {
            Look::new()
                .fill(ink(c::CARD, cx))
                .hover(ink(c::HOVER, cx))
                .border(1.0, skin::hairline(cx))
        };
        click_row(
            ElementId::Name(format!("ds-blab-theme-{idx}").into()),
            space::_6,
        )
        .fixed_box()
        .pxy(space::_10, space::_6)
        .child(
            div()
                .sq(space::_12)
                .capsule_look(Look::new().fill(col.top).border(1.0, col.edge)),
        )
        .child(
            div()
                .type_style(if on {
                    style::CAPTION_MEDIUM
                } else {
                    style::CAPTION
                })
                .fg(cx)
                .child(name),
        )
        .on_click(move |_, w, cx| {
            cx.default_global::<LabLocal>().theme_idx = idx;
            upd(Box::new(|_| {}), w, cx);
        })
        .capsule_look(look)
    });

    let switches = wrap_row(space::_8)
        .children(LAB_SWITCHES.into_iter().map(|(id, lbl, get, set)| {
            let upd = cb.on_update_state.clone();
            switch_chip(
                id,
                lbl,
                get(local),
                move |v, w, cx| {
                    set(cx.default_global::<LabLocal>(), v);
                    upd(Box::new(|_| {}), w, cx);
                },
                cx,
            )
        }))
        .child(switch_chip(
            "ds-blab-sw-lit",
            "落点标记(lit)",
            state.lit_demo,
            move |v, w, cx| u_lit(Box::new(move |s| s.lit_demo = v), w, cx),
            cx,
        ));

    vstack_full(space::_12)
        .min_w_0()
        .p_n(space::_16)
        .squircle_look(radius::SURFACE, Look::new().fill(ink(c::MUTED, cx)))
        .child(
            wrap_row(space::_12)
                .justify_between()
                .child(seg_idx(
                    "ds-blab-variant",
                    "内容类型（state.bubble_variant）",
                    VARIANTS.to_vec(),
                    state.bubble_variant % VARIANTS.len(),
                    move |n, w, cx| {
                        u_var(
                            Box::new(move |s| s.bubble_variant = n % VARIANTS.len()),
                            w,
                            cx,
                        )
                    },
                    cx,
                ))
                .child(
                    vstack(space::_6)
                        .min_w_0()
                        .max_w_full()
                        .child(muted_label(
                            "发送方向（state.bubble_outgoing）",
                            style::CAPTION_MEDIUM,
                            cx,
                        ))
                        .child(side_seg),
                ),
        )
        .child(
            wrap_row(space::_12)
                .justify_between()
                .child(seg_idx(
                    "ds-blab-form",
                    "几何形态（BubbleForm）",
                    FORMS.iter().map(|f| f.1).collect(),
                    local.form_idx % FORMS.len(),
                    move |n, w, cx| {
                        cx.default_global::<LabLocal>().form_idx = n % FORMS.len();
                        u_form(Box::new(|_| {}), w, cx);
                    },
                    cx,
                ))
                .child(seg_idx(
                    "ds-blab-quote",
                    "骑跨引用（BubbleQuote）",
                    QUOTES.iter().map(|q| q.0).collect(),
                    local.quote_idx % QUOTES.len(),
                    move |n, w, cx| {
                        cx.default_global::<LabLocal>().quote_idx = n % QUOTES.len();
                        u_q(Box::new(|_| {}), w, cx);
                    },
                    cx,
                )),
        )
        .child(seg_idx(
            "ds-blab-lane",
            "画布宽度约束（窄/宽响应式压力测试）",
            LANES.iter().map(|l| l.1).collect(),
            local.lane_idx % LANES.len(),
            move |n, w, cx| {
                cx.default_global::<LabLocal>().lane_idx = n % LANES.len();
                u_lane(Box::new(|_| {}), w, cx);
            },
            cx,
        ))
        .child(
            vstack(space::_6)
                .min_w_0()
                .max_w_full()
                .child(muted_label(
                    "气泡配色（BubbleTheme）",
                    style::CAPTION_MEDIUM,
                    cx,
                ))
                .child(wrap_row(space::_8).children(themes)),
        )
        .child(switches)
}

fn render_live_stage(
    state: &ShowcaseState,
    local: &LabLocal,
    cb: &ShowcaseCallbacks,
    cx: &App,
) -> impl IntoElement {
    let (_, form_name, is_grp) = FORMS[local.form_idx % FORMS.len()];
    let (lane_w, lane_name) = LANES[local.lane_idx % LANES.len()];
    let (bare_sender, spec) = specimen::build_specimen(state, local, cb);
    let max_w = lane_w.map_or(width::_480, |w| (w - space::_24 * 2.0).max(width::_240));
    let t_ret = cb.on_toast.clone();
    let retry = move |_: &ClickEvent, w: &mut Window, cx: &mut App| {
        t_ret(ToastKind::Success, "已触发实验室失败重发回调".into(), w, cx);
    };

    let row_el: AnyElement = if is_grp {
        let av = Avatar::new(
            if state.bubble_outgoing {
                AvatarKind::Person
            } else {
                AvatarKind::Bot
            },
            avatar_size::SMALL,
        )
        .name(if state.bubble_outgoing { "你" } else { "Lucy" })
        .into_any_element();
        let mut r = GroupChatRow::new("ds-blab-grp")
            .first(true)
            .max_width(max_w)
            .avatar(Some(av));
        if local.failed {
            r = r.failed(retry);
        }
        if let Some(s) = bare_sender {
            r = r.child(sender_label(s, true, cx));
        }
        r.child(spec).into_any_element()
    } else {
        let side = if state.bubble_outgoing {
            BubbleSide::Outgoing
        } else {
            BubbleSide::Incoming
        };
        let mut r = ChatRow::new("ds-blab-dm", side)
            .first(true)
            .max_width(max_w);
        if local.failed && state.bubble_outgoing {
            r = r.failed(retry);
        }
        r.child(spec).into_any_element()
    };

    let has_sel = has_chat_selection(cx);
    let (t_cp, u_cl, t_cl) = (
        cb.on_toast.clone(),
        cb.on_update_state.clone(),
        cb.on_toast.clone(),
    );
    let non_txt = matches!(state.bubble_variant % VARIANTS.len(), 2..=6)
        .then_some("点击样本本体可交互切换状态");
    let fail_hint = (local.failed && !state.bubble_outgoing && !is_grp)
        .then_some("失败角标仅呈现在我方或群聊消息");

    let lane = vstack_full(space::_8)
        .min_w_0()
        .when_some(lane_w, |d, w| d.max_w_n(w).mx_auto())
        .p_n(space::_16)
        .squircle_look(
            radius::CARD,
            Look::new()
                .fill(ink(c::WINDOW, cx))
                .border(1.0, skin::hairline_strong(cx)),
        )
        .child(
            wrap_row(space::_6)
                .justify_between()
                .child(
                    wrap_row(space::_6)
                        .child(Badge::new(lane_name).variant(BadgeVariant::Outline))
                        .child(Badge::new(form_name).variant(BadgeVariant::Secondary)),
                )
                .child(
                    wrap_row(space::_6)
                        .when_some(non_txt, |d, h| {
                            d.child(Badge::new(h).variant(BadgeVariant::Secondary))
                        })
                        .when_some(fail_hint, |d, h| {
                            d.child(Badge::new(h).variant(BadgeVariant::Danger))
                        }),
                ),
        )
        .child(row_el);

    let sel_bar = wrap_row(space::_10)
        .justify_between()
        .p_n(space::_12)
        .squircle_look(
            radius::LG,
            Look::new()
                .fill(ink(c::CARD, cx))
                .border(1.0, skin::hairline(cx)),
        )
        .child(
            wrap_row(space::_8)
                .child(
                    Badge::new(if has_sel {
                        "划词选区：已激活"
                    } else {
                        "划词选区：空闲"
                    })
                    .variant(if has_sel {
                        BadgeVariant::Primary
                    } else {
                        BadgeVariant::Secondary
                    }),
                )
                .child(muted_label(
                    "支持拖拽局部选字 · 双击选词 · 三击全选 · ⌘C 复制",
                    style::CAPTION,
                    cx,
                )),
        )
        .child(
            wrap_row(space::_8)
                .child(
                    Button::new("ds-blab-cp")
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Small)
                        .icon(Icon::Copy)
                        .label("复制选区")
                        .on_click(move |_, w, cx| {
                            if copy_chat_selection(cx) {
                                t_cp(
                                    ToastKind::Success,
                                    "已复制实验台选区文字到剪贴板".into(),
                                    w,
                                    cx,
                                );
                            } else {
                                t_cp(
                                    ToastKind::Info,
                                    "请在上方气泡正文上拖动、双击或三击以选中文字".into(),
                                    w,
                                    cx,
                                );
                            }
                        }),
                )
                .when(has_sel, |d| {
                    d.child(
                        Button::new("ds-blab-cl")
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Small)
                            .label("清空选区")
                            .on_click(move |_, w, cx| {
                                if clear_chat_selection(cx) {
                                    u_cl(Box::new(|_| {}), w, cx);
                                    t_cl(ToastKind::Info, "已清空实验台文字选区".into(), w, cx);
                                }
                            }),
                    )
                }),
        );

    vstack_full(space::_12)
        .min_w_0()
        .p_n(space::_20)
        .squircle_look(
            radius::SURFACE,
            Look::new()
                .fill(ink(c::MUTED, cx))
                .border(1.0, skin::hairline(cx)),
        )
        .child(lane)
        .child(sel_bar)
}

pub(super) fn render(state: &ShowcaseState, cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let local = cx.try_global::<LabLocal>().cloned().unwrap_or_default();
    let (u_rst, t_rst) = (cb.on_update_state.clone(), cb.on_toast.clone());
    let (form, _, is_grp) = FORMS[local.form_idx % FORMS.len()];
    let mode_lbl = match (is_grp, state.bubble_outgoing) {
        (true, true) => "群聊 · 贴左穿我方皮",
        (true, false) => "群聊 · 贴左穿对方皮",
        (false, true) => "私聊 · 我方右对齐",
        (false, false) => "私聊 · 对方左对齐",
    };

    let summary = wrap_row(space::_8)
        .justify_between()
        .child(
            wrap_row(space::_8)
                .child(
                    Badge::new(if is_dark(cx) {
                        "深色主题"
                    } else {
                        "浅色主题"
                    })
                    .variant(BadgeVariant::Outline),
                )
                .child(
                    Badge::new(format!(
                        "内容：{}",
                        VARIANTS[state.bubble_variant % VARIANTS.len()]
                    ))
                    .variant(BadgeVariant::Secondary),
                )
                .child(Badge::new(mode_lbl).variant(BadgeVariant::Secondary))
                .child(
                    Badge::new(format!("下垂 {:.1}px", bubble_drop(form)))
                        .variant(BadgeVariant::Secondary),
                ),
        )
        .child(
            Button::new("ds-blab-reset")
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Small)
                .icon(Icon::Undo)
                .label("重置实验台")
                .on_click(move |_, w, cx| {
                    *cx.default_global::<LabLocal>() = LabLocal::default();
                    let _ = clear_chat_selection(cx);
                    u_rst(
                        Box::new(|s| {
                            s.bubble_variant = 0;
                            s.bubble_outgoing = false;
                            s.lit_demo = true;
                        }),
                        w,
                        cx,
                    );
                    t_rst(ToastKind::Info, "已重置气泡实验室至默认状态".into(), w, cx);
                }),
        );

    vstack_full(space::_20)
        .min_w_0()
        .child(section_header(
            "bubble-lab",
            "气泡实验室（Live Bubble Lab）",
            "MessageBubble",
            cb.on_toast.clone(),
            cx,
        ))
        .child(summary)
        .child(render_controls(state, &local, cb, cx))
        .child(render_live_stage(state, &local, cb, cx))
        .child(panels::render_microscope(state, &local, cb, cx))
        .child(panels::render_stress_matrix(state, &local, cx))
}
