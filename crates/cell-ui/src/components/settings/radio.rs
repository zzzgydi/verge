// [INPUT]: 依赖 gpui-kit（Div、FluentBuilder、RenderOnce、ElementId、SharedString、AnyElement）、foundation::{palette, theme::ink, tokens::{style, radius, role::state::DISABLED, space}}、primitives::{dsl::*, surface::{Look, Rounding, SurfaceExt}} 与父模块 non_empty / subtle_press_look / apply_focus_ring。
// [OUTPUT]: 提供单色同心单选组原语：SettingsRadioVariant、SettingsRadioOption 与 SettingsRadioGroup。
// [POS]: components/settings 的单选组切片（对齐 Figma 3122:842：20px 外环 + 10px 选中实心圆点，纯黑白灰单色无色偏），由 settings/mod.rs 转出。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::foundation::{
    palette as c,
    theme::ink,
    tokens::{radius, role::state::DISABLED, space},
};
use crate::primitives::{
    dsl::*,
    surface::{Look, Rounding, SurfaceExt},
};

use super::{apply_focus_ring, non_empty, subtle_press_look};

/// 单色同心单选圆环描边宽（对齐 Web border-2）
const RADIO_RING_BORDER: f32 = 2.0;

/// 单选组外观形态：Plain（开放画布 16px 竖排）或 Card（柔和色阶分组卡 + 发丝分隔）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsRadioVariant {
    #[default]
    Plain,
    Card,
}

type OnRadioChange = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

/// 单色同心单选项的数据与构建器（交由 SettingsRadioGroup 渲染）
pub struct SettingsRadioOption {
    pub value: SharedString,
    pub title: SharedString,
    pub description: Option<SharedString>,
    pub trailing: Option<AnyElement>,
    pub disabled: bool,
}

impl SettingsRadioOption {
    pub fn new(value: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            title: title.into(),
            description: None,
            trailing: None,
            disabled: false,
        }
    }

    pub fn description(mut self, desc: impl Into<SharedString>) -> Self { self.description = Some(desc.into()); self }
    pub fn trailing(mut self, el: impl IntoElement) -> Self { self.trailing = Some(el.into_any_element()); self }
    pub fn disabled(mut self, d: bool) -> Self { self.disabled = d; self }
}

/// 单色同心单选组（web SettingsRadioGroup 同形）：20px 外环 + 10px 选中实心圆点，纯黑白灰单色无色偏
#[derive(IntoElement)]
pub struct SettingsRadioGroup {
    id: ElementId,
    value: SharedString,
    variant: SettingsRadioVariant,
    options: Vec<SettingsRadioOption>,
    on_change: Option<OnRadioChange>,
}

impl SettingsRadioGroup {
    pub fn new(id: impl Into<ElementId>, value: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            variant: SettingsRadioVariant::Plain,
            options: Vec::new(),
            on_change: None,
        }
    }

    pub fn variant(mut self, variant: SettingsRadioVariant) -> Self { self.variant = variant; self }
    pub fn option(mut self, opt: SettingsRadioOption) -> Self { self.options.push(opt); self }
    pub fn options(mut self, opts: impl IntoIterator<Item = SettingsRadioOption>) -> Self {
        self.options.extend(opts);
        self
    }
    pub fn on_change(mut self, f: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for SettingsRadioGroup {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let fg = ink(c::FOREGROUND, cx);
        let border_strong = ink(c::BORDER_STRONG, cx);
        let is_card = self.variant == SettingsRadioVariant::Card;

        let rows: Vec<AnyElement> = self
            .options
            .into_iter()
            .enumerate()
            .map(|(idx, opt)| {
                let selected = opt.value == self.value;
                let val = opt.value.clone();
                let on_change = self.on_change.clone();

                let ring = center_sq(space::_20)
                    .mt_n(space::_2)
                    .when(selected, |d| {
                        d.child(div().sq(space::_10).capsule_look(Look::new().fill(fg)))
                    })
                    .capsule_look(Look::new().border(
                        RADIO_RING_BORDER,
                        if selected { fg } else { border_strong },
                    ));

                let text_col = grow_col_gap(space::_4)
                    .child(label(opt.title, style::BASE_MEDIUM, cx))
                    .when_some(non_empty(opt.description), |d, desc| {
                        d.child(muted_label(desc, style::NOTE, cx))
                    });

                let opt_id = ElementId::from((self.id.clone(), format!("radio-opt-{idx}")));
                let mut item = div()
                    .id(opt_id.clone())
                    .relative()
                    .flex()
                    .w_full()
                    .items_start()
                    .gap_n(space::_12)
                    .map(|d| if is_card { d.pxy(space::_20, space::_16) } else { d.py_n(space::_2) })
                    .child(ring)
                    .child(text_col)
                    .when_some(opt.trailing, |d, tr| {
                        d.child(row().fixed_box().self_center().child(tr))
                    });

                let mut look = Look::new();
                if opt.disabled {
                    item = item.opacity(DISABLED).cursor_not_allowed();
                } else {
                    item = item.cursor_pointer();
                    if is_card {
                        look = subtle_press_look(cx);
                    }
                    if let Some(cb) = on_change {
                        item = item.on_click(move |_, w, cx| cb(&val, w, cx));
                    }
                    item = apply_focus_ring(item, opt_id, &mut look, window, cx);
                }

                let rounding = if is_card { Rounding::SQUARE } else { Rounding::squircle(radius::XL) };
                item.surface(rounding, look).into_any_element()
            })
            .collect();

        if is_card {
            divided_col(rows, space::_20, cx)
                .tonal_surface(radius::SURFACE, cx)
                .into_any_element()
        } else {
            vstack_full(space::_16).children(rows).into_any_element()
        }
    }
}
