use crate::{
    appearance::{
        self, ACCENT_PRESETS, accent_to_hsla, contrasting_swatch_ink, metrics, preset_swatch_hsla,
    },
    domain::AccentColor,
    i18n::{Lang, tr},
    view::MainView,
};
use cell_ui::palette as c;
use cell_ui::theme::ink;
use cell_ui::tokens::{space, style as ts};
use cell_ui::{
    ControlSize, Icon as CellIcon, Input as CellInput, SegmentItem, Segmented as CellSegmented,
    TwExt as _,
};
use gpui_kit::base::{ColorSwatch, Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    color_picker::ColorPickerState,
    h_flex,
    popover::Popover,
    separator::Separator,
    slider::SliderState,
    theme,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

pub(super) fn picker(
    view: &MainView,
    accent: Option<AccentColor>,
    lang: Lang,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> impl IntoElement + use<> {
    let state = &view.accent_color_picker;
    let open = state.read(cx).is_open();
    let mode = cx.theme().mode;
    let current = accent.map_or_else(|| appearance::default_accent_hsla(mode), accent_to_hsla);
    let trigger = Button::new("settings-accent-custom")
        .debug_selector(|| "settings-accent-custom".into())
        .ghost()
        .small()
        .size(px(metrics::TOOLBAR_CONTROL_HEIGHT))
        .p_0()
        .cursor_pointer()
        .tooltip(tr(lang, "settings.accent"))
        .accessibility_label(tr(lang, "settings.accent"))
        .child(chip(current, cx).size(px(18.)));
    let target = state.clone();
    Popover::new("theme-colors")
        .trigger(trigger)
        .anchor(Anchor::TopRight)
        .w(px(288.))
        .open(open)
        .on_open_change(move |open, window, cx| {
            target.update(cx, |picker, cx| {
                if *open {
                    picker.set_value(current, window, cx);
                }
                picker.set_open(*open, cx);
            });
        })
        .when(open, |popup| {
            popup.child(panel(state, accent, lang, window, cx))
        })
}

fn chip(color: Hsla, cx: &App) -> Div {
    div()
        .rounded(px(5.))
        .bg(color)
        .border_1()
        .border_color(ink(c::HAIRLINE_STRONG, cx))
}

fn swatch(id: SharedString, color: Hsla, selected: bool, cx: &App) -> ColorSwatch {
    let check_ink = contrasting_swatch_ink(color);
    let outline = ink(c::FOREGROUND, cx);
    ColorSwatch::new(id.clone(), color)
        .debug_selector(move || id.to_string())
        .selected(selected)
        .flex()
        .items_center()
        .justify_center()
        .h(px(20.))
        .flex_1()
        .rounded(px(4.))
        .bg(color)
        .border_1()
        .border_color(outline.opacity(0.12))
        .hover(move |s| s.border_color(outline))
        .focus_visible(move |s| s.border_2().border_color(outline))
        .cursor_pointer()
        .when(selected, |s| s.child(CellIcon::Check.el(12., check_ink)))
}

fn panel(
    state: &Entity<ColorPickerState>,
    accent: Option<AccentColor>,
    lang: Lang,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> Div {
    let mode = cx.theme().mode;
    let presets = h_flex()
        .w_full()
        .gap_1()
        .children(ACCENT_PRESETS.iter().map(|preset| {
            let view = cx.entity();
            let label = tr(lang, preset.label_key);
            swatch(
                format!("accent-preset-{}", preset.id).into(),
                preset_swatch_hsla(preset, mode),
                accent == preset.color,
                cx,
            )
            .h(px(24.))
            .accessibility_label(label)
            .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
            .on_click(move |_, _, window, cx| {
                view.update(cx, |view, cx| {
                    view.set_accent_color(preset.color, window, cx)
                });
            })
        }));
    let picker = state.read(cx);
    let tab = picker.active_tab();
    let color = picker
        .displayed_color()
        .unwrap_or_else(|| appearance::default_accent_hsla(mode));
    let input = picker.hex_input().clone();
    let sliders = picker.sliders().clone();
    let tabs_state = state.clone();
    let tabs = div()
        .relative()
        .w_full()
        .child(
            CellSegmented::new(
                "accent-tabs",
                vec![
                    SegmentItem::new("palette", tr(lang, "settings.accent.palette")),
                    SegmentItem::new("hsl", "HSL"),
                ],
                if tab == 0 { "palette" } else { "hsl" },
            )
            .glass(true)
            .full_width()
            .tone(ink(c::POPOVER, cx))
            .on_change(move |value, _, cx| {
                let index = if value.as_ref() == "hsl" { 1 } else { 0 };
                tabs_state.update(cx, |picker, cx| picker.set_active_tab(index, cx));
            }),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .debug_selector(|| "accent-palette".into()),
                )
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .debug_selector(|| "accent-hsl".into()),
                ),
        );
    let mut panel = v_flex()
        .debug_selector(|| "accent-panel".into())
        .gap_3()
        .child(presets)
        .child(tabs);
    if tab == 0 {
        let rows: [fn(usize) -> Hsla; 9] = [
            theme::stone,
            theme::red,
            theme::orange,
            theme::yellow,
            theme::green,
            theme::cyan,
            theme::blue,
            theme::purple,
            theme::pink,
        ];
        let grid = v_flex()
            .gap_1()
            .children(rows.into_iter().enumerate().map(|(row, scale)| {
                h_flex().gap_1().children(
                    [950, 900, 800, 700, 600, 500, 400, 300, 200, 100, 50].map(|shade| {
                        let color = scale(shade);
                        let target = state.clone();
                        let hover = state.clone();
                        swatch(
                            format!("accent-color-{row}-{shade}").into(),
                            color,
                            accent == Some(appearance::hsla_to_accent(color)),
                            cx,
                        )
                        .on_hover(move |color, entered, window, cx| {
                            hover.update(cx, |picker, cx| {
                                if entered {
                                    picker.preview_color(color, window, cx);
                                } else {
                                    picker.clear_preview(window, cx);
                                }
                            })
                        })
                        .on_click(move |color, _, window, cx| {
                            target.update(cx, |picker, cx| picker.select_color(color, window, cx))
                        })
                    }),
                )
            }));
        panel = panel.child(grid);
    } else {
        let hue: [Hsla; 7] = std::array::from_fn(|i| hsla(i as f32 / 6., 1., 0.5, 1.));
        let saturation = [
            hsla(color.h, 0., color.l, 1.),
            hsla(color.h, 1., color.l, 1.),
        ];
        let lightness = [
            theme::black(),
            hsla(color.h, color.s, 0.5, 1.),
            theme::white(),
        ];
        for (slider, key, stops, value) in [
            (
                sliders.hue(),
                "settings.accent.hue",
                &hue[..],
                format!("{:.0}°", color.h * 360.),
            ),
            (
                sliders.saturation(),
                "settings.accent.saturation",
                &saturation[..],
                format!("{:.0}%", color.s * 100.),
            ),
            (
                sliders.lightness(),
                "settings.accent.lightness",
                &lightness[..],
                format!("{:.0}%", color.l * 100.),
            ),
        ] {
            panel = panel.child(slider_row(
                slider,
                key,
                tr(lang, key),
                stops,
                value,
                window,
                cx,
            ));
        }
    }
    panel.child(Separator::horizontal()).child(
        h_flex()
            .items_center()
            .gap_2()
            .child(chip(color.opacity(1.), cx).size(px(20.)).flex_shrink_0())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(CellInput::new(&input).size(ControlSize::Small)),
            ),
    )
}

fn slider_row(
    state: &Entity<SliderState>,
    key: &'static str,
    label: &'static str,
    stops: &[Hsla],
    formatted: String,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let focus = window
        .use_keyed_state(("accent-slider-focus", state.entity_id()), cx, |_, cx| {
            cx.focus_handle()
        })
        .read(cx)
        .clone()
        .tab_index(0)
        .tab_stop(true);
    let value = state.read(cx).value().start();
    let track = h_flex()
        .debug_selector(move || key.into())
        .size_full()
        .children(stops.windows(2).enumerate().map(|(ix, pair)| {
            div()
                .h_full()
                .flex_1()
                .when(ix == 0, |s| s.rounded_l(px(4.)))
                .when(ix + 2 == stops.len(), |s| s.rounded_r(px(4.)))
                .bg(linear_gradient(
                    90.,
                    linear_color_stop(pair[0], 0.),
                    linear_color_stop(pair[1], 1.),
                ))
        }));
    let thumb = SliderThumb::new(state)
        .absolute()
        .left(relative(value))
        .ml_n(-space::_8)
        .top(px(-2.))
        .size(px(16.))
        .rounded_full()
        .border_2()
        .border_color(theme::white())
        .bg(theme::gray_900())
        .shadow_sm()
        .when(focus.is_focused(window), |s| {
            s.border_color(cx.theme().ring)
        });
    h_flex()
        .items_center()
        .gap_3()
        .type_style(ts::LABEL)
        .child(div().w(px(64.)).child(label))
        .child(
            Slider::new(state)
                .flex_1()
                .child(
                    SliderTrack::new(state)
                        .flex()
                        .items_center()
                        .w_full()
                        .h(px(26.))
                        .child(
                            SliderIndicator::new(state)
                                .relative()
                                .w_full()
                                .h(px(12.))
                                .child(track)
                                .child(thumb),
                        ),
                ),
        )
        .child(
            div()
                .w(px(36.))
                .text_right()
                .font_features(appearance::tabular_nums())
                .child(formatted),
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
            let modes = cx.debug_bounds("settings-theme-modes").unwrap();
            assert!(custom.right() <= modes.left());
            assert!(modes.right() <= row.right());
            assert!(cx.debug_bounds("accent-preset-default").is_none());
            cx.simulate_click(custom.center(), Modifiers::default());
            cx.run_until_parked();
            let panel = cx.debug_bounds("accent-panel").unwrap();
            assert!(panel.bottom() <= px(height));
            assert!(panel.left() >= px(0.));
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
            if width == 960. {
                let hsl = cx.debug_bounds("accent-hsl").unwrap();
                cx.simulate_click(hsl.center(), Modifiers::default());
                cx.run_until_parked();
                assert!(cx.debug_bounds("accent-color-0-950").is_none());
                let palette = cx.debug_bounds("accent-palette").unwrap();
                cx.simulate_click(palette.center(), Modifiers::default());
                cx.run_until_parked();
                assert!(cx.debug_bounds("accent-color-0-950").is_some());
                cx.simulate_keystrokes("escape");
                cx.run_until_parked();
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

        // Exercise the real tracks, including the light end of the lightness gradient.
        let trigger = cx.debug_bounds("settings-accent-custom").unwrap();
        cx.simulate_click(trigger.center(), Modifiers::default());
        cx.run_until_parked();
        let hsl = cx.debug_bounds("accent-hsl").unwrap();
        cx.simulate_click(hsl.center(), Modifiers::default());
        cx.run_until_parked();
        for key in [
            "settings.accent.hue",
            "settings.accent.saturation",
            "settings.accent.lightness",
        ] {
            let track = cx.debug_bounds(key).unwrap();
            assert!(track.size.width > px(80.) && track.size.height == px(12.));
            let mut target = track.center();
            target.x = track.left() + track.size.width * 0.8;
            cx.simulate_click(target, Modifiers::default());
            cx.run_until_parked();
        }
        let color = cx.update(|_, cx| view.read(cx).accent_color_picker.read(cx).value().unwrap());
        assert!(
            (color.h - 0.8).abs() < 0.02
                && (color.s - 0.8).abs() < 0.02
                && (color.l - 0.8).abs() < 0.02,
            "{color:?}"
        );
        assert_eq!(color.a, 1.);
        // The default preset is available in both panels and cancels pending slider saves.
        let reset = cx.debug_bounds("accent-preset-default").unwrap();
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
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(250));
        cx.run_until_parked();
        let saved: Vec<_> = rx
            .try_iter()
            .filter_map(|env| match env.request {
                UiRequest::Profile(AppCommand::UpdateApplicationSettings { settings }) => {
                    Some(settings.accent_color)
                }
                _ => None,
            })
            .collect();
        assert_eq!(saved, [None], "no delayed slider save after resetting");
    }
}
