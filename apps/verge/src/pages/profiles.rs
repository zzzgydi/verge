mod actions;
mod details;
pub(crate) mod scripts;
mod sheets;
#[cfg(test)]
mod tests;
use super::components::{PageHeader, hero_panel, panel, status_pill, tag_pill};
use crate::appearance;
use crate::{
    domain::{Profile, ProfileSource, UpdatePolicy},
    format,
    i18n::{Lang, tr},
    ui::UiAction,
    view::MainView,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

#[derive(Default)]
pub(crate) struct ImportDialogState {
    pub pending: Option<u64>,
    pub error: Option<String>,
}

fn policy_summary(lang: Lang, profile: &Profile) -> String {
    let policy = match profile.update_policy {
        UpdatePolicy::Manual => tr(lang, "profiles.policy.manual").to_owned(),
        UpdatePolicy::Interval { seconds } => format::interval(lang, seconds),
    };
    let mut summary = format!(
        "{policy} · {} {}",
        tr(lang, "profiles.updated_at"),
        format::updated_at(lang, profile.updated_at)
    );
    if profile.consecutive_failures > 0 {
        summary.push_str(&format!(
            " · {} {}",
            tr(lang, "profiles.policy.failures"),
            profile.consecutive_failures
        ));
    }
    if let Some(error) = &profile.last_error {
        summary.push_str(&format!(" · {error}"));
    }
    summary
}

pub fn render(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let refreshing = view.is_pending(&["profiles"]);
    let mut list = v_flex().gap_2();
    if view.state.profiles.is_empty() {
        list = list.child(if refreshing {
            super::skeleton_rows(2).into_any_element()
        } else {
            super::EmptyState::new(
                IconName::File,
                tr(lang, "profiles.empty.title"),
                tr(lang, "profiles.empty.desc"),
            )
            .action(
                Button::new("empty-import")
                    .label(tr(lang, "profiles.import"))
                    .small()
                    .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                    .primary()
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_import_dialog(window, cx)),
                    ),
            )
            .into_any_element()
        });
    }
    for (profile_index, profile) in view.state.profiles.iter().enumerate() {
        let id = profile.id.clone();
        let selected = view.state.selected_profile.as_ref() == Some(&id);
        let remote = matches!(profile.source, ProfileSource::Remote { .. });
        let source = tr(
            lang,
            if remote {
                "profiles.source.remote"
            } else {
                "profiles.source.local"
            },
        );
        let actions = h_flex()
            .gap_2()
            .flex_wrap()
            .child(
                Button::new(format!("load-profile-{}", id.as_str()))
                    .label(tr(lang, "profiles.view_yaml"))
                    .small()
                    .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                    .ghost()
                    .loading(view.is_pending(&["profile_yaml"]))
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |this, _, window, cx| this.open_yaml_sheet(id.clone(), window, cx)
                    })),
            )
            .when(remote, |row| {
                row.child(
                    Button::new(format!("update-profile-{}", id.as_str()))
                        .label(tr(lang, "common.update_now"))
                        .small()
                        .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                        .ghost()
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |this, _, _, cx| {
                                this.dispatch(UiAction::UpdateRemoteProfile(id.clone()), cx)
                            }
                        })),
                )
            })
            .child(
                Button::new(format!("select-profile-{}", id.as_str()))
                    .label(tr(
                        lang,
                        if selected {
                            "profiles.selected"
                        } else {
                            "profiles.select"
                        },
                    ))
                    .small()
                    .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                    .outline()
                    .disabled(selected)
                    .loading(view.is_pending(&["profile_write"]))
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |this, _, _, cx| this.dispatch(UiAction::SelectProfile(id.clone()), cx)
                    })),
            )
            .child(
                Button::new(format!("profile-more-{}", id.as_str()))
                    .debug_selector(|| "profile-more".into())
                    .icon(IconName::Ellipsis)
                    .small()
                    .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                    .ghost()
                    .accessibility_label(tr(lang, "common.more"))
                    .tooltip(tr(lang, "common.more"))
                    .dropdown_menu({
                        let entity = cx.entity().downgrade();
                        let id = id.clone();
                        let name = profile.name.clone();
                        let profile = profile.clone();
                        let can_up = profile_index > 0;
                        let can_down = profile_index + 1 < view.state.profiles.len();
                        move |menu, _, _| {
                            let merged_entity = entity.clone();
                            let merged_id = id.clone();
                            let policy_entity = entity.clone();
                            let policy_id = id.clone();
                            let policy_name = name.clone();
                            let delete_entity = entity.clone();
                            let delete_id = id.clone();
                            let delete_name = name.clone();
                            let up_entity = entity.clone();
                            let up_id = id.clone();
                            let down_entity = entity.clone();
                            let down_id = id.clone();
                            let details_entity = entity.clone();
                            let details_profile = profile.clone();
                            let script_entity = entity.clone();
                            let script_id = id.clone();
                            menu.item(
                                PopupMenuItem::new(tr(lang, "profiles.edit_details")).on_click(
                                    move |_, window, cx| {
                                        let _ = details_entity.update(cx, |this, cx| {
                                            this.open_profile_details(
                                                details_profile.clone(),
                                                window,
                                                cx,
                                            )
                                        });
                                    },
                                ),
                            )
                            .item(PopupMenuItem::new(tr(lang, "profiles.script")).on_click(
                                move |_, window, cx| {
                                    let _ = script_entity.update(cx, |this, cx| {
                                        this.open_script_sheet(Some(script_id.clone()), window, cx)
                                    });
                                },
                            ))
                            .separator()
                            .when(can_up, |menu| {
                                menu.item(
                                    PopupMenuItem::new(tr(lang, "profiles.move_up")).on_click(
                                        move |_, _, cx| {
                                            let _ = up_entity.update(cx, |view, cx| {
                                                view.dispatch(
                                                    UiAction::MoveProfile {
                                                        id: up_id.clone(),
                                                        up: true,
                                                    },
                                                    cx,
                                                )
                                            });
                                        },
                                    ),
                                )
                            })
                            .when(can_down, |menu| {
                                menu.item(
                                    PopupMenuItem::new(tr(lang, "profiles.move_down")).on_click(
                                        move |_, _, cx| {
                                            let _ = down_entity.update(cx, |view, cx| {
                                                view.dispatch(
                                                    UiAction::MoveProfile {
                                                        id: down_id.clone(),
                                                        up: false,
                                                    },
                                                    cx,
                                                )
                                            });
                                        },
                                    ),
                                )
                            })
                            .item(PopupMenuItem::new(tr(lang, "profiles.merged")).on_click(
                                move |_, window, cx| {
                                    let _ = merged_entity.update(cx, |this, cx| {
                                        this.open_merged_sheet(merged_id.clone(), window, cx)
                                    });
                                },
                            ))
                            .when(remote, |menu| {
                                menu.item(
                                    PopupMenuItem::new(tr(lang, "profiles.set_interval")).on_click(
                                        move |_, window, cx| {
                                            let _ = policy_entity.update(cx, |this, cx| {
                                                this.open_interval_dialog(
                                                    policy_id.clone(),
                                                    policy_name.clone(),
                                                    window,
                                                    cx,
                                                )
                                            });
                                        },
                                    ),
                                )
                            })
                            .separator()
                            .item(
                                PopupMenuItem::new(tr(lang, "profiles.delete_menu")).on_click(
                                    move |_, window, cx| {
                                        let _ = delete_entity.update(cx, |this, cx| {
                                            this.confirm_delete_profile(
                                                delete_id.clone(),
                                                delete_name.clone(),
                                                window,
                                                cx,
                                            )
                                        });
                                    },
                                ),
                            )
                        }
                    }),
            );
        let dark = cx.theme().is_dark();
        let card = if selected { hero_panel(cx) } else { panel(cx) };
        list = list.child(
            card.id(SharedString::from(format!("profile-{}", id.as_str())))
                .p_0()
                .gap_0()
                .overflow_hidden()
                .when(selected, |card| {
                    card.border_color(cx.theme().list_active_border)
                })
                .child(
                    h_flex()
                        .px_4()
                        .py_3()
                        .gap_3()
                        .child(
                            div()
                                .size(px(36.))
                                .flex_shrink_0()
                                .rounded(px(8.))
                                .border_1()
                                .when(selected, |el| {
                                    el.bg(appearance::emblem_surface(cx))
                                        .border_color(
                                            cx.theme().list_active_border.opacity(if dark {
                                                0.5
                                            } else {
                                                0.7
                                            }),
                                        )
                                        .text_color(cx.theme().primary)
                                })
                                .when(!selected, |el| {
                                    el.bg(cx.theme().muted)
                                        .border_color(cx.theme().border.opacity(0.8))
                                        .text_color(cx.theme().muted_foreground)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    Icon::new(if remote {
                                        IconName::Globe
                                    } else {
                                        IconName::File
                                    })
                                    .size_4(),
                                ),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    div()
                                        .text_base()
                                        .font_semibold()
                                        .truncate()
                                        .child(profile.name.clone()),
                                )
                                .child(h_flex().gap_2().child(tag_pill(source, selected, cx))),
                        )
                        .when(selected, |row| {
                            row.child(status_pill(
                                cx.theme().success,
                                tr(lang, "profiles.current"),
                                cx,
                            ))
                        }),
                )
                .child(
                    h_flex()
                        .px_4()
                        .py_2()
                        .gap_3()
                        .flex_wrap()
                        .bg(appearance::well_background(cx))
                        .border_t_1()
                        .border_color(cx.theme().border.opacity(0.8))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(160.))
                                .text_xs()
                                .font_features(appearance::tabular_nums())
                                .text_color(cx.theme().muted_foreground)
                                .child(policy_summary(lang, profile)),
                        )
                        .child(actions),
                ),
        );
    }
    v_flex()
        .flex_1()
        .min_h_0()
        .gap_4()
        .child(
            PageHeader::new(tr(lang, "profiles.title")).child(
                h_flex()
                    .gap_2()
                    .child(crate::kubai_icons::attach_kubai_button_icon(
                        Button::new("refresh-profiles")
                            .accessibility_label(tr(lang, "common.refresh"))
                            .tooltip(tr(lang, "common.refresh"))
                            .small()
                            .w(px(crate::appearance::metrics::COMPACT_CONTROL))
                            .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dispatch(UiAction::RefreshProfiles, cx)
                            })),
                        view.kubai_icons.clone(),
                        crate::kubai_icons::KubaiIconSlot::Toolbar(
                            crate::kubai_icons::ToolbarIconSlot::ProfilesRefresh,
                        ),
                        crate::kubai_icons::KubaiLineIcon::RotateCw,
                        px(14.),
                        None,
                        false,
                        refreshing,
                    ))
                    .child(
                        Button::new("open-global-script")
                            .debug_selector(|| "open-global-script".into())
                            .label(tr(lang, "profiles.global_script"))
                            .small()
                            .outline()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_script_sheet(None, window, cx)
                            })),
                    )
                    .child(
                        Button::new("open-merge-sheet")
                            .label(tr(lang, "profiles.merge_config"))
                            .small()
                            .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                            .outline()
                            .loading(view.is_pending(&["merge_config"]))
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.open_merge_sheet(window, cx)
                                }),
                            ),
                    )
                    .child(
                        Button::new("open-runtime-sheet")
                            .debug_selector(|| "open-runtime-sheet".into())
                            .label(tr(lang, "profiles.runtime_config"))
                            .small()
                            .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                            .outline()
                            .loading(view.is_pending(&["runtime_config_yaml"]))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_runtime_sheet(window, cx)
                            })),
                    )
                    .child(crate::kubai_icons::attach_kubai_button_icon(
                        Button::new("open-import-dialog")
                            .small()
                            .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_import_dialog(window, cx)
                            })),
                        view.kubai_icons.clone(),
                        crate::kubai_icons::KubaiIconSlot::Toolbar(
                            crate::kubai_icons::ToolbarIconSlot::ProfilesImport,
                        ),
                        crate::kubai_icons::KubaiLineIcon::Plus,
                        px(14.),
                        Some(tr(lang, "profiles.import").into()),
                        false,
                        false,
                    )),
            ),
        )
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .id("profiles-body")
                .child(list),
        )
        .into_any_element()
}
