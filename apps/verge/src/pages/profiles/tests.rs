use std::{cell::RefCell, rc::Rc, sync::mpsc};

use gpui_kit::component::{
    Root, WindowExt as _,
    dialog::{Cancel, Confirm},
};
use gpui_kit::{AppContext as _, TestAppContext, VisualTestContext};

use crate::{
    domain::{
        AppCommand, AppCommandOutput, AppCommandResult, AppError, ErrorCode, Profile, ProfileId,
        ProfileSource, UpdatePolicy,
    },
    ui::{UiRequest, UiRequestEnvelope, UiResponse, UiResponseEnvelope},
    view::MainView,
};

fn setup(
    cx: &mut TestAppContext,
) -> (
    gpui_kit::Entity<MainView>,
    mpsc::Receiver<UiRequestEnvelope>,
    &mut VisualTestContext,
) {
    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    (view, rx, cx)
}

fn response(
    request: &UiRequestEnvelope,
    result: Result<AppCommandOutput, AppError>,
) -> UiResponseEnvelope {
    let UiRequest::Profile(command) = &request.request else {
        panic!("expected Profile request")
    };
    UiResponseEnvelope::for_request(
        request,
        UiResponse::Profile {
            request: command.clone(),
            result: result.map(|output| AppCommandResult {
                output,
                summary: String::new(),
            }),
        },
    )
}

fn deliver(
    view: &mut MainView,
    response: UiResponseEnvelope,
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::Context<MainView>,
) {
    view.finish_profile_import(&response, window, cx);
    view.profile_sheet_response(&response, window, cx);
    view.state.apply_response_envelope(response);
    cx.notify();
}

#[gpui_kit::test]
fn profile_import_waits_for_own_result_and_preserves_failed_drafts(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));
    for remote in [false, true] {
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.profile_id
                    .update(cx, |s, cx| s.set_value("test-import", window, cx));
                v.profile_name
                    .update(cx, |s, cx| s.set_value("Test Import", window, cx));
                v.profile_url.update(cx, |s, cx| {
                    s.set_value("https://example.org/test.yaml", window, cx)
                });
                v.open_import_dialog(window, cx);
            })
        });
        cx.run_until_parked();
        if !remote {
            let local = cx.debug_bounds("import-source-local").unwrap();
            cx.simulate_click(local.center(), Default::default());
            cx.run_until_parked();
        }
        let button = "import-submit";
        let bounds = cx.update(|window, _| {
            gpui_kit::base::test_support::snapshots(window)
                .into_iter()
                .find(|s| s.visible() && s.path().contains(&gpui_kit::ElementId::from(button)))
                .unwrap()
                .bounds()
        });
        cx.simulate_click(bounds.center(), Default::default());
        cx.run_until_parked();
        let feedback = cx.debug_bounds("profile-import-feedback").unwrap();
        let button_bounds = cx.update(|window, _| {
            gpui_kit::base::test_support::snapshots(window)
                .into_iter()
                .find(|s| s.visible() && s.path().contains(&gpui_kit::ElementId::from(button)))
                .unwrap()
                .bounds()
        });
        assert!(feedback.top() >= gpui_kit::px(0.));
        assert!(feedback.size.height > gpui_kit::px(0.));
        assert!(feedback.bottom() <= gpui_kit::px(640.));
        assert!(
            feedback.bottom() <= button_bounds.top(),
            "pending feedback stays above the fixed buttons"
        );
        let request = rx.try_recv().unwrap();
        assert!(matches!(
            (&request.request, remote),
            (
                UiRequest::Profile(AppCommand::ImportRemoteProfile { .. }),
                true
            ) | (UiRequest::Profile(AppCommand::ImportProfile { .. }), false)
        ));
        let list = rx.try_recv().unwrap();
        assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                assert_eq!(v.profile_import.read(cx).pending, Some(request.request_id));
                v.import_profile(remote, cx);
                assert!(rx.try_recv().is_err(), "busy submit must not send again");
                deliver(
                    v,
                    response(
                        &list,
                        Ok(AppCommandOutput::Profiles {
                            profiles: Vec::new(),
                            selected: None,
                        }),
                    ),
                    window,
                    cx,
                );
                assert_eq!(v.profile_import.read(cx).pending, Some(request.request_id));
                deliver(
                    v,
                    response(
                        &request,
                        Err(AppError::new(ErrorCode::ValidationFailed, "invalid YAML")),
                    ),
                    window,
                    cx,
                );
                assert!(v.profile_import.read(cx).pending.is_none());
                assert_eq!(
                    v.profile_import.read(cx).error.as_deref(),
                    Some("invalid YAML")
                );
                assert_eq!(v.profile_id.read(cx).value().as_str(), "test-import");
            })
        });
        cx.run_until_parked();
        assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
        let feedback = cx.debug_bounds("profile-import-feedback").unwrap();
        let button_bounds = cx.update(|window, _| {
            gpui_kit::base::test_support::snapshots(window)
                .into_iter()
                .find(|s| s.visible() && s.path().contains(&gpui_kit::ElementId::from(button)))
                .unwrap()
                .bounds()
        });
        assert!(feedback.top() >= gpui_kit::px(0.));
        assert!(feedback.size.height > gpui_kit::px(0.));
        assert!(feedback.bottom() <= gpui_kit::px(640.));
        assert!(
            feedback.bottom() <= button_bounds.top(),
            "errors stay visible without scrolling the form"
        );
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.import_profile(remote, cx);
                let retry = rx.try_recv().unwrap();
                let _list = rx.try_recv().unwrap();
                deliver(
                    v,
                    response(
                        &retry,
                        Ok(AppCommandOutput::Profiles {
                            profiles: Vec::new(),
                            selected: None,
                        }),
                    ),
                    window,
                    cx,
                );
                assert!(v.profile_id.read(cx).value().is_empty());
            })
        });
        cx.run_until_parked();
        assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
    }
}

#[gpui_kit::test]
fn profile_import_closed_or_disconnected_reply_cannot_clear_new_draft(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    for exit in ["escape", "close", "disconnect"] {
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.profile_id
                    .update(cx, |s, cx| s.set_value("old", window, cx));
                v.profile_name
                    .update(cx, |s, cx| s.set_value("Old", window, cx));
                v.open_import_dialog(window, cx);
                v.import_profile(false, cx);
            })
        });
        cx.run_until_parked();
        let old = rx.try_recv().unwrap();
        let _list = rx.try_recv().unwrap();
        if exit == "disconnect" {
            cx.update(|window, cx| {
                view.update(cx, |v, cx| {
                    v.daemon_disconnected(window, cx);
                    assert!(v.profile_import.read(cx).pending.is_none());
                    assert!(v.profile_import.read(cx).error.is_some());
                    assert_eq!(v.profile_id.read(cx).value().as_str(), "old");
                })
            });
        } else {
            if exit == "close" {
                let bounds = cx.update(|window, _| {
                    gpui_kit::base::test_support::snapshots(window)
                        .into_iter()
                        .find(|s| {
                            s.visible() && s.path().contains(&gpui_kit::ElementId::from("cancel"))
                        })
                        .unwrap()
                        .bounds()
                });
                cx.simulate_click(bounds.center(), Default::default());
            } else {
                cx.simulate_keystrokes("escape");
            }
            cx.run_until_parked();
            assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
            cx.update(|window, cx| view.update(cx, |v, cx| v.open_import_dialog(window, cx)));
        }
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.profile_id
                    .update(cx, |s, cx| s.set_value("new-draft", window, cx));
                deliver(
                    v,
                    response(
                        &old,
                        Ok(AppCommandOutput::Profiles {
                            profiles: Vec::new(),
                            selected: None,
                        }),
                    ),
                    window,
                    cx,
                );
                assert_eq!(v.profile_id.read(cx).value().as_str(), "new-draft");
            })
        });
        cx.run_until_parked();
        assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn profile_import_dispatch_failure_stays_in_dialog(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    drop(rx);
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.profile_id
                .update(cx, |s, cx| s.set_value("unsent", window, cx));
            v.profile_name
                .update(cx, |s, cx| s.set_value("Unsent", window, cx));
            v.open_import_dialog(window, cx);
            v.import_profile(false, cx);
            assert!(v.profile_import.read(cx).pending.is_none());
            assert!(v.profile_import.read(cx).error.is_some());
            assert_eq!(v.profile_id.read(cx).value().as_str(), "unsent");
        })
    });
    cx.run_until_parked();
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
}

#[gpui_kit::test]
fn reopened_editors_wait_for_their_own_response(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state.merge_yaml = Some("rules: []".into());
            view.open_merge_sheet(window, cx);
            let old = rx.try_recv().unwrap();
            window.close_sheet(cx);
            view.open_merge_sheet(window, cx);
            let current = rx.try_recv().unwrap();
            deliver(
                view,
                response(
                    &old,
                    Ok(AppCommandOutput::MergeConfigYaml {
                        yaml: "old".into(),
                        enabled: None,
                    }),
                ),
                window,
                cx,
            );
            assert!(view.sheet_state.read(cx).pending_merge);
            assert_ne!(view.merge_editor.read(cx).value().as_str(), "old");
            deliver(
                view,
                response(
                    &current,
                    Ok(AppCommandOutput::MergeConfigYaml {
                        yaml: "fresh".into(),
                        enabled: None,
                    }),
                ),
                window,
                cx,
            );
            assert_eq!(view.merge_editor.read(cx).value().as_str(), "fresh");
            // A duplicate response must not overwrite edits made after loading.
            view.merge_editor
                .update(cx, |editor, cx| editor.set_value("draft", window, cx));
            deliver(
                view,
                response(
                    &current,
                    Ok(AppCommandOutput::MergeConfigYaml {
                        yaml: "fresh".into(),
                        enabled: None,
                    }),
                ),
                window,
                cx,
            );
            assert_eq!(view.merge_editor.read(cx).value().as_str(), "draft");
        })
    });
}

#[gpui_kit::test]
fn old_yaml_failure_cannot_cancel_new_editor(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let a = ProfileId::parse("a").unwrap();
            let b = ProfileId::parse("b").unwrap();
            view.open_yaml_sheet(a, window, cx);
            let old = rx.try_recv().unwrap();
            window.close_sheet(cx);
            view.open_yaml_sheet(b.clone(), window, cx);
            let current = rx.try_recv().unwrap();
            deliver(
                view,
                response(
                    &old,
                    Err(AppError::new(ErrorCode::StorageFailed, "old failure")),
                ),
                window,
                cx,
            );
            assert_eq!(view.sheet_state.read(cx).pending_yaml, Some(b.clone()));
            deliver(
                view,
                response(
                    &current,
                    Ok(AppCommandOutput::ProfileYaml {
                        id: b,
                        yaml: "mode: rule".into(),
                    }),
                ),
                window,
                cx,
            );
            assert_eq!(view.yaml_editor.read(cx).value().as_str(), "mode: rule");
            assert!(view.sheet_state.read(cx).pending_yaml.is_none());
        })
    });
}

#[gpui_kit::test]
fn failed_merge_preview_cannot_open_an_unrelated_dialog(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let id = ProfileId::parse("demo").unwrap();
            view.sheet_state.update(cx, |state, _| {
                state.request_id = Some(42);
                state.pending_merged = Some(id.clone());
                state.merge_preview_dialog = true;
            });
            view.profile_sheet_response(
                &UiResponseEnvelope {
                    request_id: Some(42),
                    operation_id: Some(42),
                    response: UiResponse::Profile {
                        request: AppCommand::PreviewMergeConfig {
                            id: id.clone(),
                            yaml: "bad".into(),
                        },
                        result: Err(AppError::new(ErrorCode::ValidationFailed, "bad merge")),
                    },
                },
                window,
                cx,
            );
            assert!(!view.sheet_state.read(cx).merge_preview_dialog);
            view.open_merged_sheet(id.clone(), window, cx);
            let request = rx.try_recv().unwrap();
            deliver(
                view,
                response(
                    &request,
                    Ok(AppCommandOutput::MergedProfileYaml {
                        id,
                        yaml: "mode: rule".into(),
                    }),
                ),
                window,
                cx,
            );
            assert!(!window.has_active_dialog(cx));
        })
    });
}

#[gpui_kit::test]
fn closed_merge_editor_ignores_pending_preview(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    let id = ProfileId::parse("demo").unwrap();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state.selected_profile = Some(id.clone());
            view.state
                .daemon_capabilities
                .push(crate::ipc::protocol::MERGE_PREVIEW.into());
            view.open_merge_sheet(window, cx);
            let request = rx.try_recv().unwrap();
            deliver(
                view,
                response(
                    &request,
                    Ok(AppCommandOutput::MergeConfigYaml {
                        yaml: "rules: []".into(),
                        enabled: None,
                    }),
                ),
                window,
                cx,
            );
        })
    });
    cx.run_until_parked();
    let preview = cx.debug_bounds("preview-merge").unwrap();
    cx.simulate_click(preview.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let request = rx.try_recv().unwrap();
    cx.update(|window, cx| window.dispatch_action(Box::new(Cancel), cx));
    cx.run_until_parked();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            assert!(!window.has_active_sheet(cx));
            deliver(
                view,
                response(
                    &request,
                    Ok(AppCommandOutput::MergedProfileYaml {
                        id,
                        yaml: "mode: rule".into(),
                    }),
                ),
                window,
                cx,
            );
            assert!(!window.has_active_dialog(cx));
            assert!(!view.sheet_state.read(cx).merge_preview_dialog);
        })
    });
}

#[gpui_kit::test]
fn merged_result_rejects_keyboard_edits(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let id = ProfileId::parse("demo").unwrap();
            view.open_merged_sheet(id.clone(), window, cx);
            let request = rx.try_recv().unwrap();
            deliver(
                view,
                response(
                    &request,
                    Ok(AppCommandOutput::MergedProfileYaml {
                        id,
                        yaml: "mode: rule\n".into(),
                    }),
                ),
                window,
                cx,
            );
            view.merged_editor
                .update(cx, |editor, cx| editor.focus(window, cx));
        })
    });
    cx.run_until_parked();
    cx.simulate_input("CHANGED");
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).merged_editor.read(cx).value().as_str(),
            "mode: rule\n"
        )
    });
}

#[gpui_kit::test]
fn interval_dialog_saves_target_policy_without_changing_import_draft(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    let id = ProfileId::parse("daily").unwrap();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state.profiles = vec![
                Profile::new(
                    id.clone(),
                    "Daily",
                    ProfileSource::Remote {
                        url: "https://example.invalid/profile".into(),
                    },
                    UpdatePolicy::Interval { seconds: 86400 },
                    0,
                    None,
                )
                .unwrap(),
            ];
            view.profile_interval
                .update(cx, |input, cx| input.set_value("7200", window, cx));
            view.open_interval_dialog(id.clone(), "Daily".into(), window, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.dispatch_action(Box::new(Confirm { secondary: false }), cx));
    cx.run_until_parked();
    assert!(
        matches!(rx.try_recv().unwrap().request, UiRequest::Profile(AppCommand::SetProfileUpdatePolicy { id: actual, update_policy: UpdatePolicy::Interval { seconds: 86400 } }) if actual == id)
    );
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).profile_interval.read(cx).value().as_str(),
            "7200"
        )
    });
    // Manual updates must not silently turn into an interval on an unchanged save.
    while rx.try_recv().is_ok() {}
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state.profiles[0].update_policy = UpdatePolicy::Manual;
            view.open_interval_dialog(id, "Daily".into(), window, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.dispatch_action(Box::new(Confirm { secondary: false }), cx));
    cx.run_until_parked();
    assert!(rx.try_recv().is_err());
    cx.update(|window, cx| assert!(window.has_active_dialog(cx)));
}

#[gpui_kit::test]
fn failed_yaml_save_keeps_sheet_and_draft_for_retry(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let id = ProfileId::parse("demo").unwrap();
            view.open_yaml_sheet(id.clone(), window, cx);
            let request = rx.try_recv().unwrap();
            deliver(
                view,
                response(
                    &request,
                    Ok(AppCommandOutput::ProfileYaml {
                        id,
                        yaml: "mode: rule".into(),
                    }),
                ),
                window,
                cx,
            );
            view.yaml_editor.update(cx, |editor, cx| {
                editor.set_value("mode: [invalid", window, cx)
            });
        })
    });
    cx.run_until_parked();
    let save = cx.debug_bounds("save-yaml").unwrap();
    cx.simulate_click(save.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    cx.update(|window, cx| window.dispatch_action(Box::new(Confirm { secondary: false }), cx));
    cx.run_until_parked();
    let request = rx.try_recv().unwrap();
    assert!(
        matches!(&request.request, UiRequest::Profile(AppCommand::UpdateProfileYaml { yaml, .. }) if yaml == "mode: [invalid")
    );
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            deliver(
                view,
                response(
                    &request,
                    Err(AppError::new(ErrorCode::ValidationFailed, "invalid YAML")),
                ),
                window,
                cx,
            );
            assert!(window.has_active_sheet(cx));
            assert_eq!(view.yaml_editor.read(cx).value().as_str(), "mode: [invalid");
        })
    });
}

#[gpui_kit::test]
fn script_entries_dispatch_and_stale_load_cannot_replace_new_draft(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, rx, cx) = setup(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state
                .daemon_capabilities
                .push(crate::script::CAPABILITY.into());
            view.state.page = crate::ui::Page::Profiles;
            view.state.profiles = vec![
                Profile::new(
                    ProfileId::parse("demo").unwrap(),
                    "Demo",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
            ];
            cx.notify();
            view.open_script_sheet(None, window, cx);
            let old = rx.try_recv().unwrap();
            window.close_sheet(cx);
            view.open_script_sheet(Some(ProfileId::parse("demo").unwrap()), window, cx);
            let current = rx.try_recv().unwrap();
            view.script_response(
                &response(
                    &old,
                    Ok(AppCommandOutput::ProfileScript(
                        crate::script::ProfileScript {
                            draft: "old".into(),
                            active: None,
                            ..Default::default()
                        },
                    )),
                ),
                window,
                cx,
            );
            view.submit_script("save", window, cx);
            assert!(rx.try_recv().is_err());
            view.script_response(
                &response(
                    &current,
                    Ok(AppCommandOutput::ProfileScript(
                        crate::script::ProfileScript {
                            draft: "fresh draft".into(),
                            active: None,
                            ..Default::default()
                        },
                    )),
                ),
                window,
                cx,
            );
        })
    });
    cx.run_until_parked();
    let save = cx.debug_bounds("save-script-draft").unwrap();
    cx.simulate_click(save.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let request = rx.try_recv().unwrap();
    assert!(
        matches!(&request.request, UiRequest::Profile(AppCommand::SaveScriptDraft{source,..}) if source=="fresh draft")
    );
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.script_response(
                &response(
                    &request,
                    Err(AppError::new(ErrorCode::StorageFailed, "disk full")),
                ),
                window,
                cx,
            );
            view.submit_script("save", window, cx);
        })
    });
    assert!(
        matches!(rx.try_recv().unwrap().request,UiRequest::Profile(AppCommand::SaveScriptDraft{source,..}) if source=="fresh draft")
    );
    cx.update(|window, cx| window.close_sheet(cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("open-global-script").is_none());
    assert!(cx.debug_bounds("profiles-nav-global-script").is_some());
    let script_cell = cx.debug_bounds("profile-action-script").unwrap();
    cx.simulate_click(script_cell.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(rx.try_iter().any(|r| matches!(
        r.request,
        UiRequest::Profile(AppCommand::GetProfileScript { id: Some(_) })
    )));
    assert!(!cx.update(|window, cx| window.has_active_sheet(cx)));
    assert!(cx.debug_bounds("profiles-inline-script").is_some());
}

#[gpui_kit::test]
fn profile_details_load_existing_fields_and_keep_failed_form(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state
                .daemon_capabilities
                .push(crate::script::CAPABILITY.into());
            let profile = Profile::new(
                ProfileId::parse("demo").unwrap(),
                "Saved name",
                ProfileSource::Remote {
                    url: "https://example.invalid/sub".into(),
                },
                UpdatePolicy::Manual,
                0,
                Some("Verge-Test".into()),
            )
            .unwrap();
            view.state.profiles = vec![profile.clone()];
            view.open_profile_details(profile, window, cx);
        })
    });
    cx.run_until_parked();
    for _ in 0..25 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    }
    let save = cx.debug_bounds("profile-details-save").unwrap();
    cx.simulate_click(save.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let request = rx.try_recv().unwrap();
    assert!(
        matches!(&request.request,UiRequest::Profile(AppCommand::UpdateProfileDetails{name,source:ProfileSource::Remote{url},update_policy:UpdatePolicy::Manual,user_agent:Some(ua),..}) if name=="Saved name" && url=="https://example.invalid/sub" && ua=="Verge-Test")
    );
    while rx.try_recv().is_ok() {}
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.details_response(
                &response(
                    &request,
                    Err(AppError::new(ErrorCode::StorageFailed, "disk full")),
                ),
                window,
                cx,
            );
        })
    });
    cx.update(|window, cx| assert!(window.has_active_dialog(cx)));
    cx.update(|window, cx| window.dispatch_action(Box::new(Confirm { secondary: false }), cx));
    cx.run_until_parked();
    let retry = rx.try_recv().unwrap();
    assert_eq!(request.request, retry.request);
}

#[gpui_kit::test]
fn profile_details_lock_edits_while_saving_and_unlock_after_failure(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state
                .daemon_capabilities
                .push(crate::script::CAPABILITY.into());
            let profile = Profile::new(
                ProfileId::parse("demo").unwrap(),
                "Saved name",
                ProfileSource::Local,
                UpdatePolicy::Manual,
                0,
                None,
            )
            .unwrap();
            view.state.profiles = vec![profile.clone()];
            view.open_profile_details(profile, window, cx);
        });
    });
    cx.run_until_parked();
    for _ in 0..25 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    }
    let click = |selector, cx: &mut VisualTestContext| {
        let center = cx.debug_bounds(selector).unwrap().center();
        cx.simulate_click(center, gpui_kit::Modifiers::default());
        cx.run_until_parked();
    };
    click("profile-details-save", cx);
    let request = rx.try_recv().unwrap();
    while rx.try_recv().is_ok() {}
    click("profile-details-name", cx);
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_input("Must not replace saved name");
    cx.run_until_parked();
    click("profile-details-save", cx);
    cx.update(|window, cx| window.dispatch_action(Box::new(Confirm { secondary: false }), cx));
    cx.run_until_parked();
    assert!(rx.try_recv().is_err());
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.details_response(
                &response(
                    &request,
                    Err(AppError::new(ErrorCode::StorageFailed, "retry")),
                ),
                window,
                cx,
            )
        });
    });
    cx.run_until_parked();
    click("profile-details-save", cx);
    let retry = rx.try_recv().unwrap();
    assert_eq!(
        retry.request, request.request,
        "pending input must not change the saved fields"
    );
    while rx.try_recv().is_ok() {}
    cx.update(|window, cx| {
        view.update(cx, |view, cx| view.daemon_disconnected(window, cx));
    });
    cx.run_until_parked();
    click("profile-details-name", cx);
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_input("Revised name");
    cx.run_until_parked();
    cx.update(|_, cx| view.update(cx, |view, _| view.state.connection_notice = None));
    click("profile-details-save", cx);
    let revised = rx.try_recv().unwrap();
    assert!(
        matches!(&revised.request, UiRequest::Profile(AppCommand::UpdateProfileDetails {name, ..}) if name=="Revised name")
    );
    while rx.try_recv().is_ok() {}
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.details_response(&response(&retry, Ok(AppCommandOutput::None)), window, cx)
        });
        assert!(
            window.has_active_dialog(cx),
            "a pre-disconnect response must not close the current form"
        );
    });
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.details_response(&response(&revised, Ok(AppCommandOutput::None)), window, cx)
        });
    });
    cx.update(|window, cx| assert!(!window.has_active_dialog(cx)));
}

#[test]
fn profile_editors_ship_yaml_and_javascript_grammars() {
    let registry = gpui_kit::component::highlighter::LanguageRegistry::singleton();
    for language in ["yaml", "javascript"] {
        assert!(
            registry
                .language(language)
                .is_some_and(|grammar| grammar.has_grammar())
        );
    }
}

#[gpui_kit::test]
fn profiles_topbar_deduplicates_global_entries_and_adapts_narrow_window(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, _rx, cx) = setup(cx);
    let main_id = ProfileId::parse("main").unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1200.), gpui_kit::px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.page = crate::ui::Page::Profiles;
            view.state.selected_profile = Some(main_id.clone());
            view.state.profiles = vec![
                Profile::new(
                    main_id.clone(),
                    "Main Subscription",
                    ProfileSource::Remote {
                        url: "https://example.invalid/sub.yaml".into(),
                    },
                    UpdatePolicy::Interval { seconds: 3600 },
                    0,
                    None,
                )
                .unwrap(),
            ];
            cx.notify();
        });
    });
    cx.run_until_parked();

    assert!(cx.debug_bounds("profiles-topbar").is_some());
    let refresh_bounds = cx.debug_bounds("refresh-profiles").unwrap();
    let import_bounds = cx.debug_bounds("open-import-dialog").unwrap();
    assert!(
        refresh_bounds.right() < import_bounds.left(),
        "refresh icon button must sit to the left of Import Profile: refresh={refresh_bounds:?}, import={import_bounds:?}"
    );
    assert!(
        (refresh_bounds.size.height - import_bounds.size.height).abs() <= gpui_kit::px(1.),
        "topbar refresh and import controls must share identical height"
    );
    assert!(cx.debug_bounds("open-global-script").is_none());
    assert!(cx.debug_bounds("open-merge-sheet").is_none());
    assert!(cx.debug_bounds("open-runtime-sheet").is_none());
    assert!(cx.debug_bounds("profiles-master-pane").is_some());
    assert!(cx.debug_bounds("profiles-global-section").is_some());
    assert!(cx.debug_bounds("profiles-overview").is_some());
    assert!(cx.debug_bounds("profiles-action-band").is_some());
    let topbar_bounds = cx.debug_bounds("profiles-topbar").unwrap();
    let footer_bounds = cx
        .debug_bounds("profiles-active-chain")
        .expect("bottom active-chain pipeline strip must be rendered");
    let first_pill_bounds = cx.debug_bounds("chain-node-profile").unwrap();
    assert!(
        (first_pill_bounds.left()
            - (footer_bounds.left() + gpui_kit::px(crate::appearance::metrics::PAGE_INSET)))
        .abs()
            <= gpui_kit::px(1.)
            && (first_pill_bounds.left()
                - (topbar_bounds.left() + gpui_kit::px(crate::appearance::metrics::PAGE_INSET)))
            .abs()
                <= gpui_kit::px(1.),
        "first pipeline pill must align directly to 20px PAGE_INSET left spine with no prefix label: pill={first_pill_bounds:?}, footer={footer_bounds:?}, topbar={topbar_bounds:?}"
    );

    // Narrow window (< 760px content width) folds the left rail into a compact horizontal strip.
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));
    cx.run_until_parked();
    let strip = cx.debug_bounds("profiles-master-pane").unwrap();
    let detail = cx.debug_bounds("profiles-detail-pane").unwrap();
    assert!(strip.bottom() <= detail.top() + gpui_kit::px(1.));
    assert!(cx.debug_bounds("profiles-nav-merge").is_some());
    assert!(cx.debug_bounds("profiles-nav-global-script").is_some());
    assert!(cx.debug_bounds("profiles-nav-runtime").is_some());
    assert!(detail.right() <= gpui_kit::px(960.));
}

#[test]
fn subscription_remaining_time_handles_expiry_and_partial_days() {
    use crate::i18n::Lang;
    let now = 1_700_000_000;
    for (seconds, expected) in [
        (0, "Expired"),
        (3600, "Less than a day left"),
        (86400, "1 day left"),
        (172800, "2 days left"),
    ] {
        assert_eq!(
            super::subscription_time_left(Lang::En, now + seconds, now),
            expected
        );
    }
    assert_eq!(
        super::subscription_time_left(Lang::ZhCn, now - 1, now),
        "已过期"
    );
}

#[gpui_kit::test]
fn subscription_usage_is_visible_in_list_and_narrow_overview_only_when_reported(
    cx: &mut TestAppContext,
) {
    let (view, _rx, cx) = setup(cx);
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1200.), gpui_kit::px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let id = ProfileId::parse("quota").unwrap();
            v.state.page = crate::ui::Page::Profiles;
            v.state.selected_profile = Some(id.clone());
            let mut profile = Profile::new(
                id,
                "Quota",
                ProfileSource::Remote {
                    url: "https://example.invalid/feed".into(),
                },
                UpdatePolicy::Manual,
                100,
                None,
            )
            .unwrap();
            profile.subscription = crate::domain::SubscriptionUsage {
                used_bytes: Some(300),
                total_bytes: Some(200),
                expires_at: Some(100),
            };
            v.state.profiles = vec![profile];
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("profile-usage-quota").is_some());
    assert!(cx.debug_bounds("profile-usage-detail").is_some());
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(880.), gpui_kit::px(700.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("profile-usage-detail").is_some());
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.profiles[0].subscription = Default::default();
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("profile-usage-detail").is_none());
}

#[gpui_kit::test]
fn profiles_left_pane_and_drill_in_state_machine(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, rx, cx) = setup(cx);
    let main_id = ProfileId::parse("main").unwrap();
    let backup_id = ProfileId::parse("backup").unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1200.), gpui_kit::px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state
                .daemon_capabilities
                .push(crate::script::CAPABILITY.into());
            view.state.page = crate::ui::Page::Profiles;
            view.state.selected_profile = Some(main_id.clone());
            view.state.profiles = vec![
                Profile::new(
                    main_id.clone(),
                    "Main",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
                Profile::new(
                    backup_id.clone(),
                    "Backup",
                    ProfileSource::Remote {
                        url: "https://example.invalid/backup.yaml".into(),
                    },
                    UpdatePolicy::Interval { seconds: 7200 },
                    0,
                    None,
                )
                .unwrap(),
            ];
            cx.notify();
        });
    });
    cx.run_until_parked();

    let click = |selector: &'static str, cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds(selector).unwrap();
        cx.simulate_click(bounds.center(), gpui_kit::Modifiers::default());
        cx.run_until_parked();
    };

    // Switch to backup profile in left pane -> overview state.
    click("profile-row-backup", cx);
    cx.update(|_, cx| {
        let page = &view.read(cx).profiles_page;
        assert_eq!(
            page.target,
            Some(super::ProfileInspectTarget::Profile(backup_id.clone()))
        );
        assert_eq!(page.subview, super::ProfileDetailSubview::Overview);
    });

    // Drill into Raw YAML inline and return to overview.
    click("profile-action-yaml", cx);
    let yaml_req = rx.try_recv().unwrap();
    assert!(matches!(
        &yaml_req.request,
        UiRequest::Profile(AppCommand::GetProfileYaml { id }) if id == &backup_id
    ));
    assert!(!cx.update(|window, cx| window.has_active_sheet(cx)));
    assert!(cx.debug_bounds("profiles-inline-yaml").is_some());
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            deliver(
                view,
                response(
                    &yaml_req,
                    Ok(AppCommandOutput::ProfileYaml {
                        id: backup_id.clone(),
                        yaml: "mode: rule\n".into(),
                    }),
                ),
                window,
                cx,
            );
            assert_eq!(view.yaml_editor.read(cx).value().as_str(), "mode: rule\n");
        });
    });
    cx.run_until_parked();
    click("profiles-back-overview", cx);
    assert!(cx.debug_bounds("profiles-overview").is_some());

    // Drill into Profile Script inline, update cached enabled status, and return.
    click("profile-action-script", cx);
    let script_req = rx.try_recv().unwrap();
    assert!(matches!(
        &script_req.request,
        UiRequest::Profile(AppCommand::GetProfileScript { id: Some(id) }) if id == &backup_id
    ));
    assert!(!cx.update(|window, cx| window.has_active_sheet(cx)));
    assert!(cx.debug_bounds("profiles-inline-script").is_some());
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.script_response(
                &response(
                    &script_req,
                    Ok(AppCommandOutput::ProfileScript(
                        crate::script::ProfileScript {
                            draft: "function main(c) { return c; }".into(),
                            active: Some("function main(c) { return c; }".into()),
                            published: Some("function main(c) { return c; }".into()),
                            revision: "rev-backup".into(),
                            ..Default::default()
                        },
                    )),
                ),
                window,
                cx,
            );
            assert_eq!(
                view.profiles_page
                    .script_enabled
                    .get(&Some(backup_id.clone())),
                Some(&true)
            );
        });
    });
    cx.run_until_parked();
    click("profiles-back-overview", cx);
    assert!(cx.debug_bounds("profiles-overview").is_some());

    // Drill into Merged Preview inline and return.
    click("profile-action-merged", cx);
    let merged_req = rx.try_recv().unwrap();
    assert!(matches!(
        &merged_req.request,
        UiRequest::Profile(AppCommand::GetMergedProfileYaml { id }) if id == &backup_id
    ));
    assert!(!cx.update(|window, cx| window.has_active_sheet(cx)));
    assert!(cx.debug_bounds("profiles-inline-merged").is_some());
    click("profiles-back-overview", cx);
    assert!(cx.debug_bounds("profiles-overview").is_some());

    // Left pane bottom global entries open inline without dialogs/sheets.
    click("profiles-nav-merge", cx);
    assert!(matches!(
        rx.try_recv().unwrap().request,
        UiRequest::Profile(AppCommand::GetPipelineConfig { id: None })
    ));
    assert!(!cx.update(|window, cx| window.has_active_sheet(cx)));
    assert!(cx.debug_bounds("profiles-inline-merge").is_some());

    click("profiles-nav-global-script", cx);
    assert!(matches!(
        rx.try_recv().unwrap().request,
        UiRequest::Profile(AppCommand::GetProfileScript { id: None })
    ));
    assert!(!cx.update(|window, cx| window.has_active_sheet(cx)));
    assert!(cx.debug_bounds("profiles-inline-script").is_some());

    click("profiles-nav-runtime", cx);
    assert!(matches!(
        rx.try_recv().unwrap().request,
        UiRequest::Profile(AppCommand::GetRuntimeConfigYaml)
    ));
    assert!(!cx.update(|window, cx| window.has_active_sheet(cx)));
    assert!(cx.debug_bounds("profiles-inline-runtime").is_some());
}

#[gpui_kit::test]
fn profiles_active_chain_footer_jumps_between_stages_and_reflects_independent_merge_toggles(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, rx, cx) = setup(cx);
    let main_id = ProfileId::parse("main").unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1200.), gpui_kit::px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state
                .daemon_capabilities
                .push(crate::script::CAPABILITY.into());
            view.state.page = crate::ui::Page::Profiles;
            view.state.selected_profile = Some(main_id.clone());
            view.state.merge_config_enabled = Some(false);
            view.state
                .profile_merge_enabled
                .insert(main_id.clone(), false);
            view.state.profiles = vec![
                Profile::new(
                    main_id.clone(),
                    "Main",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
            ];
            cx.notify();
        });
    });
    cx.run_until_parked();

    // All 7 pipeline stages + core status badge render in exact compile order,
    // aligned cleanly to the 20px PAGE_INSET spine with no "当前生效链" prefix label.
    let topbar_bounds = cx.debug_bounds("profiles-topbar").unwrap();
    let footer_bounds = cx.debug_bounds("profiles-active-chain").unwrap();
    let profile_bounds = cx.debug_bounds("chain-node-profile").unwrap();
    let merge_bounds = cx.debug_bounds("chain-node-merge").unwrap();
    let pmerge_bounds = cx.debug_bounds("chain-node-profile-merge").unwrap();
    let gscript_bounds = cx.debug_bounds("chain-node-global-script").unwrap();
    let pscript_bounds = cx.debug_bounds("chain-node-profile-script").unwrap();
    let inject_bounds = cx.debug_bounds("chain-node-system-inject").unwrap();
    let runtime_bounds = cx.debug_bounds("chain-node-runtime").unwrap();
    let core_bounds = cx.debug_bounds("chain-core-status").unwrap();

    let inset = gpui_kit::px(crate::appearance::metrics::PAGE_INSET);
    assert!(
        (profile_bounds.left() - (footer_bounds.left() + inset)).abs() <= gpui_kit::px(1.)
            && (profile_bounds.left() - (topbar_bounds.left() + inset)).abs() <= gpui_kit::px(1.),
        "first pipeline pill must flush-align to 20px PAGE_INSET without any prefix label: profile={profile_bounds:?}, footer={footer_bounds:?}, topbar={topbar_bounds:?}"
    );
    assert!(
        (footer_bounds.right() - core_bounds.right() - inset).abs() <= gpui_kit::px(1.),
        "core status badge must flush-align to 20px PAGE_INSET right edge: core={core_bounds:?}, footer={footer_bounds:?}"
    );
    assert!(
        profile_bounds.right() < merge_bounds.left()
            && merge_bounds.right() < pmerge_bounds.left()
            && pmerge_bounds.right() < gscript_bounds.left()
            && gscript_bounds.right() < pscript_bounds.left()
            && pscript_bounds.right() < inject_bounds.left()
            && inject_bounds.right() < runtime_bounds.left()
            && runtime_bounds.right() <= core_bounds.left(),
        "Active Chain must match compile order: Profile -> Global Merge -> Profile Merge -> Global Script -> Profile Script -> System Inject -> Runtime -> Core"
    );

    // Independent Merge toggle dots reflect authoritative enabled states separately.
    assert!(cx.debug_bounds("chain-node-merge-active-dot").is_none());
    assert!(
        cx.debug_bounds("chain-node-profile-merge-active-dot")
            .is_none()
    );

    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.merge_config_enabled = Some(true);
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("chain-node-merge-active-dot").is_some());
    assert!(
        cx.debug_bounds("chain-node-profile-merge-active-dot")
            .is_none()
    );

    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.merge_config_enabled = Some(false);
            view.state
                .profile_merge_enabled
                .insert(main_id.clone(), true);
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("chain-node-merge-active-dot").is_none());
    assert!(
        cx.debug_bounds("chain-node-profile-merge-active-dot")
            .is_some()
    );

    let click = |selector: &'static str, cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds(selector).unwrap();
        cx.simulate_click(bounds.center(), gpui_kit::Modifiers::default());
        cx.run_until_parked();
    };

    click("chain-node-merge", cx);
    assert!(matches!(
        rx.try_recv().unwrap().request,
        UiRequest::Profile(AppCommand::GetPipelineConfig { id: None })
    ));
    assert!(cx.debug_bounds("profiles-inline-merge").is_some());

    click("chain-node-profile-merge", cx);
    assert!(matches!(
        rx.try_recv().unwrap().request,
        UiRequest::Profile(AppCommand::GetPipelineConfig { id: Some(ref id) }) if id == &main_id
    ));
    assert!(cx.debug_bounds("profiles-inline-profile-merge").is_some());

    click("chain-node-global-script", cx);
    assert!(matches!(
        rx.try_recv().unwrap().request,
        UiRequest::Profile(AppCommand::GetProfileScript { id: None })
    ));
    assert!(cx.debug_bounds("profiles-inline-script").is_some());

    click("chain-node-profile-script", cx);
    assert!(matches!(
        rx.try_recv().unwrap().request,
        UiRequest::Profile(AppCommand::GetProfileScript { id: Some(ref id) }) if id == &main_id
    ));
    assert!(cx.debug_bounds("profiles-inline-script").is_some());

    click("chain-node-system-inject", cx);
    assert!(cx.debug_bounds("profiles-inline-system-inject").is_some());

    click("chain-node-runtime", cx);
    assert!(matches!(
        rx.try_recv().unwrap().request,
        UiRequest::Profile(AppCommand::GetRuntimeConfigYaml)
    ));
    assert!(cx.debug_bounds("profiles-inline-runtime").is_some());

    click("chain-node-profile", cx);
    assert!(cx.debug_bounds("profiles-overview").is_some());
}

#[gpui_kit::test]
fn profiles_empty_state_keeps_global_layer_accessible(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, rx, cx) = setup(cx);
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1200.), gpui_kit::px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.page = crate::ui::Page::Profiles;
            view.state.profiles.clear();
            view.state.selected_profile = None;
            cx.notify();
        });
    });
    cx.run_until_parked();

    assert!(cx.debug_bounds("profiles-empty-state").is_some());
    assert!(cx.debug_bounds("empty-import").is_some());
    let merge = cx.debug_bounds("profiles-nav-merge").unwrap();
    cx.simulate_click(merge.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(matches!(
        rx.try_recv().unwrap().request,
        UiRequest::Profile(AppCommand::GetPipelineConfig { id: None })
    ));
    assert!(cx.debug_bounds("profiles-inline-merge").is_some());
}

#[gpui_kit::test]
fn inline_editors_keep_dirty_drafts_on_reclick_and_switch_until_saved_or_discarded(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, rx, cx) = setup(cx);
    let main_id = ProfileId::parse("main").unwrap();
    let backup_id = ProfileId::parse("backup").unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1200.), gpui_kit::px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state
                .daemon_capabilities
                .push(crate::script::CAPABILITY.into());
            view.state.page = crate::ui::Page::Profiles;
            view.state.selected_profile = Some(main_id.clone());
            view.state.profiles = vec![
                Profile::new(
                    main_id.clone(),
                    "Main",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
                Profile::new(
                    backup_id.clone(),
                    "Backup",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
            ];
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 1) Profile YAML: load -> edit -> re-click is no-op -> switch away & back restores draft -> discard clears draft.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| v.open_inline_yaml(main_id.clone(), window, cx))
    });
    let yaml_req = rx.try_recv().unwrap();
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            deliver(
                v,
                response(
                    &yaml_req,
                    Ok(AppCommandOutput::ProfileYaml {
                        id: main_id.clone(),
                        yaml: "port: 7890\n".into(),
                    }),
                ),
                window,
                cx,
            )
        })
    });
    cx.update(|window, cx| {
        let yaml_editor = view.read(cx).yaml_editor.clone();
        yaml_editor.update(cx, |ed, cx| ed.set_value("port: 9999\n", window, cx));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("profiles-discard-draft").is_some());

    // Re-clicking same inline YAML must be a no-op (no reload request, draft preserved).
    cx.update(|window, cx| {
        view.update(cx, |v, cx| v.open_inline_yaml(main_id.clone(), window, cx))
    });
    assert!(rx.try_recv().is_err());
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).yaml_editor.read(cx).value().as_str(),
            "port: 9999\n"
        );
    });

    // Switching to Backup profile and back restores local draft without reloading from server.
    cx.update(|_, cx| view.update(cx, |v, cx| v.select_profile_inspect(backup_id.clone(), cx)));
    cx.update(|window, cx| {
        view.update(cx, |v, cx| v.open_inline_yaml(main_id.clone(), window, cx))
    });
    assert!(rx.try_recv().is_err());
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).yaml_editor.read(cx).value().as_str(),
            "port: 9999\n"
        );
    });
    cx.run_until_parked();

    // Discarding draft clears it and triggers a fresh load from daemon.
    let discard_btn = cx.debug_bounds("profiles-discard-draft").unwrap();
    cx.simulate_click(discard_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let reload_req = rx.try_recv().unwrap();
    assert!(matches!(
        reload_req.request,
        UiRequest::Profile(AppCommand::GetProfileYaml { id }) if id == main_id
    ));

    // 2) Global Merge: load -> edit -> re-click no-op -> return to overview & reopen restores draft -> save clears draft.
    cx.update(|window, cx| view.update(cx, |v, cx| v.open_inline_merge(window, cx)));
    let merge_req = rx.try_recv().unwrap();
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            deliver(
                v,
                response(
                    &merge_req,
                    Ok(AppCommandOutput::MergeConfigYaml {
                        yaml: "rules: []\n".into(),
                        enabled: Some(false),
                    }),
                ),
                window,
                cx,
            )
        })
    });
    cx.update(|window, cx| {
        let merge_editor = view.read(cx).merge_editor.clone();
        merge_editor.update(cx, |ed, cx| {
            ed.set_value("rules:\n  - MATCH,DIRECT\n", window, cx)
        });
    });
    cx.update(|window, cx| view.update(cx, |v, cx| v.open_inline_merge(window, cx)));
    assert!(rx.try_recv().is_err());
    cx.update(|_, cx| view.update(cx, |v, cx| v.select_profile_inspect(main_id.clone(), cx)));
    cx.update(|window, cx| view.update(cx, |v, cx| v.open_inline_merge(window, cx)));
    assert!(rx.try_recv().is_err());
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).merge_editor.read(cx).value().as_str(),
            "rules:\n  - MATCH,DIRECT\n"
        );
    });
    // Saving clears draft so a subsequent leave+reopen loads from daemon again.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            deliver(
                v,
                UiResponseEnvelope {
                    request_id: Some(999),
                    operation_id: None,
                    response: UiResponse::Profile {
                        request: AppCommand::UpdateMergeConfig {
                            yaml: "rules:\n  - MATCH,DIRECT\n".into(),
                        },
                        result: Ok(AppCommandResult {
                            output: AppCommandOutput::None,
                            summary: String::new(),
                        }),
                    },
                },
                window,
                cx,
            )
        })
    });
    cx.update(|_, cx| view.update(cx, |v, cx| v.select_profile_inspect(main_id.clone(), cx)));
    cx.update(|window, cx| view.update(cx, |v, cx| v.open_inline_merge(window, cx)));
    assert!(matches!(
        rx.try_recv().unwrap().request,
        UiRequest::Profile(AppCommand::GetPipelineConfig { id: None })
    ));

    // 3) Global Script: load -> edit -> re-click no-op -> switch away & back restores draft -> save clears draft.
    cx.update(|window, cx| view.update(cx, |v, cx| v.open_inline_script(None, window, cx)));
    let script_req = rx.try_recv().unwrap();
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.script_response(
                &response(
                    &script_req,
                    Ok(AppCommandOutput::ProfileScript(
                        crate::script::ProfileScript {
                            draft: "function main(c){return c;}".into(),
                            active: None,
                            ..Default::default()
                        },
                    )),
                ),
                window,
                cx,
            );
        })
    });
    cx.update(|window, cx| {
        let editor = view.read(cx).script_editor.clone().unwrap();
        let source = editor.read(cx).source.clone();
        source.update(cx, |ed, cx| {
            ed.set_value("function main(c){c.port=1;return c;}", window, cx)
        });
    });
    // Re-clicking Global Script keeps exact entity & unsaved edits, dispatching nothing.
    cx.update(|window, cx| view.update(cx, |v, cx| v.open_inline_script(None, window, cx)));
    assert!(rx.try_recv().is_err());
    cx.update(|_, cx| {
        let editor = view.read(cx).script_editor.clone().unwrap();
        assert_eq!(
            editor.read(cx).source.read(cx).value().as_str(),
            "function main(c){c.port=1;return c;}"
        );
    });
    // Leaving via select_profile_inspect and returning restores local script draft without reload.
    cx.update(|_, cx| view.update(cx, |v, cx| v.select_profile_inspect(main_id.clone(), cx)));
    cx.update(|window, cx| view.update(cx, |v, cx| v.open_inline_script(None, window, cx)));
    assert!(rx.try_recv().is_err());
    cx.update(|_, cx| {
        let editor = view.read(cx).script_editor.clone().unwrap();
        assert_eq!(
            editor.read(cx).source.read(cx).value().as_str(),
            "function main(c){c.port=1;return c;}"
        );
    });
    // Saving script draft clears the stashed dirty draft.
    cx.update(|window, cx| view.update(cx, |v, cx| v.submit_script("save", window, cx)));
    let save_req = rx.try_recv().unwrap();
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.script_response(
                &response(
                    &save_req,
                    Ok(AppCommandOutput::ProfileScript(
                        crate::script::ProfileScript {
                            draft: "function main(c){c.port=1;return c;}".into(),
                            active: None,
                            has_draft: true,
                            revision: "rev-draft-1".into(),
                            ..Default::default()
                        },
                    )),
                ),
                window,
                cx,
            );
        })
    });
    cx.update(|_, cx| view.update(cx, |v, cx| v.select_profile_inspect(main_id.clone(), cx)));
    cx.update(|window, cx| view.update(cx, |v, cx| v.open_inline_script(None, window, cx)));
    assert!(matches!(
        rx.try_recv().unwrap().request,
        UiRequest::Profile(AppCommand::GetProfileScript { id: None })
    ));
}

#[test]
fn format_profile_last_error_localizes_legacy_yaml_mapping_error() {
    let zh = super::format_profile_last_error(
        crate::i18n::Lang::ZhCn,
        "profile YAML root must be a mapping",
    );
    assert!(zh.contains("Clash YAML"));
    assert!(zh.contains("User-Agent"));
    assert_eq!(
        super::format_profile_last_error(crate::i18n::Lang::ZhCn, "custom error"),
        "custom error"
    );
}

#[gpui_kit::test]
fn inline_script_toolbar_groups_actions_and_shows_dirty_hint_only_when_modified(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, rx, cx) = setup(cx);
    let main_id = ProfileId::parse("main").unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1360.), gpui_kit::px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state
                .daemon_capabilities
                .push(crate::script::CAPABILITY.into());
            v.state.page = crate::ui::Page::Profiles;
            v.state.selected_profile = Some(main_id.clone());
            v.state.profiles = vec![
                Profile::new(
                    main_id.clone(),
                    "1111",
                    ProfileSource::Remote {
                        url: "https://example.invalid/sub.yaml".into(),
                    },
                    UpdatePolicy::Interval { seconds: 3600 },
                    0,
                    None,
                )
                .unwrap(),
            ];
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("profiles-list-header").is_some());

    // Open Global Script (disabled, clean): independent enable switch present, no legacy
    // disable / save-and-enable buttons, no dirty hint.
    cx.update(|window, cx| view.update(cx, |v, cx| v.open_inline_script(None, window, cx)));
    let script_req = rx.try_recv().unwrap();
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.script_response(
                &response(
                    &script_req,
                    Ok(AppCommandOutput::ProfileScript(
                        crate::script::ProfileScript {
                            draft: "function main(c){return c;}".into(),
                            active: None,
                            published: Some("function main(c){return c;}".into()),
                            has_draft: false,
                            revision: "rev-global-1".into(),
                        },
                    )),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("script-help-tip").is_some());
    let initial_switch = cx.debug_bounds("script-enable-switch").unwrap();
    assert!(cx.debug_bounds("disable-script").is_none());
    assert!(cx.debug_bounds("enable-script").is_none());
    assert!(cx.debug_bounds("script-dirty-hint").is_none());

    // Toggling the independent Enable Switch ONLY dispatches SetScriptEnabled(true),
    // never sending or silently publishing unsaved editor text.
    cx.simulate_click(initial_switch.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let enable_req = rx.try_recv().unwrap();
    assert!(matches!(
        enable_req.request,
        UiRequest::Profile(AppCommand::SetScriptEnabled {
            id: None,
            enabled: true,
        })
    ));
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.script_response(
                &response(
                    &enable_req,
                    Ok(AppCommandOutput::ProfileScript(
                        crate::script::ProfileScript {
                            draft: "function main(c){return c;}".into(),
                            active: Some("function main(c){return c;}".into()),
                            published: Some("function main(c){return c;}".into()),
                            has_draft: false,
                            revision: "rev-enabled-1".into(),
                        },
                    )),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("disable-script").is_none());
    assert!(cx.debug_bounds("enable-script").is_none());
    let toolbar = cx.debug_bounds("profiles-script-toolbar").unwrap();
    let help_tip = cx.debug_bounds("script-help-tip").unwrap();
    let target_btn = cx.debug_bounds("script-preview-profile").unwrap();
    let enable_switch = cx.debug_bounds("script-enable-switch").unwrap();
    let preview_btn = cx.debug_bounds("preview-script").unwrap();
    let save_btn = cx.debug_bounds("save-script-draft").unwrap();
    assert!(help_tip.right() <= target_btn.left());
    assert!(target_btn.right() <= enable_switch.left());
    assert!(enable_switch.right() <= preview_btn.left());
    assert!(preview_btn.right() <= save_btn.left());
    assert!(
        (help_tip.center().y - save_btn.center().y).abs() <= gpui_kit::px(4.),
        "wide script toolbar must keep identity, preview, switch, and save on one single row"
    );
    assert!(
        (preview_btn.center().y - save_btn.center().y).abs() <= gpui_kit::px(4.),
        "preview button must sit in the top right header row next to save"
    );
    assert!(
        (toolbar.right() - save_btn.right() - gpui_kit::px(crate::appearance::metrics::PAGE_INSET))
            .abs()
            <= gpui_kit::px(1.),
        "script save action must flush-align to the right edge of the toolbar"
    );
    assert_eq!(
        crate::i18n::tr(crate::i18n::Lang::ZhCn, "script.save"),
        "保存"
    );
    assert_eq!(
        crate::i18n::tr(crate::i18n::Lang::En, "script.save"),
        "Save"
    );
    assert!(cx.debug_bounds("script-dirty-hint").is_none());

    // Narrow split pane (980px, ~510px detail width) in zh-CN keeps Enable Switch, Preview, and
    // Save together on row 1, moving only the Global Script preview target selector to row 2.
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(980.), gpui_kit::px(760.)));
    cx.run_until_parked();
    let narrow_toolbar = cx.debug_bounds("profiles-script-toolbar").unwrap();
    let narrow_help = cx.debug_bounds("script-help-tip").unwrap();
    let narrow_target = cx.debug_bounds("script-preview-profile").unwrap();
    let narrow_switch = cx.debug_bounds("script-enable-switch").unwrap();
    let narrow_preview = cx.debug_bounds("preview-script").unwrap();
    let narrow_save = cx.debug_bounds("save-script-draft").unwrap();
    assert!(
        (narrow_help.center().y - narrow_save.center().y).abs() <= gpui_kit::px(4.),
        "narrow row 1 must keep identity on the left and switch + preview + save on the right"
    );
    assert!(
        (narrow_preview.center().y - narrow_save.center().y).abs() <= gpui_kit::px(4.),
        "preview button must not be orphaned below row 1"
    );
    assert!(narrow_help.right() <= narrow_switch.left());
    assert!(narrow_switch.right() <= narrow_preview.left());
    assert!(narrow_preview.right() <= narrow_save.left());
    assert!(
        (narrow_toolbar.right()
            - narrow_save.right()
            - gpui_kit::px(crate::appearance::metrics::PAGE_INSET))
        .abs()
            <= gpui_kit::px(1.),
        "narrow row 1 actions must remain flush-aligned to the right edge"
    );
    assert!(narrow_target.top() > narrow_save.bottom());

    // Modifying editor source reveals the concise dirty hint.
    cx.update(|window, cx| {
        let editor = view.read(cx).script_editor.clone().unwrap();
        let source = editor.read(cx).source.clone();
        source.update(cx, |ed, cx| {
            ed.set_value("function main(c){c.port=7890;return c;}", window, cx)
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("script-dirty-hint").is_some());

    // English enabled + dirty at 980px (~510px detail width) must never overlap controls in
    // either Global Script or Profile Script toolbars.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.application_settings = Some(crate::domain::ApplicationSettingsSnapshot {
                settings: crate::domain::ApplicationSettings {
                    language: "en".into(),
                    ..crate::domain::ApplicationSettings::default()
                },
                data_directory: "/tmp/verge-data".into(),
                app_version: Some("0.1.0".into()),
                network_scene_status: Default::default(),
            });
            cx.notify();
        });
    });
    cx.run_until_parked();
    let en_global_toolbar = cx.debug_bounds("profiles-script-toolbar").unwrap();
    let en_global_help = cx.debug_bounds("script-help-tip").unwrap();
    let en_global_target = cx.debug_bounds("script-preview-profile").unwrap();
    let en_global_switch = cx.debug_bounds("script-enable-switch").unwrap();
    let en_global_discard = cx.debug_bounds("profiles-discard-draft").unwrap();
    let en_global_preview = cx.debug_bounds("preview-script").unwrap();
    let en_global_save = cx.debug_bounds("save-script-draft").unwrap();
    assert!(en_global_help.right() <= en_global_target.left());
    assert!(
        (en_global_help.center().y - en_global_target.center().y).abs() <= gpui_kit::px(4.),
        "narrow English global script row 1 keeps title and preview target aligned"
    );
    assert!(en_global_switch.top() > en_global_help.bottom());
    assert!(en_global_switch.right() <= en_global_discard.left());
    assert!(en_global_discard.right() <= en_global_preview.left());
    assert!(en_global_preview.right() <= en_global_save.left());
    assert!(
        (en_global_toolbar.right()
            - en_global_save.right()
            - gpui_kit::px(crate::appearance::metrics::PAGE_INSET))
        .abs()
            <= gpui_kit::px(1.),
        "narrow English global script actions must stay flush-right without overlapping"
    );

    // Switch to Profile Script (enabled + dirty) in English at 980px (~510px detail width).
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.open_inline_script(Some(main_id.clone()), window, cx)
        })
    });
    let profile_script_req = rx.try_recv().unwrap();
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.script_response(
                &response(
                    &profile_script_req,
                    Ok(AppCommandOutput::ProfileScript(
                        crate::script::ProfileScript {
                            draft: "function main(c){return c;}".into(),
                            active: Some("function main(c){return c;}".into()),
                            published: Some("function main(c){return c;}".into()),
                            has_draft: false,
                            revision: "rev-enabled-1".into(),
                        },
                    )),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        let editor = view.read(cx).script_editor.clone().unwrap();
        let source = editor.read(cx).source.clone();
        source.update(cx, |ed, cx| {
            ed.set_value("function main(c){c.port=7891;return c;}", window, cx)
        });
    });
    cx.run_until_parked();
    let en_prof_toolbar = cx.debug_bounds("profiles-script-toolbar").unwrap();
    let en_prof_back = cx.debug_bounds("profiles-back-overview").unwrap();
    let en_prof_help = cx.debug_bounds("script-help-tip").unwrap();
    let en_prof_switch = cx.debug_bounds("script-enable-switch").unwrap();
    let en_prof_discard = cx.debug_bounds("profiles-discard-draft").unwrap();
    let en_prof_preview = cx.debug_bounds("preview-script").unwrap();
    let en_prof_save = cx.debug_bounds("save-script-draft").unwrap();
    assert!(en_prof_back.right() <= en_prof_help.left());
    assert!(
        en_prof_help.right()
            <= en_prof_toolbar.right() - gpui_kit::px(crate::appearance::metrics::PAGE_INSET)
                + gpui_kit::px(1.)
    );
    assert!(en_prof_switch.top() > en_prof_help.bottom());
    assert!(en_prof_switch.right() <= en_prof_discard.left());
    assert!(en_prof_discard.right() <= en_prof_preview.left());
    assert!(en_prof_preview.right() <= en_prof_save.left());
    assert!(
        (en_prof_toolbar.right()
            - en_prof_save.right()
            - gpui_kit::px(crate::appearance::metrics::PAGE_INSET))
        .abs()
            <= gpui_kit::px(1.),
        "narrow English profile script actions must stay flush-right without overlapping"
    );

    // At normal desktop width (1200px) in zh-CN, Profile Script fits identity, Enable Switch,
    // Discard, Preview, and Save all on ONE single row.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.application_settings = Some(crate::domain::ApplicationSettingsSnapshot {
                settings: crate::domain::ApplicationSettings {
                    language: "zh-CN".into(),
                    ..crate::domain::ApplicationSettings::default()
                },
                data_directory: "/tmp/verge-data".into(),
                app_version: Some("0.1.0".into()),
                network_scene_status: Default::default(),
            });
            cx.notify();
        });
    });
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1200.), gpui_kit::px(760.)));
    cx.run_until_parked();
    let zh_prof_help = cx.debug_bounds("script-help-tip").unwrap();
    let zh_prof_switch = cx.debug_bounds("script-enable-switch").unwrap();
    let zh_prof_preview = cx.debug_bounds("preview-script").unwrap();
    let zh_prof_save = cx.debug_bounds("save-script-draft").unwrap();
    assert!(zh_prof_help.right() <= zh_prof_switch.left());
    assert!(zh_prof_switch.right() <= zh_prof_preview.left());
    assert!(zh_prof_preview.right() <= zh_prof_save.left());
    assert!(
        (zh_prof_help.center().y - zh_prof_preview.center().y).abs() <= gpui_kit::px(4.)
            && (zh_prof_preview.center().y - zh_prof_save.center().y).abs() <= gpui_kit::px(4.),
        "desktop Profile Script toolbar must keep preview and actions on a single header row"
    );

    // Dismiss any prior toast notification so it does not occlude top-right toolbar clicks.
    cx.update(|window, cx| window.clear_notifications(cx));
    cx.run_until_parked();

    // Saving while enabled publishes with explicit CAS expected_revision.
    cx.simulate_click(zh_prof_save.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let save_enabled_req = rx.try_recv().unwrap();
    assert!(matches!(
        &save_enabled_req.request,
        UiRequest::Profile(AppCommand::PublishScriptDraft {
            id: Some(id),
            source: Some(src),
            expected_revision,
        }) if id == &main_id
            && src == "function main(c){c.port=7891;return c;}"
            && expected_revision == "rev-enabled-1"
    ));
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.script_response(
                &response(
                    &save_enabled_req,
                    Ok(AppCommandOutput::ProfileScript(
                        crate::script::ProfileScript {
                            draft: "function main(c){c.port=7891;return c;}".into(),
                            active: Some("function main(c){c.port=7891;return c;}".into()),
                            published: Some("function main(c){c.port=7891;return c;}".into()),
                            has_draft: false,
                            revision: "rev-enabled-2".into(),
                        },
                    )),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();

    cx.update(|window, cx| window.clear_notifications(cx));
    cx.run_until_parked();

    // Toggling the Enable Switch OFF dispatches SetScriptEnabled(false).
    let zh_prof_switch = cx.debug_bounds("script-enable-switch").unwrap();
    cx.simulate_click(zh_prof_switch.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let disable_req = rx.try_recv().unwrap();
    assert!(matches!(
        &disable_req.request,
        UiRequest::Profile(AppCommand::SetScriptEnabled {
            id: Some(id),
            enabled: false,
        }) if id == &main_id
    ));
}

#[gpui_kit::test]
fn profile_action_band_renders_single_four_column_row_and_falls_back_when_narrow(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, _rx, cx) = setup(cx);
    let main_id = ProfileId::parse("main").unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1200.), gpui_kit::px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state
                .daemon_capabilities
                .push(crate::script::CAPABILITY.into());
            v.state.page = crate::ui::Page::Profiles;
            v.state.selected_profile = Some(main_id.clone());
            v.state.profiles = vec![
                Profile::new(
                    main_id.clone(),
                    "Main",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
            ];
            cx.notify();
        });
    });
    cx.run_until_parked();

    let yaml = cx.debug_bounds("profile-action-yaml").unwrap();
    let merge = cx.debug_bounds("profile-action-merge").unwrap();
    let script = cx.debug_bounds("profile-action-script").unwrap();
    let merged = cx.debug_bounds("profile-action-merged").unwrap();
    assert!(
        (yaml.center().y - merge.center().y).abs() <= gpui_kit::px(1.)
            && (merge.center().y - script.center().y).abs() <= gpui_kit::px(1.)
            && (script.center().y - merged.center().y).abs() <= gpui_kit::px(1.),
        "desktop profile action tiles must sit on one single horizontal row"
    );
    assert!(yaml.left() < merge.left() && (yaml.right() - merge.left()).abs() <= gpui_kit::px(1.));
    assert!(
        merge.left() < script.left() && (merge.right() - script.left()).abs() <= gpui_kit::px(1.)
    );
    assert!(
        script.left() < merged.left() && (script.right() - merged.left()).abs() <= gpui_kit::px(1.)
    );

    // Very narrow window (< 480px detail width) falls back cleanly to a 2x2 vertical-divider grid.
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(640.), gpui_kit::px(760.)));
    cx.run_until_parked();
    let narrow_yaml = cx.debug_bounds("profile-action-yaml").unwrap();
    let narrow_merge = cx.debug_bounds("profile-action-merge").unwrap();
    let narrow_script = cx.debug_bounds("profile-action-script").unwrap();
    let narrow_merged = cx.debug_bounds("profile-action-merged").unwrap();
    assert!((narrow_yaml.center().y - narrow_merge.center().y).abs() <= gpui_kit::px(1.));
    assert!((narrow_script.center().y - narrow_merged.center().y).abs() <= gpui_kit::px(1.));
    assert!(
        narrow_yaml.left() < narrow_merge.left()
            && (narrow_yaml.right() - narrow_merge.left()).abs() <= gpui_kit::px(1.)
    );
    assert!(
        narrow_script.left() < narrow_merged.left()
            && (narrow_script.right() - narrow_merged.left()).abs() <= gpui_kit::px(1.)
    );
    assert!(narrow_script.top() >= narrow_yaml.bottom() - gpui_kit::px(1.));
}

#[gpui_kit::test]
fn global_merge_status_stays_consistent_before_and_after_loading_empty_rules(
    cx: &mut TestAppContext,
) {
    use gpui_kit::component::ActiveTheme as _;

    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, _rx, cx) = setup(cx);
    cx.update(|_, cx| {
        let lang = crate::i18n::Lang::ZhCn;
        let disabled = crate::i18n::tr(lang, "profiles.status.disabled");
        let enabled = crate::i18n::tr(lang, "profiles.status.enabled");

        // Unloaded merge_yaml must report disabled (not fallback "YAML"), matching active chain.
        let unloaded = super::global_merge_active(view.read(cx));
        assert!(!unloaded);
        assert_eq!(
            super::status_label_and_color(lang, unloaded, cx),
            (disabled, cx.theme().muted_foreground)
        );

        // Loading empty rules keeps the exact same disabled status with no jump.
        view.update(cx, |v, _| {
            v.state.merge_yaml = Some("rules: []\n".into());
        });
        let empty_loaded = super::global_merge_active(view.read(cx));
        assert!(!empty_loaded);
        assert_eq!(
            super::status_label_and_color(lang, empty_loaded, cx),
            (disabled, cx.theme().muted_foreground)
        );

        // Non-empty valid rules flip both left rail status and active chain to enabled.
        view.update(cx, |v, _| {
            v.state.merge_yaml = Some("mode: global\n".into());
        });
        let active = super::global_merge_active(view.read(cx));
        assert!(active);
        assert_eq!(
            super::status_label_and_color(lang, active, cx),
            (enabled, cx.theme().success)
        );
    });
}

#[gpui_kit::test]
fn navigating_to_profiles_preloads_global_merge_status_before_opening_editor(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, rx, cx) = setup(cx);
    while rx.try_recv().is_ok() {}

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Home;
            v.state.merge_yaml = None;
            v.state.merge_config_enabled = None;
            v.navigate(crate::ui::Page::Profiles, cx);
        });
    });

    let dispatched: Vec<_> = rx.try_iter().collect();
    let merge_req = dispatched
        .iter()
        .find(|env| matches!(env.request, UiRequest::Profile(AppCommand::GetMergeConfig)))
        .expect("entering Profiles must preload GetMergeConfig");
    assert!(
        dispatched
            .iter()
            .any(|env| matches!(env.request, UiRequest::Profile(AppCommand::ListProfiles))),
        "entering Profiles must also list profiles"
    );

    // Delivering a configured merge YAML immediately reflects enabled status on first screen.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            deliver(
                v,
                response(
                    merge_req,
                    Ok(AppCommandOutput::MergeConfigYaml {
                        yaml: "mode: global\n".into(),
                        enabled: None,
                    }),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.state.merge_config_enabled, Some(true));
        assert!(super::global_merge_active(v));
    });

    // Reconnecting while already on Profiles also dispatches GetMergeConfig.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.refresh_after_connect(cx);
        });
    });
    let reconnect_dispatched: Vec<_> = rx.try_iter().collect();
    let reconnect_merge_req = reconnect_dispatched
        .iter()
        .find(|env| matches!(env.request, UiRequest::Profile(AppCommand::GetMergeConfig)))
        .expect("refresh_after_connect on Profiles must preload GetMergeConfig");

    // Delivering empty rules updates merge_config_enabled cleanly to false.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            deliver(
                v,
                response(
                    reconnect_merge_req,
                    Ok(AppCommandOutput::MergeConfigYaml {
                        yaml: "rules: []\n".into(),
                        enabled: Some(false),
                    }),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.state.merge_config_enabled, Some(false));
        assert!(!super::global_merge_active(v));
    });
}

#[gpui_kit::test]
fn cached_editor_dirty_tracks_large_multi_chunk_rope_edits_without_stale_state(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, rx, cx) = setup(cx);
    let id = ProfileId::parse("large-sub").unwrap();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.state.selected_profile = Some(id.clone());
            v.state.profiles = vec![
                Profile::new(
                    id.clone(),
                    "Large Sub",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
            ];
            cx.notify();
        });
    });
    let baseline = "proxies:\n".to_owned() + &"  - { name: n, type: direct }\n".repeat(4000);
    cx.update(|window, cx| view.update(cx, |v, cx| v.open_inline_yaml(id.clone(), window, cx)));
    let req = rx.try_recv().unwrap();
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            deliver(
                v,
                response(
                    &req,
                    Ok(AppCommandOutput::ProfileYaml {
                        id: id.clone(),
                        yaml: baseline.clone(),
                    }),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(!view.read(cx).is_inline_yaml_dirty(&id, cx));
    });

    let mut edited = baseline.clone();
    edited.push_str("mode: rule\n");
    cx.update(|window, cx| {
        let editor = view.read(cx).yaml_editor.clone();
        editor.update(cx, |ed, cx| ed.set_value(edited.clone(), window, cx));
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(view.read(cx).is_inline_yaml_dirty(&id, cx));
    });

    // Reverting to baseline clears cached dirty state.
    cx.update(|window, cx| {
        let editor = view.read(cx).yaml_editor.clone();
        editor.update(cx, |ed, cx| ed.set_value(baseline.clone(), window, cx));
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(!view.read(cx).is_inline_yaml_dirty(&id, cx));
    });
}

#[gpui_kit::test]
fn import_dialog_prefills_short_random_id_and_preserves_custom_draft(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, _rx, cx) = setup(cx);
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));
    let existing_id = ProfileId::parse("a1b2c3d4").unwrap();
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state.profiles = vec![
                Profile::new(
                    existing_id.clone(),
                    "Existing",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
            ];
            v.open_import_dialog(window, cx);
        });
    });
    cx.run_until_parked();
    let first_id = cx.update(|_, cx| view.read(cx).profile_id.read(cx).value().to_string());
    assert_eq!(first_id.len(), 8);
    assert!(
        first_id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    );
    assert!(ProfileId::parse(first_id.clone()).is_ok());
    assert_ne!(first_id, existing_id.as_str());
    assert!(cx.debug_bounds("import-choose-local-file").is_none());
    assert!(cx.debug_bounds("import-profile-yaml").is_none());
    assert!(cx.debug_bounds("import-submit").is_some());
    cx.simulate_input("Draft name");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| view.read(cx).profile_name.read(cx).value().to_string()),
        "Draft name"
    );
    let id_bounds = cx
        .debug_bounds("import-profile-id")
        .expect("import ID input must mount");
    let name_bounds = cx
        .debug_bounds("import-profile-name")
        .expect("import Name input must mount");
    let url_bounds = cx
        .debug_bounds("import-profile-url")
        .expect("import URL input must mount");
    let interval_bounds = cx
        .debug_bounds("import-profile-interval")
        .expect("import interval input must mount");
    let ua_bounds = cx
        .debug_bounds("import-profile-ua")
        .expect("import User-Agent input must mount");
    assert!((id_bounds.origin.y - name_bounds.origin.y).abs() < gpui::px(1.));
    assert!(id_bounds.right() < name_bounds.left());
    assert!(url_bounds.origin.y > id_bounds.bottom());
    assert!(url_bounds.size.width > id_bounds.size.width * 1.5);
    assert!((interval_bounds.origin.y - ua_bounds.origin.y).abs() < gpui::px(1.));
    assert!(interval_bounds.right() < ua_bounds.left());
    assert!(interval_bounds.origin.y > url_bounds.bottom());

    let local = cx.debug_bounds("import-source-local").unwrap();
    cx.simulate_click(local.center(), Default::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("import-profile-url").is_none());
    assert!(cx.debug_bounds("import-profile-ua").is_none());
    assert!(cx.debug_bounds("import-profile-interval").is_none());
    assert!(cx.debug_bounds("import-profile-name").is_some());
    assert!(cx.debug_bounds("import-choose-local-file").is_some());
    assert!(cx.debug_bounds("import-profile-yaml").is_some());
    assert!(cx.debug_bounds("import-submit").unwrap().bottom() <= gpui::px(640.));
    let remote = cx.debug_bounds("import-source-remote").unwrap();
    cx.simulate_click(remote.center(), Default::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("import-profile-url").is_some());
    assert!(cx.debug_bounds("import-profile-yaml").is_none());
    assert_eq!(
        cx.update(|_, cx| view.read(cx).profile_name.read(cx).value().to_string()),
        "Draft name"
    );

    // Closing and reopening without editing regenerates an untouched auto ID.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|window, cx| view.update(cx, |v, cx| v.open_import_dialog(window, cx)));
    cx.run_until_parked();
    let second_id = cx.update(|_, cx| view.read(cx).profile_id.read(cx).value().to_string());
    assert_eq!(second_id.len(), 8);
    assert!(ProfileId::parse(second_id.clone()).is_ok());
    assert_eq!(
        cx.update(|_, cx| view.read(cx).profiles_page.last_auto_generated_id.clone()),
        Some(second_id)
    );

    // User-edited draft ID is preserved across reopen.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.profile_id
                .update(cx, |input, cx| input.set_value("my-custom", window, cx));
        });
    });
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|window, cx| view.update(cx, |v, cx| v.open_import_dialog(window, cx)));
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| view.read(cx).profile_id.read(cx).value().to_string()),
        "my-custom"
    );
}

#[gpui_kit::test]
fn import_local_file_populates_yaml_and_stem_and_validates_errors(cx: &mut TestAppContext) {
    struct Cleanup(Vec<std::path::PathBuf>);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            for path in &self.0 {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    let (view, _rx, cx) = setup(cx);
    let suffix = super::actions::generate_short_profile_id(&[]);
    let temp = std::env::temp_dir();
    let first_path = temp.join(format!("verge_office_{suffix}.yaml"));
    let second_path = temp.join(format!("verge_backup_{suffix}.yml"));
    let bad_utf8_path = temp.join(format!("verge_bad_{suffix}.yaml"));
    let oversized_path = temp.join(format!("verge_huge_{suffix}.yaml"));
    let _cleanup = Cleanup(vec![
        first_path.clone(),
        second_path.clone(),
        bad_utf8_path.clone(),
        oversized_path.clone(),
    ]);

    let first_yaml = "mode: rule\nproxies: []\n";
    let second_yaml = "mode: global\nproxies: []\n";
    std::fs::write(&first_path, first_yaml).unwrap();
    std::fs::write(&second_path, second_yaml).unwrap();
    std::fs::write(&bad_utf8_path, [0xffu8, 0xfe, 0x00]).unwrap();
    let huge = vec![b'a'; (super::actions::MAX_LOCAL_PROFILE_FILE_BYTES + 1) as usize];
    std::fs::write(&oversized_path, huge).unwrap();

    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            let lang = v.lang();
            let loaded = super::actions::read_local_profile_yaml_file(lang, &first_path);
            v.apply_local_profile_file_result(loaded, window, cx);
            assert_eq!(v.profile_yaml.read(cx).value().as_str(), first_yaml);
            assert_eq!(
                v.profile_name.read(cx).value().as_str(),
                format!("verge_office_{suffix}")
            );
            assert!(v.profile_import.read(cx).error.is_none());

            // Non-empty display name must not be overwritten on subsequent file pick.
            let second = super::actions::read_local_profile_yaml_file(lang, &second_path);
            v.apply_local_profile_file_result(second, window, cx);
            assert_eq!(v.profile_yaml.read(cx).value().as_str(), second_yaml);
            assert_eq!(
                v.profile_name.read(cx).value().as_str(),
                format!("verge_office_{suffix}")
            );

            // Invalid UTF-8 reports an error and leaves existing YAML untouched.
            let bad_utf8 = super::actions::read_local_profile_yaml_file(lang, &bad_utf8_path);
            assert!(bad_utf8.is_err());
            v.apply_local_profile_file_result(bad_utf8, window, cx);
            assert_eq!(v.profile_yaml.read(cx).value().as_str(), second_yaml);
            assert!(v.profile_import.read(cx).error.is_some());

            // Oversized files are rejected before loading into the editor.
            let oversized = super::actions::read_local_profile_yaml_file(lang, &oversized_path);
            assert!(oversized.is_err());
        });
    });
}

#[gpui_kit::test]
fn profile_overview_reorders_properties_aligns_headers_and_copies_source(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, _rx, cx) = setup(cx);
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1200.), gpui_kit::px(760.)));
    let remote_id = ProfileId::parse("sub_remote").unwrap();
    let local_id = ProfileId::parse("sub_local").unwrap();
    let long_url = "https://example.invalid/very/long/subscription/path/with/token/1234567890abcdef/sub.yaml?flag=clash&extra=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.state.selected_profile = Some(remote_id.clone());
            v.state.profiles = vec![
                Profile::new(
                    remote_id.clone(),
                    "1111",
                    ProfileSource::Remote {
                        url: long_url.into(),
                    },
                    UpdatePolicy::Interval { seconds: 3600 },
                    1_700_000_000,
                    None,
                )
                .unwrap(),
                Profile::new(
                    local_id.clone(),
                    "Local",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    1_700_000_000,
                    None,
                )
                .unwrap(),
            ];
            cx.notify();
        });
    });
    cx.run_until_parked();

    // Left pane section headers share identical 32px centered height, and the count badge sits
    // on the list section header rather than the top page header.
    let topbar = cx.debug_bounds("profiles-topbar").unwrap();
    let list_hdr = cx.debug_bounds("profiles-list-header").unwrap();
    let list_count = cx.debug_bounds("profiles-list-count").unwrap();
    let global_hdr = cx.debug_bounds("profiles-global-header").unwrap();
    assert!((list_hdr.size.height - global_hdr.size.height).abs() <= gpui_kit::px(0.5));
    assert!((global_hdr.size.height - gpui_kit::px(32.)).abs() <= gpui_kit::px(0.5));
    assert!(list_count.top() >= topbar.bottom());
    assert!(list_count.top() >= list_hdr.top() && list_count.bottom() <= list_hdr.bottom());
    assert!(list_count.left() >= list_hdr.left() && list_count.right() <= list_hdr.right());

    // Active profile left-rail subtitle stays clean without appending a rules count suffix.
    let active_row_without_rules = cx.debug_bounds("profile-row-sub_remote").unwrap();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.rules = (0..698)
                .map(|_| crate::domain::RuleEntry {
                    kind: "DOMAIN".into(),
                    payload: "example.invalid".into(),
                    proxy: "DIRECT".into(),
                    size: 0,
                })
                .collect::<Vec<_>>()
                .into();
            cx.notify();
        });
    });
    cx.run_until_parked();
    let active_row_with_rules = cx.debug_bounds("profile-row-sub_remote").unwrap();
    assert!(
        (active_row_with_rules.size.height - active_row_without_rules.size.height).abs()
            <= gpui_kit::px(0.5)
    );

    // Property table puts Profile ID first, followed by Source, Last updated, Next update,
    // Interval, and Scale, with comfortable >=48px row height.
    let id_row = cx.debug_bounds("profile-prop-id").unwrap();
    let source_row = cx.debug_bounds("profile-prop-source").unwrap();
    let updated_row = cx.debug_bounds("profile-prop-updated").unwrap();
    let next_update_row = cx.debug_bounds("profile-prop-next-update").unwrap();
    let interval_row = cx.debug_bounds("profile-prop-interval").unwrap();
    let scale_row = cx.debug_bounds("profile-prop-scale").unwrap();
    assert!(id_row.top() < source_row.top());
    assert!(source_row.top() < updated_row.top());
    assert!(updated_row.top() < next_update_row.top());
    assert!(next_update_row.top() < interval_row.top());
    assert!(interval_row.top() < scale_row.top());
    for row in [
        id_row,
        source_row,
        updated_row,
        next_update_row,
        interval_row,
        scale_row,
    ] {
        assert_eq!(row.size.height, gpui_kit::px(48.));
    }

    // Remote source URL is compactly capped and paired with a right-aligned 28px copy icon button.
    let source_val = cx.debug_bounds("profile-source-value").unwrap();
    let copy_btn = cx.debug_bounds("copy-profile-source").unwrap();
    assert!(source_val.size.width <= gpui_kit::px(210.5));
    assert!((copy_btn.size.width - gpui_kit::px(28.)).abs() <= gpui_kit::px(1.));
    assert!((copy_btn.size.height - gpui_kit::px(28.)).abs() <= gpui_kit::px(1.));
    assert!(source_val.right() <= copy_btn.left());
    let update_btn = cx.debug_bounds("update-profile-now").unwrap();
    assert!(copy_btn.right() <= update_btn.left());
    assert_eq!(
        update_btn.center().y,
        source_row.center().y - gpui_kit::px(0.5)
    );
    assert!((source_row.right() - update_btn.right()).abs() <= gpui_kit::px(2.));
    assert!(cx.debug_bounds("apply-profile-changes").is_some());
    assert!(cx.debug_bounds("edit-profile-details").is_none());

    cx.simulate_click(copy_btn.center(), Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some(long_url)
        );
    });

    // Remote manual-update profiles omit the standalone next-update row.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.profiles[0].update_policy = UpdatePolicy::Manual;
            v.state.profiles[0].next_update_at = Some(1_700_003_600);
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("profile-prop-next-update").is_none());

    // Local profiles omit both the subscription copy button and the next-update row.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.select_profile_inspect(local_id.clone(), cx);
        });
    });
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("profile-prop-source").unwrap(), source_row);
    assert_eq!(
        cx.debug_bounds("profile-prop-updated").unwrap(),
        updated_row
    );
    assert!(cx.debug_bounds("update-profile-now").is_none());
    assert!(cx.debug_bounds("select-profile-current").is_some());
    assert!(cx.debug_bounds("copy-profile-source").is_none());
    assert!(cx.debug_bounds("profile-prop-next-update").is_none());

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.profiles[1].source = ProfileSource::Composed;
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("profile-prop-source").unwrap(), source_row);
    assert_eq!(
        cx.debug_bounds("profile-prop-updated").unwrap(),
        updated_row
    );
    for key in ["edit-composition", "regenerate-profile-now"] {
        let button = cx.debug_bounds(key).unwrap();
        assert!(button.top() >= source_row.top() && button.bottom() <= source_row.bottom());
    }
}

#[gpui_kit::test]
fn profile_overview_keeps_edit_in_menu_for_a_single_profile(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    let id = ProfileId::parse("remote").unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(994.), gpui_kit::px(640.)));
    cx.update(|_, cx| {
        cx.set_reduce_motion(true);
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.state.selected_profile = Some(id.clone());
            v.state.profiles = vec![
                Profile::new(
                    id.clone(),
                    "Remote profile with a very long name that needs truncation",
                    ProfileSource::Remote {
                        url: "https://example.invalid/sub".into(),
                    },
                    UpdatePolicy::Manual,
                    1,
                    None,
                )
                .unwrap(),
            ];
            cx.notify();
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}
    let apply = cx.debug_bounds("apply-profile-changes").unwrap();
    let more = cx.debug_bounds("profile-order-menu").unwrap();
    assert_eq!(apply.top(), more.top());
    let update = cx.debug_bounds("update-profile-now").unwrap();
    cx.simulate_click(update.center(), Default::default());
    cx.run_until_parked();
    assert!(
        matches!(rx.try_recv().unwrap().request, UiRequest::Profile(AppCommand::UpdateRemoteProfile { id: target }) if target == id)
    );
    choose_menu_item(cx, "profile-order-menu", 1);
    assert!(cx.debug_bounds("profile-details-name").is_some());
}

#[test]
fn system_inject_dsl_formatters_cover_tailscale_and_tap_modes() {
    use crate::domain::{TailscaleSettings, TapCaptureConfig, TapScopeMode, TapSessionStatus};
    use crate::i18n::Lang;
    use crate::tap::TapUpstreamMode;

    assert_eq!(
        super::system_inject_badge_summary(Lang::ZhCn, true, true),
        ("Tailscale + Tap".to_owned(), true)
    );
    assert_eq!(
        super::system_inject_badge_summary(Lang::ZhCn, true, false),
        ("Tailscale".to_owned(), true)
    );
    assert_eq!(
        super::system_inject_badge_summary(Lang::ZhCn, false, true),
        ("Tap".to_owned(), true)
    );
    assert!(!super::system_inject_badge_summary(Lang::ZhCn, false, false).1);

    let ts_disabled = TailscaleSettings::default();
    assert!(super::format_tailscale_inject_dsl(&ts_disabled).is_empty());

    let ts_enabled = TailscaleSettings {
        enabled: true,
        hostname: "macbook".into(),
        route_ips: true,
        magic_dns: true,
        subnets: vec!["10.20.0.0/16".parse().unwrap()],
        exit_node: Some(std::net::Ipv4Addr::new(100, 64, 0, 10)),
    };
    let ts_lines: Vec<String> = super::format_tailscale_inject_dsl(&ts_enabled)
        .into_iter()
        .map(|line| line.display_line())
        .collect();
    assert_eq!(
        ts_lines,
        vec![
            "OUTBOUND Verge-Tailscale (tailscale, hostname=macbook, exit-node=100.64.0.10)",
            "DOMAIN-SUFFIX ts.net -> Verge-Tailscale",
            "DNS +.ts.net -> tailscale://Verge-Tailscale",
            "IP-CIDR 100.64.0.0/10 -> Verge-Tailscale",
            "IP-CIDR6 fd7a:115c:a1e0::/48 -> Verge-Tailscale",
            "IP-CIDR 10.20.0.0/16 -> Verge-Tailscale",
        ]
    );

    let tap_loopback = TapSessionStatus {
        running: true,
        proxy_addr: Some("127.0.0.1:18787".into()),
        return_port: Some(18788),
        config: TapCaptureConfig {
            scope_mode: TapScopeMode::Targeted,
            upstream_mode: TapUpstreamMode::MihomoLoopback,
            domains: vec!["api.example.com".into()],
            block_quic: true,
            ..TapCaptureConfig::default()
        },
        ..TapSessionStatus::default()
    };
    let loopback_lines: Vec<String> = super::format_tap_inject_dsl(&tap_loopback)
        .into_iter()
        .map(|line| line.display_line())
        .collect();
    assert_eq!(
        loopback_lines,
        vec![
            "LISTENER verge-tap-return (127.0.0.1:18788)",
            "OUTBOUND Verge-Tap (127.0.0.1:18787)",
            "UPSTREAM -> mihomo-loopback",
            "RULE #1 UDP :443  ->  REJECT  [QUIC fallback]",
            "RULE #1 DOMAIN api.example.com  ->  Verge-Tap  [!IN-NAME(verge-tap-return)]",
        ]
    );

    let tap_direct = TapSessionStatus {
        running: true,
        proxy_addr: Some("127.0.0.1:18787".into()),
        return_port: Some(18788),
        config: TapCaptureConfig {
            scope_mode: TapScopeMode::Targeted,
            upstream_mode: TapUpstreamMode::Direct,
            domains: vec!["api.example.com".into()],
            block_quic: false,
            ..TapCaptureConfig::default()
        },
        ..TapSessionStatus::default()
    };
    let direct_lines: Vec<String> = super::format_tap_inject_dsl(&tap_direct)
        .into_iter()
        .map(|line| line.display_line())
        .collect();
    assert_eq!(
        direct_lines,
        vec![
            "LISTENER verge-tap-return (127.0.0.1:18788)",
            "OUTBOUND Verge-Tap (127.0.0.1:18787)",
            "UPSTREAM -> direct",
            "RULE #1 IN-NAME verge-tap-return  ->  DIRECT  [loop-safe direct]",
            "RULE #1 DOMAIN api.example.com  ->  Verge-Tap  [!IN-NAME(verge-tap-return)]",
        ]
    );
}

#[gpui_kit::test]
fn profiles_system_inject_nav_opens_readonly_dsl_and_jumps_to_mitm(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, _rx, cx) = setup(cx);
    let main_id = ProfileId::parse("main").unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            let mut core_net = crate::domain::CoreNetworkSettings::default();
            core_net.tailscale.enabled = true;
            view.state.core_network_settings = Some(core_net);
            view.state.tap_status.running = true;
            view.state.tap_status.proxy_addr = Some("127.0.0.1:18787".into());
            view.state.tap_status.return_port = Some(18788);
            view.state.tap_status.config.domains = vec!["api.example.com".into()];
            view.state.page = crate::ui::Page::Profiles;
            view.state.selected_profile = Some(main_id.clone());
            view.state.profiles = vec![
                Profile::new(
                    main_id.clone(),
                    "Main",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
            ];
            cx.notify();
        });
    });
    cx.run_until_parked();

    let script_bounds = cx.debug_bounds("chain-node-profile-script").unwrap();
    let inject_bounds = cx.debug_bounds("chain-node-system-inject").unwrap();
    let runtime_bounds = cx.debug_bounds("chain-node-runtime").unwrap();
    assert!(
        script_bounds.right() < inject_bounds.left()
            && inject_bounds.right() < runtime_bounds.left(),
        "System Inject node must sit right between Profile Script and Runtime Config"
    );
    cx.simulate_click(inject_bounds.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();

    assert!(!cx.update(|window, cx| window.has_active_sheet(cx)));
    let pane_bounds = cx.debug_bounds("profiles-inline-system-inject").unwrap();
    let header_bounds = cx.debug_bounds("system-inject-header").unwrap();
    let info_bounds = cx.debug_bounds("system-inject-info-trigger").unwrap();
    let ts_section = cx.debug_bounds("system-inject-card-tailscale").unwrap();
    let tap_section = cx.debug_bounds("system-inject-card-tap").unwrap();
    assert!(
        info_bounds.top() >= header_bounds.top() && info_bounds.bottom() <= header_bounds.bottom(),
        "System Inject info tooltip trigger must sit inline in the header"
    );
    assert!(
        (ts_section.left() - pane_bounds.left()).abs() <= gpui_kit::px(1.)
            && (ts_section.right() - pane_bounds.right()).abs() <= gpui_kit::px(1.)
            && (tap_section.left() - pane_bounds.left()).abs() <= gpui_kit::px(1.)
            && (tap_section.right() - pane_bounds.right()).abs() <= gpui_kit::px(1.),
        "System Inject sections must render full-bleed edge-to-edge without outer card padding"
    );
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).profiles_page.target,
            Some(super::ProfileInspectTarget::SystemInject)
        );
    });

    let open_mitm = cx.debug_bounds("system-inject-open-mitm").unwrap();
    cx.simulate_click(open_mitm.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(view.read(cx).state.page, crate::ui::Page::Mitm);
        assert_eq!(
            view.read(cx).mitm_page.read(cx).active_tab,
            crate::pages::mitm::MitmTab::Routing
        );
    });
}

#[gpui_kit::test]
fn profiles_active_chain_footer_truncates_long_profile_name_and_keeps_clean_system_inject_label(
    cx: &mut TestAppContext,
) {
    use crate::i18n::{Lang, tr};

    assert_eq!(tr(Lang::En, "profiles.global_script"), "Global Script");
    assert_eq!(tr(Lang::En, "profiles.script"), "Profile Script");

    let zh_stages = [
        super::active_chain_merge_label(Lang::ZhCn),
        super::active_chain_profile_merge_label(Lang::ZhCn),
        super::active_chain_global_script_label(Lang::ZhCn),
        super::active_chain_profile_script_label(Lang::ZhCn),
        super::active_chain_system_inject_label(Lang::ZhCn),
        super::active_chain_runtime_label(Lang::ZhCn),
    ];
    assert_eq!(
        zh_stages,
        [
            "全局覆写",
            "配置覆写",
            "全局脚本",
            "配置脚本",
            "系统注入",
            "运行配置",
        ]
    );
    assert!(zh_stages.iter().all(|label| !label.starts_with('无')));

    let en_stages = [
        super::active_chain_merge_label(Lang::En),
        super::active_chain_profile_merge_label(Lang::En),
        super::active_chain_global_script_label(Lang::En),
        super::active_chain_profile_script_label(Lang::En),
        super::active_chain_system_inject_label(Lang::En),
        super::active_chain_runtime_label(Lang::En),
    ];
    assert_eq!(
        en_stages,
        [
            "Merge",
            "Profile Merge",
            "Script",
            "Profile Script",
            "Inject",
            "Runtime",
        ]
    );
    assert!(en_stages.iter().all(|label| !label.starts_with("No ")));

    // Confirm the removed "当前生效链" / "Active Chain" prefix key is no longer present in locales.
    assert!(
        !include_str!("../../../locales/zh-CN.json").contains("\"profiles.chain.label\""),
        "zh-CN locale must not keep unused profiles.chain.label key"
    );
    assert!(
        !include_str!("../../../locales/en.json").contains("\"profiles.chain.label\""),
        "en locale must not keep unused profiles.chain.label key"
    );

    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, _rx, cx) = setup(cx);
    let main_id = ProfileId::parse("long-sub").unwrap();
    let long_name = "Ultra-Long-Subscription-Profile-Name-That-Must-Truncate-With-Ellipsis-And-Never-Wrap-The-Active-Chain-Footer";
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));

    for lang_code in ["zh-CN", "en"] {
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                let mut core_net = crate::domain::CoreNetworkSettings::default();
                core_net.tailscale.enabled = true;
                view.state.core_network_settings = Some(core_net);
                view.state.core_status = crate::ui::CoreStatus::Running;
                view.state.tap_status.running = true;
                view.state.merge_config_enabled = Some(true);
                view.state
                    .profile_merge_enabled
                    .insert(main_id.clone(), true);
                view.profiles_page.script_enabled.insert(None, true);
                view.profiles_page
                    .script_enabled
                    .insert(Some(main_id.clone()), true);
                view.state.page = crate::ui::Page::Profiles;
                view.state.selected_profile = Some(main_id.clone());
                view.state.profiles = vec![
                    Profile::new(
                        main_id.clone(),
                        long_name,
                        ProfileSource::Local,
                        UpdatePolicy::Manual,
                        0,
                        None,
                    )
                    .unwrap(),
                ];
                view.state.application_settings =
                    Some(crate::domain::ApplicationSettingsSnapshot {
                        settings: crate::domain::ApplicationSettings {
                            language: lang_code.into(),
                            ..crate::domain::ApplicationSettings::default()
                        },
                        data_directory: "/tmp/verge-data".into(),
                        app_version: Some("0.1.0".into()),
                        network_scene_status: Default::default(),
                    });
                cx.notify();
            });
        });
        cx.run_until_parked();

        let footer_bounds = cx.debug_bounds("profiles-active-chain").unwrap();
        let profile_bounds = cx.debug_bounds("chain-node-profile").unwrap();
        let inject_bounds = cx.debug_bounds("chain-node-system-inject").unwrap();
        let runtime_bounds = cx.debug_bounds("chain-node-runtime").unwrap();
        let core_bounds = cx.debug_bounds("chain-core-status").unwrap();

        assert!(
            (profile_bounds.left()
                - (footer_bounds.left() + gpui_kit::px(crate::appearance::metrics::PAGE_INSET)))
            .abs()
                <= gpui_kit::px(1.),
            "{lang_code}: profile pill must align to 20px PAGE_INSET without prefix label: profile={profile_bounds:?}, footer={footer_bounds:?}"
        );
        assert!(
            profile_bounds.size.width <= gpui_kit::px(super::ACTIVE_CHAIN_PROFILE_MAX_WIDTH + 2.),
            "{lang_code}: active profile pill must respect max width: got {:?}",
            profile_bounds.size.width
        );
        assert!(
            (profile_bounds.top() - runtime_bounds.top()).abs() <= gpui_kit::px(2.),
            "{lang_code}: long profile name must not wrap active-chain footer onto two lines: profile={profile_bounds:?}, runtime={runtime_bounds:?}"
        );
        assert!(
            footer_bounds.size.height <= gpui_kit::px(44.),
            "{lang_code}: active-chain footer should stay single-line: got {:?}",
            footer_bounds.size.height
        );
        assert!(
            inject_bounds.size.width < gpui_kit::px(100.),
            "{lang_code}: Inject pill should stay compact: got {:?}",
            inject_bounds.size.width
        );
        assert!(
            runtime_bounds.right() <= core_bounds.left()
                && core_bounds.right() <= footer_bounds.right(),
            "{lang_code}: Runtime pill and Core loaded pill must never collide at 960px: runtime={runtime_bounds:?}, core={core_bounds:?}, footer={footer_bounds:?}"
        );
    }
}

#[gpui_kit::test]
fn profile_merge_card_opens_inline_editor_supports_preview_save_and_chain_node(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, rx, cx) = setup(cx);
    let main_id = ProfileId::parse("dog1").unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state
                .daemon_capabilities
                .push(crate::ipc::protocol::MERGE_PREVIEW.into());
            view.state.page = crate::ui::Page::Profiles;
            view.state.selected_profile = Some(main_id.clone());
            view.state.profiles = vec![
                Profile::new(
                    main_id.clone(),
                    "dog1",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
            ];
            view.state
                .profile_merge_enabled
                .insert(main_id.clone(), false);
            cx.notify();
        });
    });
    cx.run_until_parked();

    let click = |selector: &'static str, cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds(selector).unwrap_or_else(|| {
            panic!("expected debug selector '{selector}' to be rendered");
        });
        cx.simulate_click(bounds.center(), gpui_kit::Modifiers::default());
        cx.run_until_parked();
    };

    // 1) Action card for Profile Merge exists in the 2x2 action band and opens inline editor.
    click("profile-action-merge", cx);
    let load_req = rx.try_recv().expect("GetPipelineConfig must be dispatched");
    assert!(matches!(
        &load_req.request,
        UiRequest::Profile(AppCommand::GetPipelineConfig { id: Some(id) }) if id == &main_id
    ));
    assert!(cx.debug_bounds("profiles-inline-profile-merge").is_some());

    // Deliver loaded Profile Merge YAML -> enables active chain Profile Merge pill and populates editor.
    let loaded_yaml = "prepend-rules:\n  - DOMAIN,pin.example,DIRECT\n";
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            deliver(
                view,
                response(
                    &load_req,
                    Ok(AppCommandOutput::ProfileMergeConfigYaml {
                        id: main_id.clone(),
                        yaml: loaded_yaml.into(),
                        enabled: Some(true),
                    }),
                ),
                window,
                cx,
            );
            assert_eq!(view.merge_editor.read(cx).value().as_str(), loaded_yaml);
            assert_eq!(view.state.profile_merge_enabled(&main_id), Some(true));
        });
    });
    cx.run_until_parked();

    // Active chain footer shows Profile Merge node without wrapping at 960px.
    let footer_bounds = cx.debug_bounds("profiles-active-chain").unwrap();
    let pmerge_bounds = cx.debug_bounds("chain-node-profile-merge").unwrap();
    let runtime_bounds = cx.debug_bounds("chain-node-runtime").unwrap();
    let core_bounds = cx.debug_bounds("chain-core-status").unwrap();
    assert!(
        footer_bounds.size.height <= gpui_kit::px(44.),
        "active-chain footer must stay single-line with Profile Merge node: {footer_bounds:?}"
    );
    assert!(
        (pmerge_bounds.top() - runtime_bounds.top()).abs() <= gpui_kit::px(2.)
            && runtime_bounds.right() <= core_bounds.left()
            && core_bounds.right() <= footer_bounds.right(),
        "Profile Merge node must fit cleanly inside 960px footer: pmerge={pmerge_bounds:?}, runtime={runtime_bounds:?}, core={core_bounds:?}, footer={footer_bounds:?}"
    );
    assert!(
        cx.debug_bounds("chain-node-profile-merge-active-dot")
            .is_some()
    );

    // 2) Clicking Preview dispatches PreviewProfileMergeConfig for this profile.
    click("preview-profile-merge", cx);
    let preview_req = rx
        .try_recv()
        .expect("PreviewProfileMergeConfig must be dispatched");
    assert!(matches!(
        &preview_req.request,
        UiRequest::Profile(AppCommand::PreviewProfileMergeConfig { id, yaml })
            if id == &main_id && yaml == loaded_yaml
    ));

    // 3) Returning to overview preserves dirty draft and re-opening restores it without reloading.
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.merge_editor.update(cx, |editor, cx| {
                editor.set_value("rules: []\n", window, cx);
            });
            view.refresh_inline_merge_dirty(cx);
            assert!(view.is_inline_profile_merge_dirty(&main_id, cx));
        });
    });
    cx.run_until_parked();
    click("profiles-back-overview", cx);
    assert!(cx.debug_bounds("profiles-overview").is_some());
    click("profile-action-merge", cx);
    assert!(
        rx.try_recv().is_err(),
        "stashed draft must restore without reloading"
    );
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).merge_editor.read(cx).value().as_str(),
            "rules: []\n"
        );
    });
}

#[gpui_kit::test]
fn profile_merge_actions_require_capability_and_fence_stale_save_responses(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, rx, cx) = setup(cx);
    let main_id = ProfileId::parse("dog1").unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.page = crate::ui::Page::Profiles;
            view.state.selected_profile = Some(main_id.clone());
            view.state.profiles = vec![
                Profile::new(
                    main_id.clone(),
                    "dog1",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
            ];
            cx.notify();
        });
    });
    cx.run_until_parked();

    // IPC v13 natively supports Profile Pipeline: load Profile Merge, initiate Save V1,
    // immediately edit to V2 and stash draft, then deliver the stale V1 save response:
    // V2 draft MUST NOT be wiped!
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.open_inline_profile_merge(main_id.clone(), window, cx);
        });
    });
    cx.run_until_parked();
    let load_req = rx.try_recv().expect("LoadProfileMergeConfig dispatched");
    let baseline_yaml = "rules: []\n";
    let v1_yaml =
        "rules:\n  - key: rules\n    op: prepend\n    items:\n      - DOMAIN,v1.example,DIRECT\n";
    let v2_yaml =
        "rules:\n  - key: rules\n    op: prepend\n    items:\n      - DOMAIN,v2.example,DIRECT\n";
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            deliver(
                view,
                response(
                    &load_req,
                    Ok(AppCommandOutput::ProfileMergeConfigYaml {
                        id: main_id.clone(),
                        yaml: baseline_yaml.into(),
                        enabled: None,
                    }),
                ),
                window,
                cx,
            );
            view.merge_editor
                .update(cx, |editor, cx| editor.set_value(v1_yaml, window, cx));
            view.refresh_inline_merge_dirty(cx);
            let save_req_id = view.dispatch_save_profile_merge(main_id.clone(), v1_yaml.into(), cx);
            assert!(save_req_id.is_some());

            // User immediately keeps editing to V2 and leaves overview (stashing V2).
            view.merge_editor
                .update(cx, |editor, cx| editor.set_value(v2_yaml, window, cx));
            view.refresh_inline_merge_dirty(cx);
            view.return_to_profile_overview(cx);
        });
    });
    cx.run_until_parked();
    let save_req = rx.try_recv().expect("SavePipelineConfig dispatched");
    assert!(matches!(
        &save_req.request,
        UiRequest::Profile(AppCommand::SavePipelineConfig { id: Some(id), .. }) if id == &main_id
    ));

    // Stale V1 save response arrives -> must preserve stashed V2 draft and advance baseline to V1.
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            deliver(
                view,
                response(&save_req, Ok(AppCommandOutput::None)),
                window,
                cx,
            );
            let draft = view
                .profiles_page
                .drafts
                .get(&super::ProfileDraftKey::ProfileMerge(main_id.clone()))
                .expect("newer stashed V2 draft must NOT be wiped by older V1 save response");
            assert_eq!(draft.content, v2_yaml);
            assert_eq!(draft.baseline, v1_yaml);

            // External PinConnectionRule marks conflict flag until reloaded.
            assert!(!view.has_profile_merge_external_conflict(&main_id));
            view.state.apply_profile(
                &AppCommand::PinConnectionRule {
                    request: crate::domain::PinRuleRequest {
                        match_kind: crate::domain::PinMatchKind::Domain,
                        pattern: "external-pin.example".into(),
                        target: "DIRECT".into(),
                    },
                },
                crate::domain::AppCommandResult {
                    output: AppCommandOutput::PinnedRule {
                        rule: "DOMAIN,external-pin.example,DIRECT".into(),
                        profile_id: Some(main_id.clone()),
                        enabled: Some(true),
                    },
                    summary: "Pinned".into(),
                },
            );
            assert!(
                view.has_profile_merge_external_conflict(&main_id),
                "external PinConnectionRule must flag Profile Merge conflict before overwrite"
            );
        });
    });
}

#[gpui_kit::test]
fn profiles_subpages_render_icon_only_back_button_without_text_label(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, _rx, cx) = setup(cx);
    let main_id = ProfileId::parse("main").unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1200.), gpui_kit::px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.page = crate::ui::Page::Profiles;
            view.state.selected_profile = Some(main_id.clone());
            view.state.profiles = vec![
                Profile::new(
                    main_id.clone(),
                    "Main",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
            ];
            cx.notify();
        });
    });
    cx.run_until_parked();

    let click = |selector: &'static str, cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds(selector).unwrap();
        cx.simulate_click(bounds.center(), gpui_kit::Modifiers::default());
        cx.run_until_parked();
    };

    for action_selector in [
        "profile-action-yaml",
        "profile-action-merge",
        "profile-action-merged",
    ] {
        click(action_selector, cx);
        let back_bounds = cx
            .debug_bounds("profiles-back-overview")
            .expect("inline subpage must render icon-only back button");
        assert!(
            back_bounds.size.width <= gpui_kit::px(32.),
            "back button on {action_selector} must be icon-only without text label: {back_bounds:?}"
        );
        click("profiles-back-overview", cx);
        assert!(cx.debug_bounds("profiles-overview").is_some());
    }
}

#[gpui_kit::test]
fn merge_editors_provide_independent_enable_switches_and_default_prepend_append_template(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, rx, cx) = setup(cx);
    let main_id = ProfileId::parse("main").unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1200.), gpui_kit::px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.page = crate::ui::Page::Profiles;
            view.state.selected_profile = Some(main_id.clone());
            view.state.merge_config_enabled = Some(false);
            view.state
                .profile_merge_enabled
                .insert(main_id.clone(), false);
            view.state.profiles = vec![
                Profile::new(
                    main_id.clone(),
                    "Main",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
            ];
            cx.notify();
        });
    });
    cx.run_until_parked();

    let click = |selector: &'static str, cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds(selector).unwrap();
        cx.simulate_click(bounds.center(), gpui_kit::Modifiers::default());
        cx.run_until_parked();
    };

    // 1) Open Global Merge -> empty "rules: []\n" pre-populates commented prepend/append example without dirtying.
    click("profiles-nav-merge", cx);
    let global_load = rx.try_recv().expect("GetMergeConfig dispatched");
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            deliver(
                view,
                response(
                    &global_load,
                    Ok(AppCommandOutput::MergeConfigYaml {
                        yaml: "rules: []\n".into(),
                        enabled: Some(false),
                    }),
                ),
                window,
                cx,
            );
            let editor_val = view.merge_editor.read(cx).value().to_string();
            assert!(editor_val.contains("prepend-rules:"));
            assert!(editor_val.contains("append-rules:"));
            assert!(
                !view.is_inline_merge_dirty(cx),
                "pre-populated merge template must not mark editor dirty"
            );
        });
    });
    cx.run_until_parked();

    assert!(cx.debug_bounds("chain-node-merge").is_some());
    assert!(cx.debug_bounds("chain-node-merge-active-dot").is_none());

    // Global Merge toolbar order matches Script toolbar: [Enabled Switch] -> [Preview] -> [Save].
    let global_switch = cx.debug_bounds("merge-enable-switch").unwrap();
    let global_preview = cx.debug_bounds("preview-merge").unwrap();
    let global_save = cx.debug_bounds("save-merge").unwrap();
    assert!(
        global_switch.right() < global_preview.left()
            && global_preview.right() < global_save.left(),
        "Global Merge toolbar must match Script order (switch -> preview -> save): switch={global_switch:?}, preview={global_preview:?}, save={global_save:?}"
    );

    // Toggling Global Merge Switch dispatches SetMergeEnabled immediately without saving YAML.
    click("merge-enable-switch", cx);
    let toggle_global_on = rx.try_recv().expect("SetMergeEnabled dispatched");
    assert!(matches!(
        toggle_global_on.request,
        UiRequest::Profile(AppCommand::SetMergeEnabled { enabled: true })
    ));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            deliver(
                view,
                response(&toggle_global_on, Ok(AppCommandOutput::None)),
                window,
                cx,
            );
            assert_eq!(view.state.merge_config_enabled, Some(true));
        });
    });
    let bg_global_refresh = rx
        .try_recv()
        .expect("SetMergeEnabled must trigger background GetPipelineConfig refresh");
    assert!(matches!(
        bg_global_refresh.request,
        UiRequest::Profile(AppCommand::GetPipelineConfig { id: None })
    ));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("chain-node-merge-active-dot").is_some(),
        "toggling Global Merge switch on must immediately light up the bottom pipeline dot"
    );

    // 2) Open Profile Merge -> empty "rules: []\n" pre-populates commented template without dirtying.
    click("profile-row-main", cx);
    click("profile-action-merge", cx);
    let pmerge_load = rx.try_recv().expect("GetProfileMergeConfig dispatched");
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            deliver(
                view,
                response(
                    &pmerge_load,
                    Ok(AppCommandOutput::ProfileMergeConfigYaml {
                        id: main_id.clone(),
                        yaml: "rules: []\n".into(),
                        enabled: Some(false),
                    }),
                ),
                window,
                cx,
            );
            let editor_val = view.merge_editor.read(cx).value().to_string();
            assert!(editor_val.contains("prepend-rules:"));
            assert!(editor_val.contains("append-rules:"));
            assert!(!view.is_inline_profile_merge_dirty(&main_id, cx));
            assert!(!view.has_profile_merge_external_conflict(&main_id));
        });
    });
    cx.run_until_parked();

    assert!(cx.debug_bounds("chain-node-profile-merge").is_some());
    assert!(
        cx.debug_bounds("chain-node-profile-merge-active-dot")
            .is_none()
    );

    // Profile Merge toolbar order matches Script toolbar: [Enabled Switch] -> [Preview] -> [Save].
    let profile_switch = cx.debug_bounds("profile-merge-enable-switch").unwrap();
    let profile_preview = cx.debug_bounds("preview-profile-merge").unwrap();
    let profile_save = cx.debug_bounds("save-profile-merge").unwrap();
    assert!(
        profile_switch.right() < profile_preview.left()
            && profile_preview.right() < profile_save.left(),
        "Profile Merge toolbar must match Script order (switch -> preview -> save): switch={profile_switch:?}, preview={profile_preview:?}, save={profile_save:?}"
    );

    // Toggling Profile Merge Switch dispatches SetProfileMergeEnabled immediately.
    click("profile-merge-enable-switch", cx);
    let toggle_profile_on = rx.try_recv().expect("SetProfileMergeEnabled dispatched");
    assert!(matches!(
        &toggle_profile_on.request,
        UiRequest::Profile(AppCommand::SetProfileMergeEnabled { id, enabled: true })
            if id == &main_id
    ));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            deliver(
                view,
                response(&toggle_profile_on, Ok(AppCommandOutput::None)),
                window,
                cx,
            );
            assert_eq!(view.state.profile_merge_enabled(&main_id), Some(true));
        });
    });
    let bg_profile_refresh = rx
        .try_recv()
        .expect("SetProfileMergeEnabled must trigger background GetPipelineConfig refresh");
    assert!(matches!(
        &bg_profile_refresh.request,
        UiRequest::Profile(AppCommand::GetPipelineConfig { id: Some(id) }) if id == &main_id
    ));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("chain-node-profile-merge-active-dot")
            .is_some(),
        "toggling Profile Merge switch on must immediately light up the bottom pipeline dot"
    );
}

#[gpui_kit::test]
fn undo_pinned_rule_refreshes_authoritative_off_state_and_preview_while_disabled_shows_note(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, rx, cx) = setup(cx);
    let main_id = ProfileId::parse("main").unwrap();
    let non_empty_draft = "prepend-rules:\n  - DOMAIN,kept-disabled.example,DIRECT\n";
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1200.), gpui_kit::px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state
                .daemon_capabilities
                .push(crate::ipc::protocol::PIN_ROUTE.into());
            view.state
                .daemon_capabilities
                .push(crate::ipc::protocol::MERGE_PREVIEW.into());
            view.state.page = crate::ui::Page::Profiles;
            view.state.selected_profile = Some(main_id.clone());
            view.state.merge_config_enabled = Some(false);
            view.state
                .profile_merge_enabled
                .insert(main_id.clone(), false);
            view.state.profiles = vec![
                Profile::new(
                    main_id.clone(),
                    "Main",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
            ];
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 1) Pin over previously-disabled non-empty Profile Merge, then Undo -> dispatches
    // GetProfileMergeConfig and restores switch to Off when authoritative enabled=Some(false) arrives.
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.apply_profile(
                &AppCommand::PinConnectionRule {
                    request: crate::domain::PinRuleRequest {
                        match_kind: crate::domain::PinMatchKind::Domain,
                        pattern: "pin.example".into(),
                        target: "DIRECT".into(),
                    },
                },
                crate::domain::AppCommandResult {
                    output: AppCommandOutput::PinnedRule {
                        rule: "DOMAIN,pin.example,DIRECT".into(),
                        profile_id: Some(main_id.clone()),
                        enabled: Some(true),
                    },
                    summary: "Pinned".into(),
                },
            );
            assert_eq!(view.state.profile_merge_enabled(&main_id), Some(true));
            view.dispatch(crate::ui::UiAction::UndoLastPinnedRule, cx);
        });
    });
    let undo_req = rx.try_recv().expect("UndoLastPinnedRule dispatched");
    while rx.try_recv().is_ok() {}
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            deliver(
                view,
                response(&undo_req, Ok(AppCommandOutput::None)),
                window,
                cx,
            );
        });
    });
    let refresh_req = rx
        .try_recv()
        .expect("UndoLastPinnedRule must refresh PipelineConfig");
    assert!(matches!(
        &refresh_req.request,
        UiRequest::Profile(AppCommand::GetPipelineConfig { id: Some(id) }) if id == &main_id
    ));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            deliver(
                view,
                response(
                    &refresh_req,
                    Ok(AppCommandOutput::PipelineConfig {
                        id: Some(main_id.clone()),
                        yaml: non_empty_draft.into(),
                        enabled: Some(false),
                        revision: "rev-after-undo".into(),
                        steps: Vec::new(),
                        warnings: Vec::new(),
                    }),
                ),
                window,
                cx,
            );
            assert_eq!(
                view.state.profile_merge_enabled(&main_id),
                Some(false),
                "authoritative enabled=Some(false) must restore switch to Off despite non-empty YAML"
            );
        });
    });
    cx.run_until_parked();

    // 2) Previewing Global Merge draft while switch is Off displays the disabled-switch preview note.
    let nav_merge = cx.debug_bounds("profiles-nav-merge").unwrap();
    cx.simulate_click(nav_merge.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let load_global = rx.try_recv().expect("GetMergeConfig dispatched");
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            deliver(
                view,
                response(
                    &load_global,
                    Ok(AppCommandOutput::MergeConfigYaml {
                        yaml: non_empty_draft.into(),
                        enabled: Some(false),
                    }),
                ),
                window,
                cx,
            );
            view.preview_merge_draft(main_id.clone(), window, cx);
        });
    });
    cx.run_until_parked();
    let preview_req = rx.try_recv().expect("PreviewMergeConfig dispatched");
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            deliver(
                view,
                response(
                    &preview_req,
                    Ok(AppCommandOutput::MergedProfileYaml {
                        id: main_id.clone(),
                        yaml: "rules:\n  - DOMAIN,kept-disabled.example,DIRECT\n".into(),
                    }),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("merge-preview-disabled-note").is_some(),
        "preview dialog must explain it previews as if enabled when switch is off"
    );
}

fn sample_node_entry(
    origin: &str,
    node_id: Option<&str>,
    node_ref: &str,
    name: &str,
    protocol: &str,
) -> crate::mcp::backend::McpNodePoolEntry {
    let source_label = match origin {
        "manual" => "Manual",
        "provider" => "Provider",
        _ => "Subscription",
    };
    crate::mcp::backend::McpNodePoolEntry {
        source: origin.to_owned(),
        source_label: source_label.to_owned(),
        origin: origin.to_owned(),
        node_id: node_id.map(str::to_owned),
        node_ref: node_ref.to_owned(),
        name: name.to_owned(),
        display_name: (origin == "manual").then(|| name.to_owned()),
        protocol: protocol.to_owned(),
        hidden: false,
        read_only: origin != "manual",
        tags: Vec::new(),
        profile_id: (origin != "manual").then(|| "sub_main".to_owned()),
        profile_name: (origin != "manual").then(|| "Airport Main".to_owned()),
        provider: (origin == "provider").then(|| "hk-provider".to_owned()),
        content_fp: (origin != "provider").then(|| "sha256:abcdef".to_owned()),
        endpoint_fp: (origin != "provider").then(|| format!("{protocol}:1.2.3.4:443")),
        proxy: None,
        delay_ms: None,
        metrics: None,
        references: Vec::new(),
        created_at: None,
        updated_at: None,
    }
}

#[gpui_kit::test]
fn profiles_topbar_subtab_switcher_and_nodepool_navigation(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.state.profiles = vec![
                Profile::new(
                    ProfileId::parse("main").unwrap(),
                    "Main",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
            ];
            v.state.selected_profile = Some(ProfileId::parse("main").unwrap());
            cx.notify();
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    // Default tab is Config: topbar renders [ 列表 | 节点池 ] and keeps master/detail + 7-stage pipeline.
    let topbar = cx.debug_bounds("profiles-topbar").unwrap();
    let cfg_tab = cx.debug_bounds("profiles-subtab-config").unwrap();
    let pool_tab = cx.debug_bounds("profiles-subtab-nodepool").unwrap();
    assert!(cfg_tab.top() >= topbar.top() && cfg_tab.bottom() <= topbar.bottom());
    assert!(pool_tab.top() >= topbar.top() && pool_tab.bottom() <= topbar.bottom());
    assert!(
        cfg_tab.right() <= pool_tab.left(),
        "Config subtab must sit immediately to the left of Node Pool subtab"
    );
    assert!(cx.debug_bounds("profiles-main-split").is_some());
    assert!(cx.debug_bounds("profiles-active-chain").is_some());
    assert!(cx.debug_bounds("profiles-nodepool-view").is_none());

    // Clicking Node Pool switches to full-width table, dispatches ListNodes, and hides bottom pipeline.
    cx.simulate_click(pool_tab.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();

    let dispatched: Vec<_> = rx.try_iter().collect();
    assert!(
        dispatched.iter().any(|env| matches!(
            &env.request,
            UiRequest::Profile(AppCommand::ListNodes {
                source,
                include_hidden: false,
                profile_id: None,
            }) if source == "all"
        )),
        "entering Node Pool subtab must dispatch AppCommand::ListNodes(source=\"all\")"
    );

    let pool_view = cx.debug_bounds("profiles-nodepool-view").unwrap();
    assert!(
        (pool_view.left() - topbar.left()).abs() <= gpui_kit::px(1.)
            && (pool_view.right() - topbar.right()).abs() <= gpui_kit::px(1.),
        "Node Pool view must span full 100% width without master rail"
    );
    assert!(cx.debug_bounds("profiles-main-split").is_none());
    assert!(cx.debug_bounds("profiles-active-chain").is_none());

    let refresh_btn = cx.debug_bounds("refresh-nodepool").unwrap();
    let delay_btn = cx.debug_bounds("nodepool-batch-delay").unwrap();
    let import_btn = cx.debug_bounds("nodepool-toggle-import").unwrap();
    assert!(
        refresh_btn.right() < delay_btn.left() && delay_btn.right() < import_btn.left(),
        "Node Pool topbar right actions must be ordered [Refresh] [Batch Delay] [Import Node]"
    );

    // Switching back to Config restores master/detail split and bottom pipeline strip.
    let cfg_tab = cx.debug_bounds("profiles-subtab-config").unwrap();
    cx.simulate_click(cfg_tab.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("profiles-main-split").is_some());
    assert!(cx.debug_bounds("profiles-active-chain").is_some());
    assert!(cx.debug_bounds("profiles-nodepool-view").is_none());
}

fn choose_menu_item(cx: &mut VisualTestContext, button: &'static str, steps: i32) {
    let trigger = cx.debug_bounds(button).unwrap();
    cx.simulate_click(trigger.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
    for _ in 0..steps.abs() {
        cx.simulate_keystrokes(if steps < 0 { "up" } else { "down" });
        cx.run_until_parked();
    }
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn nodepool_column_menu_persists_across_reopen_and_reset(cx: &mut TestAppContext) {
    use crate::config::FileSettingsStore;
    use crate::domain::{
        ApplicationSettings, ApplicationSettingsSnapshot, NodePoolColumnVisibility,
    };

    let directory = tempfile::tempdir().unwrap();
    let (view, rx, cx) = setup(cx);
    let mut initial = ApplicationSettings::default();
    initial.mitm_ui_prefs.columns.protocol = true;
    let load = |cx: &mut VisualTestContext, settings: ApplicationSettings| {
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.state.page = crate::ui::Page::Profiles;
                view.profiles_page.sub_tab = super::ProfilesSubTab::NodePool;
                view.profiles_page.node_pool = Default::default();
                view.state.application_settings = Some(ApplicationSettingsSnapshot {
                    settings,
                    data_directory: String::new(),
                    app_version: None,
                    network_scene_status: Default::default(),
                });
                cx.notify();
            });
        });
        cx.run_until_parked();
    };
    load(cx, initial.clone());
    while rx.try_recv().is_ok() {}

    let save_and_reopen = || {
        let UiRequest::Profile(AppCommand::UpdateApplicationSettings { settings }) =
            rx.try_recv().unwrap().request
        else {
            panic!("expected a settings update");
        };
        assert!(matches!(
            rx.try_recv().unwrap().request,
            UiRequest::Profile(AppCommand::GetApplicationSettings)
        ));
        FileSettingsStore::open(directory.path())
            .unwrap()
            .update(settings)
            .unwrap();
        FileSettingsStore::open(directory.path())
            .unwrap()
            .get()
            .clone()
    };

    assert!(cx.debug_bounds("nodepool-col-header-id").is_some());
    assert!(cx.debug_bounds("nodepool-col-header-name").is_some());
    assert!(cx.debug_bounds("nodepool-col-header-protocol").is_some());
    choose_menu_item(cx, "nodepool-columns", 1);
    assert!(!save_and_reopen().node_pool_columns.id);
    choose_menu_item(cx, "nodepool-columns", 2);
    assert!(!save_and_reopen().node_pool_columns.name);
    assert!(cx.debug_bounds("nodepool-col-header-protocol").is_some());
    choose_menu_item(cx, "nodepool-columns", 3);
    assert!(!save_and_reopen().node_pool_columns.protocol);
    choose_menu_item(cx, "nodepool-columns", 7);
    let saved = save_and_reopen();
    assert_eq!(
        saved.node_pool_columns,
        NodePoolColumnVisibility {
            id: false,
            name: false,
            protocol: false,
            delay: false,
            ..Default::default()
        }
    );
    assert_eq!(saved.mitm_ui_prefs, initial.mitm_ui_prefs);

    load(cx, saved);
    for col in [
        "nodepool-col-header-id",
        "nodepool-col-header-name",
        "nodepool-col-header-protocol",
        "nodepool-col-header-delay",
    ] {
        assert!(cx.debug_bounds(col).is_none());
    }
    assert!(
        rx.try_recv().is_err(),
        "loading preferences must not save them again"
    );

    choose_menu_item(cx, "nodepool-columns", -1);
    let reset = save_and_reopen();
    assert_eq!(reset, initial);
    load(cx, reset);
    for col in [
        "nodepool-col-header-id",
        "nodepool-col-header-name",
        "nodepool-col-header-protocol",
        "nodepool-col-header-delay",
    ] {
        assert!(cx.debug_bounds(col).is_some());
    }
}

#[gpui_kit::test]
fn nodepool_scrolls_variable_height_rows_and_selects_offscreen_nodes(cx: &mut TestAppContext) {
    use gpui_kit::{ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, point, px, size};

    let (view, _rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(size(px(1280.), px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.profiles_page.sub_tab = super::ProfilesSubTab::NodePool;
            v.state.nodes = (0..64)
                .map(|i| {
                    let id = format!("nd_{i}");
                    sample_node_entry("manual", Some(&id), &format!("manual:{id}"), &id, "ss")
                })
                .collect();
            v.state.nodes[0].tags = vec!["home".into()];
            v.state.nodes.push(sample_node_entry(
                "subscription",
                Some("abcd1234"),
                "sub:main:abcd1234",
                "Last",
                "ss",
            ));
            cx.notify();
        });
    });
    cx.run_until_parked();
    let first = cx.debug_bounds("nodepool-row-0").unwrap();
    let second = cx.debug_bounds("nodepool-row-1").unwrap();
    assert!(first.size.height > second.size.height);
    assert!(cx.debug_bounds("nodepool-row-64").is_none());

    let select_all = cx.debug_bounds("nodepool-select-all").unwrap();
    cx.simulate_click(select_all.center(), Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).profiles_page.node_pool.selected_refs.len(),
            65
        )
    });

    let position = cx.debug_bounds("nodepool-row-3").unwrap().center();
    cx.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), px(-5000.))),
        modifiers: Default::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("nodepool-row-0").is_none());
    let last = cx.debug_bounds("nodepool-check-64").unwrap();
    cx.simulate_click(last.center(), Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let selected = &view.read(cx).profiles_page.node_pool.selected_refs;
        assert_eq!(selected.len(), 64);
        assert!(!selected.contains("sub:main:abcd1234"));
    });

    let filter = cx.debug_bounds("nodepool-filter-subscription").unwrap();
    cx.simulate_click(filter.center(), Default::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("nodepool-row-0").is_some());
    assert!(cx.debug_bounds("nodepool-row-1").is_none());
}

#[gpui_kit::test]
fn nodepool_table_renders_origins_fixed_delay_hidden_toggle_and_delete_guard(
    cx: &mut TestAppContext,
) {
    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(760.)));

    let mut manual_ref = sample_node_entry(
        "manual",
        Some("nd_us_home"),
        "manual:nd_us_home",
        "US Residential",
        "socks5",
    );
    manual_ref.delay_ms = Some(123);
    manual_ref.tags = vec!["residential".into()];
    manual_ref.metrics = Some(crate::mcp::backend::McpNodeMetricsSummary {
        dialers: Vec::new(),
        revision: "0123456789abcdef".into(),
        ipv4: Some(crate::mcp::backend::McpIpFamilyObservation {
            ip: "104.28.41.91".into(),
            country: Some("United States".into()),
            country_code: Some("US".into()),
            region: Some("California".into()),
            city: Some("San Jose".into()),
            asn: Some("AS7922".into()),
            org: Some("Comcast".into()),
            ip_type: Some("residential".into()),
            probed_at: 1_766_904_000,
            provider_id: "ipinfo".into(),
        }),
        ipv6: None,
        delay_ms: Some(123),
        probed_at: 1_766_904_000,
        revision_stale: false,
    });
    manual_ref.references = vec![crate::mcp::backend::McpNodeReference {
        scope: "profile:main".into(),
        profile_id: Some("main".into()),
        profile_name: Some("Main".into()),
        pipeline_enabled: true,
        step_id: "stp-chatgpt".into(),
        step_name: "ChatGPT".into(),
        step_enabled: true,
    }];

    let manual_unref = sample_node_entry(
        "manual",
        Some("nd_jp_free"),
        "manual:nd_jp_free",
        "JP Landing",
        "vless",
    );

    let mut sub_stale = sample_node_entry(
        "subscription",
        Some("1111aaaa"),
        "sub:main:1111aaaa",
        "HK-IEPL-01",
        "ss",
    );
    sub_stale.delay_ms = Some(240);
    sub_stale.metrics = Some(crate::mcp::backend::McpNodeMetricsSummary {
        dialers: Vec::new(),
        revision: "fedcba9876543210".into(),
        ipv4: Some(crate::mcp::backend::McpIpFamilyObservation {
            ip: "203.0.113.10".into(),
            country: Some("Hong Kong".into()),
            country_code: Some("HK".into()),
            region: None,
            city: None,
            asn: Some("AS13335".into()),
            org: Some("Example DC".into()),
            ip_type: Some("datacenter".into()),
            probed_at: 1_766_900_000,
            provider_id: "ipinfo".into(),
        }),
        ipv6: None,
        delay_ms: Some(240),
        probed_at: 1_766_900_000,
        revision_stale: true,
    });

    let provider_ro = sample_node_entry(
        "provider",
        None,
        "provider:main:hk-provider:HK-P1",
        "HK-P1",
        "trojan",
    );

    let mut hidden_sub = sample_node_entry(
        "subscription",
        None,
        "sub:main:sha256:9999",
        "Expired-Traffic-Info",
        "ss",
    );
    hidden_sub.hidden = true;

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.profiles_page.sub_tab = super::ProfilesSubTab::NodePool;
            v.state.nodes_revision = 7;
            v.state.nodes_include_hidden = false;
            v.state.nodes = vec![manual_ref, manual_unref, sub_stale, provider_ro, hidden_sub];
            cx.notify();
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    // 4 visible rows, hidden node filtered out while nodes_include_hidden == false.
    assert!(cx.debug_bounds("nodepool-row-0").is_some());
    assert!(cx.debug_bounds("nodepool-row-1").is_some());
    assert!(cx.debug_bounds("nodepool-row-2").is_some());
    assert!(cx.debug_bounds("nodepool-row-3").is_some());
    assert!(cx.debug_bounds("nodepool-row-4").is_none());

    // Fixed 66px delay column width (zero horizontal jitter).
    let delay_bounds = cx.debug_bounds("nodepool-delay-0").unwrap();
    assert!(
        (delay_bounds.size.width - gpui_kit::px(super::nodepool::DELAY_COL_WIDTH)).abs()
            <= gpui_kit::px(0.5),
        "delay column must be locked to 66px, got {:?}",
        delay_bounds.size.width
    );

    // Stale revision telemetry pill appears on stale subscription row.
    assert!(cx.debug_bounds("nodepool-stale-2").is_some());

    // The last enabled action on an unreferenced manual node is Delete.
    choose_menu_item(cx, "nodepool-more-1", -1);
    assert!(
        matches!(
            rx.try_recv().expect("DeleteManualNode dispatched").request,
            UiRequest::Profile(AppCommand::DeleteManualNode { .. })
        ),
        "unreferenced manual node delete button must dispatch DeleteManualNode"
    );
    assert!(
        matches!(
            rx.try_recv()
                .expect("follow-up ListNodes dispatched after delete")
                .request,
            UiRequest::Profile(AppCommand::ListNodes {
                include_hidden: false,
                ..
            })
        ),
        "follow-up ListNodes after delete must keep include_hidden=false"
    );

    // Provider row is read-only: no delete button, and checkbox does not select it.
    assert!(cx.debug_bounds("nodepool-probe-readonly-3").is_some());
    let provider_check = cx.debug_bounds("nodepool-check-3").unwrap();
    cx.simulate_click(provider_check.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("nodepool-selection-bar").is_none(),
        "provider rows must not be selectable"
    );

    // Checking a non-provider row reveals contextual selection bar with Probe IP + Compose actions.
    let manual_check = cx.debug_bounds("nodepool-check-0").unwrap();
    cx.simulate_click(manual_check.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("nodepool-selection-bar").is_some());
    assert!(cx.debug_bounds("nodepool-probe-selected").is_some());
    assert!(cx.debug_bounds("nodepool-compose-selected").is_some());

    // Toggling "Show Hidden" dispatches ListNodes(include_hidden: true) and reveals row 4.
    let toggle_hidden = cx.debug_bounds("nodepool-toggle-hidden").unwrap();
    cx.simulate_click(toggle_hidden.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let hidden_req = rx
        .try_recv()
        .expect("toggling Show Hidden must dispatch ListNodes");
    assert!(matches!(
        &hidden_req.request,
        UiRequest::Profile(AppCommand::ListNodes {
            include_hidden: true,
            ..
        })
    ));
    assert!(cx.debug_bounds("nodepool-row-4").is_some());

    // Delete is disabled for referenced nodes, so Up skips it and selects Hide.
    choose_menu_item(cx, "nodepool-more-0", -1);
    assert!(matches!(
        rx.try_recv().unwrap().request,
        UiRequest::Profile(AppCommand::SetNodeHidden { hidden: true, .. })
    ));
    assert!(
        cx.debug_bounds("nodepool-selection-bar").is_none(),
        "hiding the only selected node must clear it from selection"
    );
}

#[gpui_kit::test]
fn nodepool_import_and_compose_dialogs_validate_and_close(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.profiles_page.sub_tab = super::ProfilesSubTab::NodePool;
            cx.notify();
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    // Open Import Node dialog via GPUI Kit native dialog layer and verify empty submission validation.
    let import_toggle = cx.debug_bounds("nodepool-toggle-import").unwrap();
    cx.simulate_click(import_toggle.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
    assert!(cx.debug_bounds("nodepool-import-dialog").is_some());
    assert!(cx.debug_bounds("nodepool-compose-dialog").is_none());

    let import_submit = cx.debug_bounds("nodepool-import-submit").unwrap();
    cx.simulate_click(import_submit.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("nodepool-dialog-error").is_some());
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
    assert!(rx.try_recv().is_err());

    let input = cx.debug_bounds("nodepool-import-content").unwrap();
    cx.simulate_click(input.center(), gpui_kit::Modifiers::default());
    cx.simulate_input("invalid-yaml");
    cx.run_until_parked();
    for _ in 0..2 {
        let button = cx.debug_bounds("nodepool-import-submit").unwrap();
        cx.simulate_click(button.center(), gpui_kit::Modifiers::default());
        cx.run_until_parked();
        let request = rx.try_recv().unwrap();
        assert!(
            matches!(&request.request, UiRequest::Profile(AppCommand::UpsertManualNode { yaml: Some(value), .. }) if value == "invalid-yaml")
        );
        while rx.try_recv().is_ok() {}
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                deliver(
                    v,
                    response(
                        &request,
                        Err(AppError::new(ErrorCode::ValidationFailed, "Invalid YAML")),
                    ),
                    window,
                    cx,
                );
            })
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("nodepool-dialog-error").is_some());
    }

    let import_cancel = cx.debug_bounds("nodepool-import-cancel").unwrap();
    cx.simulate_click(import_cancel.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
    assert!(cx.debug_bounds("nodepool-import-dialog").is_none());

    // Open Composed Profile dialog, validate empty name error, and close via Escape.
    let open_compose = cx.debug_bounds("nodepool-open-compose").unwrap();
    cx.simulate_click(open_compose.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
    assert!(cx.debug_bounds("nodepool-compose-dialog").is_some());
    assert!(cx.debug_bounds("nodepool-import-dialog").is_none());

    let compose_submit = cx.debug_bounds("nodepool-compose-submit").unwrap();
    cx.simulate_click(compose_submit.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("nodepool-dialog-error").is_some());
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
    assert!(rx.try_recv().is_err());

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
    assert!(cx.debug_bounds("nodepool-compose-dialog").is_none());
}

#[gpui_kit::test]
fn nodepool_detail_dialog_displays_metadata_redacted_yaml_and_reveals_secrets_on_demand(
    cx: &mut TestAppContext,
) {
    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(760.)));

    let mut manual = sample_node_entry(
        "manual",
        Some("nd_us_home"),
        "manual:nd_us_home",
        "US Residential",
        "socks5",
    );
    manual.proxy = Some(serde_json::json!({
        "name": "US Residential",
        "type": "socks5",
        "server": "1.2.3.4",
        "port": 1080,
        "password": "***"
    }));
    manual.references = vec![crate::mcp::backend::McpNodeReference {
        scope: "profile:main".into(),
        profile_id: Some("main".into()),
        profile_name: Some("Main".into()),
        pipeline_enabled: true,
        step_id: "stp-ai".into(),
        step_name: "AI Route".into(),
        step_enabled: true,
    }];

    let mut sub = sample_node_entry(
        "subscription",
        None,
        "sub:sub_main:sha256:abcdef123456",
        "Tokyo-SS",
        "ss",
    );
    sub.content_fp = Some("sha256:abcdef123456".into());
    sub.proxy = Some(serde_json::json!({
        "name": "Tokyo-SS",
        "type": "ss",
        "server": "jp.example.com",
        "port": 443,
        "password": "***"
    }));

    let provider = sample_node_entry(
        "provider",
        None,
        "provider:sub_main:hk-provider:HK-P1",
        "HK-P1",
        "trojan",
    );

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.profiles_page.sub_tab = super::ProfilesSubTab::NodePool;
            v.state.core_status = crate::ui::CoreStatus::Running;
            v.state.nodes = vec![manual, sub, provider];
            v.state.nodes_revision = 9;
            cx.notify();
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    // Row metadata renders recognizable IDs and specific subscription/provider sources.
    assert!(cx.debug_bounds("nodepool-id-0").is_some());
    assert!(cx.debug_bounds("nodepool-id-1").is_some());
    assert!(cx.debug_bounds("nodepool-source-1").is_some());
    assert!(cx.debug_bounds("nodepool-id-2").is_some());
    assert!(cx.debug_bounds("nodepool-source-2").is_some());

    // Clicking checkbox, delay, or disabled provider controls must NOT open detail dialog.
    for selector in [
        "nodepool-check-0",
        "nodepool-delay-0",
        "nodepool-probe-readonly-2",
        "nodepool-check-2",
    ] {
        let bounds = cx.debug_bounds(selector).unwrap();
        cx.simulate_click(bounds.center(), gpui_kit::Modifiers::default());
        cx.run_until_parked();
        assert!(
            !cx.update(|window, cx| window.has_active_dialog(cx)),
            "clicking {selector} must not bubble to open detail dialog"
        );
    }
    while rx.try_recv().is_ok() {}

    // Clicking manual node name opens Detail Dialog with redacted YAML and Show Secrets button.
    let manual_name = cx.debug_bounds("nodepool-name-0").unwrap();
    cx.simulate_click(manual_name.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
    assert!(cx.debug_bounds("nodepool-detail-dialog").is_some());
    assert!(cx.debug_bounds("nodepool-detail-yaml").is_some());
    let show_secrets = cx
        .debug_bounds("nodepool-detail-show-secrets")
        .expect("manual node detail must expose Show Secrets action");
    cx.simulate_click(show_secrets.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let reveal_req = rx
        .try_recv()
        .expect("Show Secrets must invoke MainView::request_node_yaml");
    assert!(matches!(
        reveal_req.request,
        UiRequest::Profile(AppCommand::GetNodeYaml { ref node_ref, ref name })
            if node_ref == "manual:nd_us_home" && name == "US Residential"
    ));

    // Close stacked plaintext dialog, then close detail dialog via Close button.
    cx.update(|window, cx| window.close_dialog(cx));
    cx.run_until_parked();
    let close_btn = cx.debug_bounds("nodepool-detail-close").unwrap();
    cx.simulate_click(close_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));

    // Clicking subscription row opens Detail Dialog and requests plaintext YAML with exact node_ref & name.
    let sub_name = cx.debug_bounds("nodepool-name-1").unwrap();
    cx.simulate_click(sub_name.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("nodepool-detail-dialog").is_some());
    assert!(cx.debug_bounds("nodepool-detail-yaml").is_some());
    let sub_secrets = cx.debug_bounds("nodepool-detail-show-secrets").unwrap();
    cx.simulate_click(sub_secrets.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let sub_reveal_req = rx
        .try_recv()
        .expect("subscription Show Secrets must dispatch GetNodeYaml");
    assert!(matches!(
        sub_reveal_req.request,
        UiRequest::Profile(AppCommand::GetNodeYaml { ref node_ref, ref name })
            if node_ref == "sub:sub_main:sha256:abcdef123456" && name == "Tokyo-SS"
    ));
    cx.update(|window, cx| {
        window.close_dialog(cx);
        window.close_dialog(cx);
    });
    cx.run_until_parked();
    assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));

    // The row menu opens the same read-only provider details.
    choose_menu_item(cx, "nodepool-more-2", 1);
    assert!(cx.debug_bounds("nodepool-detail-dialog").is_some());
    assert!(cx.debug_bounds("nodepool-detail-provider-notice").is_some());
    assert!(cx.debug_bounds("nodepool-detail-yaml").is_none());
    assert!(cx.debug_bounds("nodepool-detail-show-secrets").is_none());
    let close_btn = cx.debug_bounds("nodepool-detail-close").unwrap();
    cx.simulate_click(close_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));

    // Editing directly from the action menu must target the subscription, not the row index.
    choose_menu_item(cx, "nodepool-more-1", 2);
    assert!(matches!(
        rx.try_recv().unwrap().request,
        UiRequest::Profile(AppCommand::GetNodeYaml { ref node_ref, .. })
            if node_ref == "sub:sub_main:sha256:abcdef123456"
    ));
    assert!(cx.debug_bounds("nodepool-detail-dialog").is_none());
    cx.update(|window, cx| window.close_dialog(cx));
}

#[gpui_kit::test]
fn nodepool_full_yaml_dialog_edits_manual_in_place_and_subscription_as_cow_copy(
    cx: &mut TestAppContext,
) {
    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(760.)));

    let mut manual = sample_node_entry(
        "manual",
        Some("nd_us_home"),
        "manual:nd_us_home",
        "US Residential",
        "socks5",
    );
    manual.proxy = Some(serde_json::json!({
        "name": "US Residential",
        "type": "socks5",
        "server": "1.2.3.4",
        "port": 1080,
        "password": "***"
    }));

    // Subscription nodes may also carry a deterministic node_id; COW behavior must key off `origin`.
    let mut sub = sample_node_entry(
        "subscription",
        Some("nd_sub1234"),
        "sub:sub_main:sha256:abcdef123456",
        "Tokyo-SS",
        "ss",
    );
    sub.display_name = None;
    sub.content_fp = Some("sha256:abcdef123456".into());
    sub.proxy = Some(serde_json::json!({
        "name": "Tokyo-SS",
        "type": "ss",
        "server": "jp.example.com",
        "port": 443,
        "password": "***"
    }));

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.profiles_page.sub_tab = super::ProfilesSubTab::NodePool;
            v.state.nodes = vec![manual, sub];
            v.state.nodes_revision = 9;
            cx.notify();
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    // 1. Manual node: opens editable full YAML dialog without COW banner, reuses node_id in place,
    //    surfaces validation errors inline, and closes stacked dialogs on success.
    let manual_name = cx.debug_bounds("nodepool-name-0").unwrap();
    cx.simulate_click(manual_name.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let show_secrets = cx.debug_bounds("nodepool-detail-show-secrets").unwrap();
    cx.simulate_click(show_secrets.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let reveal_req = rx.try_recv().unwrap();
    assert!(cx.debug_bounds("nodepool-yaml-dialog").is_some());
    assert!(cx.debug_bounds("nodepool-yaml-cow-notice").is_none());

    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            deliver(
                v,
                response(
                    &reveal_req,
                    Ok(AppCommandOutput::NodeYaml(
                        "name: US Residential\ntype: socks5\nserver: 1.2.3.4\nport: 1080\npassword: real-manual-secret\n"
                            .into(),
                    )),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();

    let tags_bounds = cx.debug_bounds("nodepool-yaml-tags").unwrap();
    cx.simulate_click(tags_bounds.center(), gpui_kit::Modifiers::default());
    cx.simulate_input("residential, us");
    cx.run_until_parked();

    let save_bounds = cx.debug_bounds("nodepool-yaml-save").unwrap();
    cx.simulate_click(save_bounds.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let save_req = rx.try_recv().unwrap();
    assert!(matches!(
        &save_req.request,
        UiRequest::Profile(AppCommand::UpsertManualNode {
            node_id: Some(id),
            display_name: Some(name),
            tags: Some(tags),
            yaml: Some(yaml),
            expected_revision: Some(9),
            ..
        }) if id == "nd_us_home"
            && name == "US Residential"
            && tags == &["residential", "us"]
            && yaml.contains("real-manual-secret")
    ));
    while rx.try_recv().is_ok() {}

    // Error keeps dialog open and renders inline error alert.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            deliver(
                v,
                response(
                    &save_req,
                    Err(AppError::new(ErrorCode::ValidationFailed, "invalid port")),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("nodepool-yaml-error").is_some());
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));

    // Retry succeeds and closes both full-YAML and underlying detail dialogs.
    let save_bounds = cx.debug_bounds("nodepool-yaml-save").unwrap();
    cx.simulate_click(save_bounds.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let retry_req = rx.try_recv().unwrap();
    while rx.try_recv().is_ok() {}
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            deliver(
                v,
                response(
                    &retry_req,
                    Ok(AppCommandOutput::ManualNodeUpserted(Box::new(
                        crate::mcp::backend::McpNodeUpsertOutput {
                            node_id: "nd_us_home".into(),
                            node_ids: vec!["nd_us_home".into()],
                            revision: 10,
                            created: false,
                            reloaded_core: false,
                            count: 1,
                            node: serde_json::json!({"node_id": "nd_us_home"}),
                            nodes: vec![serde_json::json!({"node_id": "nd_us_home"})],
                            undo_snapshot_id: None,
                            summary: "Updated manual node".into(),
                        },
                    ))),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));

    // 2. Subscription node (even with node_id populated): shows COW notice and saves with node_id: None.
    let sub_name = cx.debug_bounds("nodepool-name-1").unwrap();
    cx.simulate_click(sub_name.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let show_secrets = cx.debug_bounds("nodepool-detail-show-secrets").unwrap();
    cx.simulate_click(show_secrets.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let sub_reveal_req = rx.try_recv().unwrap();
    assert!(cx.debug_bounds("nodepool-yaml-dialog").is_some());
    assert!(
        cx.debug_bounds("nodepool-yaml-cow-notice").is_some(),
        "subscription node full-YAML dialog must show COW copy notice"
    );

    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            deliver(
                v,
                response(
                    &sub_reveal_req,
                    Ok(AppCommandOutput::NodeYaml(
                        "name: Tokyo-SS\ntype: ss\nserver: jp.example.com\nport: 443\npassword: real-sub-secret\n"
                            .into(),
                    )),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();

    let tags_bounds = cx.debug_bounds("nodepool-yaml-tags").unwrap();
    cx.simulate_click(tags_bounds.center(), gpui_kit::Modifiers::default());
    cx.simulate_input("jp, copy");
    cx.run_until_parked();

    let save_bounds = cx.debug_bounds("nodepool-yaml-save").unwrap();
    cx.simulate_click(save_bounds.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let cow_req = rx.try_recv().unwrap();
    assert!(matches!(
        &cow_req.request,
        UiRequest::Profile(AppCommand::UpsertManualNode {
            node_id: None,
            display_name: Some(name),
            tags: Some(tags),
            yaml: Some(yaml),
            expected_revision: None,
            ..
        }) if name == "Tokyo-SS"
            && tags == &["jp", "copy"]
            && yaml.contains("real-sub-secret")
    ));
    while rx.try_recv().is_ok() {}

    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            deliver(
                v,
                response(
                    &cow_req,
                    Ok(AppCommandOutput::ManualNodeUpserted(Box::new(
                        crate::mcp::backend::McpNodeUpsertOutput {
                            node_id: "nd_newcopy1".into(),
                            node_ids: vec!["nd_newcopy1".into()],
                            revision: 11,
                            created: true,
                            reloaded_core: false,
                            count: 1,
                            node: serde_json::json!({"node_id": "nd_newcopy1"}),
                            nodes: vec![serde_json::json!({"node_id": "nd_newcopy1"})],
                            undo_snapshot_id: None,
                            summary: "Created manual node".into(),
                        },
                    ))),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
}

#[gpui_kit::test]
fn nodepool_compact_960x640_layout_fits_without_clipping(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));

    let manual = sample_node_entry(
        "manual",
        Some("nd_compact_1"),
        "manual:nd_compact_1",
        "Very Long Residential Manual Node Name For Narrow Window Test",
        "vless",
    );
    let sub = sample_node_entry(
        "subscription",
        None,
        "sub:sub_main:sha256:1234567890ab",
        "HK-IEPL-Premium-01",
        "ss",
    );
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.profiles_page.sub_tab = super::ProfilesSubTab::NodePool;
            v.state.nodes = vec![manual, sub];
            cx.notify();
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    let pool_bounds = cx.debug_bounds("profiles-nodepool-view").unwrap();
    let row0 = cx.debug_bounds("nodepool-row-0").unwrap();
    let delay0 = cx.debug_bounds("nodepool-delay-0").unwrap();
    let probe = cx.debug_bounds("nodepool-probe-row-0").unwrap();
    let more = cx.debug_bounds("nodepool-more-0").unwrap();

    assert!(
        (delay0.size.width - gpui_kit::px(super::nodepool::DELAY_COL_WIDTH)).abs()
            <= gpui_kit::px(0.5),
        "compact layout must keep delay column fixed at 66px"
    );
    assert!(
        delay0.right() <= pool_bounds.right()
            && probe.right() <= pool_bounds.right()
            && more.right() <= pool_bounds.right(),
        "compact 960x640 layout must not clip right-hand columns: pool={pool_bounds:?}, delay={delay0:?}, probe={probe:?}, more={more:?}"
    );
    assert!(
        (row0.right() - pool_bounds.right()).abs() <= gpui_kit::px(1.5),
        "row width must stay bounded to Node Pool viewport"
    );
}

#[test]
fn nodepool_subscription_color_hash_is_deterministic_spread_and_wcag_aa_in_both_themes() {
    use std::collections::HashSet;

    use crate::i18n::Lang;
    use gpui_kit::{Hsla, Rgba};

    use super::nodepool::{
        NodeSourceBadgeKind, SUBSCRIPTION_PALETTE_LEN, format_node_table_id,
        format_source_cell_display, subscription_color_key, subscription_hash,
        subscription_palette_index, subscription_palette_slot, subscription_pill_colors,
    };

    fn srgb_to_linear(channel: f32) -> f32 {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    }

    fn contrast_ratio(a: Hsla, b: Hsla) -> f32 {
        let ca = Rgba::from(a);
        let cb = Rgba::from(b);
        let la = 0.2126 * srgb_to_linear(ca.r)
            + 0.7152 * srgb_to_linear(ca.g)
            + 0.0722 * srgb_to_linear(ca.b);
        let lb = 0.2126 * srgb_to_linear(cb.r)
            + 0.7152 * srgb_to_linear(cb.g)
            + 0.0722 * srgb_to_linear(cb.b);
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    // Determinism: identical subscription keys always resolve to the same hash, slot, and colors.
    for key in ["sub_main", "主用的配置", "dog1", "Airport Main"] {
        assert_eq!(subscription_hash(key), subscription_hash(key));
        assert_eq!(
            subscription_palette_index(key),
            subscription_palette_index(key)
        );
        assert_eq!(
            subscription_pill_colors(key, false),
            subscription_pill_colors(key, false)
        );
        assert_eq!(
            subscription_pill_colors(key, true),
            subscription_pill_colors(key, true)
        );
    }

    // Distribution: distinct subscriptions spread cleanly across the curated palette.
    let sample_keys = [
        "主用的配置",
        "dog1",
        "sub_main",
        "Airport Main",
        "sub_hk",
        "sub_jp",
        "work-sub",
        "backup",
        "pro-1",
        "pro-2",
        "cat-cloud",
        "my-sub",
    ];
    let used_slots: HashSet<usize> = sample_keys
        .iter()
        .map(|key| subscription_palette_index(key))
        .collect();
    assert!(
        used_slots.len() >= 6,
        "distinct subscriptions should spread across palette slots, got {used_slots:?}"
    );

    // Every palette slot meets WCAG AA (>= 4.5:1) and stays softly desaturated in both themes.
    assert!((8..=10).contains(&SUBSCRIPTION_PALETTE_LEN));
    for slot in 0..SUBSCRIPTION_PALETTE_LEN {
        for dark in [false, true] {
            let colors = subscription_palette_slot(slot, dark);
            let ratio = contrast_ratio(colors.fg, colors.bg);
            assert!(
                ratio >= 4.5,
                "slot {slot} (dark={dark}) must meet WCAG AA contrast, got {ratio:.2}"
            );
            assert!(
                colors.fg.s <= 0.72,
                "slot {slot} (dark={dark}) must avoid harsh neon saturation, got s={:.2}",
                colors.fg.s
            );
            assert_ne!(colors.bg, colors.border);
            assert_ne!(colors.fg, colors.bg);
        }
    }

    // ID column & Source column display formatting across manual, subscription, and provider rows.
    let manual = sample_node_entry(
        "manual",
        Some("nd_us_home"),
        "manual:nd_us_home",
        "US Residential",
        "hysteria2",
    );
    assert_eq!(format_node_table_id(&manual).as_deref(), Some("nd_us_ho"));
    assert_eq!(subscription_color_key(&manual), None);
    let manual_en = format_source_cell_display(&manual, Lang::En);
    assert_eq!(manual_en.kind, NodeSourceBadgeKind::Manual);
    assert_eq!(manual_en.label, "Manual");
    let manual_zh = format_source_cell_display(&manual, Lang::ZhCn);
    assert_eq!(manual_zh.kind, NodeSourceBadgeKind::Manual);
    assert_eq!(manual_zh.label, "手动");

    let mut sub = sample_node_entry(
        "subscription",
        Some("a1b2c3d4"),
        "sub:sub_main:a1b2c3d4",
        "Tokyo-AnyTLS",
        "anytls",
    );
    sub.profile_name = Some("主用的配置".into());
    assert_eq!(format_node_table_id(&sub).as_deref(), Some("a1b2c3d4"));
    assert_eq!(subscription_color_key(&sub), Some("sub_main"));
    let sub_zh = format_source_cell_display(&sub, Lang::ZhCn);
    assert_eq!(
        sub_zh.kind,
        NodeSourceBadgeKind::Subscription {
            color_key: "sub_main".into()
        }
    );
    assert_eq!(sub_zh.label, "主用的配置");
    assert_eq!(sub_zh.tooltip.as_deref(), Some("订阅 · 主用的配置"));
    let sub_en = format_source_cell_display(&sub, Lang::En);
    assert_eq!(sub_en.tooltip.as_deref(), Some("Subscription · 主用的配置"));

    // Subscription without profile_id falls back to profile_name for deterministic color key,
    // and strips sha256: prefix when deriving the 8-char table ID from node_ref.
    let mut sub_fallback = sample_node_entry(
        "subscription",
        None,
        "sub:dog1:sha256:abcdef123456",
        "SG-01",
        "vless",
    );
    sub_fallback.profile_id = None;
    sub_fallback.profile_name = Some("dog1".into());
    assert_eq!(
        format_node_table_id(&sub_fallback).as_deref(),
        Some("abcdef12")
    );
    assert_eq!(subscription_color_key(&sub_fallback), Some("dog1"));

    // Read-only provider node without an 8-char pool ID yields None (rendered as muted `—`).
    let provider = sample_node_entry(
        "provider",
        None,
        "provider:sub_main:hk-provider:HK-P1",
        "HK-Mieru",
        "mieru",
    );
    assert_eq!(format_node_table_id(&provider), None);
    assert_eq!(subscription_color_key(&provider), None);
    let provider_en = format_source_cell_display(&provider, Lang::En);
    assert_eq!(provider_en.kind, NodeSourceBadgeKind::Provider);
    assert_eq!(provider_en.label, "Provider · hk-provider");
    assert_eq!(
        provider_en.tooltip.as_deref(),
        Some("Provider · hk-provider · Airport Main")
    );
}

#[gpui_kit::test]
fn nodepool_redesigned_columns_render_id_name_source_and_align_1to1_at_wide_and_960px(
    cx: &mut TestAppContext,
) {
    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));

    let manual = sample_node_entry(
        "manual",
        Some("nd_us_home"),
        "manual:nd_us_home",
        "US Residential",
        "hysteria2",
    );
    let mut sub = sample_node_entry(
        "subscription",
        Some("a1b2c3d4"),
        "sub:sub_main:a1b2c3d4",
        "Tokyo-AnyTLS",
        "anytls",
    );
    sub.profile_name = Some("主用的配置".into());
    sub.delay_ms = Some(1175);
    sub.metrics = Some(serde_json::from_value(serde_json::json!({
        "revision": "sample", "probed_at": 1, "revision_stale": false,
        "ipv4": {"ip": "198.51.100.123", "country_code": "US", "ip_type": "residential",
                 "asn": "AS64500", "org": "Example Network Services", "probed_at": 1, "provider_id": "sample"},
        "ipv6": {"ip": "2001:db8::1", "probed_at": 1, "provider_id": "sample"}
    })).unwrap());
    let provider = sample_node_entry(
        "provider",
        None,
        "provider:sub_main:hk-provider:HK-P1",
        "HK-Mieru",
        "mieru",
    );

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.profiles_page.sub_tab = super::ProfilesSubTab::NodePool;
            v.state.core_status = crate::ui::CoreStatus::Running;
            v.state.nodes = vec![manual, sub, provider];
            cx.notify();
        });
    });

    use gpui_kit::component::theme::ThemeMode;
    for (width, height, mode) in [
        (1280., 800., ThemeMode::Light),
        (1280., 800., ThemeMode::Dark),
        (960., 640., ThemeMode::Light),
        (960., 640., ThemeMode::Dark),
        (994., 720., ThemeMode::Light),
    ] {
        let is_wide = width >= 1280.;
        cx.simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(height)));
        cx.update(|_, cx| {
            crate::appearance::apply(mode, cx);
            view.update(cx, |_, cx| cx.notify());
        });
        cx.run_until_parked();
        while rx.try_recv().is_ok() {}

        let pool_bounds = cx.debug_bounds("profiles-nodepool-view").unwrap();
        assert!(cx.debug_bounds("nodepool-col-header-id").is_some());
        assert!(cx.debug_bounds("nodepool-col-header-references").is_none());
        assert!(
            cx.debug_bounds("nodepool-name-cell-1").unwrap().size.width
                >= gpui_kit::px(if is_wide { 190. } else { 128. })
        );
        assert!(cx.debug_bounds("nodepool-ip-1").unwrap().size.width >= gpui_kit::px(96.));
        assert!(cx.debug_bounds("nodepool-probe-row-1").is_some());
        let heading = cx.debug_bounds("nodepool-delay-heading").unwrap();
        for key in ["nodepool-delay-value-0", "nodepool-delay-value-1"] {
            let value = cx.debug_bounds(key).unwrap();
            assert!(
                (value.right() - heading.right()).abs() <= gpui_kit::px(0.5),
                "{value:?} vs {heading:?}"
            );
        }
        let toolbar = cx.debug_bounds("nodepool-filter-toolbar").unwrap();
        assert!(toolbar.size.height <= gpui_kit::px(46.), "{toolbar:?}");
        let columns = cx.debug_bounds("nodepool-columns").unwrap();
        for key in ["nodepool-open-compose", "nodepool-ip-provider-indicator"] {
            let tool = cx.debug_bounds(key).unwrap();
            assert_eq!(tool.top(), columns.top());
            assert_eq!(tool.size.height, columns.size.height);
            if !is_wide {
                assert_eq!(tool.size.width, columns.size.width);
            }
        }
        choose_menu_item(cx, "nodepool-columns", 6);
        let h_protocol = cx.debug_bounds("nodepool-col-header-protocol").unwrap();
        let h_id = cx
            .debug_bounds("nodepool-col-header-id")
            .expect("ID column header must render");
        let h_name = cx
            .debug_bounds("nodepool-col-header-name")
            .expect("Node Name column header must render");
        let h_source = cx
            .debug_bounds("nodepool-col-header-source")
            .expect("Source column header must render");
        let h_exit = cx
            .debug_bounds("nodepool-col-header-exit")
            .expect("Exit column header must render");
        let h_refs = cx
            .debug_bounds("nodepool-col-header-references")
            .expect("References column header must render");
        let h_delay = cx
            .debug_bounds("nodepool-col-header-delay")
            .expect("Delay column header must render");
        let h_actions = cx
            .debug_bounds("nodepool-col-header-actions")
            .expect("Actions column header must render");

        // Column order: ID -> Node -> Protocol -> Source -> Exit -> References -> Delay -> Actions.
        assert!(h_id.right() <= h_name.left());
        assert!(h_name.right() <= h_protocol.left());
        assert!(h_protocol.right() <= h_source.left());
        assert!(h_source.right() <= h_exit.left());
        assert!(h_exit.right() <= h_refs.left());
        assert!(h_refs.right() <= h_delay.left());
        assert!(h_delay.right() <= h_actions.left());
        assert!(
            h_actions.right() <= pool_bounds.right(),
            "headers must not clip at {width}x{height}"
        );

        if is_wide {
            assert!(
                (h_id.size.width - gpui_kit::px(super::nodepool::ID_COL_WIDTH)).abs()
                    <= gpui_kit::px(0.5)
            );
            assert!(
                (h_source.size.width - gpui_kit::px(super::nodepool::SOURCE_COL_WIDTH)).abs()
                    <= gpui_kit::px(0.5)
            );
            assert!(
                (h_delay.size.width - gpui_kit::px(super::nodepool::DELAY_COL_WIDTH)).abs()
                    <= gpui_kit::px(0.5)
            );
        }

        struct RowSelectors {
            row: &'static str,
            id_cell: &'static str,
            id_badge: &'static str,
            name_cell: &'static str,
            name: &'static str,
            protocol: &'static str,
            source_cell: &'static str,
            source: &'static str,
            exit_cell: &'static str,
            refs_cell: &'static str,
            delay_cell: &'static str,
            actions_cell: &'static str,
        }

        const ROWS: [RowSelectors; 3] = [
            RowSelectors {
                row: "nodepool-row-0",
                id_cell: "nodepool-id-cell-0",
                id_badge: "nodepool-id-0",
                name_cell: "nodepool-name-cell-0",
                name: "nodepool-name-0",
                protocol: "nodepool-protocol-0",
                source_cell: "nodepool-source-cell-0",
                source: "nodepool-source-0",
                exit_cell: "nodepool-exit-cell-0",
                refs_cell: "nodepool-refs-cell-0",
                delay_cell: "nodepool-delay-cell-0",
                actions_cell: "nodepool-actions-cell-0",
            },
            RowSelectors {
                row: "nodepool-row-1",
                id_cell: "nodepool-id-cell-1",
                id_badge: "nodepool-id-1",
                name_cell: "nodepool-name-cell-1",
                name: "nodepool-name-1",
                protocol: "nodepool-protocol-1",
                source_cell: "nodepool-source-cell-1",
                source: "nodepool-source-1",
                exit_cell: "nodepool-exit-cell-1",
                refs_cell: "nodepool-refs-cell-1",
                delay_cell: "nodepool-delay-cell-1",
                actions_cell: "nodepool-actions-cell-1",
            },
            RowSelectors {
                row: "nodepool-row-2",
                id_cell: "nodepool-id-cell-2",
                id_badge: "nodepool-id-2",
                name_cell: "nodepool-name-cell-2",
                name: "nodepool-name-2",
                protocol: "nodepool-protocol-2",
                source_cell: "nodepool-source-cell-2",
                source: "nodepool-source-2",
                exit_cell: "nodepool-exit-cell-2",
                refs_cell: "nodepool-refs-cell-2",
                delay_cell: "nodepool-delay-cell-2",
                actions_cell: "nodepool-actions-cell-2",
            },
        ];

        for (idx, sel) in ROWS.iter().enumerate() {
            let row = cx.debug_bounds(sel.row).unwrap();
            assert!(
                row.size.height <= gpui_kit::px(60.),
                "row {idx} at {width}x{height} must stay compact without 3rd-line wrapping: {row:?}"
            );

            let col_pairs = [
                ("id", sel.id_cell, h_id),
                ("name", sel.name_cell, h_name),
                ("protocol", sel.protocol, h_protocol),
                ("source", sel.source_cell, h_source),
                ("exit", sel.exit_cell, h_exit),
                ("refs", sel.refs_cell, h_refs),
                ("delay", sel.delay_cell, h_delay),
                ("actions", sel.actions_cell, h_actions),
            ];
            for (col_key, cell_selector, header_bounds) in col_pairs {
                let cell = cx
                    .debug_bounds(cell_selector)
                    .unwrap_or_else(|| panic!("missing cell {cell_selector}"));
                assert!(
                    (cell.origin.x - header_bounds.origin.x).abs() <= gpui_kit::px(0.5),
                    "row {idx} col {col_key} left misaligned at {width}x{height}: cell={cell:?}, header={header_bounds:?}"
                );
                assert!(
                    (cell.size.width - header_bounds.size.width).abs() <= gpui_kit::px(0.5),
                    "row {idx} col {col_key} width misaligned at {width}x{height}: cell={cell:?}, header={header_bounds:?}"
                );
            }

            // Col 1: single-line non-wrapping ID badge / muted em-dash inside ID cell.
            let id_cell = cx.debug_bounds(sel.id_cell).unwrap();
            let id_badge = cx.debug_bounds(sel.id_badge).unwrap();
            assert!(
                id_badge.size.height <= gpui_kit::px(22.),
                "row {idx} ID must stay single-line: {id_badge:?}"
            );
            assert!(
                id_badge.left() >= id_cell.left() - gpui_kit::px(0.5)
                    && id_badge.right() <= id_cell.right() + gpui_kit::px(0.5),
                "row {idx} ID badge must stay inside ID column"
            );

            // Name is independent of the protocol column.
            let name_cell = cx.debug_bounds(sel.name_cell).unwrap();
            let name_el = cx.debug_bounds(sel.name).unwrap();
            assert!(
                name_el.left() >= name_cell.left() - gpui_kit::px(0.5)
                    && name_el.right() <= name_cell.right() + gpui_kit::px(0.5),
                "row {idx} name must stay inside Name column"
            );

            // Col 3: Manual / Subscription / Provider pill inside Source column.
            let source_cell = cx.debug_bounds(sel.source_cell).unwrap();
            let source_el = cx.debug_bounds(sel.source).unwrap();
            assert!(
                source_el.left() >= source_cell.left() - gpui_kit::px(0.5)
                    && source_el.right() <= source_cell.right() + gpui_kit::px(0.5),
                "row {idx} source pill must stay inside Source column"
            );
        }
        choose_menu_item(cx, "nodepool-columns", -1);
        assert!(cx.debug_bounds("nodepool-id-cell-0").is_some());
        assert!(cx.debug_bounds("nodepool-refs-cell-0").is_none());
    }
}

#[test]
fn nodepool_filter_cache_reuses_sources_and_refreshes_selection_and_metrics() {
    use super::nodepool::{NodePoolState, NodeSourceFilter};
    let mut pool = NodePoolState::default();
    let mut manual = sample_node_entry("manual", Some("exit"), "manual:exit", "Exit", "ss");
    manual.tags.push("Home".into());
    let mut sub = sample_node_entry("subscription", Some("hk"), "sub:main:hk", "HK", "ss");
    sub.hidden = true;
    sub.metrics = Some(
        serde_json::from_value(serde_json::json!({
            "revision": "sample", "probed_at": 1, "revision_stale": false,
            "ipv6": {"ip": "2001:db8::1", "asn": "AS64500", "city": "Hong Kong",
                     "probed_at": 1, "provider_id": "sample"}
        }))
        .unwrap(),
    );
    let nodes = [manual, sub];
    let (rows, hidden, selected) = pool.filtered_nodes(&nodes, 1, false, "  HOME ");
    assert_eq!((&rows.indices[..], hidden, selected), (&[0][..], 1, 0));
    pool.selected_refs.insert("manual:exit".into());
    pool.source_filter = NodeSourceFilter::Subscription;
    assert!(
        pool.filtered_nodes(&nodes, 1, false, "home")
            .0
            .indices
            .is_empty()
    );
    pool.source_filter = NodeSourceFilter::All;
    let (again, _, selected) = pool.filtered_nodes(&nodes, 1, false, "home");
    assert!(Rc::ptr_eq(&rows, &again));
    assert_eq!(selected, 1);
    assert_eq!(
        pool.filtered_nodes(&nodes, 1, true, " as64500 ").0.indices,
        [1]
    );
    assert_eq!(
        pool.filtered_nodes(&nodes, 1, true, "DB8::1").0.indices,
        [1]
    );
    assert!(
        pool.filtered_nodes(&nodes, 1, false, "DB8::1")
            .0
            .indices
            .is_empty()
    );
    let mut refreshed = nodes.clone();
    refreshed[0].tags.clear();
    assert_eq!(pool.filtered_nodes(&nodes, 1, false, "home").0.indices, [0]);
    assert!(
        pool.filtered_nodes(&refreshed, 1, false, "home")
            .0
            .indices
            .is_empty()
    );
    refreshed[0].tags.push("Home".into());
    assert_eq!(
        pool.filtered_nodes(&refreshed, 2, false, "home").0.indices,
        [0]
    );
}

#[test]
fn nodepool_pure_helpers_parse_uri_yaml_tags_and_search() {
    use super::nodepool::{
        NodeSourceFilter, effective_node_name, extract_node_address, format_node_redacted_yaml,
        format_node_short_id, format_node_source, matches_search, matches_source_filter,
        parse_tags_csv, split_import_input,
    };

    assert_eq!(split_import_input("   "), (None, None));
    assert_eq!(
        split_import_input("socks5://u:p@1.2.3.4:1080#US: Home"),
        (Some("socks5://u:p@1.2.3.4:1080#US: Home".into()), None)
    );
    assert_eq!(
        split_import_input("type: socks5\nserver: 1.2.3.4\nport: 1080"),
        (
            None,
            Some("type: socks5\nserver: 1.2.3.4\nport: 1080".into())
        )
    );
    let yaml_list = "- name: A\n  type: ss\n  server: 1.1.1.1\n  port: 443\n- name: B\n  type: vless\n  server: 2.2.2.2\n  port: 443";
    assert_eq!(
        split_import_input(yaml_list),
        (None, Some(yaml_list.into()))
    );
    assert_eq!(
        parse_tags_csv("residential, us， residential,  ai "),
        vec!["residential", "us", "ai"]
    );

    let mut entry = sample_node_entry(
        "manual",
        Some("nd_1"),
        "manual:nd_1",
        "SOCKS5 · 1.2.3.4:1080",
        "socks5",
    );
    entry.display_name = None;
    assert_eq!(effective_node_name(&entry), "SOCKS5 · 1.2.3.4:1080");
    entry.display_name = Some("US Home".into());
    assert_eq!(effective_node_name(&entry), "US Home");
    assert_eq!(format_node_short_id(&entry), "nd_1");
    assert_eq!(format_node_source(&entry), None);
    assert_eq!(extract_node_address(&entry).as_deref(), Some("1.2.3.4:443"));
    entry.proxy = Some(serde_json::json!({
        "type": "vless",
        "server": "2001:db8::1",
        "port": 443
    }));
    assert_eq!(
        extract_node_address(&entry).as_deref(),
        Some("[2001:db8::1]:443")
    );
    assert!(
        format_node_redacted_yaml(&entry)
            .unwrap()
            .contains("server: 2001:db8::1")
    );

    let mut sub = sample_node_entry(
        "subscription",
        Some("abcdef12"),
        "sub:sub_main:abcdef12",
        "HK-01",
        "ss",
    );
    sub.content_fp = Some("sha256:abcdef123456".into());
    assert_eq!(format_node_short_id(&sub), "abcdef12");
    assert_eq!(format_node_source(&sub).as_deref(), Some("Airport Main"));

    let provider = sample_node_entry(
        "provider",
        None,
        "provider:sub_main:hk-provider:HK-P1",
        "HK-P1",
        "trojan",
    );
    assert_eq!(
        format_node_short_id(&provider),
        "provider:sub_main:hk-provider:HK-P1"
    );
    assert_eq!(
        format_node_source(&provider).as_deref(),
        Some("hk-provider · Airport Main")
    );
    assert_eq!(extract_node_address(&provider), None);
    assert_eq!(format_node_redacted_yaml(&provider), None);

    assert!(matches_source_filter("manual", NodeSourceFilter::All));
    assert!(matches_source_filter("manual", NodeSourceFilter::Manual));
    assert!(!matches_source_filter("manual", NodeSourceFilter::Provider));
    assert!(matches_search(&entry, "socks5"));
    assert!(matches_search(&entry, "us home"));
    assert!(matches_search(&entry, "nd_1"));
    assert!(matches_search(&sub, "abcdef12"));
    assert!(matches_search(&sub, "sub_main"));
    assert!(!matches_search(&entry, "AS99999"));

    use super::sheets::resolve_edited_display_name;
    assert_eq!(
        resolve_edited_display_name("New Name", "Old Name", "name: Old Name\ntype: ss\n")
            .as_deref(),
        Some("New Name")
    );
    assert_eq!(
        resolve_edited_display_name("Old Name", "Old Name", "name: YAML Renamed\ntype: ss\n"),
        None
    );
    assert_eq!(
        resolve_edited_display_name("Old Name", "Old Name", "type: ss\nserver: 1.1.1.1\n")
            .as_deref(),
        Some("Old Name")
    );
    assert_eq!(
        resolve_edited_display_name("   ", "Old Name", "name: FromYAML\ntype: ss\n"),
        None
    );
}

#[gpui_kit::test]
fn nodepool_subscription_nodes_remain_selectable_probable_and_delay_testable_while_provider_stays_readonly(
    cx: &mut TestAppContext,
) {
    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(760.)));

    let sub_node = sample_node_entry(
        "subscription",
        Some("a1b2c3d4"),
        "sub:airport:a1b2c3d4",
        "Tokyo-SS",
        "ss",
    );
    assert!(
        sub_node.read_only,
        "daemon returns read_only=true for subscription nodes"
    );
    let mut provider_node = sample_node_entry(
        "provider",
        None,
        "provider:airport:hk:HK-01",
        "HK-01",
        "trojan",
    );
    provider_node.read_only = true;

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.profiles_page.sub_tab = super::ProfilesSubTab::NodePool;
            v.state.core_status = crate::ui::CoreStatus::Running;
            v.state.nodes = vec![sub_node, provider_node];
            v.state.nodes_revision = 5;
            cx.notify();
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    // Subscription node (row 0) renders Probe IP button & interactive checkbox + delay button.
    let sub_check = cx
        .debug_bounds("nodepool-check-0")
        .expect("subscription checkbox must render");
    cx.simulate_click(sub_check.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(
            view.read(cx)
                .profiles_page
                .node_pool
                .selected_refs
                .contains("sub:airport:a1b2c3d4"),
            "subscription node must be selectable despite daemon read_only=true"
        );
    });

    let batch = cx.debug_bounds("nodepool-batch-delay").unwrap();
    cx.simulate_click(batch.center(), Default::default());
    cx.run_until_parked();
    let request = rx.try_recv().unwrap();
    assert!(matches!(&request.request,
        UiRequest::Profile(AppCommand::TestNodeDelay {node_refs, ..}) if node_refs == &["sub:airport:a1b2c3d4"]));
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            deliver(
                v,
                response(&request, Err(AppError::new(ErrorCode::Conflict, "busy"))),
                window,
                cx,
            );
            v.pump_node_delay_batch(cx);
            assert!(v.profiles_page.node_pool.delay_progress().is_none());
        });
    });
    cx.run_until_parked();

    let sub_probe = cx
        .debug_bounds("nodepool-probe-row-0")
        .expect("subscription node must expose Exit Profile Probe IP button");
    cx.simulate_click(sub_probe.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let probe_req = rx
        .try_recv()
        .expect("ProbeNodeIp must be dispatched for subscription node");
    assert!(matches!(
        probe_req.request,
        UiRequest::Profile(AppCommand::ProbeNodeIp { ref node_refs, .. })
            if node_refs == &["sub:airport:a1b2c3d4"]
    ));

    choose_menu_item(cx, "nodepool-columns", 7);
    assert!(cx.debug_bounds("nodepool-delay-0").is_none());
    let sub_delay = cx
        .debug_bounds("nodepool-test-row-0")
        .expect("subscription node must expose Delay test button");
    cx.simulate_click(sub_delay.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let delay_req = rx
        .try_recv()
        .expect("TestNodeDelay must be dispatched for subscription node");
    assert!(matches!(
        delay_req.request,
        UiRequest::Profile(AppCommand::TestNodeDelay { ref node_refs, .. })
            if node_refs == &["sub:airport:a1b2c3d4"]
    ));

    // Provider node (row 1) allows native provider delay testing when core is online,
    // while remaining strictly read-only for Probe IP and batch selection.
    let prov_delay = cx
        .debug_bounds("nodepool-test-row-1")
        .expect("provider node must expose Delay test button");
    cx.simulate_click(prov_delay.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let prov_delay_req = rx
        .try_recv()
        .expect("TestNodeDelay must be dispatched for online provider node");
    assert!(matches!(
        prov_delay_req.request,
        UiRequest::Profile(AppCommand::TestNodeDelay { ref node_refs, .. })
            if node_refs == &["provider:airport:hk:HK-01"]
    ));

    assert!(
        cx.debug_bounds("nodepool-probe-row-1").is_none(),
        "provider node must not render Probe IP button"
    );
    let prov_check = cx.debug_bounds("nodepool-check-1").unwrap();
    cx.simulate_click(prov_check.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(
            !view
                .read(cx)
                .profiles_page
                .node_pool
                .selected_refs
                .contains("provider:airport:hk:HK-01"),
            "provider node must remain unselectable"
        );
    });
}

#[gpui_kit::test]
fn nodepool_hidden_preference_hidden_count_and_loading_probe_error_states(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(760.)));

    // 1) Deliver NodesList with include_hidden=false and hidden_filtered_count=2.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.profiles_page.sub_tab = super::ProfilesSubTab::NodePool;
            v.state.nodes_include_hidden = false;
            v.state.apply_profile(
                &AppCommand::ListNodes {
                    source: "all".into(),
                    include_hidden: false,
                    profile_id: None,
                },
                AppCommandResult {
                    output: AppCommandOutput::NodesList(crate::mcp::backend::McpNodesListOutput {
                        revision: 3,
                        source: "all".into(),
                        include_hidden: false,
                        total_count: 1,
                        hidden_filtered_count: 2,
                        nodes: vec![sample_node_entry(
                            "manual",
                            Some("nd_vis"),
                            "manual:nd_vis",
                            "Visible Exit",
                            "socks5",
                        )],
                        warnings: Vec::new(),
                    }),
                    summary: String::new(),
                },
            );
            assert_eq!(v.state.nodes_hidden_filtered_count, 2);
            assert!(!v.state.nodes_include_hidden);
            cx.notify();
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    // Clicking Hide on row 0 while nodes_include_hidden=false must follow up with ListNodes(include_hidden=false).
    choose_menu_item(cx, "nodepool-more-0", -2);
    let hide_req = rx.try_recv().expect("SetNodeHidden dispatched");
    assert!(matches!(
        hide_req.request,
        UiRequest::Profile(AppCommand::SetNodeHidden { hidden: true, .. })
    ));
    let follow_list = rx.try_recv().expect("follow-up ListNodes dispatched");
    assert!(
        matches!(
            follow_list.request,
            UiRequest::Profile(AppCommand::ListNodes {
                include_hidden: false,
                ..
            })
        ),
        "follow-up ListNodes after Hide must preserve nodes_include_hidden=false"
    );

    // Even if a NodesList response reports include_hidden=true, user preference must NOT be overwritten.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.apply_profile(
                &AppCommand::ListNodes {
                    source: "all".into(),
                    include_hidden: true,
                    profile_id: None,
                },
                AppCommandResult {
                    output: AppCommandOutput::NodesList(crate::mcp::backend::McpNodesListOutput {
                        revision: 4,
                        source: "all".into(),
                        include_hidden: true,
                        total_count: 0,
                        hidden_filtered_count: 3,
                        nodes: Vec::new(),
                        warnings: Vec::new(),
                    }),
                    summary: String::new(),
                },
            );
            assert!(
                !v.state.nodes_include_hidden,
                "NodesList response must never forcibly flip nodes_include_hidden"
            );
            cx.notify();
        });
    });

    // 2) ListNodes begin sets nodes_loading, failure clears it, and disconnect clears both flags.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let list_req = UiRequest::Profile(AppCommand::ListNodes {
                source: "all".into(),
                include_hidden: false,
                profile_id: None,
            });
            v.state.begin(&list_req);
            assert!(v.state.nodes_loading);
            v.state
                .fail(&list_req, AppError::new(ErrorCode::PlatformFailed, "boom"));
            assert!(!v.state.nodes_loading);

            v.state.begin(&list_req);
            v.state.node_probe_pending = true;
            v.state.disconnect("offline".into());
            assert!(!v.state.nodes_loading);
            assert!(!v.state.node_probe_pending);

            cx.notify();
        });
    });

    // 3) All-failed non-empty NodeProbeCompleted records per-row probe errors without
    // rendering a layout-shifting inline banner.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.nodes = vec![sample_node_entry(
                "manual",
                Some("nd_vis"),
                "manual:nd_vis",
                "Visible Exit",
                "socks5",
            )];
            cx.notify();
        });
    });
    cx.run_until_parked();
    let toolbar_before = cx
        .debug_bounds("nodepool-source-tabs")
        .expect("nodepool filter toolbar must render");
    let row_before = cx
        .debug_bounds("nodepool-row-0")
        .expect("nodepool row 0 must render");

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state
                .apply_realtime(crate::domain::RealtimeEvent::NodeProbeCompleted {
                    revision: 5,
                    items: vec![crate::domain::NodeProbeCompletedItem {
                        node_ref: "manual:nd_vis".into(),
                        node_id: "nd_vis".into(),
                        dialers: Vec::new(),
                        ipv4: None,
                        ipv6: None,
                        ipv4_error: Some("raw internal timeout".into()),
                        ipv6_error: Some("raw internal timeout".into()),
                        probed_at: 100,
                        provider_id: "default".into(),
                        revision: "0123456789abcdef".into(),
                    }],
                });
            assert!(
                v.state.node_probe_errors.contains_key("manual:nd_vis"),
                "failed NodeProbeCompleted item must record per-row probe error"
            );
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("nodepool-probe-failed-notice").is_none(),
        "failed NodeProbeCompleted batch must not render an inline layout-shifting banner"
    );
    assert!(
        cx.debug_bounds("nodepool-probe-error-0").is_some(),
        "failed probe row must render compact inline error indicator"
    );
    let toolbar_after = cx
        .debug_bounds("nodepool-source-tabs")
        .expect("nodepool filter toolbar must stay visible");
    let row_after = cx
        .debug_bounds("nodepool-row-0")
        .expect("nodepool row 0 must stay visible");
    assert!(
        (toolbar_after.origin.y - toolbar_before.origin.y).abs() <= gpui_kit::px(0.5),
        "probe failure must not shift filter toolbar vertically"
    );
    assert!(
        (row_after.origin.y - row_before.origin.y).abs() <= gpui_kit::px(0.5),
        "probe failure must not shift table rows vertically"
    );
    assert!(
        (row_after.size.height - row_before.size.height).abs() <= gpui_kit::px(0.5),
        "per-row probe error indicator must preserve row height"
    );
}

#[gpui_kit::test]
fn pipeline_enable_toggle_refreshes_cas_without_clobbering_draft_and_guards_divergent_external_edits(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, rx, cx) = setup(cx);
    let main_id = ProfileId::parse("main").unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1200.), gpui_kit::px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.state.selected_profile = Some(main_id.clone());
            v.state.profiles = vec![
                Profile::new(
                    main_id.clone(),
                    "Main",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
            ];
            cx.notify();
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    // Open Profile Pipeline -> loads baseline YAML with rev-1.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.open_inline_profile_merge(main_id.clone(), window, cx);
        });
    });
    let load_req = rx.try_recv().expect("GetPipelineConfig dispatched");
    let baseline = "version: 1
steps: []
";
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            deliver(
                v,
                response(
                    &load_req,
                    Ok(AppCommandOutput::PipelineConfig {
                        id: Some(main_id.clone()),
                        yaml: baseline.into(),
                        enabled: Some(false),
                        revision: "rev-1".into(),
                        steps: Vec::new(),
                        warnings: Vec::new(),
                    }),
                ),
                window,
                cx,
            );
            // User edits draft locally before toggling enable switch.
            v.merge_editor.update(cx, |ed, cx| {
                ed.set_value(
                    "version: 1
steps:
  - id: stp-1
    name: S
    enabled: true
    op: prepend-rules
    with:
      rules:
        - DOMAIN,a.com,DIRECT
",
                    window,
                    cx,
                );
            });
            v.refresh_inline_merge_dirty(cx);
        });
    });
    cx.run_until_parked();

    // Toggle Enable switch ON -> delivers Ok(None) -> triggers background GetPipelineConfig.
    let switch = cx.debug_bounds("profile-merge-enable-switch").unwrap();
    cx.simulate_click(switch.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let toggle_req = rx.try_recv().expect("SetProfileMergeEnabled dispatched");
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            deliver(
                v,
                response(&toggle_req, Ok(AppCommandOutput::None)),
                window,
                cx,
            );
        });
    });
    let bg_req = rx
        .try_recv()
        .expect("background GetPipelineConfig must refresh CAS revision after enable toggle");
    assert!(matches!(
        &bg_req.request,
        UiRequest::Profile(AppCommand::GetPipelineConfig { id: Some(id) }) if id == &main_id
    ));

    // Background response returns SAME persisted YAML with new revision rev-2 ->
    // editor CAS revision advances to rev-2 while unsaved draft stays intact!
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            deliver(
                v,
                response(
                    &bg_req,
                    Ok(AppCommandOutput::PipelineConfig {
                        id: Some(main_id.clone()),
                        yaml: baseline.into(),
                        enabled: Some(true),
                        revision: "rev-2".into(),
                        steps: Vec::new(),
                        warnings: Vec::new(),
                    }),
                ),
                window,
                cx,
            );
            assert!(
                v.merge_editor
                    .read(cx)
                    .value()
                    .contains("DOMAIN,a.com,DIRECT"),
                "unsaved draft must survive background metadata refresh"
            );
            v.dispatch_save_profile_merge(
                main_id.clone(),
                v.merge_editor.read(cx).value().to_string(),
                cx,
            );
        });
    });
    let save_req = rx.try_recv().expect("SavePipelineConfig dispatched");
    assert!(
        matches!(
            &save_req.request,
            UiRequest::Profile(AppCommand::SavePipelineConfig {
                expected_revision: Some(rev),
                ..
            }) if rev == "rev-2"
        ),
        "Save after enable toggle must use refreshed rev-2, got {:?}",
        save_req.request
    );

    // Now simulate an external YAML edit arriving via background refresh (persisted YAML diverged!):
    // editor CAS revision MUST stay at rev-2 so an unconfirmed Save never silently clobbers it!
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            let fake_bg = UiRequestEnvelope {
                request_id: 999_999,
                operation_id: 999_999,
                operation_index: 0,
                operation_len: 1,
                context: crate::domain::CommandContext {
                    actor: crate::domain::CommandActor::UserInterface,
                    approval: None,
                },
                request: UiRequest::Profile(AppCommand::GetPipelineConfig {
                    id: Some(main_id.clone()),
                }),
            };
            deliver(
                v,
                response(
                    &fake_bg,
                    Ok(AppCommandOutput::PipelineConfig {
                        id: Some(main_id.clone()),
                        yaml: "version: 1
steps:
  - id: external
    name: Ext
    enabled: true
    op: prepend-rules
    with:
      rules:
        - DOMAIN,ext.com,DIRECT
"
                        .into(),
                        enabled: Some(true),
                        revision: "rev-3-external".into(),
                        steps: Vec::new(),
                        warnings: Vec::new(),
                    }),
                ),
                window,
                cx,
            );
            assert!(v.has_profile_merge_external_conflict(&main_id));
            v.dispatch_save_profile_merge(
                main_id.clone(),
                v.merge_editor.read(cx).value().to_string(),
                cx,
            );
        });
    });
    let fenced_save = rx.try_recv().expect("fenced SavePipelineConfig dispatched");
    assert!(
        matches!(
            &fenced_save.request,
            UiRequest::Profile(AppCommand::SavePipelineConfig {
                expected_revision: Some(rev),
                ..
            }) if rev == "rev-2"
        ),
        "divergent background refresh must NOT silently advance editor CAS revision: {:?}",
        fenced_save.request
    );
}

#[gpui_kit::test]
fn pipeline_add_step_uses_root_dialog_and_returns_to_editor(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, rx, cx) = setup(cx);
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.open_inline_merge(window, cx);
            let req = rx.try_recv().unwrap();
            deliver(
                v,
                response(
                    &req,
                    Ok(AppCommandOutput::PipelineConfig {
                        id: None,
                        yaml: crate::config::EMPTY_PIPELINE_YAML.into(),
                        enabled: Some(true),
                        revision: "rev-1".into(),
                        steps: vec![],
                        warnings: vec![],
                    }),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    let add = cx.debug_bounds("pipeline-add-step-btn").unwrap();
    cx.simulate_click(add.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
    let choice = cx.debug_bounds("pipeline-pick-op-proxy-node").unwrap();
    cx.simulate_click(choice.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
    cx.update(|_, cx| {
        assert!(
            view.read(cx)
                .merge_editor
                .read(cx)
                .value()
                .contains("proxy-node")
        )
    });
}

#[gpui_kit::test]
fn pipeline_yaml_cache_handles_same_length_set_value_and_reuses_errors(cx: &mut TestAppContext) {
    let (view, _rx, cx) = setup(cx);
    cx.update(|window, cx| {
        let editor = view.read(cx).merge_editor.clone();
        let mut cache = super::pipeline_editor::PipelineYamlCache::default();
        let prefix = format!("# {}\n", "x".repeat(4096));
        let valid = format!("{prefix}version: 1\nsteps: []\n");
        editor.update(cx, |ed, cx| ed.set_value(valid.clone(), window, cx));
        let first = cache.parse(editor.read(cx));
        assert!(first.is_ok());
        assert!(Rc::ptr_eq(&first, &cache.parse(editor.read(cx))));
        editor.update(cx, |ed, cx| ed.set_value(valid.clone(), window, cx));
        assert!(Rc::ptr_eq(&first, &cache.parse(editor.read(cx))));
        editor.update(cx, |ed, cx| {
            ed.set_value(valid.replace("[]", "[["), window, cx)
        });
        let invalid = cache.parse(editor.read(cx));
        assert!(invalid.is_err());
        assert!(Rc::ptr_eq(&invalid, &cache.parse(editor.read(cx))));
        editor.update(cx, |ed, cx| ed.replace_all(valid, window, cx));
        assert!(cache.parse(editor.read(cx)).is_ok());
    });
}

#[gpui_kit::test]
fn pipeline_editor_rebuilds_expanded_step_form_after_raw_yaml_edit(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, rx, cx) = setup(cx);
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1200.), gpui_kit::px(760.)));
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.open_inline_merge(window, cx);
        });
    });
    let load_req = rx.try_recv().expect("GetPipelineConfig dispatched");
    let initial_yaml = concat!(
        "version: 1
",
        "steps:
",
        "  - id: stp-1
",
        "    name: Old Step Name
",
        "    enabled: true
",
        "    op: prepend-rules
",
        "    with:
",
        "      rules:
",
        "        - DOMAIN,old.example,DIRECT
",
    );
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            deliver(
                v,
                response(
                    &load_req,
                    Ok(AppCommandOutput::PipelineConfig {
                        id: None,
                        yaml: initial_yaml.into(),
                        enabled: Some(true),
                        revision: "rev-raw-1".into(),
                        steps: Vec::new(),
                        warnings: Vec::new(),
                    }),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();

    // 1) Expand stp-1 in Steps view.
    let step_row = cx
        .debug_bounds("pipeline-step-row-stp-1")
        .expect("stp-1 row renders in Steps view");
    cx.simulate_click(step_row.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("pipeline-step-apply-stp-1").is_some());

    // 2) Switch to Raw YAML -> edit stp-1 directly in merge_editor -> switch back to Steps.
    let raw_tab = cx.debug_bounds("pipeline-tab-raw-yaml").unwrap();
    cx.simulate_click(raw_tab.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("pipeline-raw-yaml-view").is_some());

    let edited_yaml = concat!(
        "version: 1
",
        "steps:
",
        "  - id: stp-1
",
        "    name: Updated From Raw
",
        "    enabled: true
",
        "    op: prepend-rules
",
        "    with:
",
        "      rules:
",
        "        - DOMAIN,new.example,DIRECT
",
    );
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.merge_editor
                .update(cx, |ed, cx| ed.set_value(edited_yaml, window, cx));
        });
    });
    cx.run_until_parked();

    let steps_tab = cx.debug_bounds("pipeline-tab-steps").unwrap();
    cx.simulate_click(steps_tab.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();

    // 3) Click Apply on the still-expanded stp-1 form: because active_form was cleared on
    //    Raw YAML entry and rebuilt from edited_yaml, Apply must preserve Updated From Raw
    //    and DOMAIN,new.example,DIRECT (never reverting to Old Step Name / old.example!).
    let apply_btn = cx
        .debug_bounds("pipeline-step-apply-stp-1")
        .expect("stp-1 remains expanded with freshly rebuilt form");
    cx.simulate_click(apply_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();

    cx.update(|_, cx| {
        let final_yaml = view.read(cx).merge_editor.read(cx).value().to_string();
        assert!(
            final_yaml.contains("Updated From Raw")
                && final_yaml.contains("DOMAIN,new.example,DIRECT"),
            "Apply after Raw YAML edit must preserve new values, got:
{final_yaml}"
        );
        assert!(
            !final_yaml.contains("Old Step Name") && !final_yaml.contains("old.example"),
            "stale pre-Raw form values must never overwrite Raw YAML edits:
{final_yaml}"
        );
    });
}

#[gpui_kit::test]
fn missing_rules_offer_retry_and_require_explicit_continue(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));
    let id = ProfileId::parse("composed-test").unwrap();
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.dispatch(crate::ui::UiAction::SelectProfile(id.clone()), cx)
        })
    });
    for action in ["pending-retry", "pending-continue"] {
        let request = rx.try_recv().unwrap();
        assert_eq!(
            request.request,
            UiRequest::Profile(AppCommand::SelectProfile { id: id.clone() })
        );
        assert!(request.context.approval.is_none());
        while rx.try_recv().is_ok() {}
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                deliver(
                    view,
                    response(
                        &request,
                        Err(AppError::new(
                            ErrorCode::RuleSetsUnavailable,
                            "Missing rules",
                        )),
                    ),
                    window,
                    cx,
                )
            })
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("pending-edit").is_some());
        let button = cx.debug_bounds(action).unwrap();
        cx.simulate_click(button.center(), gpui_kit::Modifiers::default());
        cx.run_until_parked();
    }
    let confirmed = rx.try_recv().unwrap();
    assert!(confirmed.context.approval.is_some());
    assert_eq!(
        confirmed.request,
        UiRequest::Profile(AppCommand::ApplyWithPendingRules {
            request: Box::new(AppCommand::SelectProfile { id })
        })
    );
}

#[gpui_kit::test]
fn compare_routes_selects_one_exit_and_preserves_distinct_relay_ids(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.page = crate::ui::Page::Profiles;
            view.profiles_page.sub_tab = super::ProfilesSubTab::NodePool;
            view.state.nodes = vec![
                sample_node_entry(
                    "manual",
                    Some("12345678"),
                    "manual:12345678",
                    "Exit",
                    "socks5",
                ),
                sample_node_entry(
                    "subscription",
                    Some("aabbccdd"),
                    "sub:one:aabbccdd",
                    "Relay",
                    "ss",
                ),
                sample_node_entry(
                    "subscription",
                    Some("aabbcc11"),
                    "sub:two:aabbcc11",
                    "Relay",
                    "ss",
                ),
            ];
            view.profiles_page.node_pool.selected_refs = view
                .state
                .nodes
                .iter()
                .map(|n| n.node_ref.clone())
                .collect();
            cx.notify();
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}
    for selector in ["compare-node-routes", "compare-exit-0"] {
        let button = cx.debug_bounds(selector).unwrap();
        cx.simulate_click(button.center(), gpui_kit::Modifiers::default());
        cx.run_until_parked();
    }
    let req = rx.try_recv().unwrap();
    assert!(
        matches!(req.request, UiRequest::Profile(AppCommand::CompareNodeRoutes { node_id, relays })
        if node_id == "12345678" && relays == ["aabbccdd","aabbcc11"])
    );
}

#[gpui_kit::test]
fn nodepool_delay_test_works_offline_for_manual_and_sub_skips_offline_provider_and_isolates_same_names(
    cx: &mut TestAppContext,
) {
    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(760.)));

    // Three nodes from different origins sharing the exact same display name "HK-01".
    let manual_hk = sample_node_entry("manual", Some("nd_hk"), "manual:nd_hk", "HK-01", "socks5");
    let mut sub_hk = sample_node_entry(
        "subscription",
        Some("1234abcd"),
        "sub:p1:1234abcd",
        "HK-01",
        "ss",
    );
    sub_hk.profile_id = Some("p1".into());
    let mut prov_hk =
        sample_node_entry("provider", None, "provider:p1:hk:HK-01", "HK-01", "trojan");
    prov_hk.profile_id = Some("p1".into());

    // Start with core offline and NO active profile.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.profiles_page.sub_tab = super::ProfilesSubTab::NodePool;
            v.state.core_status = crate::ui::CoreStatus::Offline;
            v.state.selected_profile = None;
            v.state.nodes = vec![manual_hk, sub_hk, prov_hk];
            v.state.nodes_revision = 9;
            // Seed Proxies page delay cache under the same display name "HK-01" to prove isolation.
            v.state.delays.insert("HK-01".into(), 999);
            cx.notify();
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    // 1) Offline single-row clicks: manual and static subscription dispatch TestNodeDelay;
    //    provider delay button is disabled while offline.
    let manual_btn = cx.debug_bounds("nodepool-delay-0").unwrap();
    cx.simulate_click(manual_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let req0 = rx.try_recv().expect("manual delay dispatched offline");
    assert!(matches!(
        req0.request,
        UiRequest::Profile(AppCommand::TestNodeDelay { ref node_refs, .. })
            if node_refs == &["manual:nd_hk"]
    ));

    let sub_btn = cx.debug_bounds("nodepool-delay-1").unwrap();
    cx.simulate_click(sub_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let req1 = rx
        .try_recv()
        .expect("subscription delay dispatched offline");
    assert!(matches!(
        req1.request,
        UiRequest::Profile(AppCommand::TestNodeDelay { ref node_refs, .. })
            if node_refs == &["sub:p1:1234abcd"]
    ));

    let prov_btn = cx.debug_bounds("nodepool-delay-2").unwrap();
    cx.simulate_click(prov_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(
        rx.try_recv().is_err(),
        "provider delay button must be disabled while core is offline"
    );

    let spinner = cx.debug_bounds("nodepool-delay-loading-0").unwrap();
    let heading = cx.debug_bounds("nodepool-delay-heading").unwrap();
    assert!((spinner.right() - heading.right()).abs() <= gpui_kit::px(0.5));
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.apply_realtime_batch(
                vec![crate::domain::RealtimeEvent::NodeDelayCompleted {
                    items: ["manual:nd_hk", "sub:p1:1234abcd"]
                        .map(|node_ref| crate::domain::NodeDelayCompletedItem {
                            node_ref: node_ref.into(),
                            delay_ms: Some(50),
                            error: None,
                        })
                        .into(),
                }],
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();

    // 2) Offline batch delay dispatches ONE TestNodeDelay with manual + sub (skipping offline provider).
    let batch_btn = cx.debug_bounds("nodepool-batch-delay").unwrap();
    cx.simulate_click(batch_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let batch_offline = rx.try_recv().expect("offline batch delay dispatched");
    assert!(matches!(
        batch_offline.request,
        UiRequest::Profile(AppCommand::TestNodeDelay { ref node_refs, .. })
            if node_refs == &["manual:nd_hk", "sub:p1:1234abcd"]
    ));
    assert!(
        rx.try_recv().is_err(),
        "batch delay must dispatch a single command"
    );

    // 3) Realtime results keyed strictly by node_ref never bleed across identical display names
    //    or into the Proxies page `delays` cache.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.apply_realtime_batch(
                vec![crate::domain::RealtimeEvent::NodeDelayCompleted {
                    items: vec![
                        crate::domain::NodeDelayCompletedItem {
                            node_ref: "manual:nd_hk".into(),
                            delay_ms: Some(38),
                            error: None,
                        },
                        crate::domain::NodeDelayCompletedItem {
                            node_ref: "sub:p1:1234abcd".into(),
                            delay_ms: None,
                            error: Some(crate::domain::AppError::new(
                                crate::domain::ErrorCode::RequestTimeout,
                                "timed out",
                            )),
                        },
                    ],
                }],
                window,
                cx,
            );
            assert_eq!(v.state.node_delays.get("manual:nd_hk"), Some(&38));
            assert!(!v.state.node_delays.contains_key("sub:p1:1234abcd"));
            assert!(v.state.node_delay_errors.contains_key("sub:p1:1234abcd"));
            assert!(!v.state.node_delays.contains_key("provider:p1:hk:HK-01"));
            assert_eq!(v.state.delays.get("HK-01"), Some(&999));
            // Turn core online for step 4.
            v.state.core_status = crate::ui::CoreStatus::Running;
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 4) Online batch delay includes all three distinct node_refs (no display-name deduplication).
    let batch_btn = cx.debug_bounds("nodepool-batch-delay").unwrap();
    cx.simulate_click(batch_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let batch_online = rx.try_recv().expect("online batch delay dispatched");
    assert!(matches!(
        batch_online.request,
        UiRequest::Profile(AppCommand::TestNodeDelay { ref node_refs, .. })
            if node_refs == &["manual:nd_hk", "sub:p1:1234abcd", "provider:p1:hk:HK-01"]
    ));
}

#[gpui_kit::test]
fn nodepool_batch_runs_all_filtered_targets_in_bounded_requests(cx: &mut TestAppContext) {
    use crate::domain::{NodeDelayCompletedItem, RealtimeEvent};
    let (view, rx, cx) = setup(cx);
    let refs: Vec<_> = (0..53).map(|i| format!("manual:{i:08}")).collect();
    cx.update(|_, cx| {
        cx.set_reduce_motion(true);
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.profiles_page.sub_tab = super::ProfilesSubTab::NodePool;
            let nodes = &mut v.state.nodes;
            nodes.push(sample_node_entry(
                "manual",
                None,
                "manual:other",
                "Other",
                "ss",
            ));
            nodes.extend(
                refs.iter()
                    .map(|key| sample_node_entry("manual", None, key, "Match", "ss")),
            );
            nodes.push(nodes[1].clone());
            let mut hidden = sample_node_entry("manual", None, "manual:hidden", "Match", "ss");
            hidden.hidden = true;
            nodes.push(hidden);
            cx.notify();
        });
    });
    cx.run_until_parked();
    let search = cx.debug_bounds("nodepool-search").unwrap();
    cx.simulate_click(search.center(), Default::default());
    cx.simulate_input("Match");
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}
    for _ in 0..2 {
        let button = cx.debug_bounds("nodepool-batch-delay").unwrap();
        cx.simulate_click(button.center(), Default::default());
        cx.run_until_parked();
    }
    let mut done = 0;
    for expected in refs.chunks(24) {
        let request = rx.try_recv().unwrap();
        assert!(
            matches!(&request.request, UiRequest::Profile(AppCommand::TestNodeDelay { node_refs, .. }) if node_refs == expected)
        );
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                deliver(
                    v,
                    response(
                        &request,
                        Ok(AppCommandOutput::NodeDelayStarted {
                            requested: expected.len(),
                            summary: String::new(),
                        }),
                    ),
                    window,
                    cx,
                );
                v.pump_node_delay_batch(cx);
                assert_eq!(
                    v.profiles_page.node_pool.delay_progress(),
                    Some((done, refs.len()))
                );
                for part in expected.chunks(7) {
                    assert!(
                        rx.try_recv().is_err(),
                        "wait for all results before advancing"
                    );
                    let items = part
                        .iter()
                        .map(|key| NodeDelayCompletedItem {
                            node_ref: key.clone(),
                            delay_ms: (key != &refs[0]).then_some(32),
                            error: (key == &refs[0])
                                .then(|| AppError::new(ErrorCode::RequestTimeout, "timeout")),
                        })
                        .collect();
                    v.apply_realtime_batch(
                        vec![RealtimeEvent::NodeDelayCompleted { items }],
                        window,
                        cx,
                    );
                    done += part.len();
                    assert_eq!(
                        v.profiles_page.node_pool.delay_progress(),
                        (done < refs.len()).then_some((done, refs.len()))
                    );
                }
            });
        });
    }
    assert!(rx.try_recv().is_err());
    cx.update(|_, cx| {
        let state = &view.read(cx).state;
        assert!(state.node_delay_pending.is_empty());
        assert_eq!(state.node_delays.len(), 52);
        assert!(state.node_delay_errors.contains_key(&refs[0]));
    });
}

#[test]
fn composer_pool_filtering_search_unique_names_and_cycle_detection() {
    use std::collections::{HashMap, HashSet};

    let manual = sample_node_entry(
        "manual",
        Some("nd_us_home"),
        "manual:nd_us_home",
        "US Residential",
        "socks5",
    );
    let sub = sample_node_entry(
        "subscription",
        Some("nd_sub_jp"),
        "sub:sub_main:sha256:jp1",
        "Tokyo-SS",
        "ss",
    );
    let sub_without_id = sample_node_entry(
        "subscription",
        None,
        "sub:sub_main:sha256:noid",
        "NoId-Sub",
        "ss",
    );
    let provider = sample_node_entry(
        "provider",
        Some("nd_prov_ignored"),
        "provider:sub_main:hk:HK-01",
        "HK-Provider",
        "trojan",
    );

    let pool = super::composer::collect_pool_nodes(
        &[manual, sub, sub_without_id, provider],
        crate::i18n::Lang::En,
    );
    assert_eq!(pool.len(), 2);
    assert_eq!(pool[0].node_id, "nd_us_home");
    assert_eq!(pool[1].node_id, "nd_sub_jp");

    let mut search = super::composer::PoolSearch::default();
    let tokyo = search.filter(&pool, "   TOKYO  ");
    assert_eq!(&*tokyo, &[1]);
    assert!(Rc::ptr_eq(&tokyo, &search.filter(&pool, "tokyo")));
    assert_eq!(&*search.filter(&pool, "  "), &[0, 1]);

    // Search matches ID, name, and source.
    assert!(super::composer::matches_pool_search(&pool[0], "nd_us_home"));
    assert!(super::composer::matches_pool_search(
        &pool[0],
        "residential"
    ));
    assert!(super::composer::matches_pool_search(
        &pool[1],
        "airport main"
    ));
    assert!(super::composer::matches_pool_search(&pool[1], "tokyo"));
    assert!(!super::composer::matches_pool_search(
        &pool[1],
        "nonexistent"
    ));

    // Unique name generation avoids collisions and reserved Mihomo names.
    let mut used = HashSet::new();
    let first = super::composer::next_unique_name("US-Home", "nd_1", &used);
    assert_eq!(first, "US-Home");
    used.insert(first);
    let second = super::composer::next_unique_name("US-Home", "nd_1", &used);
    assert_eq!(second, "US-Home-2");
    used.insert(second);
    let third = super::composer::next_unique_name("US-Home", "nd_1", &used);
    assert_eq!(third, "US-Home-3");
    let reserved = super::composer::next_unique_name("DIRECT", "nd_fallback", &used);
    assert_eq!(reserved, "nd_fallback");

    // Cycle detection catches cycles and passes DAGs.
    let mut dag = HashMap::new();
    dag.insert("Main".to_owned(), vec!["Auto".to_owned()]);
    dag.insert("Auto".to_owned(), vec!["HK".to_owned()]);
    assert!(super::composer::find_graph_cycle(&dag).is_none());

    let mut cyclic = HashMap::new();
    cyclic.insert("A".to_owned(), vec!["B".to_owned()]);
    cyclic.insert("B".to_owned(), vec!["C".to_owned()]);
    cyclic.insert("C".to_owned(), vec!["A".to_owned()]);
    let cycle = super::composer::find_graph_cycle(&cyclic).expect("must detect cycle");
    assert_eq!(cycle.first(), cycle.last());
    assert!(cycle.len() >= 4);
}

#[gpui_kit::test]
fn composer_wizard_create_prefill_multi_instance_and_three_step_flow(cx: &mut TestAppContext) {
    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));

    let landing = sample_node_entry(
        "manual",
        Some("nd_landing"),
        "manual:nd_landing",
        "US-Landing",
        "socks5",
    );
    let sub_hk = sample_node_entry(
        "subscription",
        Some("nd_hk"),
        "sub:sub_main:sha256:hk1",
        "HK-Entry",
        "ss",
    );
    let provider = sample_node_entry(
        "provider",
        Some("nd_prov"),
        "provider:sub_main:hk:HK-P",
        "HK-Provider",
        "trojan",
    );

    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.profiles_page.sub_tab = super::ProfilesSubTab::NodePool;
            v.state.nodes = vec![landing, sub_hk, provider];
            v.profiles_page
                .node_pool
                .selected_refs
                .insert("sub:sub_main:sha256:hk1".into());
            super::nodepool::open_compose_profile_dialog(v, window, cx);
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    // Step 1: only manual + subscription appear in pool (provider excluded); checked node is prefilled.
    assert!(cx.debug_bounds("nodepool-compose-dialog").is_some());
    assert!(cx.debug_bounds("composer-pool-add-0").is_some());
    assert!(cx.debug_bounds("composer-pool-add-1").is_some());
    assert!(
        cx.debug_bounds("composer-pool-add-2").is_none(),
        "provider nodes must be excluded from composer pool"
    );
    assert!(cx.debug_bounds("composer-line-alias-0").is_some());
    assert!(cx.debug_bounds("composer-line-alias-1").is_none());

    // Add the same landing node twice for multi-instance relay lines.
    // Duplicate aliases must NOT be auto-renamed with "-2": conflict is shown and Preview is blocked.
    for _ in 0..2 {
        let add0 = cx.debug_bounds("composer-pool-add-0").unwrap();
        cx.simulate_click(add0.center(), gpui_kit::Modifiers::default());
        cx.run_until_parked();
    }
    assert!(cx.debug_bounds("composer-line-alias-1").is_some());
    assert!(cx.debug_bounds("composer-line-alias-2").is_some());
    assert!(cx.debug_bounds("composer-line-alias-error-0").is_none());
    assert!(cx.debug_bounds("composer-line-alias-error-1").is_some());
    assert!(cx.debug_bounds("composer-line-alias-error-2").is_some());

    let preview_blocked = cx.debug_bounds("composer-preview-btn").unwrap();
    cx.simulate_click(preview_blocked.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(
        rx.try_recv().is_err(),
        "PreviewComposition must be blocked while duplicate aliases exist"
    );
    assert!(cx.debug_bounds("nodepool-dialog-error").is_some());

    // User manually renames the second instance to resolve the conflict.
    let alias2 = cx.debug_bounds("composer-line-alias-2").unwrap();
    cx.simulate_click(alias2.center(), gpui_kit::Modifiers::default());
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    cx.simulate_input("US-Landing-Relay");
    cx.run_until_parked();
    assert!(cx.debug_bounds("composer-line-alias-error-1").is_none());
    assert!(cx.debug_bounds("composer-line-alias-error-2").is_none());
    assert!(cx.debug_bounds("nodepool-dialog-error").is_none());

    // Navigate to Step 2: switch primary Proxy group to url-test and verify health-check inputs.
    let next1 = cx.debug_bounds("composer-next-btn").unwrap();
    cx.simulate_click(next1.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let url_test = cx.debug_bounds("composer-group-type-url-test").unwrap();
    cx.simulate_click(url_test.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("composer-group-url").is_some());
    assert!(cx.debug_bounds("composer-group-interval").is_some());

    // Create and delete an extra group.
    let add_group = cx.debug_bounds("composer-group-add").unwrap();
    cx.simulate_click(add_group.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("composer-group-row-1").is_some());
    let del_group = cx.debug_bounds("composer-group-delete-1").unwrap();
    cx.simulate_click(del_group.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("composer-group-row-1").is_none());

    // Navigate to Step 3: verify all four routing templates render and switch templates cleanly.
    let next2 = cx.debug_bounds("composer-next-btn").unwrap();
    cx.simulate_click(next2.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    for key in [
        "composer-template-basic",
        "composer-template-domestic",
        "composer-template-on_demand",
        "composer-template-custom",
    ] {
        assert!(
            cx.debug_bounds(key).is_some(),
            "routing template '{key}' must render"
        );
    }
    let custom_tpl = cx.debug_bounds("composer-template-custom").unwrap();
    cx.simulate_click(custom_tpl.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();

    // Add a custom rule and fill in its expression.
    let add_custom = cx.debug_bounds("composer-route-add-custom").unwrap();
    cx.simulate_click(add_custom.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let rule_input = cx.debug_bounds("composer-route-rule-0").unwrap();
    cx.simulate_click(rule_input.center(), gpui_kit::Modifiers::default());
    cx.simulate_input("DOMAIN-SUFFIX,openai.com");
    cx.run_until_parked();

    // Preview YAML works without closing the wizard dialog (even before filling profile name).
    let preview_btn = cx.debug_bounds("composer-preview-btn").unwrap();
    cx.simulate_click(preview_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let preview_req = rx
        .try_recv()
        .expect("PreviewComposition must be dispatched");
    assert!(matches!(
        preview_req.request,
        UiRequest::Profile(AppCommand::PreviewComposition { ref recipe })
            if recipe.nodes.len() == 3
    ));
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));

    // Fill profile name and submit ComposeProfile.
    let name_box = cx.debug_bounds("nodepool-compose-name").unwrap();
    cx.simulate_click(name_box.center(), gpui_kit::Modifiers::default());
    cx.simulate_input("Relay Workflow");
    cx.run_until_parked();

    let submit_btn = cx.debug_bounds("nodepool-compose-submit").unwrap();
    cx.simulate_click(submit_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let req = rx.try_recv().expect("ComposeProfile must be dispatched");
    let UiRequest::Profile(AppCommand::ComposeProfile { id, name, recipe }) = &req.request else {
        panic!("expected ComposeProfile, got {:?}", req.request);
    };
    assert!(id.is_none());
    assert_eq!(name, "Relay Workflow");
    assert_eq!(recipe.nodes.len(), 3);
    assert_eq!(recipe.nodes[0].node_id, "nd_hk");
    assert_eq!(recipe.nodes[0].alias.as_deref(), Some("HK-Entry"));
    assert_eq!(recipe.nodes[1].node_id, "nd_landing");
    assert_eq!(recipe.nodes[1].alias.as_deref(), Some("US-Landing"));
    assert_eq!(recipe.nodes[2].node_id, "nd_landing");
    assert_eq!(recipe.nodes[2].alias.as_deref(), Some("US-Landing-Relay"));
    assert_eq!(recipe.groups.len(), 1);
    assert_eq!(
        recipe.groups[0].proxies,
        vec!["HK-Entry", "US-Landing", "US-Landing-Relay"]
    );
    assert_eq!(recipe.groups[0].group_type, "url-test");
    assert_eq!(recipe.groups[0].interval, Some(300));
    assert_eq!(recipe.routing.rules.len(), 1);
    assert_eq!(
        recipe.routing.rules[0].rule.as_deref(),
        Some("DOMAIN-SUFFIX,openai.com")
    );
}

#[gpui_kit::test]
fn composer_wizard_edit_mode_alias_rename_sync_and_error_preserves_form(cx: &mut TestAppContext) {
    use crate::domain::{
        ComposedGroupSpec, ComposedNode, ComposedRecipe, ComposedRoute, ComposedRouting,
    };

    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(800.)));

    let existing_id = ProfileId::parse("workflow-1").unwrap();
    let existing_recipe = ComposedRecipe {
        version: 1,
        nodes: vec![
            ComposedNode {
                node_id: "nd_hk".into(),
                alias: Some("HK-Entry".into()),
                dialer: None,
            },
            ComposedNode {
                node_id: "nd_us".into(),
                alias: Some("US-Exit".into()),
                dialer: Some("HK-Entry".into()),
            },
        ],
        groups: vec![
            ComposedGroupSpec {
                name: "Auto".into(),
                group_type: "url-test".into(),
                proxies: vec!["HK-Entry".into(), "US-Exit".into()],
                url: Some("https://example.com/204".into()),
                interval: Some(120),
            },
            ComposedGroupSpec {
                name: "Main".into(),
                group_type: "select".into(),
                proxies: vec!["Auto".into(), "HK-Entry".into(), "DIRECT".into()],
                url: None,
                interval: None,
            },
        ],
        routing: ComposedRouting {
            download_proxy: Some("HK-Entry".into()),
            rules: vec![
                ComposedRoute {
                    ruleset: None,
                    rule: Some("DOMAIN-SUFFIX,example.org".into()),
                    target: "HK-Entry".into(),
                    download_proxy: None,
                },
                ComposedRoute {
                    ruleset: Some("private".into()),
                    rule: None,
                    target: "Auto".into(),
                    download_proxy: Some("HK-Entry".into()),
                },
            ],
            fallback: "Main".into(),
        },
        verge_merge: None,
    };

    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state.nodes = vec![
                sample_node_entry("subscription", Some("nd_hk"), "sub:s:hk", "HK", "ss"),
                sample_node_entry("manual", Some("nd_us"), "manual:nd_us", "US", "socks5"),
            ];
            super::composer::open(
                v,
                Some((existing_id.clone(), "Existing Flow".into(), existing_recipe)),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    // Clear and retype alias of line 0 ("HK-Entry" -> "" -> "HK-Relay"):
    // all references in dialers, groups, and routing must synchronize seamlessly.
    let alias0 = cx.debug_bounds("composer-line-alias-0").unwrap();
    cx.simulate_click(alias0.center(), gpui_kit::Modifiers::default());
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    cx.simulate_input("HK-Relay");
    cx.run_until_parked();

    let submit_btn = cx.debug_bounds("nodepool-compose-submit").unwrap();
    cx.simulate_click(submit_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let req = rx.try_recv().expect("edit ComposeProfile dispatched");
    while rx.try_recv().is_ok() {}

    let UiRequest::Profile(AppCommand::ComposeProfile { id, name, recipe }) = &req.request else {
        panic!("expected ComposeProfile, got {:?}", req.request);
    };
    assert_eq!(id.as_ref(), Some(&existing_id));
    assert_eq!(name, "Existing Flow");
    assert_eq!(recipe.nodes[0].alias.as_deref(), Some("HK-Relay"));
    assert_eq!(recipe.nodes[1].dialer.as_deref(), Some("HK-Relay"));
    assert_eq!(recipe.groups[0].proxies, vec!["HK-Relay", "US-Exit"]);
    assert_eq!(recipe.groups[1].proxies, vec!["Auto", "HK-Relay", "DIRECT"]);
    assert_eq!(recipe.routing.download_proxy.as_deref(), Some("HK-Relay"));
    assert_eq!(recipe.routing.rules[0].target, "HK-Relay");
    assert_eq!(
        recipe.routing.rules[1].download_proxy.as_deref(),
        Some("HK-Relay")
    );
    assert_eq!(recipe.routing.fallback, "Main");

    // Backend failure must keep the dialog open with error banner and preserve the form for retry.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            deliver(
                v,
                response(
                    &req,
                    Err(AppError::new(ErrorCode::ValidationFailed, "invalid recipe")),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
    assert!(cx.debug_bounds("nodepool-dialog-error").is_some());

    // Retry submits the exact same preserved recipe, and Ok closes the dialog.
    let retry_btn = cx.debug_bounds("nodepool-compose-submit").unwrap();
    cx.simulate_click(retry_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let retry = rx.try_recv().expect("retry ComposeProfile dispatched");
    assert_eq!(retry.request, req.request);
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            deliver(v, response(&retry, Ok(AppCommandOutput::None)), window, cx);
        });
    });
    cx.run_until_parked();
    assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
}

#[gpui_kit::test]
fn composer_wizard_no_auto_rename_for_preselect_reserved_and_duplicate_instance(
    cx: &mut TestAppContext,
) {
    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(800.)));

    let dup_a = sample_node_entry(
        "subscription",
        Some("nd_dup_a"),
        "sub:sub_main:sha256:dup_a",
        "SameName",
        "ss",
    );
    let dup_b = sample_node_entry(
        "subscription",
        Some("nd_dup_b"),
        "sub:sub_main:sha256:dup_b",
        "SameName",
        "ss",
    );
    let reserved = sample_node_entry(
        "manual",
        Some("nd_reserved"),
        "manual:nd_reserved",
        "DIRECT",
        "socks5",
    );

    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.profiles_page.sub_tab = super::ProfilesSubTab::NodePool;
            v.state.nodes = vec![dup_a, dup_b, reserved];
            v.profiles_page
                .node_pool
                .selected_refs
                .insert("sub:sub_main:sha256:dup_a".into());
            v.profiles_page
                .node_pool
                .selected_refs
                .insert("sub:sub_main:sha256:dup_b".into());
            v.profiles_page
                .node_pool
                .selected_refs
                .insert("manual:nd_reserved".into());
            super::nodepool::open_compose_profile_dialog(v, window, cx);
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    // All three preselected lines must keep their raw names and report conflicts/reserved errors.
    assert!(cx.debug_bounds("composer-line-alias-0").is_some());
    assert!(cx.debug_bounds("composer-line-alias-1").is_some());
    assert!(cx.debug_bounds("composer-line-alias-2").is_some());
    assert!(cx.debug_bounds("composer-line-alias-error-0").is_some());
    assert!(cx.debug_bounds("composer-line-alias-error-1").is_some());
    assert!(cx.debug_bounds("composer-line-alias-error-2").is_some());

    let name_box = cx.debug_bounds("nodepool-compose-name").unwrap();
    cx.simulate_click(name_box.center(), gpui_kit::Modifiers::default());
    cx.simulate_input("Manual Alias Flow");
    cx.run_until_parked();

    // Both Preview and Submit must be blocked until conflicts and reserved names are fixed.
    let preview_btn = cx.debug_bounds("composer-preview-btn").unwrap();
    cx.simulate_click(preview_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(rx.try_recv().is_err());
    assert!(cx.debug_bounds("nodepool-dialog-error").is_some());

    let submit_btn = cx.debug_bounds("nodepool-compose-submit").unwrap();
    cx.simulate_click(submit_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(rx.try_recv().is_err());
    assert!(cx.debug_bounds("nodepool-dialog-error").is_some());

    // Resolve duplicate alias on line 1; line 2 ("DIRECT") must still block submission.
    let alias1 = cx.debug_bounds("composer-line-alias-1").unwrap();
    cx.simulate_click(alias1.center(), gpui_kit::Modifiers::default());
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    cx.simulate_input("SameName-Relay");
    cx.run_until_parked();
    assert!(cx.debug_bounds("composer-line-alias-error-0").is_none());
    assert!(cx.debug_bounds("composer-line-alias-error-1").is_none());
    assert!(cx.debug_bounds("composer-line-alias-error-2").is_some());

    let submit_btn = cx.debug_bounds("nodepool-compose-submit").unwrap();
    cx.simulate_click(submit_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(rx.try_recv().is_err());
    assert!(cx.debug_bounds("nodepool-dialog-error").is_some());

    // Resolve reserved name on line 2; submission must succeed without rewriting built-in DIRECT.
    let alias2 = cx.debug_bounds("composer-line-alias-2").unwrap();
    cx.simulate_click(alias2.center(), gpui_kit::Modifiers::default());
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    cx.simulate_input("Direct-Exit");
    cx.run_until_parked();
    assert!(cx.debug_bounds("composer-line-alias-error-2").is_none());

    let submit_btn = cx.debug_bounds("nodepool-compose-submit").unwrap();
    cx.simulate_click(submit_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let req = rx
        .try_recv()
        .expect("ComposeProfile must dispatch once aliases are valid");
    let UiRequest::Profile(AppCommand::ComposeProfile { name, recipe, .. }) = &req.request else {
        panic!("expected ComposeProfile, got {:?}", req.request);
    };
    assert_eq!(name, "Manual Alias Flow");
    assert_eq!(recipe.nodes.len(), 3);
    assert_eq!(recipe.nodes[0].alias.as_deref(), Some("SameName"));
    assert_eq!(recipe.nodes[1].alias.as_deref(), Some("SameName-Relay"));
    assert_eq!(recipe.nodes[2].alias.as_deref(), Some("Direct-Exit"));
    assert_eq!(
        recipe.groups[0].proxies,
        vec!["SameName", "SameName-Relay", "Direct-Exit"]
    );
    assert_eq!(recipe.routing.rules[0].target, "DIRECT");
}

#[gpui_kit::test]
fn composer_wizard_missing_node_replace_and_shared_alias_edit_preserves_refs(
    cx: &mut TestAppContext,
) {
    use crate::domain::{
        ComposedGroupSpec, ComposedNode, ComposedRecipe, ComposedRoute, ComposedRouting,
    };

    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(800.)));

    let existing_id = ProfileId::parse("workflow-missing").unwrap();
    let existing_recipe = ComposedRecipe {
        version: 1,
        nodes: vec![
            ComposedNode {
                node_id: "nd_deleted".into(),
                alias: Some("HK-Entry".into()),
                dialer: Some("Relay-Base".into()),
            },
            ComposedNode {
                node_id: "nd_relay".into(),
                alias: Some("Relay-Base".into()),
                dialer: None,
            },
            ComposedNode {
                node_id: "nd_exit".into(),
                alias: Some("US-Exit".into()),
                dialer: Some("HK-Entry".into()),
            },
        ],
        groups: vec![ComposedGroupSpec {
            name: "Auto".into(),
            group_type: "select".into(),
            proxies: vec!["HK-Entry".into(), "Relay-Base".into(), "US-Exit".into()],
            url: None,
            interval: None,
        }],
        routing: ComposedRouting {
            download_proxy: Some("HK-Entry".into()),
            rules: vec![
                ComposedRoute {
                    ruleset: None,
                    rule: Some("DOMAIN-SUFFIX,example.com".into()),
                    target: "HK-Entry".into(),
                    download_proxy: None,
                },
                ComposedRoute {
                    ruleset: Some("private".into()),
                    rule: None,
                    target: "Auto".into(),
                    download_proxy: Some("HK-Entry".into()),
                },
            ],
            fallback: "Auto".into(),
        },
        verge_merge: None,
    };

    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state.nodes = vec![
                sample_node_entry(
                    "subscription",
                    Some("nd_hk_v2"),
                    "sub:s:hk_v2",
                    "HK-Entry",
                    "ss",
                ),
                sample_node_entry(
                    "manual",
                    Some("nd_relay"),
                    "manual:nd_relay",
                    "Relay-Base",
                    "socks5",
                ),
                sample_node_entry(
                    "manual",
                    Some("nd_exit"),
                    "manual:nd_exit",
                    "US-Exit",
                    "socks5",
                ),
            ];
            super::composer::open(
                v,
                Some((
                    existing_id.clone(),
                    "Recoverable Flow".into(),
                    existing_recipe,
                )),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    // Only missing node line 0 shows the in-place Replace dropdown button.
    assert!(cx.debug_bounds("composer-line-replace-0").is_some());
    assert!(cx.debug_bounds("composer-line-replace-1").is_none());
    assert!(cx.debug_bounds("composer-line-replace-2").is_none());

    // Replace missing node_id in-place with the first pool node ("nd_hk_v2").
    let replace_btn = cx.debug_bounds("composer-line-replace-0").unwrap();
    cx.simulate_click(replace_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("composer-line-replace-0").is_none(),
        "replace button must disappear after replacing missing node"
    );

    // Duplicate line 0: must keep same alias ("HK-Entry"), report conflict, and block Submit.
    let dup_btn = cx.debug_bounds("composer-line-dup-0").unwrap();
    cx.simulate_click(dup_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("composer-line-alias-3").is_some());
    assert!(cx.debug_bounds("composer-line-alias-error-0").is_some());
    assert!(cx.debug_bounds("composer-line-alias-error-3").is_some());

    let submit_blocked = cx.debug_bounds("nodepool-compose-submit").unwrap();
    cx.simulate_click(submit_blocked.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(rx.try_recv().is_err());
    assert!(cx.debug_bounds("nodepool-dialog-error").is_some());

    // Rename the duplicated line 3 from shared "HK-Entry" to "HK-Backup":
    // existing references pointing to line 0's "HK-Entry" must remain untouched.
    let alias3 = cx.debug_bounds("composer-line-alias-3").unwrap();
    cx.simulate_click(alias3.center(), gpui_kit::Modifiers::default());
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    cx.simulate_input("HK-Backup");
    cx.run_until_parked();
    assert!(cx.debug_bounds("composer-line-alias-error-0").is_none());
    assert!(cx.debug_bounds("composer-line-alias-error-3").is_none());

    let submit_btn = cx.debug_bounds("nodepool-compose-submit").unwrap();
    cx.simulate_click(submit_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let req = rx.try_recv().expect("edit ComposeProfile dispatched");
    let UiRequest::Profile(AppCommand::ComposeProfile { id, name, recipe }) = &req.request else {
        panic!("expected ComposeProfile, got {:?}", req.request);
    };
    assert_eq!(id.as_ref(), Some(&existing_id));
    assert_eq!(name, "Recoverable Flow");
    assert_eq!(recipe.nodes.len(), 4);
    assert_eq!(recipe.nodes[0].node_id, "nd_hk_v2");
    assert_eq!(recipe.nodes[0].alias.as_deref(), Some("HK-Entry"));
    assert_eq!(recipe.nodes[0].dialer.as_deref(), Some("Relay-Base"));
    assert_eq!(recipe.nodes[2].dialer.as_deref(), Some("HK-Entry"));
    assert_eq!(recipe.nodes[3].node_id, "nd_hk_v2");
    assert_eq!(recipe.nodes[3].alias.as_deref(), Some("HK-Backup"));
    assert_eq!(
        recipe.groups[0].proxies,
        vec!["HK-Entry", "Relay-Base", "US-Exit"]
    );
    assert_eq!(recipe.routing.download_proxy.as_deref(), Some("HK-Entry"));
    assert_eq!(recipe.routing.rules[0].target, "HK-Entry");
    assert_eq!(
        recipe.routing.rules[1].download_proxy.as_deref(),
        Some("HK-Entry")
    );
}

#[gpui_kit::test]
fn nodepool_route_comparison_floats_without_shifting_table_rows(cx: &mut TestAppContext) {
    let (view, _rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(720.)));

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.profiles_page.sub_tab = super::ProfilesSubTab::NodePool;
            v.state.startup_config_quarantine =
                Some(crate::domain::StartupConfigQuarantineNotice {
                    backup_dir: "/tmp/verge-quarantine-backup".into(),
                    files: vec!["settings.json".into(), "profiles.json".into()],
                });
            v.state.nodes = vec![
                sample_node_entry(
                    "manual",
                    Some("nd_exit"),
                    "manual:nd_exit",
                    "Exit US",
                    "socks5",
                ),
                sample_node_entry(
                    "manual",
                    Some("nd_relay"),
                    "manual:nd_relay",
                    "Relay HK",
                    "socks5",
                ),
            ];
            cx.notify();
        });
    });
    cx.run_until_parked();

    let toolbar_before = cx
        .debug_bounds("nodepool-source-tabs")
        .expect("filter toolbar must render");
    let row_before = cx
        .debug_bounds("nodepool-row-0")
        .expect("nodepool row 0 must render");

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state
                .apply_realtime(crate::domain::RealtimeEvent::NodeRoutesCompared(Ok(vec![
                    crate::config::NodeMetricsEntry {
                        node_id: "nd_exit".into(),
                        dialers: Vec::new(),
                        revision: "rev-1".into(),
                        ipv4: Some(crate::config::IpFamilyObservation {
                            ip: "203.0.113.123".into(),
                            country: Some("United States".into()),
                            country_code: Some("US".into()),
                            region: None,
                            city: None,
                            asn: Some("AS64500".into()),
                            org: None,
                            ip_type: None,
                            probed_at: 100,
                            provider_id: "auto".into(),
                        }),
                        ipv6: Some(crate::config::IpFamilyObservation {
                            ip: "2001:db8:ffff:ffff:ffff:ffff:ffff:ffff".into(),
                            country: Some("United States".into()),
                            country_code: Some("US".into()),
                            region: None,
                            city: None,
                            asn: Some("AS64501".into()),
                            org: None,
                            ip_type: None,
                            probed_at: 100,
                            provider_id: "auto".into(),
                        }),
                        delay_ms: Some(120),
                        probed_at: 100,
                    },
                    crate::config::NodeMetricsEntry {
                        node_id: "nd_exit".into(),
                        dialers: vec!["nd_relay".into()],
                        revision: "rev-1".into(),
                        ipv4: None,
                        ipv6: None,
                        delay_ms: Some(85),
                        probed_at: 100,
                    },
                ])));
            cx.notify();
        });
    });
    cx.run_until_parked();

    let panel_bounds = cx
        .debug_bounds("nodepool-route-comparison")
        .expect("route comparison floating panel must render when results arrive");
    let quarantine_bounds = cx
        .debug_bounds("startup-config-quarantine-toast")
        .expect("bottom-right global quarantine toast must remain visible");
    let close_btn = cx
        .debug_bounds("dismiss-comparison")
        .expect("route comparison close button must render");
    assert!(
        panel_bounds.bottom() <= quarantine_bounds.top(),
        "top-anchored route comparison panel must not overlap bottom-right global overlays"
    );
    assert!(
        close_btn.bottom() <= quarantine_bounds.top(),
        "route comparison close button must remain unoccluded by bottom-right global overlays"
    );

    let toolbar_after = cx
        .debug_bounds("nodepool-source-tabs")
        .expect("filter toolbar must stay visible");
    let row_after = cx
        .debug_bounds("nodepool-row-0")
        .expect("nodepool row 0 must stay visible");
    assert!(
        (toolbar_after.origin.y - toolbar_before.origin.y).abs() <= gpui_kit::px(0.5),
        "route comparison overlay must not shift filter toolbar"
    );
    assert!(
        (row_after.origin.y - row_before.origin.y).abs() <= gpui_kit::px(0.5),
        "route comparison overlay must not shift table rows"
    );

    cx.simulate_click(close_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("nodepool-route-comparison").is_none(),
        "closing route comparison overlay while global quarantine toast is visible must dismiss it"
    );
    assert!(
        cx.debug_bounds("startup-config-quarantine-toast").is_some(),
        "closing route comparison must leave global quarantine toast intact"
    );
}

#[gpui_kit::test]
fn inline_script_operation_error_toasts_without_shifting_editor(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, rx, cx) = setup(cx);
    let main_id = ProfileId::parse("main").unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state
                .daemon_capabilities
                .push(crate::script::CAPABILITY.into());
            v.state.page = crate::ui::Page::Profiles;
            v.state.selected_profile = Some(main_id.clone());
            v.state.profiles = vec![
                Profile::new(
                    main_id.clone(),
                    "Main",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
            ];
            cx.notify();
        });
    });
    cx.run_until_parked();

    cx.update(|window, cx| view.update(cx, |v, cx| v.open_inline_script(None, window, cx)));
    let load_req = rx.try_recv().expect("GetProfileScript dispatched");
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.script_response(
                &response(
                    &load_req,
                    Ok(AppCommandOutput::ProfileScript(
                        crate::script::ProfileScript {
                            draft: "function main(c){return c;}".into(),
                            active: None,
                            published: Some("function main(c){return c;}".into()),
                            has_draft: false,
                            revision: "rev-1".into(),
                        },
                    )),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();

    let editor_before = cx
        .debug_bounds("profiles-inline-script-editor")
        .expect("inline script editor must render");
    let before_notifications = cx.update(|window, cx| window.notifications(cx).len());

    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.submit_script("save", window, cx);
        });
    });
    let save_req = rx.try_recv().expect("SaveScriptDraft dispatched");
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.script_response(
                &response(
                    &save_req,
                    Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        "SyntaxError: unexpected token",
                    )),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();

    let after_notifications = cx.update(|window, cx| window.notifications(cx).len());
    assert!(
        after_notifications > before_notifications,
        "script save error must surface via floating notification"
    );
    let editor_after = cx
        .debug_bounds("profiles-inline-script-editor")
        .expect("inline script editor must remain visible");
    assert!(
        (editor_after.origin.y - editor_before.origin.y).abs() <= gpui_kit::px(0.5),
        "script error notification must not shift editor top"
    );
    assert!(
        (editor_after.size.height - editor_before.size.height).abs() <= gpui_kit::px(0.5),
        "script error notification must not shrink editor height"
    );
}

#[gpui_kit::test]
fn inline_script_initial_load_failure_shows_retry_empty_state_without_toolbar_shift(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, rx, cx) = setup(cx);
    let main_id = ProfileId::parse("main").unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(760.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state
                .daemon_capabilities
                .push(crate::script::CAPABILITY.into());
            v.state.page = crate::ui::Page::Profiles;
            v.state.selected_profile = Some(main_id.clone());
            v.state.profiles = vec![
                Profile::new(
                    main_id.clone(),
                    "Main",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
            ];
            cx.notify();
        });
    });
    cx.run_until_parked();

    cx.update(|window, cx| view.update(cx, |v, cx| v.open_inline_script(None, window, cx)));
    let first_load = rx.try_recv().expect("initial GetProfileScript dispatched");
    cx.run_until_parked();
    let toolbar_before = cx
        .debug_bounds("profiles-script-toolbar")
        .expect("script toolbar must render");

    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.script_response(
                &response(
                    &first_load,
                    Err(AppError::new(
                        ErrorCode::StorageFailed,
                        "failed to read global script",
                    )),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();

    let toolbar_after = cx
        .debug_bounds("profiles-script-toolbar")
        .expect("script toolbar must stay visible");
    assert!(
        (toolbar_after.origin.y - toolbar_before.origin.y).abs() <= gpui_kit::px(0.5)
            && (toolbar_after.size.height - toolbar_before.size.height).abs() <= gpui_kit::px(0.5),
        "initial script load failure must not shift toolbar"
    );
    assert!(
        cx.debug_bounds("profiles-inline-script-load-error")
            .is_some(),
        "initial script load failure must render empty-state error in editor body"
    );
    let retry_btn = cx
        .debug_bounds("retry-inline-script")
        .expect("retry button must render in load-error empty state");
    cx.simulate_click(retry_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();

    let retry_load = rx
        .try_recv()
        .expect("clicking retry must dispatch GetProfileScript");
    assert!(matches!(
        retry_load.request,
        UiRequest::Profile(AppCommand::GetProfileScript { id: None })
    ));

    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.script_response(
                &response(
                    &retry_load,
                    Ok(AppCommandOutput::ProfileScript(
                        crate::script::ProfileScript {
                            draft: "function main(c){return c;}".into(),
                            active: None,
                            published: None,
                            has_draft: false,
                            revision: "rev-retry-1".into(),
                        },
                    )),
                ),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("profiles-inline-script-load-error")
            .is_none(),
        "successful retry must clear load-error empty state"
    );
    assert!(
        cx.debug_bounds("profiles-inline-script-editor").is_some(),
        "successful retry must restore script editor"
    );
}

#[gpui_kit::test]
fn composer_wizard_collapsible_verge_merge_validates_hydrates_and_persists(
    cx: &mut TestAppContext,
) {
    use crate::domain::{ComposedGroupSpec, ComposedNode, ComposedRecipe, ComposedRouting};

    let (view, rx, cx) = setup(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(800.)));

    let existing_id = ProfileId::parse("workflow-merge").unwrap();
    let mut initial_merge = serde_json::Map::new();
    initial_merge.insert("tcp-concurrent".into(), serde_json::json!(true));
    let existing_recipe = ComposedRecipe {
        version: 1,
        nodes: vec![ComposedNode {
            node_id: "nd_hk".into(),
            alias: Some("HK-Entry".into()),
            dialer: None,
        }],
        groups: vec![ComposedGroupSpec {
            name: "Proxy".into(),
            group_type: "select".into(),
            proxies: vec!["HK-Entry".into()],
            url: None,
            interval: None,
        }],
        routing: ComposedRouting {
            download_proxy: None,
            rules: Vec::new(),
            fallback: "Proxy".into(),
        },
        verge_merge: Some(initial_merge.clone()),
    };

    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state.nodes = vec![sample_node_entry(
                "manual",
                Some("nd_hk"),
                "manual:nd_hk",
                "HK-Entry",
                "socks5",
            )];
            super::composer::open(
                v,
                Some((existing_id.clone(), "Merged Flow".into(), existing_recipe)),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    // Navigate to Step 3 (Routing): Additional Config (YAML) must be collapsed by default.
    let step_routing = cx.debug_bounds("composer-step-routing").unwrap();
    cx.simulate_click(step_routing.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("composer-merge-toggle").is_some());
    assert!(
        cx.debug_bounds("composer-merge-editor").is_none(),
        "Additional Config (YAML) section must start collapsed by default"
    );

    // Previewing while collapsed preserves hydrated verge_merge verbatim.
    let collapsed_preview = cx.debug_bounds("composer-preview-btn").unwrap();
    cx.simulate_click(collapsed_preview.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let hydrated_req = rx
        .try_recv()
        .expect("hydrated PreviewComposition dispatched");
    let UiRequest::Profile(AppCommand::PreviewComposition { recipe: hydrated }) =
        &hydrated_req.request
    else {
        panic!(
            "expected PreviewComposition, got {:?}",
            hydrated_req.request
        );
    };
    assert_eq!(hydrated.verge_merge, Some(initial_merge));

    // Expanding shows the YAML editor and fixed-height validation status row.
    let toggle = cx.debug_bounds("composer-merge-toggle").unwrap();
    cx.simulate_click(toggle.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let editor_bounds = cx.debug_bounds("composer-merge-editor").unwrap();
    let status_bounds_valid = cx.debug_bounds("composer-merge-status").unwrap();

    // Entering a reserved key shows live validation error without jumping layout height and blocks Submit.
    cx.simulate_click(editor_bounds.center(), gpui_kit::Modifiers::default());
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_keystrokes("backspace");
    cx.simulate_input("proxies: []");
    cx.run_until_parked();
    assert!(cx.debug_bounds("composer-merge-error-badge").is_some());
    let status_bounds_invalid = cx.debug_bounds("composer-merge-status").unwrap();
    assert_eq!(
        status_bounds_valid.size.height, status_bounds_invalid.size.height,
        "live validation error must not cause layout height jump"
    );

    let submit_blocked = cx.debug_bounds("nodepool-compose-submit").unwrap();
    cx.simulate_click(submit_blocked.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(rx.try_recv().is_err());
    assert!(
        cx.debug_bounds("nodepool-dialog-error").is_none(),
        "YAML validation error must stay in the inline status slot without inserting a duplicate footer Alert"
    );
    assert!(cx.debug_bounds("composer-merge-error-badge").is_some());
    let submit_after = cx.debug_bounds("nodepool-compose-submit").unwrap();
    assert_eq!(
        submit_blocked.origin.y, submit_after.origin.y,
        "clicking Submit on invalid YAML must not shift footer vertical position"
    );

    // Replacing with valid top-level YAML clears the error and persists into recipe.verge_merge.
    let editor_bounds = cx.debug_bounds("composer-merge-editor").unwrap();
    cx.simulate_click(editor_bounds.center(), gpui_kit::Modifiers::default());
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_keystrokes("backspace");
    cx.simulate_input("tcp-concurrent: true");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("mode: global");
    cx.run_until_parked();
    assert!(cx.debug_bounds("composer-merge-error-badge").is_none());

    let preview_btn = cx.debug_bounds("composer-preview-btn").unwrap();
    cx.simulate_click(preview_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let preview_req = rx.try_recv().expect("PreviewComposition dispatched");
    let UiRequest::Profile(AppCommand::PreviewComposition { recipe }) = &preview_req.request else {
        panic!("expected PreviewComposition, got {:?}", preview_req.request);
    };
    let preview_merge = recipe
        .verge_merge
        .as_ref()
        .expect("verge_merge must be set");
    assert_eq!(
        preview_merge.get("tcp-concurrent"),
        Some(&serde_json::json!(true))
    );
    assert_eq!(
        preview_merge.get("mode"),
        Some(&serde_json::json!("global"))
    );

    let submit_btn = cx.debug_bounds("nodepool-compose-submit").unwrap();
    cx.simulate_click(submit_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let req = rx.try_recv().expect("ComposeProfile dispatched");
    let UiRequest::Profile(AppCommand::ComposeProfile { id, name, recipe }) = &req.request else {
        panic!("expected ComposeProfile, got {:?}", req.request);
    };
    assert_eq!(id.as_ref(), Some(&existing_id));
    assert_eq!(name, "Merged Flow");
    let saved_merge = recipe
        .verge_merge
        .as_ref()
        .expect("verge_merge must persist");
    assert_eq!(
        saved_merge.get("tcp-concurrent"),
        Some(&serde_json::json!(true))
    );
    assert_eq!(saved_merge.get("mode"), Some(&serde_json::json!("global")));
}

#[gpui_kit::test]
fn batch_refresh_updates_remote_profiles_once_active_last_and_reports_each_result(
    cx: &mut TestAppContext,
) {
    use crate::i18n::Lang;
    let (view, rx, cx) = setup(cx);
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));
    let remote = || ProfileSource::Remote {
        url: "https://example.invalid/profile".into(),
    };
    let profile = |name: &str, source| {
        Profile::new(
            ProfileId::parse(name).unwrap(),
            name,
            source,
            UpdatePolicy::Manual,
            1,
            None,
        )
        .unwrap()
    };
    cx.update(|_, cx| {
        cx.set_reduce_motion(true);
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Profiles;
            v.state.selected_profile = Some(ProfileId::parse("active").unwrap());
            v.state.profiles = vec![
                profile("local", ProfileSource::Local),
                profile("active", remote()),
                profile("first", remote()),
                profile("derived", ProfileSource::Composed),
                profile("busy", remote()),
            ];
            cx.notify();
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}
    let bounds = cx.debug_bounds("update-all-subscriptions").unwrap();
    assert!(bounds.right() <= cx.debug_bounds("refresh-profiles").unwrap().left());
    cx.simulate_click(bounds.center(), Default::default());
    cx.run_until_parked();
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.update_all_subscriptions(window, cx);
            for (name, result, expected) in [
                ("first", Err(AppError::new(ErrorCode::Conflict, "validation conflict")), "Failed"),
                ("busy", Err(AppError::new(ErrorCode::Conflict, crate::config::PROFILE_UPDATE_IN_PROGRESS)), "Skipped"),
                ("active", Ok(AppCommandOutput::None), "Updated"),
            ] {
                let request = rx.try_recv().unwrap();
                let id = ProfileId::parse(name).unwrap();
                assert!(matches!(&request.request, UiRequest::Profile(AppCommand::UpdateRemoteProfile { id: current }) if current == &id));
                assert_eq!(request.operation_len, 1);
                assert!(rx.try_recv().is_err());
                let reply = response(&request, result);
                let unsolicited = UiResponseEnvelope::realtime(reply.response.clone());
                assert!(!v.profiles_page.batch.record(&unsolicited));
                assert!(v.profiles_page.batch.record(&reply));
                v.state.apply_response_envelope(reply);
                v.advance_subscription_batch(window, cx);
                assert_eq!(v.profiles_page.batch.label(&id, Lang::En), Some(expected));
            }
            assert!(!v.profiles_page.batch.running());
            assert_eq!(window.notifications(cx).len(), 1);
            assert!(matches!(rx.try_recv().unwrap().request, UiRequest::Profile(AppCommand::ListProfiles)));
            assert!(matches!(rx.try_recv().unwrap().request, UiRequest::Profile(AppCommand::GetMergeConfig)));
            assert!(rx.try_recv().is_err());
            v.update_all_subscriptions(window, cx);
            let stale = rx.try_recv().unwrap();
            v.daemon_disconnected(window, cx);
            assert!(!v.profiles_page.batch.running());
            assert!(!v.profiles_page.batch.record(&response(&stale, Ok(AppCommandOutput::None))));
            assert!(rx.try_recv().is_err());
        });
    });
}
