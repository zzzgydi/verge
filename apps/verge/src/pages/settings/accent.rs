use crate::appearance::{
    ACCENT_PRESETS, accent_to_hsla, contrasting_swatch_ink, is_preset_accent, metrics,
    preset_swatch_hsla,
};
use crate::domain::ApplicationSettings;
use crate::i18n::{Lang, tr};
use crate::pages::settings::components::{SettingRow, field};
use crate::view::MainView;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, button::Button,
    color_picker::ColorPicker, h_flex, tooltip::Tooltip,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

pub(super) fn build_accent_row(
    view: &MainView,
    settings: &ApplicationSettings,
    lang: Lang,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> SettingRow {
    let mode = cx.theme().mode;
    let selected_accent = settings.accent_color;
    let custom_accent = selected_accent.filter(|_| !is_preset_accent(selected_accent));
    let featured_colors: Vec<Hsla> = ACCENT_PRESETS
        .iter()
        .filter_map(|preset| preset.color)
        .map(accent_to_hsla)
        .collect();
    let custom_label: SharedString = match custom_accent {
        Some(color) => color.to_hex_upper().into(),
        None => tr(lang, "settings.accent.custom").into(),
    };

    let swatches = h_flex()
        .items_center()
        .gap(px(4.))
        .children(ACCENT_PRESETS.iter().map(|preset| {
            let swatch = preset_swatch_hsla(preset, mode);
            let selected = selected_accent == preset.color;
            let preset_color = preset.color;
            let label = SharedString::from(tr(lang, preset.label_key));
            let tooltip_text = match preset.color {
                Some(color) => SharedString::from(format!(
                    "{} ({})",
                    tr(lang, preset.label_key),
                    color.to_hex_upper()
                )),
                None => label.clone(),
            };
            let swatch_id = SharedString::from(format!("accent-preset-{}", preset.id));
            let debug_id = swatch_id.clone();
            let focus_handle = window
                .use_keyed_state(swatch_id.clone(), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
                .tab_index(0)
                .tab_stop(true);
            let ring_color = if selected {
                cx.theme().foreground
            } else {
                cx.theme().border
            };

            div()
                .id(swatch_id)
                .debug_selector(move || debug_id.to_string())
                .role(Role::RadioButton)
                .aria_label(label)
                .aria_selected(selected)
                .aria_toggled(if selected {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .track_focus(&focus_handle)
                .focus_visible(|style| {
                    style.shadow(vec![BoxShadow {
                        color: cx.theme().ring,
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(0.),
                        spread_radius: px(2.),
                        inset: false,
                    }])
                })
                .flex()
                .items_center()
                .justify_center()
                .size(px(22.))
                .rounded_full()
                .border_1()
                .border_color(ring_color)
                .when(selected, |el| el.border_2().p(px(1.)))
                .cursor_pointer()
                .tooltip(move |window, cx| Tooltip::new(tooltip_text.clone()).build(window, cx))
                .on_mouse_down(MouseButton::Left, |_, window, _| {
                    window.prevent_default();
                })
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    if !event.keystroke.modifiers.modified()
                        && matches!(event.keystroke.key.as_str(), "enter" | "space")
                    {
                        this.set_accent_color(preset_color, window, cx);
                        cx.stop_propagation();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_accent_color(preset_color, window, cx);
                }))
                .child(
                    div()
                        .size_full()
                        .rounded_full()
                        .bg(swatch)
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(selected, |inner| {
                            inner.child(
                                Icon::new(IconName::Check)
                                    .size(px(10.))
                                    .text_color(contrasting_swatch_ink(swatch)),
                            )
                        }),
                )
        }));

    let divider = div()
        .w(px(1.))
        .h(px(14.))
        .bg(cx.theme().border)
        .flex_shrink_0();

    let custom_picker = h_flex()
        .debug_selector(|| "settings-accent-custom".into())
        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
        .px(px(6.))
        .gap(px(4.))
        .items_center()
        .rounded(px(6.))
        .border_1()
        .text_xs()
        .when(custom_accent.is_some(), |pill| {
            pill.bg(cx.theme().list_active)
                .border_color(cx.theme().list_active_border)
                .text_color(cx.theme().accent_foreground)
                .font_weight(FontWeight::MEDIUM)
        })
        .when(custom_accent.is_none(), |pill| {
            pill.bg(cx.theme().background)
                .border_color(cx.theme().border)
                .text_color(cx.theme().muted_foreground)
        })
        .when(custom_accent.is_some(), |pill| {
            pill.child(
                Icon::new(IconName::Check)
                    .size(px(10.))
                    .text_color(cx.theme().accent_foreground),
            )
        })
        .child(
            ColorPicker::new(&view.accent_color_picker)
                .xsmall()
                .anchor(Anchor::TopRight)
                .featured_colors(featured_colors)
                .accessibility_label(tr(lang, "settings.accent.custom"))
                .accessibility_id("settings-accent-custom")
                .label(custom_label)
                .cursor_pointer(),
        );

    let is_default = selected_accent.is_none();
    let reset_button = Button::new("reset-accent-color")
        .debug_selector(|| "reset-accent-color".into())
        .label(tr(lang, "settings.accent.reset"))
        .small()
        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
        .outline()
        .disabled(is_default)
        .tooltip(tr(lang, "settings.accent.reset.tooltip"))
        .when(!is_default, |button| button.cursor_pointer())
        .on_click(cx.listener(|this, _, window, cx| {
            this.set_accent_color(None, window, cx);
        }));

    field()
        .debug_id("settings-accent-color")
        .label(tr(lang, "settings.accent"))
        .description(tr(lang, "settings.accent.desc"))
        .keywords(&[
            "accent",
            "color",
            "theme",
            "brand",
            "hex",
            "purple",
            "主题色",
            "配色",
            "主色",
            "颜色",
        ])
        .child(
            h_flex()
                .items_center()
                .justify_end()
                .gap(px(6.))
                .child(swatches)
                .child(divider)
                .child(custom_picker)
                .child(reset_button),
        )
}

#[cfg(test)]
mod tests {
    use crate::appearance::{BRAND_PURPLE_DARK, BRAND_PURPLE_LIGHT};
    use crate::domain::{
        AccentColor, AppCommand, ApplicationSettings, ApplicationSettingsSnapshot, ThemePreference,
    };
    use crate::ui::{Page, UiRequest};
    use crate::view::MainView;
    use gpui_kit::component::{ActiveTheme as _, Root};
    use gpui_kit::{AppContext as _, Hsla, Modifiers, TestAppContext, px, rgb, size};
    use std::{cell::RefCell, rc::Rc, sync::mpsc};

    #[gpui_kit::test]
    fn accent_picker_preset_custom_hex_and_reset_apply_immediately_and_persist(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(true);
        });
        let (tx, rx) = mpsc::sync_channel(32);
        let slot = Rc::new(RefCell::new(None));
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MainView::new(tx, window, cx));
            view.update(cx, |v, cx| {
                v.state.page = Page::Settings;
                v.state.application_settings = Some(ApplicationSettingsSnapshot {
                    settings: ApplicationSettings {
                        theme: ThemePreference::Light,
                        language: "zh-CN".into(),
                        ..ApplicationSettings::default()
                    },
                    data_directory: "/tmp/verge-accent-test".into(),
                    app_version: None,
                    network_scene_status: Default::default(),
                });
                v.sync_theme(window, cx);
                v.sync_form_inputs(window, cx);
            });
            *slot.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = slot.borrow().clone().unwrap();

        // Compact row fits cleanly within both supported desktop sizes.
        for (width, height) in [(960., 640.), (1280., 800.)] {
            cx.simulate_resize(size(px(width), px(height)));
            cx.run_until_parked();
            let row = cx
                .debug_bounds("settings-accent-color")
                .expect("accent row renders in Settings -> General");
            let custom = cx
                .debug_bounds("settings-accent-custom")
                .expect("custom color picker trigger renders");
            let reset = cx
                .debug_bounds("reset-accent-color")
                .expect("reset button renders");
            assert!(custom.right() <= row.right());
            assert!(reset.right() <= row.right());
            assert!(reset.right() <= px(width));
            for selector in [
                "accent-preset-default",
                "accent-preset-blue",
                "accent-preset-teal",
                "accent-preset-green",
                "accent-preset-amber",
                "accent-preset-rose",
            ] {
                let bounds = cx
                    .debug_bounds(selector)
                    .expect("each curated preset swatch renders");
                assert!(bounds.right() <= px(width));
            }
        }

        // Default brand color is Version A light purple.
        cx.update(|_, cx| {
            assert_eq!(cx.theme().primary, Hsla::from(rgb(BRAND_PURPLE_LIGHT)));
        });

        // Clicking a curated preset applies immediately and dispatches UpdateApplicationSettings.
        let blue = AccentColor::from_rgb_u32(0x3b6cb7);
        let blue_swatch = cx.debug_bounds("accent-preset-blue").unwrap();
        cx.simulate_click(blue_swatch.center(), Modifiers::default());
        cx.run_until_parked();

        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx)
                    .state
                    .application_settings
                    .as_ref()
                    .unwrap()
                    .settings
                    .accent_color,
                Some(blue)
            );
            assert_ne!(cx.theme().primary, Hsla::from(rgb(BRAND_PURPLE_LIGHT)));
        });
        let persisted_blue = std::iter::from_fn(|| rx.try_recv().ok()).any(|env| {
            matches!(
                env.request,
                UiRequest::Profile(AppCommand::UpdateApplicationSettings { settings })
                    if settings.accent_color == Some(blue)
            )
        });
        assert!(persisted_blue, "preset selection must persist via daemon");

        // Committing an arbitrary 6-digit hex in GPUI Kit ColorPicker updates immediately and persists.
        let custom = AccentColor::parse("#12ab89").unwrap();
        cx.update(|window, cx| {
            let picker = view.read(cx).accent_color_picker.clone();
            picker.update(cx, |state, cx| {
                state.set_open(true, cx);
                assert!(state.commit_hex("#12ab89", window, cx).is_some());
            });
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx)
                    .state
                    .application_settings
                    .as_ref()
                    .unwrap()
                    .settings
                    .accent_color,
                Some(custom)
            );
        });
        let persisted_custom = std::iter::from_fn(|| rx.try_recv().ok()).any(|env| {
            matches!(
                env.request,
                UiRequest::Profile(AppCommand::UpdateApplicationSettings { settings })
                    if settings.accent_color == Some(custom)
            )
        });
        assert!(
            persisted_custom,
            "custom hex commit must persist via daemon"
        );

        // Committing the same color that was just previewed must flush one write.
        let _ = rx.try_iter().count();
        let dragged = AccentColor::from_rgb_u32(0xbbaa88);
        cx.update(|window, cx| {
            let picker = view.read(cx).accent_color_picker.clone();
            picker.update(cx, |state, cx| {
                state.set_open(true, cx);
                state.update_color(rgb(dragged.rgb_u32()).into(), window, cx);
            });
        });
        cx.run_until_parked();
        assert!(rx.try_recv().is_err());
        cx.update(|window, cx| {
            let picker = view.read(cx).accent_color_picker.clone();
            picker.update(cx, |state, cx| {
                state.commit_hex("#bbaa88", window, cx).unwrap();
            });
        });
        cx.run_until_parked();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(250));
        cx.run_until_parked();
        let saves: Vec<_> = rx
            .try_iter()
            .filter_map(|env| match env.request {
                UiRequest::Profile(AppCommand::UpdateApplicationSettings { settings }) => {
                    settings.accent_color
                }
                _ => None,
            })
            .collect();
        assert_eq!(saves, vec![dragged]);

        // Switching to Dark mode preserves the custom accent and re-derives a dark-readable primary.
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.state
                    .application_settings
                    .as_mut()
                    .unwrap()
                    .settings
                    .theme = ThemePreference::Dark;
                v.sync_theme(window, cx);
                cx.notify();
            });
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert!(cx.theme().is_dark());
            assert_ne!(cx.theme().primary, Hsla::from(rgb(BRAND_PURPLE_DARK)));
        });

        // Clicking Reset restores None and exact Version A dark brand primary (#c9abe6).
        let reset = cx.debug_bounds("reset-accent-color").unwrap();
        cx.simulate_click(reset.center(), Modifiers::default());
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx)
                    .state
                    .application_settings
                    .as_ref()
                    .unwrap()
                    .settings
                    .accent_color,
                None
            );
            assert_eq!(cx.theme().primary, Hsla::from(rgb(BRAND_PURPLE_DARK)));
        });
        let persisted_reset = std::iter::from_fn(|| rx.try_recv().ok()).any(|env| {
            matches!(
                env.request,
                UiRequest::Profile(AppCommand::UpdateApplicationSettings { settings })
                    if settings.accent_color.is_none()
            )
        });
        assert!(persisted_reset, "reset button must persist default accent");
    }
}
