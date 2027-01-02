use cell_ui::palette as c;
use cell_ui::theme::ink;
use cell_ui::tokens::{icon as I, radius, space, style};
use cell_ui::typeface;
use cell_ui::{
    Badge, BadgeVariant, Button as CellButton, ButtonVariant, ControlSize, Empty, EmptySize,
    Icon as CellIcon, SegmentItem, Segmented, TwExt, TwSurfaceExt,
};
use gpui_kit::component::{
    Disableable as _, Sizable as _, WindowExt as _, h_flex,
    input::{Input, Textarea},
    notification::Notification,
    scroll::ScrollableElement as _,
    switch::Switch,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::{section_bar, semantic_pill};
use crate::appearance::metrics;
use crate::i18n::{Lang, tr};
use crate::tap::{TapBreakpointRule, TapRuleGroup};
use crate::view::MainView;

pub(super) fn render(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let running = view.state.tap_status.running;
    let hairline = ink(c::HAIRLINE, cx);
    let mono = SharedString::new_static(typeface::MONO);
    let state = view.mitm_page.read(cx);
    let groups = state.ruleset.groups.clone();
    let breakpoints = state.ruleset.breakpoints.clone();
    let selected_group_id = state.selected_group_id.clone();
    let busy = state.rules_busy;
    let rules_loaded = state.rules_loaded;
    let _ = running;
    let save_disabled = busy || !rules_loaded;
    let error = state.rules_error.clone();
    let rule_editor = state.rule_editor.clone();
    let new_group_name = state.new_group_name.clone();
    let new_bp_pattern = state.new_bp_pattern.clone();
    let new_bp_stage = state.new_bp_stage.clone();

    let active_group_name = selected_group_id
        .as_deref()
        .and_then(|id| groups.iter().find(|group| group.id == id))
        .map(|group| group.name.clone());

    h_flex()
        .id("mitm-rules-view")
        .debug_selector(|| "mitm-rules-view".into())
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .child(render_left_rail(
            groups,
            breakpoints,
            selected_group_id.as_deref(),
            new_group_name,
            new_bp_pattern,
            &new_bp_stage,
            busy,
            hairline,
            lang,
            cx,
        ))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .min_h_0()
                .overflow_hidden()
                .child(
                    section_bar(cx)
                        .h(px(40.))
                        .py_0()
                        .items_center()
                        .child(
                            div().flex_1().min_w_0().truncate_line().child(
                                active_group_name
                                    .clone()
                                    .unwrap_or_else(|| tr(lang, "mitm.rules.editor_title").into()),
                            ),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap_n(space::_6)
                                .child({
                                    let entity = cx.entity();
                                    div()
                                        .debug_selector(|| "mitm-rules-reload".into())
                                        .child(
                                            CellButton::new("mitm-rules-reload")
                                                .variant(ButtonVariant::Secondary)
                                                .size(ControlSize::Small)
                                                .disabled(busy)
                                                .leading(CellIcon::RotateCw)
                                                .label(tr(lang, "mitm.action.refresh"))
                                                .on_click(move |_, _, cx| {
                                                    entity.update(cx, |this, cx| {
                                                        this.load_mitm_rules(cx);
                                                    });
                                                }),
                                        )
                                })
                                .child({
                                    let entity = cx.entity();
                                    div()
                                        .debug_selector(|| "mitm-rules-save".into())
                                        .child(
                                            CellButton::new("mitm-rules-save")
                                                .variant(ButtonVariant::Primary)
                                                .size(ControlSize::Small)
                                                .disabled(save_disabled)
                                                .leading(if busy {
                                                    CellIcon::Spinner
                                                } else {
                                                    CellIcon::Check
                                                })
                                                .label(tr(
                                                    lang,
                                                    if running {
                                                        "mitm.rules.save_apply"
                                                    } else {
                                                        "mitm.rules.save_offline"
                                                    },
                                                ))
                                                .on_click(move |_, _, cx| {
                                                    entity.update(cx, |this, cx| {
                                                        this.save_mitm_rules(cx);
                                                    });
                                                }),
                                        )
                                }),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .flex_shrink_0()
                        .px(px(14.))
                        .py(px(6.))
                        .gap_2()
                        .items_center()
                        .bg_canvas(cx)
                        .border_b_1()
                        .border_color(hairline)
                        .child(
                            div()
                                .type_style(style::CAPTION)
                                .muted_fg(cx)
                                .child(tr(lang, "mitm.rules.syntax_hint")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(mono.clone())
                                .type_style(style::CAPTION)
                                .muted_fg(cx)
                                .truncate_line()
                                .child("api.example.com resHeaders://x-debug=1  ·  resDelay://300"),
                        )
                        .when(!running, |row| {
                            row.child(
                                div()
                                    .debug_selector(|| "mitm-rules-offline-hint".into())
                                    .flex_shrink_0()
                                    .child(
                                        Badge::new(tr(lang, "mitm.rules.offline_hint"))
                                            .variant(BadgeVariant::Secondary),
                                    ),
                            )
                        }),
                )
                .child(if active_group_name.is_some() {
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .p_n(space::_12)
                        .child(
                            Textarea::new(&rule_editor)
                                .font_family(mono)
                                .disabled(busy)
                                .h_full(),
                        )
                        .into_any_element()
                } else if !rules_loaded && let Some(err) = error {
                    let retry_entity = cx.entity();
                    div()
                        .debug_selector(|| "mitm-rules-load-error-empty".into())
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_n(space::_8)
                        .px_n(space::_24)
                        .child(
                            Empty::new(tr(lang, "alert.op_failed"))
                                .size(EmptySize::Medium)
                                .icon(CellIcon::TriangleAlert)
                                .description(err),
                        )
                        .child(
                            div()
                                .debug_selector(|| "mitm-rules-retry".into())
                                .child(
                                    CellButton::new("mitm-rules-retry")
                                        .variant(ButtonVariant::Secondary)
                                        .size(ControlSize::Small)
                                        .disabled(busy)
                                        .leading(CellIcon::RotateCw)
                                        .label(tr(lang, "mitm.action.refresh"))
                                        .on_click(move |_, _, cx| {
                                            retry_entity.update(cx, |this, cx| {
                                                this.load_mitm_rules(cx);
                                            });
                                        }),
                                ),
                        )
                        .into_any_element()
                } else {
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .px_n(space::_24)
                        .child(
                            Empty::new(tr(lang, "mitm.rules.no_group_title"))
                                .size(EmptySize::Medium)
                                .icon(CellIcon::FileText)
                                .description(tr(lang, "mitm.rules.no_group_desc")),
                        )
                        .into_any_element()
                }),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_left_rail(
    groups: Vec<TapRuleGroup>,
    breakpoints: Vec<TapBreakpointRule>,
    selected_group_id: Option<&str>,
    new_group_name: Entity<gpui_kit::component::input::InputState>,
    new_bp_pattern: Entity<gpui_kit::component::input::InputState>,
    new_bp_stage: &str,
    busy: bool,
    hairline: Hsla,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let mono = SharedString::new_static(typeface::MONO);
    let group_count = groups.len();
    let bp_count = breakpoints.len();
    let stage_is_req = new_bp_stage != "response";

    div()
        .id("mitm-rules-rail")
        .debug_selector(|| "mitm-rules-rail".into())
        .w(px(268.))
        .flex_shrink_0()
        .h_full()
        .min_h_0()
        .border_r_1()
        .border_color(hairline)
        .overflow_y_scrollbar()
        .child(
            v_flex()
                .w_full()
                .child(
                    section_bar(cx)
                        .h(px(40.))
                        .py_0()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate_line()
                                .child(tr(lang, "mitm.rules.groups_title")),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .child(
                                    Badge::new(group_count.to_string())
                                        .variant(BadgeVariant::Secondary),
                                ),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .px_n(space::_10)
                        .py_n(space::_8)
                        .gap_n(space::_6)
                        .items_center()
                        .border_b_1()
                        .border_color(hairline)
                        .child(div().flex_1().min_w_0().child(gpui_kit::Styled::h(
                            Input::new(&new_group_name).small(),
                            px(metrics::TOOLBAR_CONTROL_HEIGHT),
                        )))
                        .child({
                            let entity = cx.entity();
                            div()
                                .debug_selector(|| "mitm-add-rule-group".into())
                                .flex_shrink_0()
                                .child(
                                    CellButton::new("mitm-add-rule-group")
                                        .variant(ButtonVariant::Secondary)
                                        .size(ControlSize::Small)
                                        .disabled(busy)
                                        .icon(CellIcon::Plus)
                                        .icon_size(I::SM)
                                        .on_click(move |_, window, cx| {
                                            entity.update(cx, |this, cx| {
                                                add_rule_group(this, window, cx);
                                            });
                                        }),
                                )
                        }),
                )
                .children(groups.into_iter().map(|group| {
                    let is_selected = selected_group_id == Some(group.id.as_str());
                    let select_id = group.id.clone();
                    let toggle_id = group.id.clone();
                    let delete_id = group.id.clone();
                    let group_name = group.name.clone();
                    let group_enabled = group.enabled;
                    let switch_id = SharedString::from(format!("mitm-rule-grp-sw-{}", group.id));
                    let del_btn_id = SharedString::from(format!("mitm-rule-grp-del-{}", group.id));

                    h_flex()
                        .id(SharedString::from(format!("mitm-rule-grp-{}", group.id)))
                        .w_full()
                        .px(px(12.))
                        .py(px(8.))
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .border_b_1()
                        .border_color(hairline.opacity(0.6))
                        .cursor_pointer()
                        .when(is_selected, |el| {
                            el.bg(ink(c::SIDEBAR_SELECTED, cx))
                                .fg(cx)
                                .type_style(style::LABEL_MEDIUM)
                        })
                        .when(!is_selected, |el| {
                            el.type_style(style::LABEL)
                                .hover(|h| h.bg(ink(c::HOVER, cx)))
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let target = select_id.clone();
                            this.mitm_page.update(cx, |page, cx| {
                                if page.selected_group_id.as_deref() == Some(target.as_str()) {
                                    return;
                                }
                                page.commit_active_rule_editor_to_ruleset(cx);
                                if let Some(group) =
                                    page.ruleset.groups.iter().find(|g| g.id == target)
                                {
                                    let source = group.source.clone();
                                    page.selected_group_id = Some(target);
                                    page.rule_editor
                                        .update(cx, |ed, cx| ed.set_value(source, window, cx));
                                    cx.notify();
                                }
                            });
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate_line()
                                .text_xs()
                                .child(group_name),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap_1()
                                .child(
                                    Switch::new(switch_id)
                                        .accessibility_label(tr(lang, "mitm.rules.toggle_group"))
                                        .checked(group_enabled)
                                        .disabled(busy)
                                        .when(!busy, |sw| sw.cursor_pointer())
                                        .on_click(cx.listener(
                                            move |this, checked: &bool, _, cx| {
                                                let id = toggle_id.clone();
                                                let checked = *checked;
                                                this.mitm_page.update(cx, |page, cx| {
                                                    if let Some(group) = page
                                                        .ruleset
                                                        .groups
                                                        .iter_mut()
                                                        .find(|g| g.id == id)
                                                    {
                                                        group.enabled = checked;
                                                        cx.notify();
                                                    }
                                                });
                                            },
                                        )),
                                )
                                .child({
                                    let entity = cx.entity();
                                    CellButton::new(del_btn_id)
                                        .variant(ButtonVariant::Icon)
                                        .icon(CellIcon::Close)
                                        .icon_size(I::SM)
                                        .disabled(busy)
                                        .on_click(move |_, window, cx| {
                                            let id = delete_id.clone();
                                            entity.update(cx, |this, cx| {
                                                this.mitm_page.update(cx, |page, cx| {
                                                    page.commit_active_rule_editor_to_ruleset(cx);
                                                    page.ruleset.groups.retain(|g| g.id != id);
                                                    if page.selected_group_id.as_deref()
                                                        == Some(id.as_str())
                                                    {
                                                        if let Some(first) =
                                                            page.ruleset.groups.first().cloned()
                                                        {
                                                            page.selected_group_id =
                                                                Some(first.id);
                                                            page.rule_editor.update(
                                                                cx,
                                                                |ed, cx| {
                                                                    ed.set_value(
                                                                        first.source,
                                                                        window,
                                                                        cx,
                                                                    )
                                                                },
                                                            );
                                                        } else {
                                                            page.selected_group_id = None;
                                                            page.rule_editor.update(
                                                                cx,
                                                                |ed, cx| {
                                                                    ed.set_value("", window, cx)
                                                                },
                                                            );
                                                        }
                                                    }
                                                    cx.notify();
                                                });
                                            });
                                        })
                                }),
                        )
                }))
                .child(
                    section_bar(cx)
                        .h(px(36.))
                        .py_0()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate_line()
                                .child(tr(lang, "mitm.rules.breakpoints_title")),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .child(
                                    Badge::new(bp_count.to_string())
                                        .variant(BadgeVariant::Secondary),
                                ),
                        ),
                )
                .child(
                    v_flex()
                        .w_full()
                        .px_n(space::_10)
                        .py_n(space::_8)
                        .gap_n(space::_6)
                        .border_b_1()
                        .border_color(hairline)
                        .child(Input::new(&new_bp_pattern).small())
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .gap_n(space::_6)
                                .child({
                                    let stage_entity = cx.entity();
                                    let stage_items = vec![
                                        SegmentItem::new(
                                            "request",
                                            tr(lang, "mitm.rules.stage_request"),
                                        ),
                                        SegmentItem::new(
                                            "response",
                                            tr(lang, "mitm.rules.stage_response"),
                                        ),
                                    ];
                                    div()
                                        .relative()
                                        .w(px(140.))
                                        .flex_shrink_0()
                                        .child(
                                            Segmented::new(
                                                "mitm-bp-stage-segmented",
                                                stage_items,
                                                if stage_is_req {
                                                    "request"
                                                } else {
                                                    "response"
                                                },
                                            )
                                            .glass(true)
                                            .full_width()
                                            .on_change(move |value, _, cx| {
                                                let stage = if value.as_ref() == "response" {
                                                    "response"
                                                } else {
                                                    "request"
                                                };
                                                stage_entity.update(cx, |this, cx| {
                                                    this.mitm_page.update(cx, |page, cx| {
                                                        page.new_bp_stage = stage.to_owned();
                                                        cx.notify();
                                                    });
                                                });
                                            }),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .inset_0()
                                                .flex()
                                                .flex_row()
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .h_full()
                                                        .debug_selector(|| {
                                                            "mitm-bp-stage-req".into()
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .h_full()
                                                        .debug_selector(|| {
                                                            "mitm-bp-stage-res".into()
                                                        }),
                                                ),
                                        )
                                })
                                .child({
                                    let entity = cx.entity();
                                    div()
                                        .debug_selector(|| "mitm-add-bp-rule".into())
                                        .child(
                                            CellButton::new("mitm-add-bp-rule")
                                                .variant(ButtonVariant::Secondary)
                                                .size(ControlSize::Small)
                                                .disabled(busy)
                                                .leading(CellIcon::Plus)
                                                .label(tr(lang, "mitm.rules.add_bp"))
                                                .on_click(move |_, window, cx| {
                                                    entity.update(cx, |this, cx| {
                                                        add_breakpoint_rule(this, window, cx);
                                                    });
                                                }),
                                        )
                                }),
                        ),
                )
                .children(breakpoints.into_iter().map(|rule| {
                    let toggle_id = rule.id.clone();
                    let delete_id = rule.id.clone();
                    let is_res = rule.stage == "response";
                    let stage_label = if is_res { "RES" } else { "REQ" };
                    let stage_color = if is_res {
                        ink(c::INFO, cx)
                    } else {
                        ink(c::WARNING, cx)
                    };
                    let switch_id = SharedString::from(format!("mitm-bp-rule-sw-{}", rule.id));
                    let del_id = SharedString::from(format!("mitm-bp-rule-del-{}", rule.id));

                    h_flex()
                        .id(SharedString::from(format!("mitm-bp-rule-{}", rule.id)))
                        .w_full()
                        .px(px(12.))
                        .py(px(8.))
                        .gap_1p5()
                        .items_center()
                        .justify_between()
                        .border_b_1()
                        .border_color(hairline.opacity(0.6))
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap_1p5()
                                .child(semantic_pill(stage_label, stage_color, cx))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate_line()
                                        .font_family(mono.clone())
                                        .text_size(px(11.))
                                        .child(rule.pattern),
                                ),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap_1()
                                .child(
                                    Switch::new(switch_id)
                                        .accessibility_label(tr(lang, "mitm.rules.toggle_bp"))
                                        .checked(rule.enabled)
                                        .disabled(busy)
                                        .when(!busy, |sw| sw.cursor_pointer())
                                        .on_click(cx.listener(
                                            move |this, checked: &bool, _, cx| {
                                                let id = toggle_id.clone();
                                                let checked = *checked;
                                                this.mitm_page.update(cx, |page, cx| {
                                                    if let Some(bp) = page
                                                        .ruleset
                                                        .breakpoints
                                                        .iter_mut()
                                                        .find(|b| b.id == id)
                                                    {
                                                        bp.enabled = checked;
                                                        cx.notify();
                                                    }
                                                });
                                            },
                                        )),
                                )
                                .child({
                                    let entity = cx.entity();
                                    CellButton::new(del_id)
                                        .variant(ButtonVariant::Icon)
                                        .icon(CellIcon::Close)
                                        .icon_size(I::SM)
                                        .disabled(busy)
                                        .on_click(move |_, _, cx| {
                                            let id = delete_id.clone();
                                            entity.update(cx, |this, cx| {
                                                this.mitm_page.update(cx, |page, cx| {
                                                    page.ruleset.breakpoints.retain(|b| b.id != id);
                                                    cx.notify();
                                                });
                                            });
                                        })
                                }),
                        )
                })),
        )
        .into_any_element()
}

fn add_rule_group(view: &mut MainView, window: &mut Window, cx: &mut Context<MainView>) {
    let lang = view.lang();
    let name = view
        .mitm_page
        .read(cx)
        .new_group_name
        .read(cx)
        .value()
        .trim()
        .to_owned();
    if name.is_empty() {
        window.push_notification(
            Notification::error(tr(lang, "mitm.rules.group_name_required")),
            cx,
        );
        return;
    }
    view.mitm_page.update(cx, |page, cx| {
        page.commit_active_rule_editor_to_ruleset(cx);
        let mut index = page.ruleset.groups.len() + 1;
        let mut id = format!("group-{index}");
        while page.ruleset.groups.iter().any(|g| g.id == id) {
            index += 1;
            id = format!("group-{index}");
        }
        page.ruleset.groups.insert(
            0,
            TapRuleGroup {
                id: id.clone(),
                name,
                enabled: true,
                source: String::new(),
            },
        );
        page.selected_group_id = Some(id);
        page.rule_editor
            .update(cx, |editor, cx| editor.set_value("", window, cx));
        page.new_group_name
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    });
}

fn add_breakpoint_rule(view: &mut MainView, window: &mut Window, cx: &mut Context<MainView>) {
    let lang = view.lang();
    let pattern = view
        .mitm_page
        .read(cx)
        .new_bp_pattern
        .read(cx)
        .value()
        .trim()
        .to_owned();
    if pattern.is_empty() {
        window.push_notification(
            Notification::error(tr(lang, "mitm.rules.bp_pattern_required")),
            cx,
        );
        return;
    }
    view.mitm_page.update(cx, |page, cx| {
        let mut index = page.ruleset.breakpoints.len() + 1;
        let mut id = format!("bp-{index}");
        while page.ruleset.breakpoints.iter().any(|b| b.id == id) {
            index += 1;
            id = format!("bp-{index}");
        }
        page.ruleset.breakpoints.insert(
            0,
            TapBreakpointRule {
                id,
                pattern,
                stage: page.new_bp_stage.clone(),
                enabled: true,
            },
        );
        page.new_bp_pattern
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    });
}
