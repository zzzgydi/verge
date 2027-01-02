// [INPUT]: 依赖 gpui-kit（div、Entity、InputState、ClickEvent），foundation::{palette、theme::ink、tokens::auth 的档}，components::input 的 Input、InputVariant 与 field_look、field_invalid、field_rounding（输入面的皮、错误态与角），primitives::skin 的 hairline（区号行与号码行之间的发丝线，宽 role::line::HAIRLINE），primitives::surface 的 SurfaceExt。
// [OUTPUT]: 提供 PhoneField。入参是 number、dial、region_name、flag、on_pick、disabled、invalid（错误态，边换 destructive）；两行的一面：上行国名与区号，下行号码。
// [POS]: components 层的手机号输入面，web ui/phone-field.tsx 与 iOS PhoneLoginView 的桌面同形。面照 CellCode surface::field：与 Input 同一副皮与角（radius.md 6 平滑角），号码聚焦时边换 ring 并加 skin::focus；上行整行可点，点开国家的浮层归宿主。区号前是国旗（宿主给元素），号码前是 +区号，号码本身是一个裸编辑器。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::input::{Input, InputVariant, field_invalid, field_look, field_rounding};
use crate::foundation::tokens::role::state::DISABLED;
use crate::foundation::{palette as c, theme::ink, tokens};
use crate::primitives::{dsl::*, surface::SurfaceExt};

/// 手机号输入面：国名与区号在上，号码在下。
#[derive(IntoElement)]
pub struct PhoneField {
    id: ElementId,
    number: Entity<InputState>,
    dial: SharedString,
    region_name: SharedString,
    flag: Option<AnyElement>,
    on_pick: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    disabled: bool,
    invalid: bool,
}

impl PhoneField {
    pub fn new(
        id: impl Into<ElementId>,
        number: &Entity<InputState>,
        dial: impl Into<SharedString>,
        region_name: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            number: number.clone(),
            dial: dial.into(),
            region_name: region_name.into(),
            flag: None,
            on_pick: None,
            disabled: false,
            invalid: false,
        }
    }
    /// 国旗（宿主给元素，取自 ui/icons/flags）
    pub fn flag(mut self, flag: impl IntoElement) -> Self {
        self.flag = Some(flag.into_any_element());
        self
    }
    /// 点上行开国家浮层
    pub fn on_pick(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(f));
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    /// 错误态：边换 destructive（CellCode surface::invalid，与 Input 同取 field_invalid），号码填对即由宿主撤掉
    pub fn invalid(mut self, on: bool) -> Self {
        self.invalid = on;
        self
    }
}

impl RenderOnce for PhoneField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focused = self.number.read(cx).focus_handle(cx).is_focused(window);
        let row_h = tokens::role::control::LARGE;
        let pad_x = tokens::auth::FIELD_PREFIX_INSET + tokens::space::_4;
        let muted = ink(c::MUTED_FOREGROUND, cx);
        let fg = ink(c::FOREGROUND, cx);
        let pick = self.on_pick.clone();
        let top = row_full(tokens::space::_10)
            .id((self.id.clone(), "phone-region"))
            .h_n(row_h)
            .px_n(pad_x)
            .hairline_b(cx)
            .when(self.on_pick.is_some(), |d| d.cursor_pointer())
            .children(self.flag)
            .child(div().grow().type_style(style::BASE).text_color(fg).child(self.region_name))
            .child(div().text_color(muted).child(format!("+{}", self.dial)))
            .child(crate::foundation::icons::Icon::ChevronDown.el(tokens::icon::INLINE, muted))
            .on_click(move |ev, window, cx| {
                if let Some(f) = &pick {
                    f(ev, window, cx);
                }
            });
        let bottom = hstack(tokens::space::_8)
            .h_n(row_h)
            .px_n(pad_x)
            .when(self.disabled, |d| d.opacity(DISABLED))
            .child(div().text_color(muted).child(format!("+{}", self.dial)))
            .child(
                div().grow().text_color(fg).child(
                    Input::new(&self.number)
                        .variant(InputVariant::Bare)
                        .disabled(self.disabled),
                ),
            );
        col_full().type_style(style::BASE).child(
            div().w_full().child(top).child(bottom).surface(
                field_rounding(),
                field_invalid(field_look(focused, cx), self.invalid, cx),
            ),
        )
    }
}
