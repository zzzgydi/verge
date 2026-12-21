use crate::{
    appearance::metrics,
    domain::{
        ApplicationSettings, NetworkSceneAction, NetworkSceneMatch, NetworkSceneRule,
        NetworkSceneStatus, RunMode,
    },
    i18n::{self, Lang, tr},
    optimization::Command as OptCommand,
    ui::UiAction,
    view::MainView,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _, StyledExt as _,
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    scroll::ScrollableElement as _,
    switch::Switch,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::components::{SettingsSection, field, v_form};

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

pub(super) fn render(
    view: &MainView,
    settings: &ApplicationSettings,
    scene_status: &NetworkSceneStatus,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> AnyElement {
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

    let failover_section = SettingsSection::new()
        .id("settings-automation-failover")
        .title(tr(lang, "settings.automation.failover.title"))
        .child(
            v_form()
                .child(
                    field()
                        .label(tr(lang, "settings.automation.failover.enable"))
                        .description(tr(lang, "settings.automation.failover.enable_desc"))
                        .child({
                            let mut next = policy.clone();
                            next.enabled = !policy.enabled;
                            div()
                                .debug_selector(|| "smart-failover-toggle".into())
                                .child(
                                    Switch::new("smart-failover-toggle")
                                        .checked(policy.enabled)
                                        .disabled(busy)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.dispatch(
                                                UiAction::Optimization(
                                                    OptCommand::ConfigureFailover {
                                                        policy: next.clone(),
                                                    },
                                                ),
                                                cx,
                                            );
                                        })),
                                )
                        }),
                )
                .when(policy.enabled && !opt.active_probes, |form| {
                    form.child(
                        field()
                            .label(tr(lang, "settings.automation.failover.probes_needed"))
                            .description(format!(
                                "{} {}",
                                tr(lang, "settings.automation.failover.probes_needed_desc"),
                                tr(lang, "health.probe_consent")
                            ))
                            .child(
                                Button::new("smart-failover-enable-probes")
                                    .label(tr(lang, "settings.automation.failover.enable_probes"))
                                    .small()
                                    .h(px(metrics::COMPACT_CONTROL))
                                    .outline()
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dispatch(
                                            UiAction::Optimization(OptCommand::SetActiveProbes {
                                                enabled: true,
                                            }),
                                            cx,
                                        );
                                    })),
                            ),
                    )
                })
                .child(
                    field()
                        .label(tr(lang, "settings.automation.failover.threshold"))
                        .description(tr(lang, "settings.automation.failover.threshold_desc"))
                        .child(h_flex().gap_2().children([2u8, 3u8, 5u8].map(|threshold| {
                            let mut next = policy.clone();
                            next.failure_threshold = threshold;
                            Button::new(format!("failover-threshold-{threshold}"))
                                .label(format!("{threshold}x"))
                                .small()
                                .h(px(metrics::COMPACT_CONTROL))
                                .outline()
                                .disabled(busy)
                                .selected(policy.failure_threshold == threshold)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.dispatch(
                                        UiAction::Optimization(OptCommand::ConfigureFailover {
                                            policy: next.clone(),
                                        }),
                                        cx,
                                    );
                                }))
                        }))),
                )
                .child(
                    field()
                        .label(tr(lang, "settings.automation.failover.cooldown"))
                        .description(tr(lang, "settings.automation.failover.cooldown_desc"))
                        .child(h_flex().gap_2().flex_wrap().children(
                            [(60u64, "1m"), (300, "5m"), (600, "10m"), (900, "15m")].map(
                                |(secs, label)| {
                                    let mut next = policy.clone();
                                    next.cooldown_secs = secs;
                                    Button::new(format!("failover-cooldown-{secs}"))
                                        .label(label)
                                        .small()
                                        .h(px(metrics::COMPACT_CONTROL))
                                        .outline()
                                        .disabled(busy)
                                        .selected(policy.cooldown_secs == secs)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.dispatch(
                                                UiAction::Optimization(
                                                    OptCommand::ConfigureFailover {
                                                        policy: next.clone(),
                                                    },
                                                ),
                                                cx,
                                            );
                                        }))
                                },
                            ),
                        )),
                )
                .child(
                    field()
                        .label(tr(lang, "settings.automation.failover.groups"))
                        .description(tr(lang, "settings.automation.failover.groups_desc"))
                        .child(
                            div()
                                .id("failover-groups-scroll")
                                .max_h(px(120.))
                                .overflow_y_scrollbar()
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .flex_wrap()
                                        .justify_end()
                                        .child({
                                            let mut next = policy.clone();
                                            next.target_groups.clear();
                                            Button::new("failover-group-auto")
                                                .label(tr(
                                                    lang,
                                                    "settings.automation.failover.auto_group",
                                                ))
                                                .small()
                                                .h(px(metrics::COMPACT_CONTROL))
                                                .outline()
                                                .disabled(busy)
                                                .selected(policy.target_groups.is_empty())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.dispatch(
                                                        UiAction::Optimization(
                                                            OptCommand::ConfigureFailover {
                                                                policy: next.clone(),
                                                            },
                                                        ),
                                                        cx,
                                                    );
                                                }))
                                        })
                                        .children(selector_groups.into_iter().map(|group_name| {
                                            let selected = policy
                                                .target_groups
                                                .iter()
                                                .any(|g| g == &group_name);
                                            let mut next = policy.clone();
                                            if selected {
                                                next.target_groups.retain(|g| g != &group_name);
                                            } else {
                                                next.target_groups.push(group_name.clone());
                                            }
                                            Button::new(SharedString::from(format!(
                                                "failover-group-{group_name}"
                                            )))
                                            .label(group_name)
                                            .small()
                                            .h(px(metrics::COMPACT_CONTROL))
                                            .outline()
                                            .disabled(busy)
                                            .selected(selected)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.dispatch(
                                                    UiAction::Optimization(
                                                        OptCommand::ConfigureFailover {
                                                            policy: next.clone(),
                                                        },
                                                    ),
                                                    cx,
                                                );
                                            }))
                                        })),
                                ),
                        ),
                )
                .when_some(opt.error.as_ref(), |form, err_code| {
                    form.child(
                        div()
                            .py_2()
                            .text_xs()
                            .text_color(cx.theme().danger)
                            .whitespace_normal()
                            .child(crate::pages::home::optimization::message(lang, err_code)),
                    )
                })
                .when(!opt.failover_history.is_empty(), |form| {
                    form.children(opt.failover_history.iter().take(5).map(|event| {
                        let event_id = event.id.clone();
                        let label =
                            format!("{}: {} → {}", event.group, event.previous, event.selected);
                        field()
                            .label(label)
                            .description(event.reason.clone())
                            .child(
                                Button::new(SharedString::from(format!(
                                    "failover-revert-{}",
                                    event.id
                                )))
                                .label(tr(
                                    lang,
                                    if event.reverted {
                                        "settings.automation.failover.reverted"
                                    } else {
                                        "settings.automation.failover.revert"
                                    },
                                ))
                                .small()
                                .h(px(metrics::COMPACT_CONTROL))
                                .outline()
                                .disabled(busy || event.reverted)
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.dispatch(
                                            UiAction::Optimization(OptCommand::RevertFailover {
                                                event_id: event_id.clone(),
                                            }),
                                            cx,
                                        );
                                    },
                                )),
                            )
                    }))
                }),
        );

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

    let scenes_section =
        SettingsSection::new()
            .id("settings-automation-scenes")
            .title(tr(lang, "settings.automation.scenes.title"))
            .child(
                v_form()
                    .child(
                        field()
                            .label(tr(lang, "settings.automation.scenes.current"))
                            .description(matched_desc)
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_color(cx.theme().foreground)
                                            .child(context_label),
                                    )
                                    .child(
                                        Button::new("settings-add-scene")
                                            .debug_selector(|| "settings-add-scene".into())
                                            .icon(IconName::Plus)
                                            .label(tr(lang, "settings.automation.scenes.add"))
                                            .small()
                                            .h(px(metrics::COMPACT_CONTROL))
                                            .outline()
                                            .disabled(scenes_busy)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_add_scene_dialog(window, cx);
                                            })),
                                    ),
                            ),
                    )
                    .when_some(scene_status.last_error.as_ref(), |form, err_text| {
                        form.child(
                            div()
                                .py_2()
                                .text_xs()
                                .text_color(cx.theme().danger)
                                .whitespace_normal()
                                .child(err_text.clone()),
                        )
                    })
                    .when(settings.network_scenes.is_empty(), |form| {
                        form.child(
                            div()
                                .py_3()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "settings.automation.scenes.empty")),
                        )
                    })
                    .children(
                        settings
                            .network_scenes
                            .iter()
                            .enumerate()
                            .map(|(ix, rule)| {
                                let mut toggled = settings.network_scenes.clone();
                                toggled[ix].enabled = !rule.enabled;
                                let mut removed = settings.network_scenes.clone();
                                removed.remove(ix);
                                let desc = format!(
                                    "{} · {}",
                                    matcher_summary(lang, &rule.matcher),
                                    action_summary(lang, &rule.action)
                                );
                                field().label(rule.name.clone()).description(desc).child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            Switch::new(SharedString::from(format!(
                                                "scene-toggle-{}",
                                                rule.id
                                            )))
                                            .checked(rule.enabled)
                                            .disabled(scenes_busy)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.dispatch(
                                                    UiAction::UpdateNetworkScenes(toggled.clone()),
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "scene-delete-{}",
                                                rule.id
                                            )))
                                            .icon(IconName::Close)
                                            .xsmall()
                                            .ghost()
                                            .disabled(scenes_busy)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.dispatch(
                                                    UiAction::UpdateNetworkScenes(removed.clone()),
                                                    cx,
                                                );
                                            })),
                                        ),
                                )
                            }),
                    ),
            );

    v_flex()
        .gap_4()
        .child(failover_section)
        .child(scenes_section)
        .into_any_element()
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
        let view = cx.entity().clone();
        window.open_dialog(cx, move |dialog, _, cx| {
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
                        .gap_3()
                        .child(
                            v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .child(tr(lang, "settings.automation.scenes.name")),
                                )
                                .child(Input::new(&name_input).small()),
                        )
                        .child(
                            v_flex()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .child(tr(lang, "settings.automation.scenes.matcher")),
                                )
                                .child(
                                    h_flex().gap_1p5().flex_wrap().children(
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
                                        .map(
                                            |(item_kind, key)| {
                                                let draft_ref = draft_kind.clone();
                                                Button::new(format!("scene-kind-{key}"))
                                                    .label(tr(lang, key))
                                                    .xsmall()
                                                    .outline()
                                                    .selected(kind == item_kind)
                                                    .on_click(move |_, _, cx| {
                                                        draft_ref.update(cx, |s, cx| {
                                                            s.matcher_kind = item_kind;
                                                            cx.notify();
                                                        });
                                                    })
                                            },
                                        ),
                                    ),
                                )
                                .child(Input::new(&match_input).small()),
                        )
                        .child(
                            v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .child(tr(lang, "settings.automation.scenes.mode_action")),
                                )
                                .child(
                                    h_flex().gap_1p5().flex_wrap().children(
                                        [
                                            (None, "settings.automation.unchanged"),
                                            (Some(RunMode::Rule), "home.mode.rule"),
                                            (Some(RunMode::Global), "home.mode.global"),
                                            (Some(RunMode::Direct), "home.mode.direct"),
                                        ]
                                        .map(
                                            |(item_mode, key)| {
                                                let draft_ref = draft_mode.clone();
                                                Button::new(format!("scene-mode-{key}"))
                                                    .label(tr(lang, key))
                                                    .xsmall()
                                                    .outline()
                                                    .selected(mode == item_mode)
                                                    .on_click(move |_, _, cx| {
                                                        draft_ref.update(cx, |s, cx| {
                                                            s.mode = item_mode;
                                                            cx.notify();
                                                        });
                                                    })
                                            },
                                        ),
                                    ),
                                ),
                        )
                        .child(
                            v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .child(tr(lang, "settings.automation.scenes.proxy_action")),
                                )
                                .child(
                                    h_flex().gap_1p5().flex_wrap().children(
                                        [
                                            (None, "settings.automation.unchanged"),
                                            (Some(true), "settings.automation.proxy_on"),
                                            (Some(false), "settings.automation.proxy_off"),
                                        ]
                                        .map(
                                            |(item_proxy, key)| {
                                                let draft_ref = draft_proxy.clone();
                                                Button::new(format!("scene-proxy-{key}"))
                                                    .label(tr(lang, key))
                                                    .xsmall()
                                                    .outline()
                                                    .selected(sys_proxy == item_proxy)
                                                    .on_click(move |_, _, cx| {
                                                        draft_ref.update(cx, |s, cx| {
                                                            s.system_proxy = item_proxy;
                                                            cx.notify();
                                                        });
                                                    })
                                            },
                                        ),
                                    ),
                                ),
                        )
                        .when(!groups.is_empty(), |col| {
                            col.child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div().text_xs().font_medium().child(tr(
                                            lang,
                                            "settings.automation.scenes.node_action",
                                        )),
                                    )
                                    .child(
                                        div()
                                            .id("scene-dialog-groups-scroll")
                                            .max_h(px(110.))
                                            .overflow_y_scrollbar()
                                            .child(
                                                h_flex()
                                                    .gap_1p5()
                                                    .flex_wrap()
                                                    .child({
                                                        let draft_ref = draft_group.clone();
                                                        Button::new("scene-group-none")
                                                            .label(tr(
                                                                lang,
                                                                "settings.automation.unchanged",
                                                            ))
                                                            .xsmall()
                                                            .outline()
                                                            .selected(sel_group.is_none())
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
                                                        .label(g.clone())
                                                        .xsmall()
                                                        .outline()
                                                        .selected(
                                                            sel_group.as_deref()
                                                                == Some(g.as_str()),
                                                        )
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
                                    .when(!active_members.is_empty(), |box_el| {
                                        box_el.child(
                                            div()
                                                .id("scene-dialog-nodes-scroll")
                                                .max_h(px(140.))
                                                .overflow_y_scrollbar()
                                                .child(h_flex().gap_1p5().flex_wrap().children(
                                                    active_members.into_iter().map(|node| {
                                                        let draft_ref = draft_node.clone();
                                                        let n = node.clone();
                                                        Button::new(SharedString::from(format!(
                                                            "scene-node-{node}"
                                                        )))
                                                        .label(node)
                                                        .xsmall()
                                                        .outline()
                                                        .selected(
                                                            sel_node.as_deref() == Some(n.as_str()),
                                                        )
                                                        .on_click(move |_, _, cx| {
                                                            draft_ref.update(cx, |s, cx| {
                                                                s.select_node = Some(n.clone());
                                                                cx.notify();
                                                            });
                                                        })
                                                    }),
                                                )),
                                        )
                                    }),
                            )
                        }),
                )
                .footer({
                    let built = built.clone();
                    let view = view.clone();
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("scene-dialog-cancel")
                                .label(tr(lang, "common.cancel"))
                                .small()
                                .outline()
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("scene-dialog-save")
                                .debug_selector(|| "scene-dialog-save".into())
                                .label(tr(lang, "common.save"))
                                .small()
                                .primary()
                                .disabled(built.is_none())
                                .on_click(move |_, window, cx| {
                                    if let Some(rule) = built.clone() {
                                        view.update(cx, |view, cx| {
                                            if let Some(snap) = &view.state.application_settings {
                                                let mut next = snap.settings.network_scenes.clone();
                                                next.push(rule.clone());
                                                view.dispatch(
                                                    UiAction::UpdateNetworkScenes(next),
                                                    cx,
                                                );
                                            }
                                        });
                                        window.close_dialog(cx);
                                    }
                                }),
                        )
                })
        });
    }
}
