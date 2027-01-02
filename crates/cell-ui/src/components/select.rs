// [INPUT]: 依赖 gpui-kit（gpui 的 div、use_keyed_state），foundation::control 的 ControlSize，foundation::motion 的转场登记表 transition::MENU，foundation::theme 的 ink，foundation::icons 的 Icon，primitives::surface 的 Rounding、SurfaceExt（触发器的面），primitives::skin 的 secondary（胶囊的皮），components::input 的 field_look、field_invalid 与 field_rounding（错误态边换 destructive；下拉框照 CellCode field：skin::field 的皮、radius.md 6 平滑角，开着换 ring 边加 focus 实环），components::menu 的 Menu、MenuItem、popup，components::popover 的 Placement · Side · Align（列表贴着触发框求落点），components::modal 的 Shown（下拉浮层进退），foundation::palette 与 foundation::tokens 的 style、icon、space，foundation::weight 的字重。
// [OUTPUT]: 提供 Select、SelectItem 与 SelectVariant。Select 的入参是 items、value、size（缺省 small 28）、variant、width、invalid（错误态）、on_change。SelectItem 是 value 与 label。SelectVariant 是 Field（缺省）与 Pill。
// [POS]: components 层的选择器，web ui/select.tsx 的同形，两副触发器。Field 与 Input field 同一副皮与角（照 CellCode field：skin::field 的底与边、radius.md 6 平滑角，开着时 ring 边加 focus 实环，没有悬停底），control 同档，宽 width，左右 space.8（同 Input 缺省档，CellCode kit 输入面）、字在左、下箭头在右，列表经 popover 贴在触发器下方 6、左齐、与触发器同宽，下方放不下即翻到上方。
//        Pill 照 CellCode 设置的下拉钮（Kind::Secondary 的 button_base）：skin::secondary 次钮皮、控件角 radius.control 的平滑角、宽随字、左右 10、件距 6、medium 墨色、行尾 icon.xs 12 的灰 ⌄，开着边换 ring（设置行的行尾控件）；两副触发器的错误态都经 field_invalid 换 destructive 边。列表右齐、宽取 width（web 是至少与触发器同宽，GPUI 建元素时量不到触发器宽，宿主给的 width 当这一下限）。
//        列表是 Menu 的菜单层与 MenuItem，选中项 accent 实底加对勾，经 Shown::reveal 与 popup 走 transition::MENU 进退。开合态存在以 id 为键的元素状态里，宿主只给 items、value 与 on_change。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::*;

use crate::components::{
    input::{field_invalid, field_look, field_rounding},
    menu::{Menu, MenuItem, popup},
    modal::Shown,
    popover::{Align, Placement, Side},
};
use crate::foundation::{
    control::ControlSize,
    icons::Icon,
    motion, palette as c,
    theme::ink,
    tokens::{icon, radius, space},
};
use crate::primitives::{dsl::*, skin::secondary, surface::SurfaceExt};

fn part(id: &ElementId, name: &'static str) -> ElementId {
    ElementId::NamedChild(Arc::new(id.clone()), name.into())
}

/// 选择器的一项：值与字样。
#[derive(Clone, Debug)]
pub struct SelectItem {
    pub value: SharedString,
    pub label: SharedString,
}

impl SelectItem {
    /// 以值与字样造一项。
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
        }
    }
}

type OnChange = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

/// 触发器的两副皮（web variant）：Field 像 Input，Pill 是次钮皮的胶囊
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelectVariant {
    #[default]
    Field,
    Pill,
}

/// 选择器：Field 或 Pill 形的触发器 + 菜单层的列表。
#[derive(IntoElement)]
pub struct Select {
    id: ElementId,
    items: Vec<SelectItem>,
    value: SharedString,
    size: ControlSize,
    variant: SelectVariant,
    width: f32,
    invalid: bool,
    on_change: Option<OnChange>,
}

impl Select {
    /// 以 id、项与选中值造一个选择器（缺省 small 档 28，与 Input 缺省同高；Field 形、宽 160）。
    pub fn new(
        id: impl Into<ElementId>,
        items: Vec<SelectItem>,
        value: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            items,
            value: value.into(),
            size: ControlSize::Small,
            variant: SelectVariant::Field,
            width: 160.,
            invalid: false,
            on_change: None,
        }
    }
    /// 档：与同排按钮、输入框齐高。
    pub fn size(mut self, s: ControlSize) -> Self {
        self.size = s;
        self
    }
    /// 触发器的皮：Field（缺省）或 Pill。
    pub fn variant(mut self, v: SelectVariant) -> Self {
        self.variant = v;
        self
    }
    /// Field：触发器与列表同宽（web 的 className="w-40"）；Pill：列表的宽（触发器宽随字）。
    pub fn width(mut self, w: f32) -> Self {
        self.width = w;
        self
    }
    /// 错误态：边换 destructive（CellCode surface::invalid，与 Input 同取 field_invalid），选对即由宿主撤掉
    pub fn invalid(mut self, on: bool) -> Self {
        self.invalid = on;
        self
    }
    /// 换选。
    pub fn on_change(mut self, f: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = window.use_keyed_state(part(&self.id, "open"), cx, |_, _| false);
        let is_open = *open.read(cx);
        let shown = Shown::reveal(
            part(&self.id, "menu"),
            is_open,
            motion::transition::MENU,
            window,
            cx,
        );
        let current = self
            .items
            .iter()
            .find(|i| i.value == self.value)
            .map(|i| i.label.clone())
            .unwrap_or_default();
        let toggle = open.clone();
        let pill = self.variant == SelectVariant::Pill;
        let trigger = click_row(self.id.clone(), if pill { space::_6 } else { space::_8 })
            .h_n(self.size.height(window))
            .fg(cx)
            .child(div().min_w_0().truncate().child(current))
            // 下箭头：Pill 照 CellCode 下拉钮取 12（icon.xs），Field 取 icon.sm
            .child(Icon::ChevronDown.el(
                if pill { icon::XS } else { icon::SM },
                ink(c::MUTED_FOREGROUND, cx),
            ))
            .on_click(move |_, _, cx| {
                toggle.update(cx, |o, cx| {
                    *o = !*o;
                    cx.notify();
                })
            });
        // Pill 照 CellCode 设置的下拉钮（Kind::Secondary 的 button_base）：控件角、左右 10、件距 6、base 字号、weight::MEDIUM，开着边换 ring
        let trigger = if pill {
            let look = secondary(cx);
            let look = if is_open {
                look.border(1., ink(c::RING, cx))
            } else {
                look
            };
            trigger
                .max_w_full()
                .px_n(space::_10)
                .type_style(style::BASE_MEDIUM)
                .squircle_look(radius::CONTROL, field_invalid(look, self.invalid, cx))
        } else {
            trigger
                .justify_between()
                .w_n(self.width)
                .px_n(space::_8)
                .type_style(style::BASE)
                .surface(
                    field_rounding(),
                    field_invalid(field_look(is_open, cx), self.invalid, cx),
                )
        };
        let list = shown.map(|shown| {
            let mut menu = Menu::new(part(&self.id, "menu")).width(self.width);
            for (i, item) in self.items.into_iter().enumerate() {
                let on = item.value == self.value;
                let (state, f, value) = (open.clone(), self.on_change.clone(), item.value.clone());
                menu = menu.item(
                    MenuItem::new(("select-item", i), item.label)
                        .active(on)
                        .trailing(on.then_some(Icon::Check))
                        .on_click(move |_, w, cx| {
                            state.update(cx, |o, cx| {
                                *o = false;
                                cx.notify();
                            });
                            if let Some(f) = &f {
                                f(&value, w, cx);
                            }
                        }),
                );
            }
            let close = open.clone();
            let dismiss = move |_: &MouseDownEvent, _: &mut Window, cx: &mut App| {
                close.update(cx, |o, cx| {
                    *o = false;
                    cx.notify();
                })
            };
            // web align：Field 左齐，Pill 右齐（胶囊坐在行尾）；父盒即触发框，下方放不下翻到上方
            let placement = Placement::new(Side::Below, if pill { Align::End } else { Align::Start })
                .gap(space::_6);
            popup(placement, None, shown, menu, dismiss, window, cx)
        });
        div().relative().fixed_box().child(trigger).children(list)
    }
}
