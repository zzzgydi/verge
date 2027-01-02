// [INPUT]: 依赖 gpui-kit（gpui 的 div、Stateful），primitives::dsl，同级 message_card 的 card_look（卡的皮），primitives::surface 的 Rounding（卡按平滑圆角路径画），foundation::theme 的 ink、ink_alpha，foundation::icons 的 Icon，components::button 的 OnClick，foundation::motion 的 MotionExt::breathe（进行中的状态字呼吸）， foundation::palette，foundation::tokens 的 chat（card* 的内距、底的透明度与头行间距，line* 的图标与间距，字档与媒体影）。
// [OUTPUT]: 提供 TaskCard。TaskCard是icon、label、title、state、time、on_open）与 TaskState（running、needs_input、done、failed、canceled、unknown。
// [POS]: chat/ 里气泡之外的块，web chat/message-card.tsx ChatCard的同一副卡（卡角 Rounding::squircle(radius::CARD)、同一块卡底、发丝边、媒体那道轻影），专画任务卡： 头一行「图标、任务」与右端着色的状态，下面是标题。只认状态不认进度（进度在任务视图）。点开由宿主给（打开 /tasks/<id>），没给就是一张不可点的静态卡。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::button::OnClick;
use crate::foundation::motion::MotionExt;
use crate::foundation::{
    Tone,
    icons::Icon,
    palette as c,
    theme::ink,
    tokens::{bubble as B, chat as C},
};
use crate::primitives::{
    dsl::*,
    surface::{Rounding, SurfaceExt},
};

use super::message_card::card_look;

/// 卡上的状态：宿主把内核视图的 state 字串翻成它，字样另给（已本地化）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskState {
    Running,
    NeedsInput,
    Done,
    Failed,
    Canceled,
    Unknown,
}

impl TaskState {
    /// 内核视图的 state（"running" / "needs_input" / "done" / "failed" / "canceled"），别的一律 Unknown
    pub fn parse(s: &str) -> Self {
        match s {
            "running" => Self::Running,
            "needs_input" => Self::NeedsInput,
            "done" => Self::Done,
            "failed" => Self::Failed,
            "canceled" => Self::Canceled,
            _ => Self::Unknown,
        }
    }

    /// 状态字的色：进行中、等你回答与完成是墨，没能完成是危险，取消与不明退成灰（单色律，状态靠字分）
    fn tone(self) -> Tone {
        match self {
            Self::Running | Self::NeedsInput | Self::Done => c::PRIMARY,
            Self::Failed => c::DESTRUCTIVE,
            Self::Canceled | Self::Unknown => c::MUTED_FOREGROUND,
        }
    }
}

/// 任务卡：头行「图标 · 任务」与着色的状态字，标题至多两行。
#[derive(IntoElement)]
pub struct TaskCard {
    id: ElementId,
    icon: Icon,
    label: SharedString,
    title: SharedString,
    state: TaskState,
    state_label: Option<SharedString>,
    time: Option<SharedString>,
    on_open: Option<OnClick>,
}

impl TaskCard {
    /// icon 与 label 是头一行（种类的字形与「任务」），title 是这件事的标题
    pub fn new(
        id: impl Into<ElementId>,
        icon: Icon,
        label: impl Into<SharedString>,
        title: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            label: label.into(),
            title: title.into(),
            state: TaskState::Unknown,
            state_label: None,
            time: None,
            on_open: None,
        }
    }
    /// 头一行右端的状态字；Unknown 不给字样即不画
    pub fn state(mut self, state: TaskState, label: Option<SharedString>) -> Self {
        self.state = state;
        self.state_label = label;
        self
    }
    /// 组尾时刻：卡内右下
    pub fn time(mut self, t: Option<SharedString>) -> Self {
        self.time = t;
        self
    }
    /// 点卡：宿主打开任务视图
    pub fn on_open(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(f));
        self
    }
}

/*
 *  ╭──────────────────────────────────────────╮
 *  │ [▦] 任务                          进行中 │  ← 小字档灰字，状态字着色、medium
 *  │ 做个记账 App                             │  ← 对话档前景 medium，至多两行
 *  │                                    15:36 │  ← 组尾时刻（可无）
 *  ╰──────────────────────────────────────────╯
 *  宽 = 内容列（宿主的气泡上限），与 web ChatCard 的 w-full 同
 */
impl RenderOnce for TaskCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = ink(c::MUTED_FOREGROUND, cx);
        let head = hstack(C::LINE_GAP)
            .min_w_0()
            .type_style(style::CHAT)
            .text_color(muted)
            .child(center_sq(C::LINE_ICON).child(self.icon.el(C::LINE_ICON, muted)))
            .child(div().grow().truncate().child(self.label))
            .when_some(self.state_label, |d, s| {
                let state = div()
                    .fixed_box()
                    .pl_n(C::CARD_TRAILING_MIN)
                    .type_style(style::CHAT_MEDIUM)
                    .tone_fg(self.state.tone(), cx)
                    .child(s);
                // 进行中：Agent 在干活，状态字呼吸；其余状态静止
                if self.state == TaskState::Running {
                    d.child(state.breathe("task-state"))
                } else {
                    d.child(state)
                }
            });
        let title = label(self.title, style::CHAT_MEDIUM, cx)
            .min_w_0()
            .line_clamp(2);
        vstack_full(C::CARD_HEADER_GAP)
            .id(self.id)
            .min_w_0()
            .pxy(C::CARD_PADDING_H, C::CARD_PADDING_V)
            .child(head)
            .child(title)
            .when_some(self.time, |d, t| {
                d.child(div().self_end().type_style(style::LABEL).text_color(muted).child(t))
            })
            .when_some(self.on_open, |d, f| {
                d.cursor_pointer().on_click(move |e, w, cx| f(e, w, cx))
            })
            // 与对侧用户气泡同构：上下线性底 + 亮线 lit + 外沿暗线 edge（零重外投影）
            .surface(
                Rounding::new(B::CORNER_RADIUS, B::CORNER_SMOOTHING),
                card_look(cx),
            )
    }
}
