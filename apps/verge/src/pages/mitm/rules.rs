use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _, StyledExt as _,
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, Textarea},
    notification::Notification,
    scroll::ScrollableElement as _,
    switch::Switch,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::{section_bar, semantic_pill};
use crate::appearance::{self, metrics};
use crate::i18n::{Lang, tr};
use crate::pages::EmptyState;
use crate::tap::{TapBreakpointRule, TapRuleGroup};
use crate::view::MainView;

pub(super) fn render(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let running = view.state.tap_status.running;
    let hairline = cx.theme().border;
    let mono = cx.theme().mono_font_family.clone();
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
                            div().flex_1().min_w_0().truncate().child(
                                active_group_name
                                    .clone()
                                    .unwrap_or_else(|| tr(lang, "mitm.rules.editor_title").into()),
                            ),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    Button::new("mitm-rules-reload")
                                        .debug_selector(|| "mitm-rules-reload".into())
                                        .outline()
                                        .small()
                                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                        .disabled(busy)
                                        .when(!busy, |btn| btn.cursor_pointer())
                                        .icon(IconName::RefreshCw)
                                        .label(tr(lang, "mitm.action.refresh"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.load_mitm_rules(cx);
                                        })),
                                )
                                .child(
                                    Button::new("mitm-rules-save")
                                        .debug_selector(|| "mitm-rules-save".into())
                                        .primary()
                                        .small()
                                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                        .loading(busy)
                                        .disabled(save_disabled)
                                        .when(!busy && !save_disabled, |btn| btn.cursor_pointer())
                                        .icon(IconName::Check)
                                        .label(tr(
                                            lang,
                                            if running {
                                                "mitm.rules.save_apply"
                                            } else {
                                                "mitm.rules.save_offline"
                                            },
                                        ))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_mitm_rules(cx);
                                        })),
                                ),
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
                        .bg(cx.theme().background)
                        .border_b_1()
                        .border_color(hairline.opacity(0.75))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "mitm.rules.syntax_hint")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(mono.clone())
                                .text_size(px(11.))
                                .text_color(cx.theme().muted_foreground)
                                .truncate()
                                .child("api.example.com resHeaders://x-debug=1  ·  resDelay://300"),
                        )
                        .when(!running, |row| {
                            row.child(
                                div()
                                    .debug_selector(|| "mitm-rules-offline-hint".into())
                                    .flex_shrink_0()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr(lang, "mitm.rules.offline_hint")),
                            )
                        }),
                )
                .child(if active_group_name.is_some() {
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .p(px(12.))
                        .child(
                            Textarea::new(&rule_editor)
                                .font_family(mono)
                                .disabled(busy)
                                .h_full(),
                        )
                        .into_any_element()
                } else if !rules_loaded && let Some(err) = error {
                    div()
                        .debug_selector(|| "mitm-rules-load-error-empty".into())
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .px_6()
                        .child(
                            EmptyState::new(
                                IconName::TriangleAlert,
                                tr(lang, "alert.op_failed"),
                                err,
                            )
                            .action(
                                Button::new("mitm-rules-retry")
                                    .debug_selector(|| "mitm-rules-retry".into())
                                    .outline()
                                    .small()
                                    .disabled(busy)
                                    .when(!busy, |btn| btn.cursor_pointer())
                                    .icon(IconName::RefreshCw)
                                    .label(tr(lang, "mitm.action.refresh"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.load_mitm_rules(cx);
                                    })),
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
                        .px_6()
                        .child(EmptyState::new(
                            IconName::FileText,
                            tr(lang, "mitm.rules.no_group_title"),
                            tr(lang, "mitm.rules.no_group_desc"),
                        ))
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
    let mono = cx.theme().mono_font_family.clone();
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
                                .truncate()
                                .child(tr(lang, "mitm.rules.groups_title")),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_features(appearance::tabular_nums())
                                .text_color(cx.theme().muted_foreground)
                                .child(group_count.to_string()),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .gap_1p5()
                        .items_center()
                        .border_b_1()
                        .border_color(hairline)
                        .child(div().flex_1().min_w_0().child(gpui_kit::Styled::h(
                            Input::new(&new_group_name).small(),
                            px(metrics::TOOLBAR_CONTROL_HEIGHT),
                        )))
                        .child(
                            Button::new("mitm-add-rule-group")
                                .debug_selector(|| "mitm-add-rule-group".into())
                                .outline()
                                .small()
                                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                .disabled(busy)
                                .when(!busy, |btn| btn.cursor_pointer())
                                .icon(IconName::Plus)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    add_rule_group(this, window, cx);
                                })),
                        ),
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
                            el.bg(cx.theme().list_active)
                                .text_color(cx.theme().accent_foreground)
                                .font_medium()
                        })
                        .when(!is_selected, |el| el.hover(|h| h.bg(cx.theme().list_hover)))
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
                                .truncate()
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
                                .child(
                                    Button::new(del_btn_id)
                                        .ghost()
                                        .xsmall()
                                        .disabled(busy)
                                        .when(!busy, |btn| btn.cursor_pointer())
                                        .icon(IconName::Close)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let id = delete_id.clone();
                                            this.mitm_page.update(cx, |page, cx| {
                                                page.commit_active_rule_editor_to_ruleset(cx);
                                                page.ruleset.groups.retain(|g| g.id != id);
                                                if page.selected_group_id.as_deref()
                                                    == Some(id.as_str())
                                                {
                                                    if let Some(first) =
                                                        page.ruleset.groups.first().cloned()
                                                    {
                                                        page.selected_group_id = Some(first.id);
                                                        page.rule_editor.update(cx, |ed, cx| {
                                                            ed.set_value(first.source, window, cx)
                                                        });
                                                    } else {
                                                        page.selected_group_id = None;
                                                        page.rule_editor.update(cx, |ed, cx| {
                                                            ed.set_value("", window, cx)
                                                        });
                                                    }
                                                }
                                                cx.notify();
                                            });
                                        })),
                                ),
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
                                .truncate()
                                .child(tr(lang, "mitm.rules.breakpoints_title")),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_features(appearance::tabular_nums())
                                .text_color(cx.theme().muted_foreground)
                                .child(bp_count.to_string()),
                        ),
                )
                .child(
                    v_flex()
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .gap_1p5()
                        .border_b_1()
                        .border_color(hairline)
                        .child(Input::new(&new_bp_pattern).small())
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .gap_1p5()
                                .child(
                                    h_flex()
                                        .gap(px(2.))
                                        .p(px(2.))
                                        .rounded(px(6.))
                                        .bg(cx.theme().muted)
                                        .border_1()
                                        .border_color(hairline)
                                        .child(
                                            Button::new("mitm-bp-stage-req")
                                                .ghost()
                                                .cursor_pointer()
                                                .xsmall()
                                                .h(px(20.))
                                                .px_2()
                                                .selected(stage_is_req)
                                                .label(tr(lang, "mitm.rules.stage_request"))
                                                .when(stage_is_req, |btn| {
                                                    btn.bg(cx.theme().group_box)
                                                        .text_color(cx.theme().accent_foreground)
                                                        .font_medium()
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.mitm_page.update(cx, |page, cx| {
                                                        "request"
                                                            .clone_into(&mut page.new_bp_stage);
                                                        cx.notify();
                                                    });
                                                })),
                                        )
                                        .child(
                                            Button::new("mitm-bp-stage-res")
                                                .ghost()
                                                .cursor_pointer()
                                                .xsmall()
                                                .h(px(20.))
                                                .px_2()
                                                .selected(!stage_is_req)
                                                .label(tr(lang, "mitm.rules.stage_response"))
                                                .when(!stage_is_req, |btn| {
                                                    btn.bg(cx.theme().group_box)
                                                        .text_color(cx.theme().accent_foreground)
                                                        .font_medium()
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.mitm_page.update(cx, |page, cx| {
                                                        "response"
                                                            .clone_into(&mut page.new_bp_stage);
                                                        cx.notify();
                                                    });
                                                })),
                                        ),
                                )
                                .child(
                                    Button::new("mitm-add-bp-rule")
                                        .debug_selector(|| "mitm-add-bp-rule".into())
                                        .outline()
                                        .xsmall()
                                        .disabled(busy)
                                        .when(!busy, |btn| btn.cursor_pointer())
                                        .icon(IconName::Plus)
                                        .label(tr(lang, "mitm.rules.add_bp"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            add_breakpoint_rule(this, window, cx);
                                        })),
                                ),
                        ),
                )
                .children(breakpoints.into_iter().map(|rule| {
                    let toggle_id = rule.id.clone();
                    let delete_id = rule.id.clone();
                    let is_res = rule.stage == "response";
                    let stage_label = if is_res { "RES" } else { "REQ" };
                    let stage_color = if is_res {
                        cx.theme().chart_2
                    } else {
                        cx.theme().warning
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
                                        .truncate()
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
                                .child(
                                    Button::new(del_id)
                                        .ghost()
                                        .xsmall()
                                        .disabled(busy)
                                        .when(!busy, |btn| btn.cursor_pointer())
                                        .icon(IconName::Close)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let id = delete_id.clone();
                                            this.mitm_page.update(cx, |page, cx| {
                                                page.ruleset.breakpoints.retain(|b| b.id != id);
                                                cx.notify();
                                            });
                                        })),
                                ),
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
