// [INPUT]: 依赖 gpui-kit（gpui 的 div、use_keyed_state），primitives::dsl，chat::row 的 reply_lane（AI 回复的列宽），chat::meta 的 ChatNote（系统行与私聊同一副居中灰字，ChatNote::time 拼时刻），components::count_badge 的 CountBadge（失败角标），components::button 的 OnClick，primitives::surface 的 Look（AI 签），foundation::motion 的 MotionExt、Enter、转场登记表 transition::APPEAR 与位移 offset::APPEAR（升起），foundation::palette 的 sender1…7（名字色）、muted 与 muted-foreground，foundation::tokens 的 bubble（MIN_INSET · PADDING_H · STACK_SPACING）、chat（blockSpacing、group* 一组）、style、space 与 radius。
// [OUTPUT]: 提供 BubbleSender、SENDER_TONES、sender_label、GroupChatRow 与 GroupSystemRow。BubbleSender 是群聊组首发送者（名字、七色位次与可选 AI 签）；SENDER_TONES 是名字有几种颜色；sender_label 是气泡内首行与裸媒体块上方的统一名字行；GroupChatRow 是照 iOS 群聊范式的左对齐气泡行（底对齐组尾头像列 + 气泡/媒体列 + 右侧失败角标 + 下方底排）；GroupSystemRow 是群聊居中系统行。
// [POS]: chat/ 的群聊行，1:1 对齐 iOS CCChatGroupRole + CCChatLayoutEngine 群聊范式：所有消息（他人与我）一律贴左，气泡外穿各自皮（dress），左侧恒留头像列宽（groupAvatar + groupAvatarGap，大端 32 + 10），组尾（is_last）贴底摆标准舷窗脸（items_end），短行由行高自然兜底不越界；组首（is_first）顶部让出 groupHeadTop（16），组内让出 stackSpacing（3）；appear 仅在挂载那一下记住，走 transition::APPEAR 自下方升起 offset::APPEAR。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::meta::ChatNote;
use super::row::reply_lane;
use crate::components::{button::OnClick, count_badge::CountBadge};
use crate::foundation::{
    Tone,
    motion::{Enter, MotionExt, offset, transition},
    palette as c,
    theme::ink,
    tokens,
};
use crate::primitives::{dsl::*, surface::Look};
use tokens::{bubble as B, chat as C};

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 几何与发送者名字：头像列宽 = groupAvatar + groupAvatarGap（32 + 10）；七色名字与 AI 签
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 头像列宽：群聊行的舷窗脸（大端头像小档 32）
const FACE: f32 = C::GROUP_AVATAR;

/// 名字有几种颜色
pub const SENDER_TONES: usize = 7;
/// 名字的七色（palette 的 sender1…7）
const SENDERS: [Tone; SENDER_TONES] = [
    c::SENDER1,
    c::SENDER2,
    c::SENDER3,
    c::SENDER4,
    c::SENDER5,
    c::SENDER6,
    c::SENDER7,
];

/// 一个发送者的名字色
fn tone_of(tone: usize, cx: &App) -> Hsla {
    ink(SENDERS[tone % SENDERS.len()], cx)
}

/// 名字后的身份签（AI）：muted 底的小块，时间档字、medium、灰
fn sender_badge(text: SharedString, cx: &App) -> impl IntoElement {
    div()
        .fixed_box()
        .px_n(tokens::space::_4)
        .type_style(style::LABEL_MEDIUM)
        .muted_fg(cx)
        .squircle_look(tokens::radius::SM, Look::new().fill(ink(c::MUTED, cx)))
        .child(text)
}

/// 群聊组首的发送者：名字、名字色位次（宿主按 SENDER_TONES 取）、可选的身份签（AI，已本地化）
#[derive(Clone, Debug)]
pub struct BubbleSender {
    pub name: SharedString,
    pub tone: usize,
    pub badge: Option<SharedString>,
}

/// 群聊发送者名字行：七色、medium，可挂 AI 签。
/// 气泡内作为首行（inset = false）；组首第一块为裸媒体/语音/文件/任务卡时摆在该块上方并左缩进 B::PADDING_H（inset = true）。
pub fn sender_label(sender: BubbleSender, inset: bool, cx: &App) -> Div {
    hstack(C::TIME_GAP)
        .min_w_0()
        .when(inset, |d| d.pl_n(B::PADDING_H))
        .child(
            div()
                .truncate_line()
                .type_style(style::CHAT_MEDIUM)
                .text_color(tone_of(sender.tone, cx))
                .child(sender.name),
        )
        .when_some(sender.badge, |d, b| d.child(sender_badge(b, cx)))
}

/// 群聊的一行消息（iOS 气泡 + 气泡内昵称范式）：所有消息贴左、左侧恒留头像列宽、组尾贴底放脸
#[derive(IntoElement)]
pub struct GroupChatRow {
    id: ElementId,
    first: bool,
    max_width: Option<f32>,
    reply: bool,
    avatar: Option<AnyElement>,
    appear: bool,
    failed: Option<OnClick>,
    footer: Option<AnyElement>,
    children: Vec<AnyElement>,
}

impl GroupChatRow {
    /// 以 id 造一行（id 同时是升起与挂载状态的键）。
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            first: true,
            max_width: None,
            reply: false,
            avatar: None,
            appear: false,
            failed: None,
            footer: None,
            children: Vec::new(),
        }
    }
    /// 是不是同一发送者分组的第一条：组首顶距 groupHeadTop，组内 stackSpacing
    pub fn first(mut self, f: bool) -> Self {
        self.first = f;
        self
    }
    /// 内容上限由宿主列表面板预算下发；右侧另留最小留白 MIN_INSET
    pub fn max_width(mut self, width: f32) -> Self {
        self.max_width = Some(width.max(0.));
        self
    }
    /// AI 的回复：内容列照 reply_lane 随行宽放宽，不再另留 MIN_INSET
    pub fn reply(mut self, r: bool) -> Self {
        self.reply = r;
        self
    }
    /// 组尾的脸（宿主只在 p.is_last 传标准 Avatar，边长 groupAvatar），贴底对齐内容列底沿；非组尾传 None
    pub fn avatar(mut self, a: Option<AnyElement>) -> Self {
        self.avatar = a;
        self
    }
    /// 挂载时以登记表 appear 那一档升起（宿主只在自己刚发出的那条给；挂载那一下记住，之后改了不重放）
    pub fn appear(mut self, a: bool) -> Self {
        self.appear = a;
        self
    }
    /// 发送失败（只挂在我的消息上）：内容右侧贴底一枚角标，点即重发
    pub fn failed(mut self, retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.failed = Some(Rc::new(retry));
        self
    }
    /// 内容列下面的一排（已编辑），左缘对齐气泡列
    pub fn footer(mut self, el: Option<AnyElement>) -> Self {
        self.footer = el;
        self
    }
    /// 一块内容（气泡、相册、播放器、文件卡、任务卡或裸块上方发送者名字容器）
    pub fn child(mut self, el: impl IntoElement) -> Self {
        self.children.push(el.into_any_element());
        self
    }
}

impl RenderOnce for GroupChatRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // 挂载那一下记住要不要升起：送达之后状态变了也不中断、不重放
        let appear = *window
            .use_keyed_state((self.id.clone(), "appear"), cx, |_, _| self.appear)
            .read(cx);

        // ━━━ 内容列：气泡与媒体竖排贴左，留出右沿 MIN_INSET；头像列恒留 FACE 宽、组尾脸经 items_end 贴底 ━━━
        let gutter = div().fixed_box().w_n(FACE).children(self.avatar);
        let content = if self.reply {
            reply_lane(self.max_width.unwrap_or_default()).gap_n(B::STACK_SPACING)
        } else {
            grow_col_gap(B::STACK_SPACING)
                .items_start()
                .pr_n(B::MIN_INSET)
                .when_some(self.max_width, |d, width| d.max_w_n(width + B::MIN_INSET))
        }
        .children(self.children);
        let badge = self.failed.map(|retry| {
            div()
                .id("fail")
                .flex()
                .fixed_box()
                .self_end()
                .pl_n(C::FAIL_BADGE_GAP)
                .cursor_pointer()
                .child(CountBadge::alert())
                .on_click(move |e, w, cx| retry(e, w, cx))
        });
        let main = div()
            .flex()
            .w_full()
            .items_end()
            .gap_n(C::GROUP_AVATAR_GAP)
            .child(gutter)
            .child(content)
            .children(badge);

        let footer = self.footer.map(|f| {
            div()
                .flex()
                .flex_wrap()
                .gap_n(tokens::space::_4)
                .mt_n(B::STACK_SPACING)
                .pl_n(FACE + C::GROUP_AVATAR_GAP)
                .child(f)
        });

        let body = col_full().relative().child(main).children(footer);
        let item = div()
            .w_full()
            .pt_n(if self.first {
                C::GROUP_HEAD_TOP
            } else {
                B::STACK_SPACING
            })
            .child(body);
        if appear {
            item.enter(
                (self.id, "appear"),
                Enter::FromBelow(offset::APPEAR),
                transition::APPEAR,
            )
            .into_any_element()
        } else {
            div().id(self.id).w_full().child(item).into_any_element()
        }
    }
}

/// 群聊的系统行（成员进出、改名、撤回与删除的墓碑、置顶、通话、投票结果）：与私聊同一副居中灰字（ChatNote），说明后隔一枚钉系统界面字的 em 空格跟时刻
#[derive(IntoElement)]
pub struct GroupSystemRow {
    text: SharedString,
    time: Option<SharedString>,
}

impl GroupSystemRow {
    /// 以一句说明造一行。
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            time: None,
        }
    }
    /// 说明之后的时刻。
    pub fn time(mut self, t: Option<SharedString>) -> Self {
        self.time = t;
        self
    }
}

impl RenderOnce for GroupSystemRow {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // 一段字居中折行：说明与时刻由 ChatNote 拼成一串（间隔的 em 空格钉系统界面字量），不做横排里按内容定宽的两块
        ChatNote::new(self.text).time(self.time)
    }
}
