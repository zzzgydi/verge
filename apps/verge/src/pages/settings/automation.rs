use crate::{
    domain::{
        ApplicationSettings, NetworkSceneAction, NetworkSceneMatch, NetworkSceneRule,
        NetworkSceneStatus, RunMode,
    },
    i18n::{self, Lang, tr},
    optimization::{Command as OptCommand, FailoverEvent, MAX_TARGET_GROUPS},
    ui::UiAction,
    view::MainView,
};
use cell_ui::motion;
use cell_ui::palette as c;
use cell_ui::theme::ink;
use cell_ui::tokens::{space, style as ts};
use cell_ui::{
    Align, Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Icon, Input as CellInput, Menu,
    MenuItem, Placement, SegmentItem, Segmented, Shown, Side, Switch, SwitchSize, TwExt as _,
    popup,
};
use gpui_kit::component::{
    WindowExt as _, h_flex, input::InputState, scroll::ScrollableElement as _, v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::components::{
    ScrollEdgeMode, ScrollEdgeOverlay, SettingsSection, cell_button_box, cell_button_tip,
    cell_notice_banner, cell_switch_box, field,
};

#[derive(Clone, Copy, Eq, PartialEq)]
enum SceneMatcherKind {
    SsidExact,
    SsidPrefix,
    ServiceName,
}

struct SceneDialogDraft {
    name_input: Entity<InputState>,
    match_input: Entity<InputState>,
    matcher_kind: SceneMatcherKind,
    mode: Option<RunMode>,
    system_proxy: Option<bool>,
    select_group: Option<String>,
    select_node: Option<String>,
    groups: Vec<(String, Vec<String>)>,
}

impl SceneDialogDraft {
    fn build_rule(&self, cx: &App) -> Option<NetworkSceneRule> {
        let name = self.name_input.read(cx).value().trim().to_owned();
        let raw_match = self.match_input.read(cx).value().to_string();
        let match_value = match self.matcher_kind {
            SceneMatcherKind::SsidExact | SceneMatcherKind::SsidPrefix => raw_match,
            SceneMatcherKind::ServiceName => raw_match.trim().to_owned(),
        };
        if name.is_empty() || match_value.trim().is_empty() {
            return None;
        }
        let matcher = match self.matcher_kind {
            SceneMatcherKind::SsidExact => NetworkSceneMatch::SsidExact { value: match_value },
            SceneMatcherKind::SsidPrefix => NetworkSceneMatch::SsidPrefix { value: match_value },
            SceneMatcherKind::ServiceName => NetworkSceneMatch::ServiceName { value: match_value },
        };
        let action = NetworkSceneAction {
            mode: self.mode,
            select_group: self.select_group.clone(),
            select_node: self.select_node.clone(),
            system_proxy: self.system_proxy,
        };
        let mut random = [0u8; 6];
        let _ = getrandom::fill(&mut random);
        let id = format!("scene-{}", hex::encode(random));
        let rule = NetworkSceneRule {
            id,
            name,
            enabled: true,
            matcher,
            action,
        };
        rule.validate().ok()?;
        Some(rule)
    }
}

fn matcher_summary(lang: Lang, matcher: &NetworkSceneMatch) -> String {
    match matcher {
        NetworkSceneMatch::SsidExact { value } => {
            format!(
                "{} = {value}",
                tr(lang, "settings.automation.match_ssid_exact")
            )
        }
        NetworkSceneMatch::SsidPrefix { value } => {
            format!(
                "{} {value}*",
                tr(lang, "settings.automation.match_ssid_prefix")
            )
        }
        NetworkSceneMatch::ServiceName { value } => {
            format!(
                "{} = {value}",
                tr(lang, "settings.automation.match_service")
            )
        }
    }
}

fn action_summary(lang: Lang, action: &NetworkSceneAction) -> String {
    let mut parts = Vec::new();
    if let Some(mode) = action.mode {
        let key = match mode {
            RunMode::Rule => "home.mode.rule",
            RunMode::Global => "home.mode.global",
            RunMode::Direct => "home.mode.direct",
        };
        parts.push(tr(lang, key).to_owned());
    }
    if let (Some(group), Some(node)) = (&action.select_group, &action.select_node) {
        parts.push(format!("{group} → {node}"));
    }
    if let Some(enabled) = action.system_proxy {
        parts.push(
            tr(
                lang,
                if enabled {
                    "settings.automation.proxy_on"
                } else {
                    "settings.automation.proxy_off"
                },
            )
            .to_owned(),
        );
    }
    parts.join(" · ")
}

fn format_failover_reason(lang: Lang, reason: &str) -> String {
    if let Some(raw_count) = reason.strip_prefix("consecutive_failures:")
        && let Ok(count) = raw_count.trim().parse::<u64>()
    {
        return i18n::fmt(
            lang,
            "settings.automation.failover.reason_consecutive_failures",
            &[("count", &count.to_string())],
        );
    }
    reason.to_owned()
}

fn failover_target_group_label(lang: Lang, target_groups: &[String]) -> String {
    match target_groups {
        [] => tr(lang, "settings.automation.failover.auto_group").to_owned(),
        [single] => single.clone(),
        [first, rest @ ..] => format!("{first} +{}", rest.len()),
    }
}

fn failover_target_group_tooltip(lang: Lang, target_groups: &[String]) -> String {
    if target_groups.len() > 1 {
        target_groups.join(", ")
    } else {
        failover_target_group_label(lang, target_groups)
    }
}

fn toggle_failover_target_group(target_groups: &[String], group_name: &str) -> Vec<String> {
    let mut next = target_groups.to_vec();
    if next.iter().any(|group| group == group_name) {
        next.retain(|group| group != group_name);
    } else if next.len() < MAX_TARGET_GROUPS {
        next.push(group_name.to_owned());
    }
    next
}

fn partition_failover_history(events: &[FailoverEvent]) -> (Vec<&FailoverEvent>, usize) {
    let active: Vec<&FailoverEvent> = events.iter().filter(|event| !event.reverted).collect();
    let reverted = events.len().saturating_sub(active.len());
    (active, reverted)
}

fn failover_history_summary(lang: Lang, active: usize, reverted: usize) -> String {
    let active_str = active.to_string();
    let reverted_str = reverted.to_string();
    if active > 0 && reverted > 0 {
        i18n::fmt(
            lang,
            "settings.automation.failover.history_summary_mixed",
            &[
                ("active", active_str.as_str()),
                ("reverted", reverted_str.as_str()),
            ],
        )
    } else if active > 0 {
        i18n::fmt(
            lang,
            "settings.automation.failover.history_summary_active",
            &[("active", active_str.as_str())],
        )
    } else {
        i18n::fmt(
            lang,
            "settings.automation.failover.history_summary_reverted",
            &[("reverted", reverted_str.as_str())],
        )
    }
}

pub(super) fn render(
    view: &MainView,
    settings: &ApplicationSettings,
    scene_status: &NetworkSceneStatus,
    lang: Lang,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> Vec<SettingsSection> {
    let opt = &view.state.optimization;
    let policy = opt.failover_policy.clone();
    let busy = opt.busy() || view.is_pending(&["optimization_write"]);
    let scenes_busy = view.is_pending(&["application_settings_write"]);
    let selector_groups: Vec<String> = view
        .state
        .proxies
        .groups
        .iter()
        .filter(|g| g.kind.eq_ignore_ascii_case("selector") && g.name != "GLOBAL")
        .map(|g| g.name.clone())
        .collect();
    let mut menu_groups = selector_groups;
    for configured in &policy.target_groups {
        if !menu_groups.iter().any(|group| group == configured) {
            menu_groups.push(configured.clone());
        }
    }
    let target_group_label = failover_target_group_label(lang, &policy.target_groups);
    let target_group_tooltip = failover_target_group_tooltip(lang, &policy.target_groups);
    let failover_owner = cx.entity();
    let policy_for_menu = policy.clone();

    let failover_toggle_owner = cx.entity();
    let failover_toggle_policy = policy.clone();
    let threshold_policy = policy.clone();
    let cooldown_policy = policy.clone();

    let menu_open = window.use_keyed_state("failover-target-group-open", cx, |_, _| false);
    let is_menu_open = *menu_open.read(cx);
    let toggle_menu = menu_open.clone();
    let shown = Shown::reveal(
        "failover-target-group-menu",
        is_menu_open && !busy,
        motion::transition::MENU,
        window,
        cx,
    );
    let group_menu = shown.map(|shown| {
        let mut menu = Menu::new("failover-target-group-menu").width(240.);
        let auto_owner = failover_owner.clone();
        let mut auto_policy = policy_for_menu.clone();
        auto_policy.target_groups.clear();
        let auto_active = policy_for_menu.target_groups.is_empty();
        menu = menu.item(
            MenuItem::new(
                "failover-group-auto",
                tr(lang, "settings.automation.failover.auto_group"),
            )
            .active(auto_active)
            .trailing(auto_active.then_some(Icon::Check))
            .on_click(move |_, _, cx| {
                auto_owner.update(cx, |this, cx| {
                    this.dispatch(
                        UiAction::Optimization(OptCommand::ConfigureFailover {
                            policy: auto_policy.clone(),
                        }),
                        cx,
                    );
                });
            }),
        );
        for (ix, group_name) in menu_groups.iter().enumerate() {
            let checked = policy_for_menu
                .target_groups
                .iter()
                .any(|group| group == group_name);
            let at_limit = !checked && policy_for_menu.target_groups.len() >= MAX_TARGET_GROUPS;
            let mut next = policy_for_menu.clone();
            next.target_groups =
                toggle_failover_target_group(&policy_for_menu.target_groups, group_name);
            let group_owner = failover_owner.clone();
            menu = menu.item(
                MenuItem::new(("failover-group-item", ix), group_name.clone())
                    .active(checked)
                    .trailing(checked.then_some(Icon::Check))
                    .disabled(at_limit)
                    .on_click(move |_, _, cx| {
                        group_owner.update(cx, |this, cx| {
                            this.dispatch(
                                UiAction::Optimization(OptCommand::ConfigureFailover {
                                    policy: next.clone(),
                                }),
                                cx,
                            );
                        });
                    }),
            );
        }
        let close = menu_open.clone();
        let dismiss = move |_: &MouseDownEvent, _: &mut Window, cx: &mut App| {
            close.update(cx, |o, cx| {
                *o = false;
                cx.notify();
            });
        };
        popup(
            Placement::new(Side::Below, Align::End).gap(space::_6),
            None,
            shown,
            menu,
            dismiss,
            window,
            cx,
        )
    });

    let mut failover_section = SettingsSection::new()
        .id("settings-automation-failover")
        .category(tr(lang, "settings.group.automation"))
        .title(tr(lang, "settings.automation.failover.title"))
        .subtitle(tr(lang, "settings.automation.failover.subtitle"))
        .row(
            field()
                .label(tr(lang, "settings.automation.failover.enable"))
                .description(tr(lang, "settings.automation.failover.enable_desc"))
                .keywords(&["failover", "probe", "auto switch", "故障转移"])
                .child(cell_switch_box(
                    "smart-failover-toggle",
                    Switch::new("smart-failover-toggle", policy.enabled)
                        .size(SwitchSize::Medium)
                        .disabled(busy)
                        .on_change(move |checked, _, cx| {
                            let mut next = failover_toggle_policy.clone();
                            next.enabled = checked;
                            failover_toggle_owner.update(cx, |this, cx| {
                                this.dispatch(
                                    UiAction::Optimization(OptCommand::ConfigureFailover {
                                        policy: next.clone(),
                                    }),
                                    cx,
                                );
                            });
                        }),
                )),
        )
        .when_row(policy.enabled && !opt.active_probes, || {
            field()
                .label(tr(lang, "settings.automation.failover.probes_needed"))
                .description(format!(
                    "{} {}",
                    tr(lang, "settings.automation.failover.probes_needed_desc"),
                    tr(lang, "health.probe_consent")
                ))
                .keywords(&["probe", "failover", "主动探测"])
                .child(
                    Button::new("smart-failover-enable-probes")
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Small)
                        .label(tr(lang, "settings.automation.failover.enable_probes"))
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dispatch(
                                UiAction::Optimization(OptCommand::SetActiveProbes {
                                    enabled: true,
                                }),
                                cx,
                            );
                        })),
                )
        })
        .row(
            field()
                .label(tr(lang, "settings.automation.failover.threshold"))
                .description(tr(lang, "settings.automation.failover.threshold_desc"))
                .keywords(&["failover", "threshold", "阈值"])
                .child(
                    Segmented::new(
                        "failover-threshold-seg",
                        vec![
                            SegmentItem::new("2", "2x"),
                            SegmentItem::new("3", "3x"),
                            SegmentItem::new("5", "5x"),
                        ],
                        policy.failure_threshold.to_string(),
                    )
                    .glass(true)
                    .disabled(busy)
                    .on_change(cx.listener(move |this, val: &SharedString, _, cx| {
                        if let Ok(threshold) = val.as_ref().parse::<u8>() {
                            let mut next = threshold_policy.clone();
                            next.failure_threshold = threshold;
                            this.dispatch(
                                UiAction::Optimization(OptCommand::ConfigureFailover {
                                    policy: next,
                                }),
                                cx,
                            );
                        }
                    })),
                ),
        )
        .row(
            field()
                .label(tr(lang, "settings.automation.failover.cooldown"))
                .description(tr(lang, "settings.automation.failover.cooldown_desc"))
                .keywords(&["failover", "cooldown", "冷却"])
                .child(
                    Segmented::new(
                        "failover-cooldown-seg",
                        vec![
                            SegmentItem::new("60", "1m"),
                            SegmentItem::new("300", "5m"),
                            SegmentItem::new("600", "10m"),
                            SegmentItem::new("900", "15m"),
                        ],
                        policy.cooldown_secs.to_string(),
                    )
                    .glass(true)
                    .disabled(busy)
                    .on_change(cx.listener(move |this, val: &SharedString, _, cx| {
                        if let Ok(secs) = val.as_ref().parse::<u64>() {
                            let mut next = cooldown_policy.clone();
                            next.cooldown_secs = secs;
                            this.dispatch(
                                UiAction::Optimization(OptCommand::ConfigureFailover {
                                    policy: next,
                                }),
                                cx,
                            );
                        }
                    })),
                ),
        )
        .row(
            field()
                .label(tr(lang, "settings.automation.failover.groups"))
                .description(tr(lang, "settings.automation.failover.groups_desc"))
                .keywords(&["failover", "group", "selector", "代理组"])
                .child(
                    div()
                        .relative()
                        .fixed_box()
                        .child(cell_button_tip(
                            "failover-target-group-tip",
                            Some("failover-target-group"),
                            target_group_tooltip,
                            Button::new("failover-target-group")
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .leading(Icon::Layers)
                                .label(target_group_label)
                                .pressed(is_menu_open)
                                .disabled(busy)
                                .on_click(move |_, _, cx| {
                                    toggle_menu.update(cx, |open, cx| {
                                        *open = !*open;
                                        cx.notify();
                                    });
                                }),
                        ))
                        .children(group_menu),
                ),
        );
    if let Some(err_code) = opt.failover_error.as_ref() {
        failover_section = failover_section.persistent_notice(cell_notice_banner(
            "settings-failover-error",
            c::DESTRUCTIVE,
            Some(Icon::TriangleAlert),
            crate::pages::home::optimization::message(lang, err_code),
            cx,
        ));
    }
    if !opt.failover_history.is_empty() {
        let (active_events, reverted_count) = partition_failover_history(&opt.failover_history);
        failover_section = failover_section
            .row(
                field()
                    .debug_id("settings-failover-history-header")
                    .label(tr(lang, "settings.automation.failover.history_title"))
                    .description(failover_history_summary(
                        lang,
                        active_events.len(),
                        reverted_count,
                    ))
                    .keywords(&["failover", "history", "clear", "清空", "记录"])
                    .child(cell_button_box(
                        "failover-clear-history",
                        Button::new("failover-clear-history")
                            .variant(ButtonVariant::Secondary)
                            .size(ControlSize::Small)
                            .label(tr(lang, "settings.automation.failover.clear_history"))
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dispatch(
                                    UiAction::Optimization(OptCommand::ClearFailoverHistory),
                                    cx,
                                );
                            })),
                    )),
            )
            .rows(active_events.into_iter().take(5).map(|event| {
                let event_id = event.id.clone();
                let label = format!("{}: {} → {}", event.group, event.previous, event.selected);
                field()
                    .label(label)
                    .description(format_failover_reason(lang, &event.reason))
                    .keywords(&["failover", "history", "revert"])
                    .child(
                        Button::new(SharedString::from(format!("failover-revert-{}", event.id)))
                            .variant(ButtonVariant::Secondary)
                            .size(ControlSize::Small)
                            .leading(Icon::Undo)
                            .label(tr(lang, "settings.automation.failover.revert"))
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.dispatch(
                                    UiAction::Optimization(OptCommand::RevertFailover {
                                        event_id: event_id.clone(),
                                    }),
                                    cx,
                                );
                            })),
                    )
            }));
    }

    let context_label = {
        let text = scene_status.context.display_label();
        if text.is_empty() {
            tr(lang, "common.unknown").to_owned()
        } else {
            text
        }
    };
    let matched_desc = match &scene_status.matched_rule_name {
        Some(name) => i18n::fmt(
            lang,
            "settings.automation.scenes.matched",
            &[("name", name.as_str())],
        ),
        None => tr(lang, "settings.automation.scenes.no_match").to_owned(),
    };

    let mut scenes_section = SettingsSection::new()
        .id("settings-automation-scenes")
        .category(tr(lang, "settings.group.automation"))
        .title(tr(lang, "settings.automation.scenes.title"))
        .subtitle(tr(lang, "settings.automation.scenes.subtitle"))
        .row(
            field()
                .label(tr(lang, "settings.automation.scenes.current"))
                .description(matched_desc)
                .keywords(&["scene", "wifi", "ssid", "network", "场景"])
                .child(
                    h_flex()
                        .justify_end()
                        .flex_wrap()
                        .gap_n(space::_8)
                        .items_center()
                        .child(
                            Badge::new(context_label)
                                .variant(BadgeVariant::Info)
                                .icon(Icon::Wifi),
                        )
                        .child(cell_button_box(
                            "settings-add-scene",
                            Button::new("settings-add-scene")
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .leading(Icon::Plus)
                                .label(tr(lang, "settings.automation.scenes.add"))
                                .disabled(scenes_busy)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_add_scene_dialog(window, cx);
                                })),
                        )),
                ),
        );
    if let Some(err_text) = scene_status.last_error.as_ref() {
        scenes_section = scenes_section.persistent_notice(cell_notice_banner(
            "settings-scenes-error",
            c::DESTRUCTIVE,
            Some(Icon::TriangleAlert),
            err_text.clone(),
            cx,
        ));
    }
    if settings.network_scenes.is_empty() {
        scenes_section = scenes_section.notice(
            div()
                .type_style(ts::NOTE)
                .muted_fg(cx)
                .child(tr(lang, "settings.automation.scenes.empty")),
        );
    }
    scenes_section = scenes_section.rows(settings.network_scenes.iter().enumerate().map(
        |(ix, rule)| {
            let mut toggled = settings.network_scenes.clone();
            toggled[ix].enabled = !rule.enabled;
            let mut removed = settings.network_scenes.clone();
            removed.remove(ix);
            let desc = format!(
                "{} · {}",
                matcher_summary(lang, &rule.matcher),
                action_summary(lang, &rule.action)
            );
            let toggle_owner = cx.entity();
            let delete_id: SharedString = format!("scene-delete-{}", rule.id).into();
            field()
                .label(rule.name.clone())
                .description(desc)
                .keywords(&["scene", "wifi", "ssid", "场景"])
                .child(
                    h_flex()
                        .gap_n(space::_8)
                        .items_center()
                        .child(
                            Switch::new(
                                SharedString::from(format!("scene-toggle-{}", rule.id)),
                                rule.enabled,
                            )
                            .size(SwitchSize::Medium)
                            .disabled(scenes_busy)
                            .on_change(move |_, _, cx| {
                                let next = toggled.clone();
                                toggle_owner.update(cx, |this, cx| {
                                    this.dispatch(UiAction::UpdateNetworkScenes(next), cx);
                                });
                            }),
                        )
                        .child(cell_button_tip(
                            SharedString::from(format!("{delete_id}-tip")),
                            None,
                            tr(lang, "common.delete"),
                            Button::new(delete_id)
                                .variant(ButtonVariant::Icon)
                                .icon(Icon::Close)
                                .disabled(scenes_busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.dispatch(
                                        UiAction::UpdateNetworkScenes(removed.clone()),
                                        cx,
                                    );
                                })),
                        )),
                )
        },
    ));

    let active_probes = opt.active_probes;
    let observe = opt.observe;
    let probe_owner = cx.entity();
    let observe_owner = cx.entity();
    let doctor_section = SettingsSection::new()
        .id("settings-automation-doctor")
        .category(tr(lang, "settings.group.automation"))
        .title(tr(lang, "settings.automation.doctor.title"))
        .subtitle(tr(lang, "settings.automation.doctor.subtitle"))
        .row(
            field()
                .label(tr(lang, "health.active_probes"))
                .description(tr(lang, "settings.automation.doctor.probes_desc"))
                .keywords(&[
                    "probe",
                    "doctor",
                    "health",
                    "failover",
                    "connectivity",
                    "主动探测",
                    "网络诊断",
                ])
                .child(cell_switch_box(
                    "health-probe-setting",
                    Switch::new("health-probe-setting", active_probes)
                        .size(SwitchSize::Medium)
                        .disabled(busy)
                        .on_change(move |checked, _, cx| {
                            probe_owner.update(cx, |this, cx| {
                                this.dispatch(
                                    UiAction::Optimization(OptCommand::SetActiveProbes {
                                        enabled: checked,
                                    }),
                                    cx,
                                );
                            });
                        }),
                )),
        )
        .row(
            field()
                .label(tr(lang, "health.observation"))
                .description(tr(lang, "health.observation_detail"))
                .keywords(&[
                    "observe",
                    "doctor",
                    "background",
                    "health",
                    "后台观察",
                    "巡检",
                    "网络诊断",
                ])
                .child(cell_switch_box(
                    "health-observe",
                    Switch::new("health-observe", observe)
                        .size(SwitchSize::Medium)
                        .disabled(busy)
                        .on_change(move |checked, _, cx| {
                            observe_owner.update(cx, |this, cx| {
                                this.dispatch(
                                    UiAction::Optimization(OptCommand::Configure {
                                        observe: checked,
                                    }),
                                    cx,
                                );
                            });
                        }),
                )),
        )
        .notice(
            div()
                .type_style(ts::NOTE)
                .muted_fg(cx)
                .child(tr(lang, "health.retention")),
        );
    vec![failover_section, scenes_section, doctor_section]
}

impl MainView {
    pub(crate) fn open_add_scene_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang();
        let default_match = self
            .state
            .application_settings
            .as_ref()
            .and_then(|snap| {
                snap.network_scene_status
                    .context
                    .wifi_ssid
                    .clone()
                    .or_else(|| snap.network_scene_status.context.primary_service.clone())
            })
            .unwrap_or_default();
        let default_kind = self
            .state
            .application_settings
            .as_ref()
            .and_then(|snap| snap.network_scene_status.context.wifi_ssid.as_ref())
            .map_or(SceneMatcherKind::ServiceName, |_| {
                SceneMatcherKind::SsidExact
            });
        let name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "settings.automation.scenes.name_placeholder"))
        });
        let match_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(default_match)
                .placeholder(tr(lang, "settings.automation.scenes.match_placeholder"))
        });
        let groups: Vec<(String, Vec<String>)> = self
            .state
            .proxies
            .groups
            .iter()
            .filter(|g| g.kind.eq_ignore_ascii_case("selector") && g.name != "GLOBAL")
            .map(|g| (g.name.clone(), g.members.clone()))
            .collect();
        let draft = cx.new(|_| SceneDialogDraft {
            name_input,
            match_input,
            matcher_kind: default_kind,
            mode: Some(RunMode::Rule),
            system_proxy: None,
            select_group: None,
            select_node: None,
            groups,
        });
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, window, cx| {
            let groups_scroll = window
                .use_keyed_state("scene-dialog-groups-scroll-handle", cx, |_, _| {
                    ScrollHandle::new()
                })
                .read(cx)
                .clone();
            let nodes_scroll = window
                .use_keyed_state("scene-dialog-nodes-scroll-handle", cx, |_, _| {
                    ScrollHandle::new()
                })
                .read(cx)
                .clone();
            let popover_bg = ink(c::POPOVER, cx);
            let state = draft.read(cx);
            let name_input = state.name_input.clone();
            let match_input = state.match_input.clone();
            let kind = state.matcher_kind;
            let mode = state.mode;
            let sys_proxy = state.system_proxy;
            let sel_group = state.select_group.clone();
            let sel_node = state.select_node.clone();
            let groups = state.groups.clone();
            let built = state.build_rule(cx);
            let draft_kind = draft.clone();
            let draft_mode = draft.clone();
            let draft_proxy = draft.clone();
            let draft_group = draft.clone();
            let draft_node = draft.clone();
            let view = view.clone();

            let active_members: Vec<String> = sel_group
                .as_ref()
                .and_then(|name| groups.iter().find(|(g, _)| g == name))
                .map(|(_, members)| members.clone())
                .unwrap_or_default();

            dialog
                .w(px(520.))
                .title(tr(lang, "settings.automation.scenes.dialog_title"))
                .child(
                    v_flex()
                        .px_n(space::_4)
                        .py_n(space::_2)
                        .gap_n(space::_12)
                        .child(
                            v_flex()
                                .gap_n(space::_6)
                                .child(
                                    div()
                                        .type_style(ts::LABEL)
                                        .fg(cx)
                                        .child(tr(lang, "settings.automation.scenes.name")),
                                )
                                .child(CellInput::new(&name_input).size(ControlSize::Small)),
                        )
                        .child(
                            v_flex()
                                .gap_n(space::_6)
                                .child(
                                    div()
                                        .type_style(ts::LABEL)
                                        .fg(cx)
                                        .child(tr(lang, "settings.automation.scenes.matcher")),
                                )
                                .child(
                                    h_flex().gap_n(space::_6).flex_wrap().children(
                                        [
                                            (
                                                SceneMatcherKind::SsidExact,
                                                "settings.automation.match_ssid_exact",
                                            ),
                                            (
                                                SceneMatcherKind::SsidPrefix,
                                                "settings.automation.match_ssid_prefix",
                                            ),
                                            (
                                                SceneMatcherKind::ServiceName,
                                                "settings.automation.match_service",
                                            ),
                                        ]
                                        .map(|(item_kind, key)| {
                                            let draft_ref = draft_kind.clone();
                                            Button::new(SharedString::from(format!(
                                                "scene-kind-{key}"
                                            )))
                                            .variant(if kind == item_kind {
                                                ButtonVariant::Primary
                                            } else {
                                                ButtonVariant::Secondary
                                            })
                                            .size(ControlSize::Small)
                                            .label(tr(lang, key))
                                            .on_click(move |_, _, cx| {
                                                draft_ref.update(cx, |s, cx| {
                                                    s.matcher_kind = item_kind;
                                                    cx.notify();
                                                });
                                            })
                                        }),
                                    ),
                                )
                                .child(CellInput::new(&match_input).size(ControlSize::Small)),
                        )
                        .child(
                            v_flex()
                                .gap_n(space::_6)
                                .child(
                                    div()
                                        .type_style(ts::LABEL)
                                        .fg(cx)
                                        .child(tr(lang, "settings.automation.scenes.mode_action")),
                                )
                                .child(
                                    h_flex().gap_n(space::_6).flex_wrap().children(
                                        [
                                            (None, "settings.automation.unchanged"),
                                            (Some(RunMode::Rule), "home.mode.rule"),
                                            (Some(RunMode::Global), "home.mode.global"),
                                            (Some(RunMode::Direct), "home.mode.direct"),
                                        ]
                                        .map(|(item_mode, key)| {
                                            let draft_ref = draft_mode.clone();
                                            Button::new(SharedString::from(format!(
                                                "scene-mode-{key}"
                                            )))
                                            .variant(if mode == item_mode {
                                                ButtonVariant::Primary
                                            } else {
                                                ButtonVariant::Secondary
                                            })
                                            .size(ControlSize::Small)
                                            .label(tr(lang, key))
                                            .on_click(move |_, _, cx| {
                                                draft_ref.update(cx, |s, cx| {
                                                    s.mode = item_mode;
                                                    cx.notify();
                                                });
                                            })
                                        }),
                                    ),
                                ),
                        )
                        .child(
                            v_flex()
                                .gap_n(space::_6)
                                .child(
                                    div()
                                        .type_style(ts::LABEL)
                                        .fg(cx)
                                        .child(tr(lang, "settings.automation.scenes.proxy_action")),
                                )
                                .child(
                                    h_flex().gap_n(space::_6).flex_wrap().children(
                                        [
                                            (None, "settings.automation.unchanged"),
                                            (Some(true), "settings.automation.proxy_on"),
                                            (Some(false), "settings.automation.proxy_off"),
                                        ]
                                        .map(|(item_proxy, key)| {
                                            let draft_ref = draft_proxy.clone();
                                            Button::new(SharedString::from(format!(
                                                "scene-proxy-{key}"
                                            )))
                                            .variant(if sys_proxy == item_proxy {
                                                ButtonVariant::Primary
                                            } else {
                                                ButtonVariant::Secondary
                                            })
                                            .size(ControlSize::Small)
                                            .label(tr(lang, key))
                                            .on_click(move |_, _, cx| {
                                                draft_ref.update(cx, |s, cx| {
                                                    s.system_proxy = item_proxy;
                                                    cx.notify();
                                                });
                                            })
                                        }),
                                    ),
                                ),
                        )
                        .when(!groups.is_empty(), |col| {
                            col.child(
                                v_flex()
                                    .gap_n(space::_6)
                                    .child(
                                        div().type_style(ts::LABEL).fg(cx).child(tr(
                                            lang,
                                            "settings.automation.scenes.node_action",
                                        )),
                                    )
                                    .child(ScrollEdgeOverlay::new(
                                        div()
                                            .relative()
                                            .w_full()
                                            .max_h(px(110.))
                                            .min_h_0()
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .id("scene-dialog-groups-scroll")
                                                    .w_full()
                                                    .max_h(px(110.))
                                                    .overflow_y_scroll()
                                                    .track_scroll(&groups_scroll)
                                                    .child(
                                                        h_flex()
                                                            .pl_n(space::_2)
                                                            .pr_n(space::_16)
                                                            .py_n(space::_2)
                                                            .gap_n(space::_6)
                                                            .flex_wrap()
                                                            .child({
                                                                let draft_ref = draft_group.clone();
                                                                Button::new("scene-group-none")
                                                                    .variant(if sel_group.is_none() {
                                                                        ButtonVariant::Primary
                                                                    } else {
                                                                        ButtonVariant::Secondary
                                                                    })
                                                                    .size(ControlSize::Small)
                                                                    .label(tr(
                                                                        lang,
                                                                        "settings.automation.unchanged",
                                                                    ))
                                                                    .on_click(move |_, _, cx| {
                                                                        draft_ref.update(cx, |s, cx| {
                                                                            s.select_group = None;
                                                                            s.select_node = None;
                                                                            cx.notify();
                                                                        });
                                                                    })
                                                            })
                                                            .children(groups.iter().map(|(g, members)| {
                                                                let draft_ref = draft_group.clone();
                                                                let g_name = g.clone();
                                                                let first_member = members.first().cloned();
                                                                Button::new(SharedString::from(format!(
                                                                    "scene-group-{g}"
                                                                )))
                                                                .variant(
                                                                    if sel_group.as_deref()
                                                                        == Some(g.as_str())
                                                                    {
                                                                        ButtonVariant::Primary
                                                                    } else {
                                                                        ButtonVariant::Secondary
                                                                    },
                                                                )
                                                                .size(ControlSize::Small)
                                                                .label(g.clone())
                                                                .on_click(move |_, _, cx| {
                                                                    draft_ref.update(cx, |s, cx| {
                                                                        s.select_group =
                                                                            Some(g_name.clone());
                                                                        s.select_node =
                                                                            first_member.clone();
                                                                        cx.notify();
                                                                    });
                                                                })
                                                            })),
                                                    ),
                                            )
                                            .vertical_scrollbar(&groups_scroll),
                                        groups_scroll,
                                        ScrollEdgeMode::ListRims(popover_bg),
                                    ))
                                    .when(!active_members.is_empty(), |box_el| {
                                        box_el.child(ScrollEdgeOverlay::new(
                                            div()
                                                .relative()
                                                .w_full()
                                                .max_h(px(140.))
                                                .min_h_0()
                                                .overflow_hidden()
                                                .child(
                                                    div()
                                                        .id("scene-dialog-nodes-scroll")
                                                        .w_full()
                                                        .max_h(px(140.))
                                                        .overflow_y_scroll()
                                                        .track_scroll(&nodes_scroll)
                                                        .child(
                                                            h_flex()
                                                                .pl_n(space::_2)
                                                                .pr_n(space::_16)
                                                                .py_n(space::_2)
                                                                .gap_n(space::_6)
                                                                .flex_wrap()
                                                                .children(active_members.into_iter().map(
                                                                    |node| {
                                                                        let draft_ref = draft_node.clone();
                                                                        let n = node.clone();
                                                                        Button::new(SharedString::from(
                                                                            format!("scene-node-{node}"),
                                                                        ))
                                                                        .variant(
                                                                            if sel_node.as_deref()
                                                                                == Some(n.as_str())
                                                                            {
                                                                                ButtonVariant::Primary
                                                                            } else {
                                                                                ButtonVariant::Secondary
                                                                            },
                                                                        )
                                                                        .size(ControlSize::Small)
                                                                        .label(node)
                                                                        .on_click(move |_, _, cx| {
                                                                            draft_ref.update(
                                                                                cx,
                                                                                |s, cx| {
                                                                                    s.select_node =
                                                                                        Some(n.clone());
                                                                                    cx.notify();
                                                                                },
                                                                            );
                                                                        })
                                                                    },
                                                                )),
                                                        ),
                                                )
                                                .vertical_scrollbar(&nodes_scroll),
                                            nodes_scroll,
                                            ScrollEdgeMode::ListRims(popover_bg),
                                        ))
                                    }),
                            )
                        }),
                )
                .footer({
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_n(space::_8)
                        .child(
                            Button::new("scene-dialog-cancel")
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .label(tr(lang, "common.cancel"))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(cell_button_box(
                            "scene-dialog-save",
                            Button::new("scene-dialog-save")
                                .variant(ButtonVariant::Primary)
                                .size(ControlSize::Small)
                                .label(tr(lang, "common.save"))
                                .disabled(built.is_none())
                                .on_click(move |_, window, cx| {
                                    if let Some(rule) = built.clone() {
                                        view.update(cx, |view, cx| {
                                            if let Some(snap) = &view.state.application_settings {
                                                let mut next = snap.settings.network_scenes.clone();
                                                next.push(rule);
                                                view.dispatch(
                                                    UiAction::UpdateNetworkScenes(next),
                                                    cx,
                                                );
                                            }
                                        });
                                        window.close_dialog(cx);
                                    }
                                }),
                        ))
                })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{
        failover_target_group_label, failover_target_group_tooltip, toggle_failover_target_group,
    };
    use crate::i18n::{Lang, tr};

    #[test]
    fn failover_target_group_helpers_support_multi_select_and_clear() {
        assert_eq!(
            failover_target_group_label(Lang::ZhCn, &[]),
            tr(Lang::ZhCn, "settings.automation.failover.auto_group")
        );
        assert_eq!(
            failover_target_group_label(Lang::En, &["Proxy".into()]),
            "Proxy"
        );
        assert_eq!(
            failover_target_group_label(Lang::En, &["Proxy".into(), "AI".into(), "Stream".into()]),
            "Proxy +2"
        );
        assert_eq!(
            failover_target_group_tooltip(Lang::En, &["Proxy".into(), "AI".into()]),
            "Proxy, AI"
        );

        let added = toggle_failover_target_group(&["Proxy".into(), "AI".into()], "Stream");
        assert_eq!(added, vec!["Proxy", "AI", "Stream"]);

        let removed = toggle_failover_target_group(&added, "AI");
        assert_eq!(removed, vec!["Proxy", "Stream"]);

        let cleared = toggle_failover_target_group(&["Proxy".into()], "Proxy");
        assert!(cleared.is_empty());
    }

    #[test]
    fn partition_failover_history_separates_active_events_from_reverted_entries() {
        use super::partition_failover_history;
        use crate::optimization::FailoverEvent;

        let events = vec![
            FailoverEvent {
                id: "ev-active".into(),
                timestamp: 200,
                group: "PROXY".into(),
                previous: "HK-01".into(),
                selected: "SG-01".into(),
                reason: "consecutive_failures:2".into(),
                profile_id: Some("p1".into()),
                reverted: false,
            },
            FailoverEvent {
                id: "ev-reverted".into(),
                timestamp: 100,
                group: "AI".into(),
                previous: "US-01".into(),
                selected: "US-02".into(),
                reason: "consecutive_failures:2".into(),
                profile_id: Some("p1".into()),
                reverted: true,
            },
        ];

        let (active, reverted) = partition_failover_history(&events);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].id, "ev-active");
        assert_eq!(reverted, 1);

        let (only_active, only_reverted) = partition_failover_history(&events[1..]);
        assert!(only_active.is_empty());
        assert_eq!(only_reverted, 1);
    }
}
