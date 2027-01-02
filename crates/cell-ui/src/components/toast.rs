// [INPUT]: 依赖 gpui-kit 的 Global、Task、AsyncApp 定时器与 deferred，effects::frosted 的 card（液态磨砂玻璃面与降低透明度退路），foundation::layer 的 TOAST（浮层次序），foundation::motion 的 spring、shifts、offset（RISE · MODAL）与转场登记表 transition::TOAST（进场微过冲弹簧与退场 close）· TOAST_BODY（进场透明度），foundation::timing 的 TOAST_SUCCESS_MS · TOAST_INFO_MS · TOAST_ERROR_MS（分状态停留），foundation::tokens 的 space（_12 · _20 · _28 · _64）· radius::SURFACE · style::NOTE，foundation::palette 的 SUCCESS · DESTRUCTIVE · WARNING · FOREGROUND，foundation::theme 的 ink，foundation::icons 的 Icon，primitives::surface 的 Rounding::squircle 与 primitives::dsl。
// [OUTPUT]: 提供 ToastKind、push_toast（全局唯一单槽写入最新消息并返回其编号）与 toast_layer（窗口根挂载的屏幕正中 1:1 磨砂玻璃 HUD 消息层）。
// [POS]: components 层唯一的消息通道。全局单槽 Toasts 任意时刻至多持有一条活跃消息，新消息立即原地替换旧条目并清空在场/退场态；toast_layer 负责进退场弹簧与单次定时唤醒。全屏居中浮层不拦截指针，仅 1:1 磨砂玻璃 HUD（148×148、Rounding::squircle(SURFACE)、frosted::card、28px 语义色图标上置 + 居中 SM MEDIUM 最多 3 行文案）接管悬停暂停与点按收起，延后至 layer::TOAST 绘制。静止时零帧空转，仅排一次到期唤醒。cell-ui 不读文案。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::time::{Duration, Instant};

use gpui_kit::*;

use crate::effects::frosted;
use crate::foundation::{
    Tone,
    icons::Icon,
    layer,
    motion::{self, offset, transition},
    palette as c,
    theme::ink,
    timing, tokens,
};
use crate::primitives::{dsl::*, surface::Rounding};

/// 1:1 正方形磨砂玻璃 HUD 边长：64×2 + 20 = 148px（与 Web size-148 同值）
const HUD_SIDE: f32 = tokens::space::_64 * 2. + tokens::space::_20;
/// 语义图标边长：28px（与 Web size-28 同值）
const HUD_ICON: f32 = tokens::space::_28;
/// 退场透明度落尽阈值：低于此值即移出活态
const EXIT_EPSILON: f32 = 0.01;

// ━━━ 契约：状态与单槽 ━━━

/// 消息的状态：决定语义图标、强调色与停留时长。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    /// 成功：语义绿勾，停 toast.success_ms
    Success,
    /// 出错：语义红警，停 toast.error_ms
    Error,
    /// 提示：前景墨信息图标，停 toast.info_ms
    Info,
    /// 警告：语义琥珀警，停 toast.info_ms
    Warning,
}

impl ToastKind {
    /// 语义图标与强调色
    fn tone(self) -> (Tone, Icon) {
        match self {
            ToastKind::Success => (c::SUCCESS, Icon::Check),
            ToastKind::Error => (c::DESTRUCTIVE, Icon::Alert),
            ToastKind::Info => (c::FOREGROUND, Icon::Info),
            ToastKind::Warning => (c::WARNING, Icon::Alert),
        }
    }

    /// 自动停留时长
    fn dwell(self) -> Duration {
        Duration::from_millis(match self {
            ToastKind::Success => timing::TOAST_SUCCESS_MS,
            ToastKind::Info | ToastKind::Warning => timing::TOAST_INFO_MS,
            ToastKind::Error => timing::TOAST_ERROR_MS,
        })
    }
}

/// 单槽中的一条消息：编号、状态与正文
#[derive(Clone)]
struct Item {
    id: u64,
    kind: ToastKind,
    message: SharedString,
}

/// 在场消息的渲染态与倒计时（退场期间单槽已清空该条目）
struct Live {
    item: Item,
    /// 剩余停留时长；since 为当前计时起点，None 表示悬停暂停
    left: Duration,
    since: Option<Instant>,
    closing: bool,
    /// 首帧先停在入场起点，次帧起向中心落位动画
    entered: bool,
}

impl Live {
    fn deadline(&self) -> Option<Instant> {
        self.since.map(|s| s + self.left)
    }
}

/// 全局唯一单槽与定时唤醒状态
#[derive(Default)]
struct Toasts {
    items: Option<Item>,
    next: u64,
    live: Option<Live>,
    /// 当前悬停暂停倒计时的 HUD 编号
    hovered: Option<u64>,
    /// 已排程的唤醒时刻与对应任务；替换任务即取消旧定时
    wake: Option<Instant>,
    timer: Option<Task<()>>,
}

impl Global for Toasts {}

/// 发送一条消息并触发窗口重绘，返回消息编号。立即原地替换旧条目并清空在场/退场态，倒计时从首次绘制开始计算
pub fn push_toast(kind: ToastKind, message: impl Into<SharedString>, cx: &mut App) -> u64 {
    let toasts = cx.default_global::<Toasts>();
    toasts.next += 1;
    let id = toasts.next;
    toasts.items = Some(Item {
        id,
        kind,
        message: message.into(),
    });
    toasts.live = None;
    toasts.hovered = None;
    toasts.wake = None;
    toasts.timer = None;
    cx.refresh_windows();
    id
}

/// 收起指定消息：清空单槽，下一帧播放退场淡出
fn dismiss_toast(id: u64, cx: &mut App) {
    let toasts = cx.default_global::<Toasts>();
    if toasts.items.as_ref().is_some_and(|t| t.id == id) {
        toasts.items = None;
        cx.refresh_windows();
    }
}

impl Toasts {
    /// 对齐单槽：已摘除消息转入退场，新消息立即入场
    fn sync(&mut self, now: Instant) {
        if let Some(l) = &mut self.live {
            let active = self.items.as_ref().is_some_and(|t| t.id == l.item.id);
            if !active {
                l.closing = true;
            }
        }
        if self.live.is_none() {
            if let Some(t) = &self.items {
                self.live = Some(Live {
                    left: t.kind.dwell(),
                    since: Some(now),
                    item: t.clone(),
                    closing: false,
                    entered: false,
                });
            }
        }
        if self.hovered.is_some_and(|hid| {
            !self
                .live
                .as_ref()
                .is_some_and(|l| !l.closing && l.item.id == hid)
        }) {
            self.hovered = None;
        }
    }

    /// 悬停 HUD 暂停其倒计时，离开后从余量续走
    fn tick(&mut self, now: Instant) {
        let hovered = self.hovered;
        if let Some(l) = self.live.as_mut().filter(|l| !l.closing) {
            let paused = hovered == Some(l.item.id);
            match (paused, l.since) {
                (true, Some(s)) => {
                    l.left = l.left.saturating_sub(now.saturating_duration_since(s));
                    l.since = None;
                }
                (false, None) => l.since = Some(now),
                _ => {}
            }
        }
    }

    /// 计算到期时刻；与已排程时刻不同时返回 Some(新时刻) 触发重排
    fn rewake(&mut self) -> Option<Option<Instant>> {
        let next = self
            .live
            .as_ref()
            .filter(|l| !l.closing)
            .and_then(Live::deadline);
        (next != self.wake).then(|| {
            self.wake = next;
            next
        })
    }
}

/// 仅排程一次后台唤醒：到点后摘除到期消息，零轮询
fn schedule(at: Option<Instant>, cx: &mut App) {
    let timer = at.map(|at| {
        cx.spawn(async move |cx: &mut AsyncApp| {
            cx.background_executor()
                .timer(at.saturating_duration_since(Instant::now()))
                .await;
            cx.update(expire);
        })
    });
    cx.default_global::<Toasts>().timer = timer;
}

/// 定时唤醒：把到期消息摘出单槽，交下一帧退场
fn expire(cx: &mut App) {
    let now = Instant::now();
    let toasts = cx.default_global::<Toasts>();
    toasts.wake = None;
    let due = toasts
        .live
        .as_ref()
        .filter(|l| !l.closing && l.deadline().is_some_and(|d| d <= now))
        .map(|l| l.item.id);
    if let Some(id) = due {
        if toasts.items.as_ref().is_some_and(|t| t.id == id) {
            toasts.items = None;
        }
    }
    cx.refresh_windows();
}

/// 单帧绘制快照：解除对全局状态的借用
struct Plan {
    id: u64,
    kind: ToastKind,
    message: SharedString,
    closing: bool,
    entered: bool,
}

/// 屏幕正中 1:1 磨砂玻璃 HUD 消息层。无消息在场时返回 None。
pub fn toast_layer(window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let now = Instant::now();
    let (plan, rewake) = {
        if !cx.has_global::<Toasts>() {
            return None;
        }
        let toasts = cx.global_mut::<Toasts>();
        toasts.sync(now);
        if toasts.live.is_none() {
            return None;
        }
        toasts.tick(now);
        let rewake = toasts.rewake();
        let live = toasts.live.as_mut()?;
        let plan = Plan {
            id: live.item.id,
            kind: live.item.kind,
            message: live.item.message.clone(),
            closing: live.closing,
            entered: live.entered,
        };
        live.entered = true;
        (plan, rewake)
    };
    if let Some(at) = rewake {
        schedule(at, cx);
    }

    let shifts = motion::shifts(cx);
    let enter_dy = if shifts { offset::RISE } else { 0. };
    let exit_dy = if shifts { -offset::MODAL } else { 0. };

    let key = |name: &'static str| {
        ElementId::from((ElementId::from(("toast", plan.id as usize)), name))
    };
    if !plan.entered && !plan.closing {
        window.request_animation_frame();
    }
    let (alpha_target, alpha_drive) = if plan.closing {
        (0., transition::TOAST.close())
    } else if !plan.entered {
        (0., transition::TOAST_BODY)
    } else {
        (1., transition::TOAST_BODY)
    };
    let (dy_target, dy_drive) = if plan.closing {
        (exit_dy, transition::TOAST.close())
    } else if !plan.entered {
        (enter_dy, transition::TOAST)
    } else {
        (0., transition::TOAST)
    };
    let alpha = motion::spring(key("alpha"), alpha_target, alpha_drive, true, window, cx)
        .clamp(0., 1.);
    let dy = motion::spring(key("dy"), dy_target, dy_drive, shifts, window, cx);
    if plan.closing && alpha <= EXIT_EPSILON {
        let toasts = cx.default_global::<Toasts>();
        if toasts.live.as_ref().is_some_and(|l| l.item.id == plan.id) {
            toasts.live = None;
        }
        return None;
    }

    // 全屏居中浮层不设 occlude，确保 HUD 之外的所有区域点击直通底层界面
    let overlay = center()
        .absolute()
        .inset_0()
        .child(hud(&plan, alpha, dy, cx));
    Some(deferred(overlay).with_priority(layer::TOAST).into_any_element())
}

// ━━━ 绘制：1:1 正方形磨砂玻璃 HUD ━━━

/// 1:1 正方形磨砂玻璃 HUD：28px 语义色图标上置 + 居中 SM MEDIUM 短文案（最多 3 行），悬停暂停计时、点按即收起
fn hud(p: &Plan, alpha: f32, dy: f32, cx: &App) -> AnyElement {
    let (tone, icon) = p.kind.tone();
    let id = p.id;

    // 先穿磨砂玻璃面，再挂载竖排图标与文字，确保内容绘于玻璃折射层之上
    let card = frosted::card(
        div().id(ElementId::from(("toast", id as usize))),
        Rounding::squircle(tokens::radius::SURFACE),
        cx,
    )
    .sq(HUD_SIDE)
    .p_n(tokens::space::_20)
    .centered()
    .occlude()
    .cursor_pointer()
    .on_hover(move |hovered, _, cx| {
        let toasts = cx.default_global::<Toasts>();
        let next = if *hovered {
            Some(id)
        } else if toasts.hovered == Some(id) {
            None
        } else {
            toasts.hovered
        };
        if toasts.hovered != next {
            toasts.hovered = next;
            cx.refresh_windows();
        }
    })
    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    .on_click(move |_, _, cx| {
        cx.stop_propagation();
        dismiss_toast(id, cx);
    })
    .child(
        vstack(tokens::space::_12)
            .w_full()
            .items_center()
            .justify_center()
            .child(center().fixed_box().child(icon.el(HUD_ICON, ink(tone, cx))))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_center()
                    .type_style(style::LABEL_MEDIUM)
                    .fg(cx)
                    .line_clamp(3)
                    .child(p.message.clone()),
            ),
    );

    div()
        .relative()
        .top(px(dy))
        .opacity(alpha)
        .child(card)
        .into_any_element()
}
