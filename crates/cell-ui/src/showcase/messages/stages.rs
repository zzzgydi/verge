// [INPUT]: 依赖聊天、相册、语音、文件和任务组件。
// [OUTPUT]: 提供群聊、媒体、音频、文件任务、内容卡和系统消息样本。
// [POS]: 消息分区按筛选项装配真实聊天行。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::chat::{
    AudioBubble, BubbleTheme, CardChoice, CardLead, CardLine, CardPoll, ChatDivider, ChatNote,
    ChatRow, FileCard, FileCardState, FilePaperSheet, GroupChatRow, GroupSystemRow, InlineLabels,
    InlinePlayback, MediaAlbum, MediaCell, MediaTile, MessageBubble, MessageCard, MessageText,
    Prose, Sticker, TaskCard, TaskState, VoiceBubble, sender_label,
};
use crate::components::avatar::{Avatar, AvatarKind};
use crate::components::toast::ToastKind;
use crate::foundation::icons::Icon;
use crate::foundation::palette as c;
use crate::foundation::theme::ink;
use crate::foundation::tokens::{chat as C, radius, space, width};
use crate::geometry::bubble::BubbleSide;
use crate::primitives::dsl::*;
use crate::primitives::skin;
use crate::primitives::surface::Look;

use super::super::ShowcaseCallbacks;
use super::{
    F_BOT, F_ONE, G_BOT, G_ONE, G_TOP, MessagesLocal, WAVE, av, dm, grp, marks, sender, stage,
    toast_cb,
};

const PAPERS: [(&str, &str); 9] = [
    ("CrommaBP.pdf", "PDF"),
    ("架构方案.docx", "DOCX"),
    ("整理说明.txt", "TXT"),
    ("数据看板.xlsx", "XLSX"),
    ("messages.rs", "RS"),
    ("release.zip", "ZIP"),
    ("keynote.mp4", "MP4"),
    ("design.fig", "FIG"),
    ("archive.dat", "DAT"),
];

const TASKS: [(&str, &str, TaskState, &str); 5] = [
    (
        "ds-task-run",
        "构建并部署活动细胞 v2.4",
        TaskState::Running,
        "进行中",
    ),
    (
        "ds-task-wait",
        "确认生产数据库迁移窗口",
        TaskState::NeedsInput,
        "待确认",
    ),
    (
        "ds-task-done",
        "全仓 19 道真相闸回归校验",
        TaskState::Done,
        "已完成",
    ),
    (
        "ds-task-fail",
        "外部 Webhook 连通性探针",
        TaskState::Failed,
        "失败",
    ),
    (
        "ds-task-cancel",
        "测试环境定时清理任务",
        TaskState::Canceled,
        "已取消",
    ),
];

fn tile(id: &'static str, video: bool, dur: Option<&'static str>) -> MediaTile {
    MediaTile {
        id: id.into(),
        picture: None,
        video,
        duration: dur.map(Into::into),
    }
}

fn cell(x: f32, y: f32, width: f32, height: f32) -> MediaCell {
    MediaCell {
        x,
        y,
        width,
        height,
    }
}

fn labels() -> InlineLabels {
    InlineLabels {
        play: "播放".into(),
        pause: "暂停".into(),
        speed: "切换倍速".into(),
    }
}

pub(super) fn groups_stage(
    theme: BubbleTheme,
    search: Option<SharedString>,
    cb: &ShowcaseCallbacks,
    cx: &App,
) -> Div {
    let lucy = "@林远 @全体成员 刚完成全仓 18 道真相闸巡检，Cell 群聊读扩散误差为 0。";
    let bare = "@林远 这是无气泡 MessageText 范式，支持行内 @ 洗底、Markdown 与已编辑尾注。";
    let t_prose = cb.on_toast.clone();
    let body = vstack_full(space::_4)
        .child(grp(
            "ds-g1",
            true,
            None,
            MessageBubble::new("ds-bg1", BubbleSide::Incoming, G_TOP)
                .theme(theme)
                .sender(Some(sender("陈默", 0, None)))
                .text("群聊同人连发第一句不画头像，收紧下角，把注意力留给整组内容。"),
        ))
        .child(grp(
            "ds-g2",
            false,
            av(AvatarKind::Person, "陈默"),
            MessageBubble::new("ds-bg2", BubbleSide::Incoming, G_BOT)
                .theme(theme)
                .text("组尾气泡带 Telegram 侧撇平底尾，左下精确指向 32px 成员头像。")
                .time(Some("17:02".into())),
        ))
        .child(grp(
            "ds-g-lucy",
            true,
            av(AvatarKind::Bot, "Lucy"),
            MessageBubble::new("ds-bg-lucy", BubbleSide::Incoming, G_ONE)
                .theme(theme)
                .sender(Some(sender("Lucy", 1, Some("AI"))))
                .marks(marks(lucy, &["@林远", "@全体成员"]))
                .search_query(search)
                .text(lucy)
                .time(Some("17:03".into())),
        ))
        .child(grp(
            "ds-g-me",
            true,
            av(AvatarKind::Person, "林远"),
            MessageBubble::new("ds-bg-me", BubbleSide::Incoming, G_ONE)
                .dress(BubbleSide::Outgoing)
                .theme(theme)
                .sender(Some(sender("你", 2, None)))
                .text("收到！我方在群聊里依旧贴左带 TG 侧撇尾，穿我方气泡皮并随配色实时联动。")
                .time(Some("17:04".into())),
        ))
        .child(
            GroupChatRow::new("ds-g-card")
                .first(true)
                .max_width(width::_440)
                .avatar(av(AvatarKind::Person, "苏晓"))
                .child(sender_label(sender("苏晓", 3, None), true, cx))
                .child(
                    TaskCard::new("ds-g-task", Icon::CheckOk, "群聊任务", "核对 1.0 桌面端气泡验收清单")
                        .state(TaskState::Running, Some("进行中".into()))
                        .time(Some("17:05".into()))
                        .on_open(toast_cb(cb, ToastKind::Info, "打开群内任务卡详情")),
                ),
        )
        .child(ChatDivider::new("无气泡文本与 AI 叙述原语（MessageText · Prose）"))
        .child(
            GroupChatRow::new("ds-g-plain")
                .first(true)
                .max_width(width::_440)
                .avatar(av(AvatarKind::Person, "林远"))
                .child(sender_label(sender("林远", 4, None), false, cx))
                .child(
                    MessageText::new("ds-g-text", bare)
                        .marks(marks(bare, &["@林远"]))
                        .edited(Some("(已编辑)".into())),
                ),
        )
        .child(
            ChatRow::new("ds-g-prose", BubbleSide::Incoming)
                .first(true)
                .reply(true)
                .max_width(width::_440)
                .child(
                    Prose::new("**Prose（AI 无气泡叙述）**：直接铺在面板底上，支持 `inline code` 与链接 https://heycell.im 。")
                        .on_link(move |u, w, cx| {
                            t_prose(ToastKind::Info, format!("打开 AI 正文链接：{u}").into(), w, cx)
                        }),
                ),
        );
    stage(
        "群聊全态 · TG 侧撇平底尾与七色身份",
        "同人连发收角 + 底对齐 32px 头像 · 七色名字 + AI 签 · 我方贴左穿 Outgoing 皮 · 裸块 sender_label · MessageText 与 Prose",
        body,
        cx,
    )
}

pub(super) fn media_stage(theme: BubbleTheme, cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let open = |name: &'static str, total: usize| {
        let toast = cb.on_toast.clone();
        move |idx: usize, _: Vec<crate::viewer::Anchor>, w: &mut Window, cx: &mut App| {
            toast(
                ToastKind::Info,
                format!("打开 {name}（第 {}/{total} 格）", idx + 1).into(),
                w,
                cx,
            );
        }
    };
    let one = MediaAlbum::new(
        "ds-ma-1",
        vec![tile("ds-t1", false, None)],
        vec![cell(0.0, 0.0, 220.0, 138.0)],
    )
    .on_open(open("单图查看器", 1));
    let two = MediaAlbum::new(
        "ds-ma-2",
        vec![
            tile("ds-t2a", false, None),
            tile("ds-t2b", false, None),
        ],
        vec![cell(0.0, 0.0, 108.0, 132.0), cell(112.0, 0.0, 108.0, 132.0)],
    )
    .time(Some("17:11".into()))
    .on_open(open("双图相册", 2));
    let four = MediaAlbum::new(
        "ds-ma-4",
        vec![
            tile("ds-t4a", false, None),
            tile("ds-t4b", false, None),
            tile("ds-t4c", true, Some("0:19")),
            tile("ds-t4d", false, None),
        ],
        vec![
            cell(0.0, 0.0, 108.0, 92.0),
            cell(112.0, 0.0, 108.0, 92.0),
            cell(0.0, 96.0, 108.0, 92.0),
            cell(112.0, 96.0, 108.0, 92.0),
        ],
    )
    .time(Some("17:12".into()))
    .on_open(open("四宫格混排相册", 4));
    let vid = MediaAlbum::new(
        "ds-ma-v",
        vec![tile("ds-tv", true, Some("02:18"))],
        vec![cell(0.0, 0.0, 220.0, 124.0)],
    )
    .time(Some("17:14".into()))
    .on_open(open("视频播放器", 1));

    let body = vstack_full(space::_8)
        .child(
            dm("ds-m-1", BubbleSide::Incoming, true, one).child(
                MessageBubble::new("ds-bm-cap", BubbleSide::Incoming, F_BOT)
                    .theme(theme)
                    .text("CELL_PHOTO_MESSAGE：单图采用平滑圆角与同构亮暗边，下方紧接说明气泡。")
                    .time(Some("17:10".into())),
            ),
        )
        .child(dm("ds-m-2", BubbleSide::Outgoing, true, two))
        .child(dm("ds-m-4", BubbleSide::Incoming, true, four))
        .child(dm("ds-m-v", BubbleSide::Outgoing, true, vid));
    stage(
        "视觉媒体相册 · PHOTO / VIDEO / ALBUM",
        "完全离线安全：单图、多宫格拼图、视频时长签与活锚点回调",
        body,
        cx,
    )
}

pub(super) fn voice_stage(local: &MessagesLocal, cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let rate = C::VOICE_RATES[local.voice_rate_idx % C::VOICE_RATES.len()];
    let lb = labels();
    let pb = |on: bool, pos: f32, dur: f32| {
        on.then_some(InlinePlayback {
            playing: true,
            loading: false,
            position: pos,
            duration: dur,
            rate,
            scrubbing: false,
        })
    };
    let (u_in, u_out, u_aud) = (
        cb.on_update_state.clone(),
        cb.on_update_state.clone(),
        cb.on_update_state.clone(),
    );
    let cycle = {
        let (upd, toast) = (cb.on_update_state.clone(), cb.on_toast.clone());
        move |_: &ClickEvent, w: &mut Window, cx: &mut App| {
            let st = cx.default_global::<MessagesLocal>();
            st.voice_rate_idx = (st.voice_rate_idx + 1) % C::VOICE_RATES.len();
            let next = C::VOICE_RATES[st.voice_rate_idx];
            upd(Box::new(|_| {}), w, cx);
            toast(
                ToastKind::Info,
                format!("倍速已切换为 {next}×").into(),
                w,
                cx,
            );
        }
    };
    let body = vstack_full(space::_6)
        .child(dm(
            "ds-v-in",
            BubbleSide::Incoming,
            true,
            VoiceBubble::new("ds-vb-in", BubbleSide::Incoming, F_ONE, lb.clone())
                .duration(14.0)
                .samples(WAVE)
                .unread(local.voice_in_unread)
                .time(Some("17:20".into()))
                .playback(pb(local.voice_in_playing, 6.0, 14.0), None)
                .on_toggle(move |_, w, cx| {
                    let s = cx.default_global::<MessagesLocal>();
                    s.voice_in_playing = !s.voice_in_playing;
                    s.voice_in_unread = false;
                    u_in(Box::new(|_| {}), w, cx);
                })
                .on_rate(cycle.clone()),
        ))
        .child(dm(
            "ds-v-out",
            BubbleSide::Outgoing,
            true,
            VoiceBubble::new("ds-vb-out", BubbleSide::Outgoing, F_ONE, lb.clone())
                .duration(28.0)
                .samples(WAVE)
                .time(Some("17:21".into()))
                .playback(pb(local.voice_out_playing, 11.0, 28.0), None)
                .on_toggle(move |_, w, cx| {
                    let s = cx.default_global::<MessagesLocal>();
                    s.voice_out_playing = !s.voice_out_playing;
                    u_out(Box::new(|_| {}), w, cx);
                })
                .on_rate(cycle),
        ))
        .child(
            GroupChatRow::new("ds-v-grp")
                .first(true)
                .max_width(width::_440)
                .avatar(av(AvatarKind::Person, "陈默"))
                .child(sender_label(sender("陈默", 0, None), true, cx))
                .child(
                    VoiceBubble::new("ds-vb-grp", BubbleSide::Incoming, G_ONE, lb.clone())
                        .duration(19.0)
                        .samples(WAVE)
                        .time(Some("17:22".into()))
                        .on_toggle(toast_cb(cb, ToastKind::Info, "播放群聊语音消息")),
                ),
        )
        .child(dm(
            "ds-a-in",
            BubbleSide::Incoming,
            true,
            AudioBubble::new("ds-ab-in", BubbleSide::Incoming, F_ONE, lb.clone())
                .name("Cell_Podcast_Ep05_Master.m4a")
                .size("8.4 MB")
                .duration(246.0)
                .time(Some("17:23".into()))
                .playback(pb(local.audio_playing, 74.0, 246.0), None)
                .on_toggle(move |_, w, cx| {
                    let s = cx.default_global::<MessagesLocal>();
                    s.audio_playing = !s.audio_playing;
                    u_aud(Box::new(|_| {}), w, cx);
                }),
        ))
        .child(dm(
            "ds-a-out",
            BubbleSide::Outgoing,
            true,
            AudioBubble::new("ds-ab-out", BubbleSide::Outgoing, F_ONE, lb)
                .name("会议纪要录音.m4a")
                .size("2.1 MB")
                .duration(92.0)
                .time(Some("17:24".into()))
                .sending(true),
        ));
    stage(
        "语音与音频行内播放器 · VOICE / AUDIO",
        "点击播停钮实时切换播放态（未读语音首播自动消红点），点击倍速胶囊循环 1× / 1.5× / 2×",
        body,
        cx,
    )
}

pub(super) fn files_tasks_stage(local: &MessagesLocal, cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let (fst, meta, tab, act) = match local.file_step % 3 {
        0 => (FileCardState::Remote, "8.9 MB · 点击下载", false, None),
        1 => (
            FileCardState::Transferring { progress: 0.64 },
            "5.7 / 8.9 MB",
            true,
            None,
        ),
        _ => (FileCardState::Cached, "8.9 MB", false, Some("在访达中显示")),
    };
    let (u_o, t_o, u_i, t_i) = (
        cb.on_update_state.clone(),
        cb.on_toast.clone(),
        cb.on_update_state.clone(),
        cb.on_toast.clone(),
    );
    let body = vstack_full(space::_8)
        .child(ChatDivider::new(
            "CELL_FILE_MESSAGE · 三态交互文件气泡（点击卡片或左侧槽位体验状态切换）",
        ))
        .child(dm(
            "ds-f-live",
            BubbleSide::Incoming,
            true,
            FileCard::new(
                "ds-fc-live",
                "CrommaBP_202608_Architecture_Review_Final.pdf",
                meta,
            )
            .state(fst)
            .meta_tabular(tab)
            .action_label(act)
            .time(Some("17:28".into()))
            .on_open(move |_, w, cx| {
                let st = cx.default_global::<MessagesLocal>();
                st.file_step = (st.file_step + 1) % 3;
                let msg = [
                    "已重置为未下载态",
                    "开始下载（64% 径向环，点左侧 × 可取消）",
                    "已缓存到本地，支持「在访达中显示」",
                ][st.file_step as usize];
                u_o(Box::new(|_| {}), w, cx);
                t_o(ToastKind::Info, msg.into(), w, cx);
            })
            .on_icon_click(move |_, w, cx| {
                let st = cx.default_global::<MessagesLocal>();
                let (n, msg) = match st.file_step % 3 {
                    0 => (1, "左侧热区触发下载"),
                    1 => (0, "已取消文件传输"),
                    _ => (2, "已打开本地缓存文件"),
                };
                st.file_step = n;
                u_i(Box::new(|_| {}), w, cx);
                t_i(ToastKind::Info, msg.into(), w, cx);
            })
            .on_action(toast_cb(
                cb,
                ToastKind::Success,
                "已在访达中定位 CrommaBP_202608.pdf",
            )),
        ))
        .child(dm(
            "ds-f-up",
            BubbleSide::Outgoing,
            true,
            FileCard::new(
                "ds-fc-up",
                "CELL-NET-v1.0-Protocol-Spec.pdf",
                "11.6 / 18.2 MB",
            )
            .state(FileCardState::Transferring { progress: 0.64 })
            .meta_tabular(true)
            .time(Some("17:31".into())),
        ))
        .child(ChatDivider::new(
            "FilePaperSheet · 实体折角纸张谱系（底部超椭圆压印凹槽）",
        ))
        .child(
            wrap_row(space::_12)
                .p_n(space::_12)
                .squircle_look(
                    radius::LG,
                    Look::new()
                        .fill(ink(c::CARD, cx))
                        .border(1.0, skin::hairline(cx)),
                )
                .children(PAPERS.into_iter().map(|(f, t)| {
                    vstack(space::_4)
                        .items_center()
                        .child(FilePaperSheet::new(f))
                        .child(muted_label(t, style::CAPTION, cx).mono())
                })),
        )
        .child(ChatDivider::new(
            "CELL_TASK_MESSAGE · Agent 任务卡五态全集（Running 状态字呼吸）",
        ))
        .children(
            TASKS
                .into_iter()
                .enumerate()
                .map(|(i, (id, title, st, lbl))| {
                    let toast = cb.on_toast.clone();
                    let mut card = TaskCard::new(id, Icon::CheckOk, "任务", title)
                        .state(st, Some(lbl.into()))
                        .time(Some(format!("17:{}", 38 + i).into()));
                    if st != TaskState::Canceled {
                        card = card.on_open(move |_, w, cx| {
                            let kind = if st == TaskState::Failed {
                                ToastKind::Error
                            } else {
                                ToastKind::Info
                            };
                            toast(kind, format!("打开任务：{title}（{lbl}）").into(), w, cx);
                        });
                    }
                    dm(
                        ElementId::Name(format!("ds-tk-row-{i}").into()),
                        BubbleSide::Incoming,
                        i == 0,
                        card,
                    )
                }),
        );
    stage(
        "三态实体文件与 Agent 任务卡 · FileCard / TaskCard",
        "文件气泡支持超长文件名中间省略保后缀、径向传输环取消与已缓存定位链接；任务卡完整呈现五态",
        body,
        cx,
    )
}

/// 投票样本：（选项、票数、我选的、测验的正确格）
fn ballot_sample(open: bool, multiple: bool, quiz: bool, cb: &ShowcaseCallbacks) -> CardPoll {
    let options = [
        ("周六上午，江边骑行", 6, true, false),
        ("周日下午，去看那场很晚才散的露天电影", 9, false, true),
        ("都行", 1, false, false),
    ];
    CardPoll {
        choices: options
            .into_iter()
            .map(|(text, count, picked, correct)| {
                let toast = cb.on_toast.clone();
                let choice = CardChoice::new(text, if open { 0 } else { count })
                    .picked(picked && (multiple || !open))
                    .correct(correct && quiz && !open);
                if open {
                    choice.on_pick(move |_, w, cx| toast(ToastKind::Info, text.into(), w, cx))
                } else {
                    choice
                }
            })
            .collect(),
        open,
        multiple,
        quiz,
        voters: 16,
    }
}

pub(super) fn cards_stage(cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let open = |text: &'static str| {
        let toast = cb.on_toast.clone();
        move |_: &ClickEvent, w: &mut Window, cx: &mut App| {
            toast(ToastKind::Info, text.into(), w, cx)
        }
    };
    let line = |author: Option<&'static str>, text: &'static str| CardLine {
        author: author.map(Into::into),
        text: text.into(),
    };
    let poll = |id: &'static str, rule: &'static str, sample: CardPoll| {
        MessageCard::new(id, "这周末大家想做什么？")
            .detail(rule)
            .note("16 人已投")
            .poll(sample)
            .time(Some("18:20".into()))
    };
    let cards = [
        MessageCard::new("ds-card-place", "武康大楼")
            .lead(CardLead::Glyph(Icon::MapPin))
            .detail("上海市徐汇区淮海中路 1850 号")
            .on_open(open("打开地图")),
        MessageCard::new("ds-card-contact", "陈默")
            .lead(CardLead::Face(
                Avatar::new(AvatarKind::Person, space::_40)
                    .name("陈默")
                    .into_any_element(),
            ))
            .detail("名片")
            .action("发消息")
            .on_open(open("打开资料")),
        MessageCard::new("ds-card-cell", "拼车表")
            .lead(CardLead::Glyph(Icon::Apps))
            .detail("应用")
            .action("打开")
            .on_open(open("打开细胞")),
        MessageCard::new("ds-card-merged", "聊天记录")
            .lines(vec![
                line(Some("林远"), "明天几点出发？"),
                line(Some("陈默"), "[图片]"),
                line(None, "名字还没到的一句"),
                line(Some("Lucy"), "九点，在南门集合，记得带水"),
            ])
            .note("共 12 条消息")
            .on_open(open("打开聊天记录")),
        poll("ds-poll-one", "单选", ballot_sample(true, false, false, cb)),
        poll("ds-poll-many", "多选 · 匿名", ballot_sample(true, true, false, cb))
            .on_action("投票", open("投票")),
        poll("ds-poll-result", "单选", ballot_sample(false, false, false, cb))
            .on_action("撤回投票", open("撤回投票")),
        poll("ds-poll-quiz", "测验", ballot_sample(false, false, true, cb)),
    ];
    let body = vstack_full(space::_8)
        .children(cards.into_iter().enumerate().map(|(i, card)| {
            dm(
                ElementId::Name(format!("ds-card-row-{i}").into()),
                BubbleSide::Incoming,
                true,
                card,
            )
        }))
        .child(dm(
            "ds-card-sticker",
            BubbleSide::Incoming,
            true,
            Sticker::new("🪿").time(Some("18:21".into())),
        ));
    stage(
        "内容卡与贴纸 · MessageCard / Sticker",
        "位置、名片、细胞、合并转发与投票共用一副内格；单个表情放大画",
        body,
        cx,
    )
}

pub(super) fn system_stage(theme: BubbleTheme, cx: &App) -> Div {
    let notes = [
        "你 撤回了一条消息",
        "陈默 撤回了一条消息",
        "该消息已被管理员删除",
    ];
    let fallbacks = [
        (
            "ds-sys-seal",
            "ds-b-seal",
            "[密态消息] 验证已读凭证后解锁原文",
            "17:50",
        ),
        (
            "ds-sys-unsup",
            "ds-b-unsup",
            "[未支持的消息类型] application/x-cell-spatial-canvas · 请升级到最新版 Cell 查看",
            "17:51",
        ),
    ];
    let body = vstack_full(space::_4)
        .child(ChatDivider::new("今天 · 16:40"))
        .child(ChatNote::new("林远 创建了群聊「Cell 架构委员会」"))
        .child(GroupSystemRow::new("林远 邀请 陈默、Lucy 加入了群聊").time(Some("16:41".into())))
        .child(
            GroupSystemRow::new("林远 将群名称修改为「Cell 内核与协议组」")
                .time(Some("16:42".into())),
        )
        .child(ChatDivider::new("以下为新消息"))
        .children(notes.into_iter().map(ChatNote::new))
        .child(ChatDivider::new(
            "特殊协议态 · CELL_SEALED_MESSAGE & CELL_UNSUPPORTED_MESSAGE",
        ))
        .children(fallbacks.into_iter().map(|(rid, bid, txt, tm)| {
            dm(
                rid,
                BubbleSide::Incoming,
                true,
                MessageBubble::new(bid, BubbleSide::Incoming, F_ONE)
                    .theme(theme)
                    .dim(true)
                    .text(txt)
                    .time(Some(tm.into())),
            )
        }));
    stage(
        "日期分隔 · 系统服务 · 撤回墓碑与协议兜底",
        "居中纯灰字无左右横线（ChatDivider / ChatNote / GroupSystemRow）与 dim 淡化协议降级兜底",
        body,
        cx,
    )
}
