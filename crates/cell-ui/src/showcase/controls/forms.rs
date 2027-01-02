// [INPUT]: 依赖 gpui-kit（div、App、IntoElement、RenderOnce、SharedString、Window 与 component::input::{InputState, TextareaState}），components::{button::{Button, ButtonVariant}, flag::flag, input::Input, option_row::OptionRow, phone_field::PhoneField, search::{SearchField, SearchRecents}, segmented::{SegmentItem, Segmented}, select::{Select, SelectItem, SelectVariant}, settings::{SettingsRadioGroup, SettingsRadioOption, SettingsRadioVariant}, switch::{Switch, SwitchSize}, text_field::TextField, toast::ToastKind}，foundation::{control::ControlSize, icons::Icon, palette, theme::ink, tokens::{icon, radius, space, width}}，primitives::{dsl, surface::Look}，父模块 super::{copy_click, glass_stage, info_click, surface_tray} 与祖父模块 super::super::{ShowcaseCallbacks, ShowcaseState, section_header}。
// [OUTPUT]: 提供 render_forms（活体 Input / SearchField / SearchRecents / TextField / PhoneField、3D Switch、Segmented 四态、Select 双皮、OptionRow 与 SettingsRadioGroup）。
// [POS]: showcase/controls 的表单与输入控件陈列切片（第 4 分区），由 controls.rs 转出。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::*;

use crate::components::button::{Button, ButtonVariant};
use crate::components::flag::flag;
use crate::components::input::Input;
use crate::components::option_row::OptionRow;
use crate::components::phone_field::PhoneField;
use crate::components::search::{SearchField, SearchRecents};
use crate::components::segmented::{SegmentItem, Segmented};
use crate::components::select::{Select, SelectItem, SelectVariant};
use crate::components::settings::{SettingsRadioGroup, SettingsRadioOption, SettingsRadioVariant};
use crate::components::switch::{Switch, SwitchSize};
use crate::components::text_field::TextField;
use crate::components::toast::ToastKind;
use crate::foundation::control::ControlSize;
use crate::foundation::icons::Icon;
use crate::foundation::palette as c;
use crate::foundation::theme::ink;
use crate::foundation::tokens::{icon, radius, space, width};
use crate::primitives::dsl::*;
use crate::primitives::surface::Look;

use super::super::{ShowcaseCallbacks, ShowcaseState, section_header};
use super::{copy_click, glass_stage, info_click, surface_tray};

const PLAN_SEGMENTS: [(&str, &str, Icon, u64, bool); 3] = [
    ("monthly", "每月", Icon::Clock, 0, false),
    ("annual", "年度", Icon::Sparkle, 3, false),
    ("team", "团队", Icon::Group, 2, true),
];

const MODE_OPTIONS: [(&str, &str, &str); 3] = [
    ("standard", "标准模式", "平衡响应速度与完整通知"),
    ("focus", "专注模式", "仅保留重要提及与定时提醒"),
    ("silent", "静音模式", "静默归档，不弹出提醒音"),
];

struct SwitchSpec {
    id: &'static str,
    size: SwitchSize,
    label: &'static str,
    get: fn(&ShowcaseState) -> bool,
    set: fn(&mut ShowcaseState, bool),
}

const SWITCH_SPECS: [SwitchSpec; 3] = [
    SwitchSpec {
        id: "ds-sw-sm",
        size: SwitchSize::Small,
        label: "36×20",
        get: |s| s.switch_sm,
        set: |s, v| s.switch_sm = v,
    },
    SwitchSpec {
        id: "ds-sw-md",
        size: SwitchSize::Medium,
        label: "44×24",
        get: |s| s.switch_md,
        set: |s, v| s.switch_md = v,
    },
    SwitchSpec {
        id: "ds-sw-lg",
        size: SwitchSize::Large,
        label: "52×28",
        get: |s| s.switch_lg,
        set: |s, v| s.switch_lg = v,
    },
];

const SELECT_SPECS: [(&str, ControlSize, SelectVariant, bool); 4] = [
    ("ds-sel-sm", ControlSize::Small, SelectVariant::Field, false),
    (
        "ds-sel-md",
        ControlSize::Medium,
        SelectVariant::Field,
        false,
    ),
    ("ds-sel-err", ControlSize::Small, SelectVariant::Field, true),
    (
        "ds-sel-pill",
        ControlSize::Small,
        SelectVariant::Pill,
        false,
    ),
];

fn active_segment(raw: &SharedString) -> SharedString {
    if PLAN_SEGMENTS
        .iter()
        .any(|(v, _, _, _, _)| *v == raw.as_ref())
    {
        raw.clone()
    } else {
        PLAN_SEGMENTS[0].0.into()
    }
}

fn segment_items(with_badges: bool) -> Vec<SegmentItem> {
    PLAN_SEGMENTS
        .iter()
        .map(|&(val, text, glyph, count, muted)| {
            let mut item = SegmentItem::new(val, text).icon(glyph);
            if with_badges {
                item.count = count;
                item.count_muted = muted;
            }
            item
        })
        .collect()
}

fn select_items() -> Vec<SelectItem> {
    PLAN_SEGMENTS
        .iter()
        .map(|&(val, text, _, _, _)| SelectItem::new(val, text))
        .collect()
}

fn default_recents() -> Vec<SharedString> {
    vec![
        SharedString::new_static("Lucy"),
        SharedString::new_static("Liquid Glass"),
    ]
}

#[derive(IntoElement)]
struct LiveFormInputs {
    cb: ShowcaseCallbacks,
}

impl RenderOnce for LiveFormInputs {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let in_sm = window.use_keyed_state("ds-in-sm", cx, |w, cx| {
            InputState::new(w, cx).placeholder("Small · 36px 胶囊输入")
        });
        let in_md = window.use_keyed_state("ds-in-md", cx, |w, cx| {
            InputState::new(w, cx).placeholder("Medium · 40px 带前置图标")
        });
        let in_lg = window.use_keyed_state("ds-in-lg", cx, |w, cx| {
            InputState::new(w, cx).placeholder("Large · 48px 大号输入")
        });
        let in_err = window.use_keyed_state("ds-in-err", cx, |w, cx| {
            InputState::new(w, cx)
                .placeholder("错误态")
                .default_value("invalid handle")
        });
        let in_dis = window.use_keyed_state("ds-in-dis", cx, |w, cx| {
            InputState::new(w, cx).default_value("只读禁用态")
        });
        let search = window.use_keyed_state("ds-in-search", cx, |w, cx| {
            InputState::new(w, cx).placeholder("搜索细胞、技能或消息")
        });
        let recents = window.use_keyed_state("ds-in-recents", cx, |_, _| default_recents());
        let tf_line = window.use_keyed_state("ds-tf-line", cx, |w, cx| {
            InputState::new(w, cx)
                .placeholder("单行表单面")
                .default_value("Cell Desktop")
        });
        let tf_multi = window.use_keyed_state("ds-tf-multi", cx, |w, cx| {
            TextareaState::new(w, cx)
                .auto_grow(3, 6)
                .placeholder("输入任务说明或常驻偏好…")
        });
        let phone = window.use_keyed_state("ds-in-phone", cx, |w, cx| {
            InputState::new(w, cx).placeholder("输入手机号")
        });

        let (search_pick, toast_pick) = (search.clone(), self.cb.on_toast.clone());
        let (recents_clear, toast_clear) = (recents.clone(), self.cb.on_toast.clone());
        let recents_reset = recents.clone();
        let words = recents.read(cx).clone();

        let recents_block = if words.is_empty() {
            row()
                .child(
                    Button::new("ds-recents-reset")
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Small)
                        .leading(Icon::Undo)
                        .label("恢复搜索记录")
                        .on_click(move |_, _, cx| {
                            recents_reset.update(cx, |list, cx| {
                                *list = default_recents();
                                cx.notify();
                            });
                        }),
                )
                .into_any_element()
        } else {
            SearchRecents::new("最近搜索", "清空", words)
                .on_pick(move |word, w, cx| {
                    let text = word.to_string();
                    search_pick.update(cx, |s, cx| s.set_value(text.clone(), w, cx));
                    toast_pick(ToastKind::Info, format!("填入 {text}").into(), w, cx);
                })
                .on_clear(move |_, w, cx| {
                    recents_clear.update(cx, |list, cx| {
                        list.clear();
                        cx.notify();
                    });
                    toast_clear(ToastKind::Info, "已清空最近搜索".into(), w, cx);
                })
                .into_any_element()
        };

        let mut phone_el = PhoneField::new("ds-phone", &phone, "86", "中国大陆")
            .on_pick(info_click(&self.cb, "选择国家与区号"));
        if let Some(f) = flag("CN", cx) {
            phone_el = phone_el.flag(f);
        }

        let left_col = vstack(space::_10)
            .flex_1()
            .min_w_n(width::_240)
            .child(Input::new(&in_sm).size(ControlSize::Small))
            .child(
                Input::new(&in_md)
                    .size(ControlSize::Medium)
                    .leading(Icon::User.el(icon::MD, ink(c::MUTED_FOREGROUND, cx))),
            )
            .child(Input::new(&in_lg).size(ControlSize::Large))
            .child(Input::new(&in_err).size(ControlSize::Small).invalid(true))
            .child(Input::new(&in_dis).size(ControlSize::Small).disabled(true))
            .child(
                SearchField::new(&search)
                    .hint("⌘K")
                    .on_clear(info_click(&self.cb, "已清空搜索词")),
            )
            .child(recents_block);

        let right_col = vstack(space::_12)
            .flex_1()
            .min_w_n(width::_240)
            .child(TextField::new(&tf_line).footer("TextField · 单行与错误环支持"))
            .child(TextField::multiline(&tf_multi).footer("TextField::multiline · 3–6 行自长"))
            .child(phone_el);

        surface_tray(cx).child(
            div()
                .flex()
                .flex_wrap()
                .w_full()
                .min_w_0()
                .gap_n(space::_20)
                .child(left_col)
                .child(right_col),
        )
    }
}

pub(crate) fn render_forms(state: &ShowcaseState, cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let seg_val = active_segment(&state.segment);
    let opt_idx = if state.option_idx < MODE_OPTIONS.len() {
        state.option_idx
    } else {
        0
    };
    let active_mode = MODE_OPTIONS[opt_idx].0;

    let on_seg = || {
        let (upd, on_toast) = (cb.on_update_state.clone(), cb.on_toast.clone());
        move |val: &SharedString, w: &mut Window, cx: &mut App| {
            let next = val.clone();
            let toast_val = next.clone();
            upd(Box::new(move |s| s.segment = next), w, cx);
            on_toast(ToastKind::Info, format!("已切换 {toast_val}").into(), w, cx);
        }
    };

    let on_mode = || {
        let (upd, on_toast) = (cb.on_update_state.clone(), cb.on_toast.clone());
        move |val: &SharedString, w: &mut Window, cx: &mut App| {
            if let Some(i) = MODE_OPTIONS.iter().position(|(k, _, _)| *k == val.as_ref()) {
                let title = MODE_OPTIONS[i].1;
                upd(Box::new(move |s| s.option_idx = i), w, cx);
                on_toast(ToastKind::Info, format!("模式 · {title}").into(), w, cx);
            }
        }
    };

    let switches = wrap_row(space::_20)
        .children(SWITCH_SPECS.into_iter().map(|spec| {
            let (upd, on_toast) = (cb.on_update_state.clone(), cb.on_toast.clone());
            let set = spec.set;
            let text = spec.label;
            hstack(space::_8)
                .child(
                    Switch::new(spec.id, (spec.get)(state))
                        .size(spec.size)
                        .on_change(move |v, w, cx| {
                            upd(Box::new(move |s| set(s, v)), w, cx);
                            let flag_text = if v { "开" } else { "关" };
                            on_toast(
                                ToastKind::Info,
                                format!("Switch {text} · {flag_text}").into(),
                                w,
                                cx,
                            );
                        }),
                )
                .child(label(text, style::LABEL.tabular(), cx))
        }))
        .children(
            [
                ("ds-sw-dis-off", false, "禁用关"),
                ("ds-sw-dis-on", true, "禁用开"),
            ]
            .into_iter()
            .map(|(id, on, text)| {
                hstack(space::_8)
                    .child(Switch::new(id, on).size(SwitchSize::Medium).disabled(true))
                    .child(muted_label(text, style::LABEL, cx))
            }),
        );

    let seg_row = wrap_row(space::_16)
        .child(Segmented::new("ds-seg", segment_items(true), seg_val.clone()).on_change(on_seg()))
        .child(
            Segmented::new("ds-seg-float", segment_items(false), seg_val.clone())
                .floating(true)
                .on_change(on_seg()),
        )
        .child(
            Segmented::new("ds-seg-icon", segment_items(false), seg_val.clone())
                .icon_only(true)
                .on_change(on_seg()),
        )
        .child(Segmented::new("ds-seg-dis", segment_items(false), seg_val.clone()).disabled(true));

    let glass_seg = glass_stage(cx).child(
        wrap_row(space::_12).relative().child(
            Segmented::new("ds-seg-glass", segment_items(true), seg_val.clone())
                .glass(true)
                .on_change(on_seg())
                .on_reselect({
                    let on_toast = cb.on_toast.clone();
                    move |v, w, cx| on_toast(ToastKind::Info, format!("再次点击 {v}").into(), w, cx)
                }),
        ),
    );

    let select_row =
        wrap_row(space::_12).children(SELECT_SPECS.into_iter().map(|(id, sz, var, invalid)| {
            Select::new(id, select_items(), seg_val.clone())
                .size(sz)
                .variant(var)
                .width(width::_160)
                .invalid(invalid)
                .on_change(on_seg())
        }));

    let option_col = vstack(space::_6)
        .flex_1()
        .min_w_n(width::_240)
        .p_n(space::_12)
        .squircle_look(radius::SURFACE, Look::new().fill(ink(c::MUTED, cx)))
        .children(MODE_OPTIONS.iter().enumerate().map(|(i, &(_, title, _))| {
            let (upd, on_toast) = (cb.on_update_state.clone(), cb.on_toast.clone());
            OptionRow::new(("ds-opt", i))
                .label(title)
                .selected(opt_idx == i)
                .dot(true)
                .trailing(faint_label(
                    format!("0{}", i + 1),
                    style::CAPTION.tabular(),
                    cx,
                ))
                .on_click(move |_, w, cx| {
                    upd(Box::new(move |s| s.option_idx = i), w, cx);
                    on_toast(
                        ToastKind::Info,
                        format!("OptionRow · {title}").into(),
                        w,
                        cx,
                    );
                })
        }))
        .child(OptionRow::new("ds-opt-dis").label("不可选").disabled(true))
        .child(
            OptionRow::new("ds-opt-nodot")
                .label("无圆点动作行")
                .dot(false)
                .on_click(copy_click(cb, "OptionRow")),
        );

    let radio_card = SettingsRadioGroup::new("ds-radio-card", active_mode)
        .variant(SettingsRadioVariant::Card)
        .options(
            MODE_OPTIONS
                .iter()
                .map(|&(k, title, desc)| SettingsRadioOption::new(k, title).description(desc)),
        )
        .option(
            SettingsRadioOption::new("locked", "托管模式")
                .description("组织策略锁定")
                .disabled(true),
        )
        .on_change(on_mode());

    let radio_plain = SettingsRadioGroup::new("ds-radio-plain", active_mode)
        .variant(SettingsRadioVariant::Plain)
        .options(
            MODE_OPTIONS
                .iter()
                .take(2)
                .map(|&(k, title, _)| SettingsRadioOption::new(k, title)),
        )
        .on_change(on_mode());

    let radio_col = vstack(space::_16)
        .flex_1()
        .min_w_n(width::_240)
        .child(radio_card)
        .child(
            div()
                .p_n(space::_16)
                .squircle_look(radius::SURFACE, Look::new().fill(ink(c::CARD, cx)))
                .child(radio_plain),
        );

    vstack_full(space::_24)
        .child(section_header(
            "form-inputs",
            "输入与搜索面",
            "Input",
            cb.on_toast.clone(),
            cx,
        ))
        .child(LiveFormInputs { cb: cb.clone() })
        .child(section_header(
            "form-switch",
            "3D 微拟物开关（Switch）",
            "Switch",
            cb.on_toast.clone(),
            cx,
        ))
        .child(surface_tray(cx).child(switches))
        .child(section_header(
            "form-seg",
            "分段切换与选择器",
            "Segmented",
            cb.on_toast.clone(),
            cx,
        ))
        .child(
            surface_tray(cx)
                .child(seg_row)
                .child(glass_seg)
                .child(select_row),
        )
        .child(section_header(
            "form-opt",
            "单选行与同心单选组",
            "OptionRow",
            cb.on_toast.clone(),
            cx,
        ))
        .child(
            div()
                .flex()
                .flex_wrap()
                .w_full()
                .min_w_0()
                .gap_n(space::_16)
                .child(option_col)
                .child(radio_col),
        )
}
