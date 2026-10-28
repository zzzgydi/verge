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
        let button = if remote {
            "import-remote"
        } else {
            "import-local"
        };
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
        assert!(feedback.top() >= gpui_kit::px(0.));
        assert!(feedback.size.height > gpui_kit::px(0.));
        assert!(feedback.bottom() <= gpui_kit::px(640.));
        assert!(
            feedback.bottom() <= bounds.top(),
            "pending feedback stays above the fixed buttons"
        );
        let request = rx.try_recv().unwrap();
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
        assert!(feedback.top() >= gpui_kit::px(0.));
        assert!(feedback.size.height > gpui_kit::px(0.));
        assert!(feedback.bottom() <= gpui_kit::px(640.));
        assert!(
            feedback.bottom() <= bounds.top(),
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
                    Ok(AppCommandOutput::MergeConfigYaml { yaml: "old".into() }),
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
                        },
                    )),
                ),
                window,
                cx,
            );
            view.submit_script("save", cx);
            assert!(rx.try_recv().is_err());
            view.script_response(
                &response(
                    &current,
                    Ok(AppCommandOutput::ProfileScript(
                        crate::script::ProfileScript {
                            draft: "fresh draft".into(),
                            active: None,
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
            view.submit_script("save", cx);
        })
    });
    assert!(
        matches!(rx.try_recv().unwrap().request,UiRequest::Profile(AppCommand::SaveScriptDraft{source,..}) if source=="fresh draft")
    );
    cx.update(|window, cx| window.close_sheet(cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("open-global-script").is_some());
    assert!(cx.debug_bounds("edit-profile-script").is_none());
    assert!(cx.debug_bounds("edit-profile-details").is_none());
    let more = cx.debug_bounds("profile-more").unwrap();
    cx.simulate_click(more.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    cx.simulate_keystrokes("down down enter");
    cx.run_until_parked();
    assert!(rx.try_iter().any(|r| matches!(
        r.request,
        UiRequest::Profile(AppCommand::GetProfileScript { .. })
    )));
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
    cx.simulate_keystrokes("cmd-a");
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
    cx.simulate_keystrokes("cmd-a");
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
