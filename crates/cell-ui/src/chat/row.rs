// [INPUT]: 依赖 gpui-kit（gpui 的 div），primitives::dsl，geometry::bubble 的 BubbleSide，components::count_badge 的 CountBadge（失败角标），components::button 的 OnClick，foundation::tokens 的 bubble、chat、home。
// [OUTPUT]: 提供 ChatRow 与 crate 内的 reply_lane（AI 回复的内容列宽，GroupChatRow 同用）。ChatRow 收 side、first、max_width、reply、failed、footer、children。
// [POS]: chat/的气泡行，只给私聊（人与 AI）与引导页的一问一答；群聊走 group_row 的 GroupChatRow。web chat/chat-row.tsx（iOS CCChatLayoutEngine.row）的同一种摆法：他的贴左、我的贴右，另一侧至少留白 minInset。组首离上一行 groupSpacing、组内 stackSpacing。内容取 min(宿主预算, 行宽扣留白)，短气泡按本身内容定宽；reply 的行改按面板宽取比（chat.lucyBubbleMaxRatio），下限仍是宿主预算。失败的那条在我的内容外侧挂「!」角标（点即重发）。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::{button::OnClick, count_badge::CountBadge};
use crate::foundation::tokens::{bubble as B, chat as C, space};
use crate::geometry::bubble::BubbleSide;
use crate::primitives::dsl::*;

/// AI 回复的内容列，摆进横排的 flex 行：宽 = max(行宽 × LUCY_BUBBLE_MAX_RATIO, floor)，行比 floor 窄时收到行宽。
/// 由布局逐帧解出，面板拖宽即跟；短回复仍按本身内容定宽、贴左
pub(super) fn reply_lane(floor: f32) -> Div {
    col()
        .items_start()
        .flex_grow_0()
        .flex_shrink(1.)
        .flex_basis(px(floor))
        .min_w(relative(C::LUCY_BUBBLE_MAX_RATIO))
}

/// 私聊时间线的一行：按左右摆气泡，失败时挂角标。
#[derive(IntoElement)]
pub struct ChatRow {
    id: ElementId,
    side: BubbleSide,
    first: bool,
    max_width: Option<f32>,
    reply: bool,
    failed: Option<OnClick>,
    footer: Option<AnyElement>,
    children: Vec<AnyElement>,
}

impl ChatRow {
    /// 以 id 与左右造一行。
    pub fn new(id: impl Into<ElementId>, side: BubbleSide) -> Self {
        Self {
            id: id.into(),
            side,
            first: true,
            max_width: None,
            reply: false,
            failed: None,
            footer: None,
            children: Vec::new(),
        }
    }
    /// 是不是一组的第一条
    pub fn first(mut self, f: bool) -> Self {
        self.first = f;
        self
    }
    /// 内容上限由宿主列表面板预算下发；flex 可用宽另扣失败角标与最小留白。
    pub fn max_width(mut self, width: f32) -> Self {
        self.max_width = Some(width.max(0.));
        self
    }
    /// AI 的回复：内容列照 reply_lane 随行宽放宽，不再另留 MIN_INSET
    pub fn reply(mut self, r: bool) -> Self {
        self.reply = r;
        self
    }
    /// 发送失败（只挂在我的消息上）：点角标重发
    pub fn failed(mut self, retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.failed = Some(Rc::new(retry));
        self
    }
    /// 挂在内容下面、与内容同侧对齐的一排（已编辑）
    pub fn footer(mut self, el: Option<AnyElement>) -> Self {
        self.footer = el;
        self
    }
    /// 行里的气泡或其它内容。
    pub fn child(mut self, el: impl IntoElement) -> Self {
        self.children.push(el.into_any_element());
        self
    }
}

impl RenderOnce for ChatRow {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let outgoing = self.side == BubbleSide::Outgoing;
        // 底排与内容同一条外缘：失败时让过角标
        let lane = if self.failed.is_some() && outgoing {
            C::FAIL_BADGE_GAP + crate::foundation::tokens::home::BADGE_HEIGHT
        } else {
            0.
        };
        let badge = self.failed.filter(|_| outgoing).map(|retry| {
            div()
                .id("fail")
                .flex()
                .fixed_box()
                .items_end()
                .pl_n(C::FAIL_BADGE_GAP)
                .cursor_pointer()
                .child(CountBadge::alert())
                .on_click(move |e, w, cx| retry(e, w, cx))
        });
        let content = if self.reply && !outgoing {
            reply_lane(self.max_width.unwrap_or_default()).gap_n(C::BLOCK_SPACING)
        } else {
            grow_col_gap(C::BLOCK_SPACING)
                .when_some(self.max_width, |d, width| d.max_w_n(width + B::MIN_INSET))
                .map(|d| {
                    if outgoing {
                        d.items_end().pl_n(B::MIN_INSET)
                    } else {
                        d.items_start().pr_n(B::MIN_INSET)
                    }
                })
        }
        .children(self.children);
        col_full()
            .id(self.id)
            .pt_n(if self.first {
                B::GROUP_SPACING
            } else {
                B::STACK_SPACING
            })
            .map(|d| {
                if outgoing {
                    d.items_end()
                } else {
                    d.items_start()
                }
            })
            .child(
                div()
                    .flex()
                    .w_full()
                    .items_end()
                    .when(outgoing, |d| d.flex_row_reverse())
                    .when_some(badge, |d, b| d.child(b))
                    .child(content),
            )
            .when_some(self.footer, |d, f| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_n(space::_4)
                        .mt_n(B::STACK_SPACING)
                        .map(|d| if outgoing { d.pr_n(lane) } else { d.pl_n(lane) })
                        .child(f),
                )
            })
    }
}
