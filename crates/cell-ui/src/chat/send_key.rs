// [INPUT]: 依赖 gpui-kit 的鼠标事件、窗口的键控状态与后台定时器，components::button 的 Button、ButtonVariant 与 OnClick，foundation::icons 的 Icon，foundation::timing 的 GESTURE_SEND_HOLD_MS。
// [OUTPUT]: 提供 SendKey：36×36 正圆的主色发送钮，点按即发；给了 on_options 时右键或按住出发送选项。
// [POS]: chat/ 的发送钮。ComposerBar 最右一格与宿主模态的页脚同用。按住出过选项的那一下，松手不再算点按。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::*;

use crate::components::button::{Button, ButtonVariant, OnClick};
use crate::foundation::{icons::Icon, timing::GESTURE_SEND_HOLD_MS};

type OnOptions = Rc<dyn Fn(&mut Window, &mut App)>;

/// 左键这一次按住到了哪一步
#[derive(Default)]
struct Hold {
    /// 每按一次加一，旧的定时器凭它认出自己过时
    turn: u64,
    down: bool,
    /// 这一按已经出过选项
    spent: bool,
}

/// 发送钮
#[derive(IntoElement)]
pub struct SendKey {
    id: ElementId,
    disabled: bool,
    on_send: Option<OnClick>,
    on_options: Option<OnOptions>,
}

impl SendKey {
    /// 以身份造一枚发送钮
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { id: id.into(), disabled: false, on_send: None, on_options: None }
    }
    /// 停手：点按与选项都不接
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
    /// 点按
    pub fn on_send(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_send = Some(Rc::new(f));
        self
    }
    /// 右键，或左键按住
    pub fn on_options(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_options = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for SendKey {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let hold = window.use_keyed_state((self.id.clone(), "hold"), cx, |_, _| Hold::default());
        let (send, held) = (self.on_send, hold.clone());
        let button = Button::new(self.id)
            .variant(ButtonVariant::Primary)
            .square()
            .round()
            .icon(Icon::ArrowUp)
            .disabled(self.disabled)
            .on_click(move |ev, window, cx| {
                let spent = held.update(cx, |h, _| std::mem::take(&mut h.spent));
                if let Some(send) = send.as_ref().filter(|_| !spent || ev.is_keyboard()) {
                    send(ev, window, cx);
                }
            });
        let key = div().child(button);
        let Some(options) = self.on_options.filter(|_| !self.disabled) else {
            return key.into_any_element();
        };
        let (pressed, lifted, left) = (hold.clone(), hold.clone(), hold);
        key.capture_any_mouse_down(move |ev, window, cx| match ev.button {
            MouseButton::Right => {
                window.prevent_default();
                cx.stop_propagation();
                options(window, cx);
            }
            MouseButton::Left => {
                let turn = pressed.update(cx, |h, _| {
                    *h = Hold { turn: h.turn + 1, down: true, spent: false };
                    h.turn
                });
                let (at, pressed, options) = (window.window_handle(), pressed.clone(), options.clone());
                cx.spawn(async move |cx: &mut AsyncApp| {
                    cx.background_executor().timer(Duration::from_millis(GESTURE_SEND_HOLD_MS)).await;
                    let _ = at.update(cx, |_, window, cx| {
                        let due = pressed.update(cx, |h, _| {
                            let due = h.down && h.turn == turn;
                            h.spent |= due;
                            due
                        });
                        if due {
                            options(window, cx);
                        }
                    });
                })
                .detach();
            }
            _ => {}
        })
        .capture_any_mouse_up(move |_, _, cx| lifted.update(cx, |h, _| h.down = false))
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| left.update(cx, |h, _| h.down = false))
        .into_any_element()
    }
}
