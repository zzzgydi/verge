use crate::{
    appearance,
    domain::{Connection, ConnectionPinCandidates, PinMatchKind, PinRuleRequest},
    i18n::{self, Lang, tr},
    ui::UiAction,
    view::MainView,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _, StyledExt as _,
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    notification::Notification,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

struct PinDialogState {
    candidates: ConnectionPinCandidates,
    selected_kind: PinMatchKind,
    selected_target: String,
    targets: Vec<String>,
}

impl PinDialogState {
    fn current_request(&self) -> Option<PinRuleRequest> {
        let pattern = self.candidates.pattern_for(self.selected_kind)?.to_owned();
        Some(PinRuleRequest {
            match_kind: self.selected_kind,
            pattern,
            target: self.selected_target.clone(),
        })
    }

    fn preview_rule(&self) -> Option<String> {
        self.current_request()?.build_rule().ok()
    }
}

pub(super) fn collect_pin_targets(view: &MainView) -> Vec<String> {
    let mut targets = vec!["DIRECT".to_owned(), "REJECT".to_owned()];
    for group in &view.state.proxies.groups {
        if group.name.eq_ignore_ascii_case("GLOBAL") {
            continue;
        }
        if !targets.iter().any(|existing| existing == &group.name) {
            targets.push(group.name.clone());
        }
    }
    targets
}

pub(crate) struct PinnedRuleToast;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PinnedRuleNoticeKind {
    Normal,
    MergeDisabled,
    ScriptPrecedence,
}

pub(crate) fn clear_pinned_rule_notification(window: &mut Window, cx: &mut App) {
    if window
        .root::<gpui_kit::component::Root>()
        .flatten()
        .is_some()
    {
        window.remove_notification::<PinnedRuleToast>(cx);
    }
}

pub(crate) fn refresh_pinned_rule_notification(window: &mut Window, cx: &mut App) {
    if window
        .root::<gpui_kit::component::Root>()
        .flatten()
        .is_some()
    {
        for note in window.notifications(cx).iter() {
            note.update(cx, |_, cx| cx.notify());
        }
    }
}

impl MainView {
    /// Consolidate pinned-rule feedback + Undo into a single top-right floating notification
    /// (zero layout shift on the Connections page).
    pub(crate) fn push_pinned_rule_notification(
        &mut self,
        rule: String,
        kind: PinnedRuleNoticeKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang();
        let title = match kind {
            PinnedRuleNoticeKind::Normal => tr(lang, "toast.rule_pinned"),
            PinnedRuleNoticeKind::MergeDisabled => tr(lang, "toast.rule_saved_disabled"),
            PinnedRuleNoticeKind::ScriptPrecedence => tr(lang, "toast.rule_pinned_script_note"),
        };
        let message = i18n::fmt(lang, "connections.pin_route.banner", &[("rule", &rule)]);
        let view_for_action = cx.entity().downgrade();
        let view_for_close = cx.entity().downgrade();
        let rule_for_action = rule.clone();
        let rule_for_close = rule;
        let base = match kind {
            PinnedRuleNoticeKind::Normal => Notification::success(message),
            PinnedRuleNoticeKind::MergeDisabled | PinnedRuleNoticeKind::ScriptPrecedence => {
                Notification::warning(message)
            }
        };
        let note = base
            .id::<PinnedRuleToast>()
            .title(title)
            .action(move |_note, _window, cx| {
                let pending = view_for_action.upgrade().is_none_or(|entity| {
                    let v = entity.read(cx);
                    v.is_pending(&["profile_write"])
                        || v.state.connection_notice.is_some()
                        || v.state.last_pinned_rule.as_deref() != Some(rule_for_action.as_str())
                });
                let view_for_click = view_for_action.clone();
                let rule_for_click = rule_for_action.clone();
                Button::new("connections-undo-pin-rule")
                    .debug_selector(|| "connections-undo-pin-rule".into())
                    .label(tr(lang, "connections.pin_route.undo"))
                    .icon(IconName::ArrowLeft)
                    .outline()
                    .disabled(pending)
                    .when(!pending, |b| b.cursor_pointer())
                    .on_click(cx.listener(move |_note, _, _window, cx| {
                        let _ = view_for_click.update(cx, |v, cx| {
                            let busy = v.is_pending(&["profile_write"])
                                || v.state.connection_notice.is_some()
                                || v.state.last_pinned_rule.as_deref()
                                    != Some(rule_for_click.as_str());
                            if !busy {
                                v.dispatch(UiAction::UndoLastPinnedRule, cx);
                            }
                        });
                        // Keep the toast open (with Undo disabled while `profile_write` is pending)
                        // until `UndoLastPinnedRule` succeeds or returns Conflict so dropped/failed
                        // attempts remain retryable.
                        cx.notify();
                    }))
            })
            .on_close(move |_, cx| {
                let _ = view_for_close.update(cx, |v, cx| {
                    if v.state.last_pinned_rule.as_deref() == Some(rule_for_close.as_str()) {
                        v.state.last_pinned_rule = None;
                        cx.notify();
                    }
                });
            });
        window.push_notification(note, cx);
    }

    pub(crate) fn open_pin_route_dialog(
        &mut self,
        connection: Connection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let candidates = ConnectionPinCandidates::from_connection(&connection);
        let Some(default_kind) = candidates.default_kind() else {
            return;
        };
        let lang = self.lang();
        let targets = collect_pin_targets(self);
        // Prefer flipping away from current chain: if currently DIRECT, default to first proxy group when available.
        let currently_direct =
            super::cards::is_direct_chain(&connection, Some(self.state.proxies.as_ref()));
        let default_target = if currently_direct {
            targets
                .iter()
                .find(|t| *t != "DIRECT" && *t != "REJECT")
                .cloned()
                .unwrap_or_else(|| "DIRECT".to_owned())
        } else {
            "DIRECT".to_owned()
        };
        let dialog_state = cx.new(|_| PinDialogState {
            candidates,
            selected_kind: default_kind,
            selected_target: default_target,
            targets,
        });
        let observation = std::rc::Rc::new(cx.observe(&dialog_state, |_, _, cx| cx.notify()));
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, window, cx| {
            let _observation = &observation;
            let snapshot = dialog_state.read(cx);
            let selected_kind = snapshot.selected_kind;
            let selected_target = snapshot.selected_target.clone();
            let candidates = snapshot.candidates.clone();
            let targets = snapshot.targets.clone();
            let preview = snapshot.preview_rule().unwrap_or_default();
            let request = snapshot.current_request();

            let kinds: Vec<(PinMatchKind, &'static str, &'static str, String)> = [
                (
                    PinMatchKind::DomainSuffix,
                    "pin-route-kind-domain_suffix",
                    "connections.pin_route.kind.domain_suffix",
                    candidates.domain_suffix.clone(),
                ),
                (
                    PinMatchKind::Domain,
                    "pin-route-kind-domain",
                    "connections.pin_route.kind.domain",
                    candidates.domain.clone(),
                ),
                (
                    PinMatchKind::IpCidr,
                    "pin-route-kind-ip_cidr",
                    "connections.pin_route.kind.ip_cidr",
                    candidates.ip_cidr.clone(),
                ),
            ]
            .into_iter()
            .filter_map(|(kind, id, label_key, pattern)| Some((kind, id, label_key, pattern?)))
            .collect();

            let scope_hint_key = "connections.pin_route.scope_profile";
            let scope_hint_selector = "pin-route-scope-profile";

            let view_for_apply = view.clone();
            let request_for_apply = request.clone();

            dialog
                .title(tr(lang, "connections.pin_route.title"))
                .width(rems(32.).to_pixels(window.rem_size()))
                .child(
                    v_flex()
                        .gap_3p5()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .whitespace_normal()
                                .child(tr(lang, "connections.pin_route.desc")),
                        )
                        .child(
                            v_flex()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(cx.theme().foreground)
                                        .child(tr(lang, "connections.pin_route.match_type")),
                                )
                                .child(h_flex().gap_1p5().flex_wrap().children(
                                    kinds.into_iter().map(|(kind, id, label_key, pattern)| {
                                        let active = selected_kind == kind;
                                        let state_handle = dialog_state.clone();
                                        Button::new(id)
                                            .debug_selector(move || id.into())
                                            .small()
                                            .outline()
                                            .cursor_pointer()
                                            .selected(active)
                                            .when(active, |b| {
                                                b.bg(cx.theme().primary.opacity(0.12))
                                                    .border_color(cx.theme().primary)
                                                    .text_color(cx.theme().primary)
                                            })
                                            .label(format!("{}: {pattern}", tr(lang, label_key)))
                                            .on_click(move |_, _, cx| {
                                                state_handle.update(cx, |state, cx| {
                                                    state.selected_kind = kind;
                                                    cx.notify();
                                                });
                                            })
                                    }),
                                )),
                        )
                        .child(
                            v_flex()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(cx.theme().foreground)
                                        .child(tr(lang, "connections.pin_route.target")),
                                )
                                .child(h_flex().gap_1p5().flex_wrap().children(
                                    targets.into_iter().enumerate().map(|(ix, target)| {
                                        let active = selected_target == target;
                                        let state_handle = dialog_state.clone();
                                        let target_click = target.clone();
                                        Button::new(SharedString::from(format!(
                                            "pin-route-target-{ix}"
                                        )))
                                        .debug_selector(move || format!("pin-route-target-{ix}"))
                                        .small()
                                        .outline()
                                        .cursor_pointer()
                                        .selected(active)
                                        .when(active, |b| {
                                            b.bg(cx.theme().primary.opacity(0.12))
                                                .border_color(cx.theme().primary)
                                                .text_color(cx.theme().primary)
                                        })
                                        .label(target)
                                        .on_click(
                                            move |_, _, cx| {
                                                state_handle.update(cx, |state, cx| {
                                                    state.selected_target = target_click.clone();
                                                    cx.notify();
                                                });
                                            },
                                        )
                                    }),
                                )),
                        )
                        .child(
                            v_flex()
                                .gap_1()
                                .p_2p5()
                                .rounded(px(8.))
                                .bg(appearance::well_background(cx))
                                .border_1()
                                .border_color(cx.theme().border)
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "connections.pin_route.preview")),
                                )
                                .child(
                                    div()
                                        .debug_selector(|| "pin-route-preview".into())
                                        .text_xs()
                                        .font_medium()
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_color(cx.theme().foreground)
                                        .child(preview),
                                )
                                .child(
                                    div()
                                        .debug_selector(move || scope_hint_selector.into())
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .whitespace_normal()
                                        .child(tr(lang, scope_hint_key)),
                                ),
                        ),
                )
                .footer({
                    let view = view_for_apply.clone();
                    let request = request_for_apply.clone();
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("pin-route-cancel")
                                .label(tr(lang, "common.cancel"))
                                .small()
                                .outline()
                                .cursor_pointer()
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("pin-route-confirm")
                                .debug_selector(|| "pin-route-confirm".into())
                                .label(tr(lang, "connections.pin_route.apply"))
                                .small()
                                .primary()
                                .disabled(request.is_none())
                                .when(request.is_some(), |b| b.cursor_pointer())
                                .on_click(move |_, window, cx| {
                                    if let Some(req) = request.clone() {
                                        view.update(cx, |view, cx| {
                                            view.dispatch(UiAction::PinConnectionRule(req), cx);
                                        });
                                        window.close_dialog(cx);
                                    }
                                }),
                        )
                })
        });
    }
}
