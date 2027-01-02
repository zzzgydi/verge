// [INPUT]: 依赖聊天行、气泡主题、消息样本与展台回调。
// [OUTPUT]: 提供 render_messages、消息筛选与选区检查。
// [POS]: 消息分区展示私聊、群聊、引用及消息状态。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

mod stages;

use std::ops::Range;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::chat::{
    BubbleQuote, BubbleSender, BubbleTheme, BubbleThemePreset, ChatDivider, ChatRow, GroupChatRow,
    MessageBubble, bubble_colors_in, clear_chat_selection, copy_chat_selection, has_chat_selection,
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
use crate::geometry::bubble::{BubbleForm, BubbleSide};
use crate::primitives::dsl::*;
use crate::primitives::skin;
use crate::primitives::surface::Look;

use super::{ShowcaseCallbacks, ShowcaseState, section_header};

const F_TOP: BubbleForm = BubbleForm::Capsule {
    tail: false,
    joined: false,
};
const F_MID: BubbleForm = BubbleForm::Capsule {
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
pub(super) const G_ONE: BubbleForm = BubbleForm::GroupCapsule {
    tail: true,
    joined: false,
};

pub(super) const WAVE: &[u8] = &[
    5, 9, 14, 21, 18, 28, 25, 16, 11, 19, 26, 30, 22, 15, 12, 20, 27, 24, 17, 13, 8, 16, 23, 29,
    25, 18, 14, 10, 19, 26, 21, 15, 11, 7, 13, 22, 27, 20, 14, 9,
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

const CATS: [(&str, &str); 8] = [
    ("all", "全部"),
    ("quote", "引用高亮"),
    ("direct", "私聊"),
    ("groups", "群聊"),
    ("media", "媒体"),
    ("voice", "语音"),
    ("files-tasks", "文件任务"),
    ("system", "系统兜底"),
];

#[derive(Clone, Debug)]
pub(super) struct MessagesLocal {
    pub(super) cat_idx: usize,
    pub(super) theme_idx: usize,
    pub(super) search_on: bool,
    pub(super) voice_in_playing: bool,
    pub(super) voice_in_unread: bool,
    pub(super) voice_out_playing: bool,
    pub(super) voice_rate_idx: usize,
    pub(super) audio_playing: bool,
    pub(super) file_step: u8,
}

impl Default for MessagesLocal {
    fn default() -> Self {
        Self {
            cat_idx: 0,
            theme_idx: 0,
            search_on: false,
            voice_in_playing: false,
            voice_in_unread: true,
            voice_out_playing: true,
            voice_rate_idx: 0,
            audio_playing: false,
            file_step: 0,
        }
    }
}

impl Global for MessagesLocal {}

fn resolve_theme(idx: usize) -> (BubbleTheme, &'static str) {
    let safe = idx % (PRESETS.len() + 1);
    if safe == 0 {
        (BubbleTheme::Default, "Cell Default")
    } else {
        let (p, n) = PRESETS[safe - 1];
        (BubbleTheme::Preset(p), n)
    }
}

pub(super) fn dm(
    id: impl Into<ElementId>,
    side: BubbleSide,
    first: bool,
    el: impl IntoElement,
) -> ChatRow {
    ChatRow::new(id, side)
        .first(first)
        .max_width(width::_440)
        .child(el)
}

pub(super) fn grp(
    id: &'static str,
    first: bool,
    avatar: Option<AnyElement>,
    el: impl IntoElement,
) -> GroupChatRow {
    GroupChatRow::new(id)
        .first(first)
        .max_width(width::_440)
        .avatar(avatar)
        .child(el)
}

pub(super) fn av(kind: AvatarKind, name: &'static str) -> Option<AnyElement> {
    Some(
        Avatar::new(kind, avatar_size::SMALL)
            .name(name)
            .into_any_element(),
    )
}

pub(super) fn sender(name: &'static str, tone: usize, badge: Option<&'static str>) -> BubbleSender {
    BubbleSender {
        name: name.into(),
        tone,
        badge: badge.map(Into::into),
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

pub(super) fn toast_cb(
    cb: &ShowcaseCallbacks,
    kind: ToastKind,
    msg: &'static str,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let toast = cb.on_toast.clone();
    move |_, w, cx| toast(kind, msg.into(), w, cx)
}

fn long_fold() -> String {
    let mut s = String::from("CELL-NET/1.0 协议与跨端消息同步纪要（原生 40 行折叠验证）：");
    for i in 1..=42 {
        s.push_str(&format!(
            "\n{i:02}. 第 {i} 分片已校验顺序水位，TCP 直连与 WebSocket 字节等价。"
        ));
    }
    s
}

pub(super) fn stage(title: &'static str, sub: &'static str, content: Div, cx: &App) -> Div {
    let look = Look::new()
        .fill(ink(c::WINDOW, cx))
        .border(1.0, skin::hairline(cx));
    vstack_full(space::_10)
        .min_w_0()
        .child(
            vstack(space::_2)
                .min_w_0()
                .child(label(title, style::BASE_MEDIUM, cx))
                .child(muted_label(sub, style::CAPTION, cx)),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .p_n(space::_20)
                .squircle_look(radius::SURFACE, look)
                .child(content.w_full().min_w_0().max_w_n(width::_640).mx_auto()),
        )
}

fn theme_bar(active_idx: usize, cb: &ShowcaseCallbacks, cx: &App) -> impl IntoElement {
    let safe = active_idx % (PRESETS.len() + 1);
    let chips = (0..=PRESETS.len()).map(|idx| {
        let (theme, name) = resolve_theme(idx);
        let on = idx == safe;
        let col = bubble_colors_in(BubbleSide::Outgoing, &theme, cx);
        let (upd, toast) = (cb.on_update_state.clone(), cb.on_toast.clone());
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
            ElementId::Name(format!("ds-msg-theme-{idx}").into()),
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
            cx.default_global::<MessagesLocal>().theme_idx = idx;
            upd(Box::new(|_| {}), w, cx);
            toast(
                ToastKind::Info,
                format!("预览气泡配色：{name}").into(),
                w,
                cx,
            );
        })
        .capsule_look(look)
    });
    vstack_full(space::_8)
        .min_w_0()
        .p_n(space::_14)
        .squircle_look(radius::SURFACE, Look::new().fill(ink(c::MUTED, cx)))
        .child(
            wrap_row(space::_8)
                .justify_between()
                .child(label(
                    "气泡外观配色预览（局部覆盖，不改写主应用设置）",
                    style::LABEL_MEDIUM,
                    cx,
                ))
                .child(
                    Badge::new(if is_dark(cx) {
                        "深色画布"
                    } else {
                        "浅色画布"
                    })
                    .variant(BadgeVariant::Outline),
                ),
        )
        .child(wrap_row(space::_8).children(chips))
}

fn quote_stage(lit: bool, theme: BubbleTheme, cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let jump = |msg: &'static str| {
        let (upd, toast) = (cb.on_update_state.clone(), cb.on_toast.clone());
        move |_: &ClickEvent, w: &mut Window, cx: &mut App| {
            upd(Box::new(|s| s.lit_demo = true), w, cx);
            toast(ToastKind::Info, msg.into(), w, cx);
        }
    };
    type QRow = (
        &'static str,
        &'static str,
        BubbleSide,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        bool,
    );
    let rows: [QRow; 4] = [
        (
            "ds-msg-q1",
            "ds-bq1",
            BubbleSide::Incoming,
            "林远",
            "今晚七点在 studio 同步下一版设计稿，相关素材已经传到共享文件夹",
            "对方 1 行骑跨引用：副胶囊贴在主气泡顶沿，左对齐无竖线。",
            "21:15",
            false,
        ),
        (
            "ds-msg-q2",
            "ds-bq2",
            BubbleSide::Outgoing,
            "陈默",
            "客户端到网关全程加密，一个往返就完成登录",
            "我方 1 行骑跨引用：副胶囊右对齐骑在主气泡上方，随气泡配色联动。",
            "21:16",
            false,
        ),
        (
            "ds-msg-q3",
            "ds-bq3",
            BubbleSide::Incoming,
            "Lucy",
            "CELL-NET/1.0 加密客户端与消息网关之间的每一条记录：握手与密钥派生都在内核层完成，原生直连 TCP 与 WebSocket 承载同一种二进制 Protobuf 信封，五端共用同一套协议。",
            "超长引用正文严格截断至 2 行，绝不撑破主气泡视觉重心。",
            "21:17",
            false,
        ),
        (
            "ds-msg-q4",
            "ds-bq4",
            BubbleSide::Outgoing,
            "苏晓",
            "设计规范确认：引用块外置为骑在主气泡顶沿的轻玻璃副胶囊，严格限制最多 2 行；零整行黄底与左侧竖线。",
            "我方长引用 + 落点透传态：支持点击副胶囊跳回原消息并保持无外框发光。",
            "21:18",
            lit,
        ),
    ];
    let mk_q = |(rid, bid, side, auth, q, txt, tm, is_lit): QRow| {
        dm(
            rid,
            side,
            true,
            MessageBubble::new(bid, side, F_ONE)
                .theme(theme)
                .quote(Some(BubbleQuote {
                    author: auth.into(),
                    text: q.into(),
                }))
                .on_quote(jump("已跳转并点亮原消息气泡"))
                .text(txt)
                .time(Some(tm.into()))
                .read(side == BubbleSide::Outgoing)
                .lit(is_lit),
        )
    };
    let grp_txt = "@林远 刚完成全仓 18 道真相闸巡检，P99 延迟 1.8ms。";
    let body = vstack_full(space::_4)
        .child(ChatDivider::new(
            "1 行骑跨引用 · 双方气泡顶沿副胶囊（无左竖线）",
        ))
        .child(dm(
            "ds-msg-target",
            BubbleSide::Incoming,
            true,
            MessageBubble::new("ds-b-target", BubbleSide::Incoming, F_ONE)
                .theme(theme)
                .text("今晚七点在 studio 同步下一版设计稿，相关素材已经传到共享文件夹。")
                .time(Some("21:14".into()))
                .lit(lit),
        ))
        .children(rows[..2].iter().copied().map(mk_q))
        .child(ChatDivider::new("超 2 行长文本骑跨引用 · 严格 2 行截断"))
        .children(rows[2..].iter().copied().map(mk_q))
        .child(ChatDivider::new("群聊 · 骑跨引用（TG 侧撇平底尾）"))
        .child(grp(
            "ds-msg-grp-lit",
            true,
            av(AvatarKind::Bot, "Lucy"),
            MessageBubble::new("ds-b-grp-lit", BubbleSide::Incoming, G_ONE)
                .theme(theme)
                .sender(Some(sender("Lucy", 1, Some("AI"))))
                .quote(Some(BubbleQuote {
                    author: "陈默".into(),
                    text: "群聊同人连发第一句不画头像，收紧下角把注意力留给内容。".into(),
                }))
                .on_quote(jump("已跳转并点亮群聊原消息"))
                .marks(marks(grp_txt, &["@林远"]))
                .text(grp_txt)
                .time(Some("21:19".into()))
                .lit(lit),
        ));
    stage(
        "骑跨引用胶囊（Riding Quote）与落点透传",
        "副胶囊轻贴主气泡顶沿、无左竖线、严格 2 行上限；支持直接鼠标划词选中任意气泡正文",
        body,
        cx,
    )
}

fn direct_stage(
    theme: BubbleTheme,
    search: Option<SharedString>,
    cb: &ShowcaseCallbacks,
    cx: &App,
) -> Div {
    let t_link = cb.on_toast.clone();
    let md = "**Lucy 巡检报告**：所有 5 域 Cell 服务已过 `gate-all.sh` 门禁。\n\n- 加密握手到登录完成只需往返 **1 次**\n- 文档：https://heycell.im\n\n```sh\nscripts/gate-all.sh --fast\n```";
    let body = vstack_full(space::_4)
        .child(ChatDivider::new("昨天 · 21:15"))
        .child(dm(
            "ds-dm-1",
            BubbleSide::Incoming,
            true,
            MessageBubble::new("ds-bdm-1", BubbleSide::Incoming, F_TOP)
                .theme(theme)
                .search_query(search.clone())
                .text("本地 Cell 媒体缓存已经就绪，离线也能秒开头像和相册。"),
        ))
        .child(dm(
            "ds-dm-2",
            BubbleSide::Incoming,
            false,
            MessageBubble::new("ds-bdm-2", BubbleSide::Incoming, F_MID)
                .theme(theme)
                .text("三连发中间气泡上下接缝角收成 JOIN_RADIUS（6px），视觉连贯不散架。"),
        ))
        .child(dm(
            "ds-dm-3",
            BubbleSide::Incoming,
            false,
            MessageBubble::new("ds-bdm-3", BubbleSide::Incoming, F_BOT)
                .theme(theme)
                .forwarded(Some("转发自 陈默".into()))
                .quote(Some(BubbleQuote {
                    author: "林远".into(),
                    text: "全部媒体路由与缓存存储已统一收口到规范路径".into(),
                }))
                .on_quote(toast_cb(cb, ToastKind::Info, "跳转至被引用原消息"))
                .text("已经全部收口到单一规范路径，门禁全绿。")
                .time(Some("21:16".into())),
        ))
        .child(dm(
            "ds-dm-md",
            BubbleSide::Incoming,
            true,
            MessageBubble::new("ds-bdm-md", BubbleSide::Incoming, F_ONE)
                .theme(theme)
                .markdown(true)
                .on_link(move |u, w, cx| {
                    t_link(ToastKind::Info, format!("打开链接：{u}").into(), w, cx)
                })
                .search_query(search.clone())
                .text(md)
                .time(Some("21:17".into())),
        ))
        .child(dm(
            "ds-dm-out1",
            BubbleSide::Outgoing,
            true,
            MessageBubble::new("ds-bdm-out1", BubbleSide::Outgoing, F_TOP)
                .theme(theme)
                .quote(Some(BubbleQuote {
                    author: "陈默".into(),
                    text: "原消息已删除".into(),
                }))
                .text("没关系，我这边已经把刚才的指标归档完毕。"),
        ))
        .child(
            dm(
                "ds-dm-out2",
                BubbleSide::Outgoing,
                false,
                MessageBubble::new("ds-bdm-out2", BubbleSide::Outgoing, F_BOT)
                    .theme(theme)
                    .search_query(search)
                    .text("漂亮！Cell 私聊气泡保持平滑连续曲率与已读眼珠反馈。")
                    .time(Some("21:18".into()))
                    .read(true),
            )
            .footer(Some(
                muted_label("已编辑", style::CAPTION, cx).into_any_element(),
            )),
        )
        .child(dm(
            "ds-dm-fold",
            BubbleSide::Incoming,
            true,
            MessageBubble::new("ds-bdm-fold", BubbleSide::Incoming, F_ONE)
                .theme(theme)
                .fold(Some("展开全部".into()))
                .text(long_fold())
                .time(Some("21:19".into())),
        ))
        .child(dm(
            "ds-dm-send",
            BubbleSide::Outgoing,
            true,
            MessageBubble::new("ds-bdm-send", BubbleSide::Outgoing, F_ONE)
                .theme(theme)
                .sending(true)
                .text("正在发送中的扫光状态示例…")
                .time(Some("21:20".into())),
        ))
        .child(
            dm(
                "ds-dm-fail",
                BubbleSide::Outgoing,
                true,
                MessageBubble::new("ds-bdm-fail", BubbleSide::Outgoing, F_ONE)
                    .theme(theme)
                    .text("发送失败时外侧挂红色「!」角标，点击立即重试。")
                    .time(Some("21:21".into())),
            )
            .failed(toast_cb(cb, ToastKind::Success, "已触发失败消息重发")),
        );
    stage(
        "私聊文本消息全态 · CELL_TEXT_MESSAGE",
        "三连发收缝 · 原生下垂楔 · 已读眼珠 · Markdown/代码块/链接 · 关键词高亮 · 40 行原生折叠 · 扫光与失败重试",
        body,
        cx,
    )
}

pub(super) fn render_messages(state: &ShowcaseState, cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let local = cx
        .try_global::<MessagesLocal>()
        .cloned()
        .unwrap_or_default();
    let cat = local.cat_idx % CATS.len();
    let shows = |target: usize| cat == 0 || cat == target;
    let lit = state.lit_demo;
    let (theme, _) = resolve_theme(local.theme_idx);
    let search = local.search_on.then(|| SharedString::from("Cell"));
    let has_sel = has_chat_selection(cx);

    let (u_cat, u_lit, u_hl, u_clr, u_rst) = (
        cb.on_update_state.clone(),
        cb.on_update_state.clone(),
        cb.on_update_state.clone(),
        cb.on_update_state.clone(),
        cb.on_update_state.clone(),
    );
    let (t_copy, t_clr, t_rst) = (
        cb.on_toast.clone(),
        cb.on_toast.clone(),
        cb.on_toast.clone(),
    );

    let tabs = Segmented::new(
        "ds-msg-category",
        CATS.iter()
            .map(|(id, l)| SegmentItem::new(*id, *l))
            .collect(),
        CATS[cat].0,
    )
    .on_change(move |val, w, cx| {
        cx.default_global::<MessagesLocal>().cat_idx = CATS
            .iter()
            .position(|(id, _)| *id == val.as_ref())
            .unwrap_or(0);
        u_cat(Box::new(|_| {}), w, cx);
    });

    let toolbar = wrap_row(space::_12)
        .justify_between()
        .p_n(space::_14)
        .squircle_look(radius::SURFACE, Look::new().fill(ink(c::MUTED, cx)))
        .child(
            wrap_row(space::_8)
                .child(
                    Button::new("ds-msg-lit-toggle")
                        .variant(if lit {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        })
                        .size(ControlSize::Small)
                        .icon(Icon::Pin)
                        .label(if lit {
                            "落点标记：开"
                        } else {
                            "落点标记：关"
                        })
                        .on_click(move |_, w, cx| {
                            u_lit(Box::new(|s| s.lit_demo = !s.lit_demo), w, cx)
                        }),
                )
                .child(
                    hstack(space::_6)
                        .px_n(space::_8)
                        .child(
                            Switch::new("ds-msg-search-sw", local.search_on)
                                .size(SwitchSize::Small)
                                .on_change(move |v, w, cx| {
                                    cx.default_global::<MessagesLocal>().search_on = v;
                                    u_hl(Box::new(|_| {}), w, cx);
                                }),
                        )
                        .child(label("关键词高亮（Cell）", style::CAPTION_MEDIUM, cx)),
                ),
        )
        .child(
            wrap_row(space::_8)
                .child(
                    Badge::new(if has_sel {
                        "已命中气泡划词选区"
                    } else {
                        "可直接在气泡中拖选/双击划词"
                    })
                    .variant(if has_sel {
                        BadgeVariant::Primary
                    } else {
                        BadgeVariant::Secondary
                    }),
                )
                .child(
                    Button::new("ds-msg-copy-sel")
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Small)
                        .icon(Icon::Copy)
                        .label("复制选区")
                        .on_click(move |_, w, cx| {
                            if copy_chat_selection(cx) {
                                t_copy(ToastKind::Success, "已复制气泡中选中的文字".into(), w, cx);
                            } else {
                                t_copy(
                                    ToastKind::Info,
                                    "请先在下方气泡正文中拖选或双击文字".into(),
                                    w,
                                    cx,
                                );
                            }
                        }),
                )
                .when(has_sel, |d| {
                    d.child(
                        Button::new("ds-msg-clear-sel")
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Small)
                            .label("清空选区")
                            .on_click(move |_, w, cx| {
                                if clear_chat_selection(cx) {
                                    u_clr(Box::new(|_| {}), w, cx);
                                    t_clr(ToastKind::Info, "已清空气泡文字选区".into(), w, cx);
                                }
                            }),
                    )
                })
                .child(
                    Button::new("ds-msg-reset")
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Small)
                        .icon(Icon::Undo)
                        .label("重置")
                        .on_click(move |_, w, cx| {
                            *cx.default_global::<MessagesLocal>() = MessagesLocal::default();
                            let _ = clear_chat_selection(cx);
                            u_rst(Box::new(|s| s.lit_demo = true), w, cx);
                            t_rst(ToastKind::Info, "已重置消息展台全部交互状态".into(), w, cx);
                        }),
                ),
        );

    vstack_full(space::_20)
        .min_w_0()
        .child(section_header(
            "msg-riding-quote",
            "消息与对话全态展台（IM Core）",
            "MessageBubble",
            cb.on_toast.clone(),
            cx,
        ))
        .child(tabs)
        .child(theme_bar(local.theme_idx, cb, cx))
        .child(toolbar)
        .when(shows(1), |d| d.child(quote_stage(lit, theme, cb, cx)))
        .when(shows(2), |d| {
            d.child(direct_stage(theme, search.clone(), cb, cx))
        })
        .when(shows(3), |d| {
            d.child(stages::groups_stage(theme, search, cb, cx))
        })
        .when(shows(4), |d| d.child(stages::media_stage(theme, cb, cx)))
        .when(shows(5), |d| d.child(stages::voice_stage(&local, cb, cx)))
        .when(shows(6), |d| {
            d.child(stages::files_tasks_stage(&local, cb, cx))
                .child(stages::cards_stage(cb, cx))
        })
        .when(shows(7), |d| d.child(stages::system_stage(theme, cx)))
}
