// [INPUT]: 依赖实验室参数、气泡主题、生产消息组件与回调。
// [OUTPUT]: 提供文字、Markdown、语音、音频、文件、任务、相册与长文样本。
// [POS]: 实验室按内容类型装配消息，交由预览行布局。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use super::super::{ShowcaseCallbacks, ShowcaseState};
use super::{FORMS, LabLocal, QUOTES, VARIANTS, marks, resolve_theme};
use crate::chat::{
    AudioBubble, BubbleQuote, BubbleSender, FileCard, FileCardState, InlineLabels, InlinePlayback,
    MediaAlbum, MediaCell, MediaTile, MessageBubble, TaskCard, TaskState, VoiceBubble,
};
use crate::components::toast::ToastKind;
use crate::foundation::icons::Icon;
use crate::foundation::tokens::chat as C;
use crate::geometry::bubble::BubbleSide;
use gpui_kit::*;

const TASKS: [(TaskState, &str); 5] = [
    (TaskState::Running, "进行中"),
    (TaskState::NeedsInput, "待确认"),
    (TaskState::Done, "已完成"),
    (TaskState::Failed, "失败"),
    (TaskState::Canceled, "已取消"),
];
const WAVE: &[u8] = &[
    6, 11, 17, 24, 29, 21, 14, 9, 16, 25, 30, 26, 19, 12, 8, 15, 22, 28, 23, 17, 11, 18, 27, 24,
    16, 10, 14, 21, 26, 19, 13, 8,
];

fn tile(id: &'static str, video: bool, dur: Option<&'static str>) -> MediaTile {
    MediaTile {
        id: id.into(),
        picture: None,
        video,
        duration: dur.map(Into::into),
    }
}

fn cell(x: f32, width: f32, height: f32) -> MediaCell {
    MediaCell {
        x,
        y: 0.0,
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

fn long_stress() -> String {
    let mut s = String::from(
        "Cell 气泡长文原生折叠（42 行超过 FOLD_LINES=40，点击底部「展开全部」实时展开）：",
    );
    for i in 1..=42 {
        s.push_str(&format!(
            "\n{i:02}. 校验超长段落与划词选区稳定性 · https://heycell.im/p/bubble-lab-{i:02}"
        ));
    }
    s
}

pub(super) fn build_specimen(
    state: &ShowcaseState,
    local: &LabLocal,
    cb: &ShowcaseCallbacks,
) -> (Option<BubbleSender>, AnyElement) {
    let out = state.bubble_outgoing;
    let (form, _, is_grp) = FORMS[local.form_idx % FORMS.len()];
    let g_side = if is_grp || !out {
        BubbleSide::Incoming
    } else {
        BubbleSide::Outgoing
    };
    let dress = if out {
        BubbleSide::Outgoing
    } else {
        BubbleSide::Incoming
    };
    let (theme, _) = resolve_theme(local.theme_idx);
    let quote = QUOTES[local.quote_idx % QUOTES.len()]
        .1
        .map(|(a, t)| BubbleQuote {
            author: a.into(),
            text: t.into(),
        });
    let sender = is_grp.then(|| {
        if out {
            BubbleSender {
                name: "你".into(),
                tone: 2,
                badge: None,
            }
        } else {
            BubbleSender {
                name: "Lucy".into(),
                tone: 1,
                badge: Some("AI".into()),
            }
        }
    });
    let (uq, tq) = (cb.on_update_state.clone(), cb.on_toast.clone());
    let on_q = move |_: &ClickEvent, w: &mut Window, cx: &mut App| {
        uq(Box::new(|s| s.lit_demo = true), w, cx);
        tq(
            ToastKind::Info,
            "已触发骑跨引用跳回并点亮目标".into(),
            w,
            cx,
        );
    };
    let rate = C::VOICE_RATES[local.voice_rate_idx % C::VOICE_RATES.len()];
    let pb = |pos: f32, dur: f32| {
        local.voice_playing.then_some(InlinePlayback {
            playing: true,
            loading: false,
            position: pos,
            duration: dur,
            rate,
            scrubbing: false,
        })
    };
    let mk_b = |id: &'static str, tm: &'static str| {
        MessageBubble::new(id, g_side, form)
            .dress(dress)
            .theme(theme)
            .sender(sender.clone())
            .forwarded(local.forwarded.then(|| "转发自 陈默".into()))
            .quote(quote.clone())
            .on_quote(on_q.clone())
            .search_query(local.search_hl.then(|| "Cell".into()))
            .sending(local.sending)
            .dim(local.dim)
            .lit(state.lit_demo)
            .time(Some(tm.into()))
            .read(out && !is_grp && local.read)
    };

    match state.bubble_variant % VARIANTS.len() {
        0 => {
            let txt = "@林远 气泡实验室实时预览：Cell 五色立体皮、平滑超椭圆角、骑跨引用与鼠标划词选中同步生效。";
            (
                None,
                mk_b("ds-blab-txt", "21:30")
                    .marks(marks(txt, &["@林远"]))
                    .text(txt)
                    .into_any_element(),
            )
        }
        1 => {
            let tl = cb.on_toast.clone();
            let md = "**Markdown 实时样本**：支持 *斜体*、`BubbleForm::Capsule` 行内代码与外链 https://heycell.im 。\n\n1. 支持拖拽局部划词与双击选词\n2. 命中关键词 `Cell` 自动黄底高亮\n\n```rust\nbubble_outline(side, form, w, h, [0., 0.])\n```";
            let el = mk_b("ds-blab-md", "21:31")
                .markdown(true)
                .on_link(move |u, w, cx| {
                    tl(
                        ToastKind::Info,
                        format!("实验室链接点击：{u}").into(),
                        w,
                        cx,
                    )
                })
                .text(md);
            (None, el.into_any_element())
        }
        2 => {
            let (up, ur, tr) = (
                cb.on_update_state.clone(),
                cb.on_update_state.clone(),
                cb.on_toast.clone(),
            );
            let v = VoiceBubble::new("ds-blab-v", g_side, form, labels())
                .dress(dress)
                .duration(24.0)
                .samples(WAVE)
                .unread(!out && !local.voice_playing)
                .sending(local.sending)
                .time(Some("21:32".into()))
                .playback(pb(9.0, 24.0), None)
                .on_toggle(move |_, w, cx| {
                    let s = cx.default_global::<LabLocal>();
                    s.voice_playing = !s.voice_playing;
                    up(Box::new(|_| {}), w, cx);
                })
                .on_rate(move |_, w, cx| {
                    let s = cx.default_global::<LabLocal>();
                    s.voice_rate_idx = (s.voice_rate_idx + 1) % C::VOICE_RATES.len();
                    let n = C::VOICE_RATES[s.voice_rate_idx];
                    ur(Box::new(|_| {}), w, cx);
                    tr(ToastKind::Info, format!("语音倍速：{n}×").into(), w, cx);
                });
            (sender, v.into_any_element())
        }
        3 => {
            let up = cb.on_update_state.clone();
            let a = AudioBubble::new("ds-blab-a", g_side, form, labels())
                .dress(dress)
                .name("Cell_Design_Review_2026_Master.m4a")
                .size("6.8 MB")
                .duration(187.0)
                .sending(local.sending)
                .time(Some("21:33".into()))
                .playback(pb(52.0, 187.0), None)
                .on_toggle(move |_, w, cx| {
                    let s = cx.default_global::<LabLocal>();
                    s.voice_playing = !s.voice_playing;
                    up(Box::new(|_| {}), w, cx);
                });
            (sender, a.into_any_element())
        }
        4 => {
            let (fst, meta, tab, act) = match local.file_step % 3 {
                0 => (FileCardState::Remote, "14.2 MB · 点击下载", false, None),
                1 => (
                    FileCardState::Transferring { progress: 0.64 },
                    "9.1 / 14.2 MB",
                    true,
                    None,
                ),
                _ => (
                    FileCardState::Cached,
                    "14.2 MB",
                    false,
                    Some("在访达中显示"),
                ),
            };
            let (uo, ui, ta) = (
                cb.on_update_state.clone(),
                cb.on_update_state.clone(),
                cb.on_toast.clone(),
            );
            let f = FileCard::new(
                "ds-blab-f",
                "Cell_Desktop_Bubble_Geometry_Spec_2026.pdf",
                meta,
            )
            .state(fst)
            .meta_tabular(tab)
            .action_label(act)
            .time(Some("21:34".into()))
            .on_open(move |_, w, cx| {
                let s = cx.default_global::<LabLocal>();
                s.file_step = (s.file_step + 1) % 3;
                uo(Box::new(|_| {}), w, cx);
            })
            .on_icon_click(move |_, w, cx| {
                let s = cx.default_global::<LabLocal>();
                s.file_step = if s.file_step % 3 == 1 { 0 } else { 1 };
                ui(Box::new(|_| {}), w, cx);
            })
            .on_action(move |_, w, cx| {
                ta(ToastKind::Success, "已在访达中定位示例 PDF".into(), w, cx)
            });
            (sender, f.into_any_element())
        }
        5 => {
            let (st, lbl) = TASKS[(local.task_step as usize) % TASKS.len()];
            let (upd, toast) = (cb.on_update_state.clone(), cb.on_toast.clone());
            let t = TaskCard::new(
                "ds-blab-tk",
                Icon::CheckOk,
                "任务 · 点击切换五态",
                "五端气泡轮廓像素级一致性巡检",
            )
            .state(st, Some(lbl.into()))
            .time(Some("21:35".into()))
            .on_open(move |_, w, cx| {
                let l = cx.default_global::<LabLocal>();
                l.task_step = (l.task_step + 1) % TASKS.len() as u8;
                let n = TASKS[l.task_step as usize].1;
                upd(Box::new(|_| {}), w, cx);
                toast(
                    ToastKind::Info,
                    format!("任务卡状态切换为：{n}").into(),
                    w,
                    cx,
                );
            });
            (sender, t.into_any_element())
        }
        6 => {
            let (upd, toast) = (cb.on_update_state.clone(), cb.on_toast.clone());
            let open =
                move |i: usize, _: Vec<crate::viewer::Anchor>, w: &mut Window, cx: &mut App| {
                    let l = cx.default_global::<LabLocal>();
                    l.media_step = (l.media_step + 1) % 3;
                    let n = ["单图", "双图拼图", "视频封面"][l.media_step as usize];
                    upd(Box::new(|_| {}), w, cx);
                    toast(
                        ToastKind::Info,
                        format!("点击第 {} 格 · 切换相册形态为 {n}", i + 1).into(),
                        w,
                        cx,
                    );
                };
            let album = match local.media_step % 3 {
                0 => MediaAlbum::new(
                    "ds-blab-m1",
                    vec![tile("ds-bt1", false, None)],
                    vec![cell(0.0, 220.0, 138.0)],
                ),
                1 => MediaAlbum::new(
                    "ds-blab-m2",
                    vec![tile("ds-bt2a", false, None), tile("ds-bt2b", false, None)],
                    vec![cell(0.0, 108.0, 132.0), cell(112.0, 108.0, 132.0)],
                ),
                _ => MediaAlbum::new(
                    "ds-blab-m3",
                    vec![tile("ds-bt3", true, Some("01:42"))],
                    vec![cell(0.0, 220.0, 124.0)],
                ),
            }
            .time(Some("21:36".into()))
            .on_open(open);
            (sender, album.into_any_element())
        }
        _ => (
            None,
            mk_b("ds-blab-fold", "21:37")
                .fold(Some("展开全部".into()))
                .text(long_stress())
                .into_any_element(),
        ),
    }
}
