// [INPUT]: 依赖 std::rc::Rc、std::sync::{Arc, Weak, atomic::{AtomicBool, AtomicU64, Ordering}}、std::time::Instant，gpui-kit，foundation::{layer, motion::{self, Enter, Transition, offset, transition}, palette, theme::is_dark, timing::INPUT_SEARCH_TAP_GUARD_MS, tokens}，primitives::dsl。
// [OUTPUT]: 提供 ModalSlot、Shown、on_escape、modal_scrim、modal；对 crate 提供 Trap 与 is_caret_occluded（防背景光标穿透顶层模态）。
// [POS]: components/modal 的状态栈、键盘焦点陷阱与遮罩层子模块，负责所有浮层（modal · popup · toast）的线性相位进退与叠放次序。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;
use std::sync::{
    Arc, Weak,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::foundation::{
    layer,
    motion::{self, Enter, Transition, offset, transition},
    palette as c,
    theme::is_dark,
    timing, tokens,
};
use crate::primitives::dsl::*;

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 开合态：数据在合上之后多活一程，退场放完才卸
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 一张模态的开合态，宿主持有它代替 `Option<T>`（无数据的确认卡用 `ModalSlot<()>`）。
/// open 挂上并放入场；close 放退场，数据留到退场放完；退场中 get 已答 None（逻辑当它合上了），shown 仍交出数据给画。
/// 进度是线性的 0..1，由起点进度与起步时刻算出：半路折返从此刻的进度续走，不跳。
pub struct ModalSlot<T> {
    item: Option<T>,
    transition: Transition,
    since: Instant,
    from: f32,
    open: bool,
    raised: u64,
}

/// 叠放次序的计数：全 app 一条，只增不减（CellCode modal::RAISED）
static RAISED: AtomicU64 = AtomicU64::new(1);

/// 叠放次序的下一个号：号大的画在上面。ModalSlot 由合到开时取
fn raise() -> u64 {
    RAISED.fetch_add(1, Ordering::Relaxed)
}

/// 这一帧的开合：由 ModalSlot::shown 或 Shown::reveal 造出，交给 modal、popup 或 toast_layer。
/// 两种来源同一副线性相位（phase 0..1 与这一程的转场），present 由它解出透明度与位移
#[derive(Clone, Copy, Debug)]
pub struct Shown {
    open: bool,
    raised: u64,
    phase: f32,
    transition: Transition,
    grab: bool,
}

impl Shown {
    /// 以元素的 keyed state 驱动浮层进退：keyed state 里住一只 ModalSlot<()>，与模型持有的 ModalSlot 同一副相位——
    /// 半路折返从此刻续走，由合到开即取叠放号。开着或退场没放完即返 Some(Shown)
    pub fn reveal(
        key: impl Into<ElementId>,
        open: bool,
        t: Transition,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Self> {
        let slot = window.use_keyed_state(key, cx, move |_, _| ModalSlot::<()>::with(t));
        slot.update(cx, |s, _| {
            if open && !s.is_open() {
                s.open(());
            } else if !open && s.is_open() {
                s.close();
            }
        });
        slot.read(cx).shown().map(|((), shown)| shown)
    }

    /// 此刻开着（退场中答 false，浮层据此不接点按）
    pub fn is_open(self) -> bool {
        self.open
    }

    /// 开时不夺键盘：键盘留在宿主的输入框里（自动补全的候选菜单），Esc 归输入框自己收
    pub fn keep_focus(mut self) -> Self {
        self.grab = false;
        self
    }

    /// 叠放号：号大的在上（modal 据它取绘制优先级 layer::modal），两种来源由合到开时各取一个
    pub fn raised(self) -> u64 {
        self.raised
    }

    /// 这一帧的开合呈现：(不透明度, 位移进度)。照 CellCode Slot::shown：开走入场范式（位移可微过冲），合走 close 的零回弹退场；
    /// 透明度一律 ease_clamped 夹进 0..1。还在动即向窗要下一帧；减弱动效时位移恒 1、透明度照淡
    pub fn present(self, window: &Window, cx: &App) -> (f32, f32) {
        let phase = self.phase;
        if !self.open || phase < 1. {
            window.request_animation_frame();
        }
        let leg = if self.open {
            self.transition
        } else {
            self.transition.close()
        };
        let rise = if motion::shifts(cx) { leg.ease(phase) } else { 1. };
        (leg.ease_clamped(phase), rise)
    }
}

impl<T> ModalSlot<T> {
    /// 居中卡的开合态：走 transition::MODAL
    pub fn new() -> Self {
        Self::with(transition::MODAL)
    }

    /// 菜单的开合态：走 transition::MENU
    pub fn menu() -> Self {
        Self::with(transition::MENU)
    }

    /// 消息卡的开合态：走 transition::TOAST
    pub fn toast() -> Self {
        Self::with(transition::TOAST)
    }

    fn with(transition: Transition) -> Self {
        Self {
            item: None,
            transition,
            since: Instant::now(),
            from: 0.,
            open: false,
            raised: 0,
        }
    }

    /// 线性相位：开着按入场的秒数走，合着按 close（退场范式）的秒数走
    fn phase_at(&self, now: Instant) -> f32 {
        let secs = if self.open {
            self.transition.secs()
        } else {
            self.transition.close().secs()
        };
        let x = now.saturating_duration_since(self.since).as_secs_f32() / secs.max(1e-3);
        if self.open {
            (self.from + x).min(1.)
        } else {
            (self.from - x).max(0.)
        }
    }

    /// 挂上一张并放入场；退场中重开即从此刻的进度折回，开着时换数据不重放。由合到开即取新的叠放号（压在已开的各层之上）
    pub fn open(&mut self, item: T) {
        let now = Instant::now();
        if !self.is_open() {
            self.raised = raise();
        }
        self.from = if self.item.is_some() {
            self.phase_at(now)
        } else {
            0.
        };
        self.since = now;
        self.open = true;
        self.item = Some(item);
    }

    /// 放退场；数据留到退场放完。没开着什么也不做
    pub fn close(&mut self) {
        if !self.is_open() {
            return;
        }
        let now = Instant::now();
        self.from = self.phase_at(now);
        self.since = now;
        self.open = false;
    }

    /// 开着（退场中不算）
    pub fn is_open(&self) -> bool {
        self.open && self.item.is_some()
    }

    /// 卡出来够久，点按是冲着它来的：刚出来的一小段里，正在别处连点的手指答不了它。要紧的确认卡在钮上先问它
    pub fn takes_tap(&self) -> bool {
        self.is_open()
            && self.since.elapsed() >= Duration::from_millis(timing::INPUT_SEARCH_TAP_GUARD_MS)
    }

    /// 叠放号：宿主按它从小到大画，后开的在上
    pub fn raised(&self) -> u64 {
        self.raised
    }

    /// 开着的那张；退场中答 None
    pub fn get(&self) -> Option<&T> {
        self.item.as_ref().filter(|_| self.open)
    }

    /// 开着的那张，可改；退场中答 None
    pub fn get_mut(&mut self) -> Option<&mut T> {
        if self.open { self.item.as_mut() } else { None }
    }

    /// 退场放完之后交出数据，只交一次；开着、退场中或本来就空即 None
    pub fn landed(&mut self) -> Option<T> {
        if self.shown().is_some() { None } else { self.item.take() }
    }

    /// 画的入口：在场（开着或退场没放完）即交出数据与这一帧的 Shown
    pub fn shown(&self) -> Option<(&T, Shown)> {
        let item = self.item.as_ref()?;
        let phase = self.phase_at(Instant::now());
        (self.open || phase > 0.).then_some((
            item,
            Shown {
                open: self.open,
                raised: self.raised,
                phase,
                transition: self.transition,
                grab: true,
            },
        ))
    }
}

impl<T> Default for ModalSlot<T> {
    fn default() -> Self {
        Self::new()
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 键盘：开即交焦点，Esc 即合上（CellCode Modal::open 与 on_escape）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 模态的标准 Esc 监听：按下 Escape 即调 close 并截停冒泡（业务自排的浮层同取这一份）
pub fn on_escape(
    close: impl Fn(&mut Window, &mut App) + 'static,
) -> impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static {
    move |event, window, cx| {
        if event.keystroke.key == "escape" {
            close(window, cx);
            cx.stop_propagation();
        }
    }
}

/// 当前窗口内所有打开且占焦的模态陷阱：按窗口 + 叠放号登记焦点根与存活标志，供 caret.rs 实时拦截背景光标穿透
#[derive(Default)]
struct ActiveModals(Vec<(WindowId, u64, FocusHandle, Weak<AtomicBool>)>);

impl Global for ActiveModals {}

/// 顶层打开的占焦模态是否遮挡了当前聚焦的编辑器：若存在打开的模态且焦点不在其子树内，立判被遮挡，跳过背景光标绘制
pub(crate) fn is_caret_occluded(window: &Window, cx: &App) -> bool {
    let Some(active) = cx.try_global::<ActiveModals>() else {
        return false;
    };
    let win = window.window_handle().window_id();
    let top = active
        .0
        .iter()
        .filter(|(w, _, _, flag)| {
            *w == win
                && flag
                    .upgrade()
                    .is_some_and(|alive| alive.load(Ordering::Acquire))
        })
        .max_by_key(|(_, raised, _, _)| *raised);
    match top {
        Some((_, _, focus, _)) => !focus.contains_focused(window, cx),
        None => false,
    }
}

/// 一层浮层在元素状态里记的：它的焦点、上一帧是否开着（由合到开的那一帧交焦点）、开前的焦点（合上时还回去）与存活标志（卸载即刻归零）
struct TrapState {
    focus: FocusHandle,
    armed: bool,
    prev: Option<FocusHandle>,
    alive: Arc<AtomicBool>,
}

impl Drop for TrapState {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
    }
}

/// 键盘陷阱：包住一层浮层，持一枚焦点；由合到开的那一帧把键盘交给它（焦点已在层里的不夺），Esc 即 escape；
/// 由开到合的那一帧把焦点还给开前的那一处（焦点还在层里才还）。id 带叠放号：同帧多层各有各的焦点状态，后开的那层拿到焦点。
/// 同步向 ActiveModals 登记顶层占焦边界，防止背景编辑器在开窗首帧或异步聚焦时把光标穿透画在模态之上。
pub(crate) struct Trap {
    id: ElementId,
    raised: u64,
    open: bool,
    grab: bool,
    escape: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    child: Option<Stateful<Div>>,
}

impl Trap {
    /// 以层名与这一帧的 Shown 造一只陷阱（id 是层名加叠放号）：escape 在开着时收 Esc
    pub(crate) fn new(
        name: &'static str,
        shown: Shown,
        escape: impl Fn(&mut Window, &mut App) + 'static,
        child: Stateful<Div>,
    ) -> Self {
        Self {
            id: ElementId::NamedInteger(name.into(), shown.raised()),
            raised: shown.raised(),
            open: shown.is_open(),
            grab: shown.grab,
            escape: Some(Rc::new(escape)),
            child: Some(child),
        }
    }
}

impl IntoElement for Trap {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for Trap {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, AnyElement) {
        // 交焦点只认「开着且要夺键盘」；Esc 只认开着（keep_focus 的层焦点在里面时照样收 Esc）
        let open = self.open && self.grab;
        let win_id = window.window_handle().window_id();
        let (focus, arm, restore, alive_weak) = window.with_element_state(
            id.expect("Trap must have an ElementId"),
            |state: Option<TrapState>, window| {
                let mut state = state.unwrap_or_else(|| TrapState {
                    focus: cx.focus_handle(),
                    armed: false,
                    prev: None,
                    alive: Arc::new(AtomicBool::new(false)),
                });
                state.alive.store(open, Ordering::Release);
                let arm = open && !state.armed;
                let disarm = !open && state.armed;
                let prev = if arm {
                    window.focused(cx)
                } else if disarm {
                    None
                } else {
                    state.prev.clone()
                };
                let restore = if disarm { state.prev.take() } else { None };
                let focus = state.focus.clone();
                let weak = Arc::downgrade(&state.alive);
                state.armed = open;
                state.prev = prev;
                ((focus, arm, restore, weak), state)
            },
        );
        // 登记或清理当前窗口的顶层占焦模态边界（在 paint_caret 之前生效，零首帧穿透）
        {
            let active = cx.default_global::<ActiveModals>();
            active.0.retain(|(_, _, _, flag)| flag.upgrade().is_some());
            if open {
                if let Some(entry) = active
                    .0
                    .iter_mut()
                    .find(|(w, r, _, _)| *w == win_id && *r == self.raised)
                {
                    entry.2 = focus.clone();
                    entry.3 = alive_weak;
                } else {
                    active
                        .0
                        .push((win_id, self.raised, focus.clone(), alive_weak));
                }
            } else {
                active
                    .0
                    .retain(|(w, r, _, _)| !(*w == win_id && *r == self.raised));
            }
        }
        if arm {
            // 绘制中不改焦点：排到这一帧之后；宿主已把焦点交给层里的输入框即不夺
            let f = focus.clone();
            window.defer(cx, move |window, cx| {
                if !f.contains_focused(window, cx) {
                    f.focus(window, cx);
                }
            });
        }
        if let Some(prev) = restore {
            // 合上：焦点还在这一层里，才还给开前的那一处（别处已接走焦点即不抢）
            let f = focus.clone();
            window.defer(cx, move |window, cx| {
                if f.contains_focused(window, cx) {
                    prev.focus(window, cx);
                }
            });
        }
        let escape = self.escape.clone();
        let esc_open = self.open;
        let mut child = self
            .child
            .take()
            .expect("Trap lays out once per frame")
            .track_focus(&focus)
            .when_some(escape.filter(|_| esc_open), |d, esc| {
                d.on_key_down(on_escape(move |w, cx| esc(w, cx)))
            })
            .into_any_element();
        (child.request_layout(window, cx), child)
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

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 遮罩与整窗模态层
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 遮罩：照 CellCode modal::veil；浓度是 scrim 色 × role::scrim::VEIL_LIGHT / VEIL_DARK，桌面不读 OPACITY。
fn tint(cx: &App) -> f32 {
    if is_dark(cx) {
        tokens::role::scrim::VEIL_DARK
    } else {
        tokens::role::scrim::VEIL_LIGHT
    }
}

/// 模态一族的遮罩面：scrim 色 × 浓度，铺满父元素；淡入淡出与点按由调用方挂（抽屉与覆盖的资料栏同读）
pub fn modal_scrim(cx: &App) -> Div {
    div()
        .absolute()
        .inset_0()
        .bg_tone_alpha(c::SCRIM, tint(cx), cx)
}

/// 模态的遮罩（CellCode veil）：铺满父盒、内容居中、底色随 t 淡入；从开到退场放完都挡鼠标，滚轮到此为止、不滚到背后的页。
/// Windows 上让出自绘窗头的高（CellCode under_titlebar）：遮罩仍铺满整窗，卡在窗头以下的客户区里居中，不偏上半个栏高
fn veil(t: f32, cx: &App) -> Stateful<Div> {
    center()
        .id("modal-layer")
        .absolute()
        .size_full()
        .when(cfg!(target_os = "windows"), |d| {
            d.pt_n(tokens::role::header::SHELL)
        })
        .bg_tone_alpha(c::SCRIM, tint(cx) * t, cx)
        .occlude()
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
}

/// Esc 合上时交给宿主回调的那一次点按（键盘来源，无框）
fn escaped() -> ClickEvent {
    ClickEvent::Keyboard(KeyboardClickEvent {
        button: KeyboardButton::Enter,
        bounds: Bounds::default(),
    })
}

/// 卡在遮罩上的落位（CellCode seat）：随进度淡入，并自下方升起 offset::MODAL
fn seat(card: impl IntoElement, fade: f32, rise: f32) -> Div {
    Enter::FromBelow(offset::MODAL).shift(div().occlude().opacity(fade).child(card), rise)
}

/// 遮罩上的按下即合上（CellCode veil 的 on_mouse_down）：宿主的回调收 ClickEvent，按下这一刻把它补成一次点按
fn pressed(e: &MouseDownEvent) -> ClickEvent {
    let up = MouseUpEvent {
        button: e.button,
        position: e.position,
        modifiers: e.modifiers,
        click_count: e.click_count,
    };
    ClickEvent::Mouse(MouseClickEvent {
        down: e.clone(),
        up,
    })
}

/// 整窗一层（layer::modal 按叠放号，后开的在上）：照 CellCode modal::scrim，veil 与卡随进度淡入并升起 offset::MODAL；遮罩按下或 Esc 即 on_dismiss。
/// 开即把键盘交给这一层（焦点已在卡里的不夺），Esc 走 on_escape 的标准监听；宿主不再各写各的 Esc 与焦点。
pub fn modal(
    window: &Window,
    shown: Shown,
    card: impl IntoElement,
    on_dismiss: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let size = window.viewport_size();
    let (fade, rise) = shown.present(window, cx);
    let dismiss = Rc::new(on_dismiss);
    let press = dismiss.clone();
    let mask = veil(fade, cx)
        .when(shown.is_open(), |d| {
            d.on_mouse_down(MouseButton::Left, move |e, window, cx| {
                press(&pressed(e), window, cx)
            })
        })
        .child(seat(card, fade, rise))
        .when(!shown.is_open(), |d| {
            d.child(div().absolute().inset_0().occlude())
        });
    let trap = Trap::new(
        "modal-trap",
        shown,
        move |window, cx| dismiss(&escaped(), window, cx),
        mask,
    );
    // 叠放：优先级是 MODAL 加叠放号，后开的那扇画在上面，与登记先后无关
    deferred(
        anchored()
            .position(point(px(0.), px(0.)))
            .child(div().relative().w(size.width).h(size.height).child(trap)),
    )
    .with_priority(layer::modal(shown.raised()))
}
