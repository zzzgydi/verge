use crate::{
    cell_bridge,
    domain::{Connection, ConnectionPinCandidates, PinMatchKind, PinRuleRequest},
    i18n::{self, tr},
    ui::UiAction,
    view::MainView,
};
use cell_ui::{
    Button as CellButton, ButtonVariant, Icon as CellIcon, Look, TwExt as _, TwSurfaceExt as _,
    palette as c,
    theme::{ink, ink_alpha, is_dark},
    tip,
    tokens::{icon as I, radius, role::line, space, style},
};
use gpui_kit::component::{WindowExt as _, h_flex, notification::Notification, v_flex};
use gpui_kit::*;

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
        let accent_tone = match kind {
            PinnedRuleNoticeKind::Normal => c::SUCCESS,
            PinnedRuleNoticeKind::MergeDisabled | PinnedRuleNoticeKind::ScriptPrecedence => {
                c::WARNING
            }
        };
        let status_icon = match kind {
            PinnedRuleNoticeKind::Normal => CellIcon::Shield,
            PinnedRuleNoticeKind::MergeDisabled | PinnedRuleNoticeKind::ScriptPrecedence => {
                CellIcon::TriangleAlert
            }
        };
        let note = Notification::new()
            .id::<PinnedRuleToast>()
            .autohide(false)
            .content(move |_note, _window, cx| {
                let pending = view_for_action.upgrade().is_none_or(|entity| {
                    let v = entity.read(cx);
                    v.is_pending(&["profile_write"])
                        || v.state.connection_notice.is_some()
                        || v.state.last_pinned_rule.as_deref() != Some(rule_for_action.as_str())
                });
                let view_for_click = view_for_action.clone();
                let rule_for_click = rule_for_action.clone();
                let note_entity = cx.entity().downgrade();
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_n(space::_12)
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start()
                            .gap_n(space::_8)
                            .child(
                                div()
                                    .mt_n(space::_2)
                                    .fixed_box()
                                    .child(status_icon.el(I::MD, ink(accent_tone, cx))),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_n(space::_2)
                                    .child(
                                        div()
                                            .type_style(style::LABEL)
                                            .fg(cx)
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .id("pin-toast-msg")
                                            .w_full()
                                            .min_w_0()
                                            .tooltip(tip(message.clone()))
                                            .child(
                                                cell_bridge::fade_text_tail(
                                                    message.clone(),
                                                    style::CAPTION,
                                                    true,
                                                    ink(c::MUTED_FOREGROUND, cx),
                                                    cx,
                                                )
                                                .w_full(),
                                            ),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .fixed_box()
                            .debug_selector(|| "connections-undo-pin-rule".into())
                            .child(
                                CellButton::new("connections-undo-pin-rule")
                                    .variant(ButtonVariant::Secondary)
                                    .leading(CellIcon::Undo)
                                    .label(tr(lang, "connections.pin_route.undo"))
                                    .disabled(pending)
                                    .on_click(move |_, _, cx| {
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
                                        let _ = note_entity.update(cx, |_, cx| cx.notify());
                                    }),
                            ),
                    )
                    .into_any_element()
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

            let kinds = [
                (
                    PinMatchKind::DomainSuffix,
                    "pin-route-kind-domain_suffix",
                    "connections.pin_route.kind.domain_suffix",
                    candidates.domain_suffix,
                ),
                (
                    PinMatchKind::Domain,
                    "pin-route-kind-domain",
                    "connections.pin_route.kind.domain",
                    candidates.domain,
                ),
                (
                    PinMatchKind::IpCidr,
                    "pin-route-kind-ip_cidr",
                    "connections.pin_route.kind.ip_cidr",
                    candidates.ip_cidr,
                ),
            ]
            .into_iter()
            .filter_map(|(kind, id, label_key, pattern)| Some((kind, id, label_key, pattern?)));

            let scope_hint_key = "connections.pin_route.scope_profile";
            let scope_hint_selector = "pin-route-scope-profile";

            let dark = is_dark(cx);
            dialog
                .title(tr(lang, "connections.pin_route.title"))
                .width(rems(32.).to_pixels(window.rem_size()))
                .child(
                    v_flex()
                        .gap_n(space::_14)
                        .child(
                            div()
                                .type_style(style::NOTE)
                                .muted_fg(cx)
                                .whitespace_normal()
                                .child(tr(lang, "connections.pin_route.desc")),
                        )
                        .child(
                            v_flex()
                                .gap_n(space::_6)
                                .child(
                                    div()
                                        .type_style(style::LABEL)
                                        .fg(cx)
                                        .child(tr(lang, "connections.pin_route.match_type")),
                                )
                                .child(h_flex().gap_n(space::_6).flex_wrap().children(kinds.map(
                                    |(kind, id, label_key, pattern)| {
                                        let active = selected_kind == kind;
                                        let state_handle = dialog_state.clone();
                                        let look = if active {
                                            Look::new()
                                                .fill(ink_alpha(
                                                    c::PRIMARY,
                                                    if dark { 0.18 } else { 0.10 },
                                                    cx,
                                                ))
                                                .border(line::HAIRLINE, ink(c::PRIMARY, cx))
                                        } else {
                                            Look::new()
                                                .fill(ink(c::CARD, cx))
                                                .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx))
                                                .hover(ink(c::ACCENT, cx))
                                                .press(ink(c::ACCENT_PRESSED, cx))
                                        };
                                        let fg = if active {
                                            ink(c::PRIMARY, cx)
                                        } else {
                                            ink(c::FOREGROUND, cx)
                                        };
                                        let chip_label =
                                            format!("{}: {pattern}", tr(lang, label_key));
                                        div()
                                            .id(id)
                                            .debug_selector(move || id.into())
                                            .max_w_full()
                                            .min_w_0()
                                            .h_n(space::_28)
                                            .px_n(space::_10)
                                            .centered()
                                            .cursor_pointer()
                                            .tooltip(tip(chip_label.clone()))
                                            .child(cell_bridge::fade_text_tail(
                                                chip_label,
                                                style::LABEL,
                                                false,
                                                fg,
                                                cx,
                                            ))
                                            .on_click(move |_, _, cx| {
                                                state_handle.update(cx, |state, cx| {
                                                    state.selected_kind = kind;
                                                    cx.notify();
                                                });
                                            })
                                            .squircle_look(radius::CONTROL, look)
                                    },
                                ))),
                        )
                        .child(
                            v_flex()
                                .gap_n(space::_6)
                                .child(
                                    div()
                                        .type_style(style::LABEL)
                                        .fg(cx)
                                        .child(tr(lang, "connections.pin_route.target")),
                                )
                                .child(h_flex().gap_n(space::_6).flex_wrap().children(
                                    targets.into_iter().enumerate().map(|(ix, target)| {
                                        let active = selected_target == target;
                                        let state_handle = dialog_state.clone();
                                        let target_click = target.clone();
                                        let look = if active {
                                            Look::new()
                                                .fill(ink_alpha(
                                                    c::PRIMARY,
                                                    if dark { 0.18 } else { 0.10 },
                                                    cx,
                                                ))
                                                .border(line::HAIRLINE, ink(c::PRIMARY, cx))
                                        } else {
                                            Look::new()
                                                .fill(ink(c::CARD, cx))
                                                .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx))
                                                .hover(ink(c::ACCENT, cx))
                                                .press(ink(c::ACCENT_PRESSED, cx))
                                        };
                                        let fg = if active {
                                            ink(c::PRIMARY, cx)
                                        } else {
                                            ink(c::FOREGROUND, cx)
                                        };
                                        let target_tip = target.clone();
                                        div()
                                            .id(SharedString::from(format!(
                                                "pin-route-target-{ix}"
                                            )))
                                            .debug_selector(move || {
                                                format!("pin-route-target-{ix}")
                                            })
                                            .max_w_full()
                                            .min_w_0()
                                            .h_n(space::_28)
                                            .px_n(space::_10)
                                            .centered()
                                            .cursor_pointer()
                                            .tooltip(tip(target_tip))
                                            .child(cell_bridge::fade_text(
                                                target,
                                                style::LABEL,
                                                false,
                                                fg,
                                                cx,
                                            ))
                                            .on_click(move |_, _, cx| {
                                                state_handle.update(cx, |state, cx| {
                                                    state.selected_target = target_click.clone();
                                                    cx.notify();
                                                });
                                            })
                                            .squircle_look(radius::CONTROL, look)
                                    }),
                                )),
                        )
                        .child(
                            v_flex()
                                .p_n(space::_14)
                                .gap_n(space::_6)
                                .child(
                                    div()
                                        .type_style(style::CAPTION)
                                        .muted_fg(cx)
                                        .child(tr(lang, "connections.pin_route.preview")),
                                )
                                .child(
                                    div()
                                        .id("pin-route-preview-wrap")
                                        .debug_selector(|| "pin-route-preview".into())
                                        .w_full()
                                        .min_w_0()
                                        .tooltip(tip(preview.clone()))
                                        .child(
                                            cell_bridge::fade_text_tail(
                                                preview,
                                                style::LABEL,
                                                true,
                                                ink(c::FOREGROUND, cx),
                                                cx,
                                            )
                                            .w_full(),
                                        ),
                                )
                                .child(
                                    div()
                                        .debug_selector(move || scope_hint_selector.into())
                                        .type_style(style::CAPTION)
                                        .muted_fg(cx)
                                        .whitespace_normal()
                                        .child(tr(lang, scope_hint_key)),
                                )
                                .squircle_look(
                                    radius::CARD,
                                    Look::new()
                                        .fill(ink(c::CARD, cx))
                                        .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx))
                                        .clip(),
                                ),
                        ),
                )
                .footer({
                    let view = view.clone();
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_n(space::_8)
                        .child(
                            CellButton::new("pin-route-cancel")
                                .variant(ButtonVariant::Secondary)
                                .label(tr(lang, "common.cancel"))
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            div()
                                .debug_selector(|| "pin-route-confirm".into())
                                .child(
                                    CellButton::new("pin-route-confirm")
                                        .variant(ButtonVariant::Primary)
                                        .label(tr(lang, "connections.pin_route.apply"))
                                        .disabled(request.is_none())
                                        .on_click(move |_, window, cx| {
                                            if let Some(req) = request.clone() {
                                                view.update(cx, |view, cx| {
                                                    view.dispatch(
                                                        UiAction::PinConnectionRule(req),
                                                        cx,
                                                    );
                                                });
                                                window.close_dialog(cx);
                                            }
                                        }),
                                ),
                        )
                })
        });
    }
}
