//! Application palette. Component behavior continues to come from GPUI Kit.
pub mod metrics;
use gpui_kit::component::{
    ActiveTheme as _,
    theme::{Theme, ThemeMode},
};
use gpui_kit::{
    App, Background, BoxShadow, FontFeatures, Hsla, linear_color_stop, linear_gradient, point, px,
    rgb,
};
use std::sync::{Arc, OnceLock};

// Shared with the MCP authorization page, which renders outside GPUI.
pub(crate) const BRAND_PURPLE_LIGHT: u32 = 0x796295;
pub(crate) const BRAND_PURPLE_DARK: u32 = 0xc9abe6;

/// OpenType tabular numerals (`tnum`) so live rates, delays, ports and counters stay rock-steady.
pub fn tabular_nums() -> FontFeatures {
    static FEATURES: OnceLock<FontFeatures> = OnceLock::new();
    FEATURES
        .get_or_init(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
        .clone()
}

pub fn delay_neutral(cx: &App) -> Hsla {
    rgb(if cx.theme().is_dark() {
        0xaeb3ca
    } else {
        0x4e5368
    })
    .into()
}

pub fn delay_color(delay: u32, cx: &App) -> Hsla {
    match delay {
        0 => cx.theme().danger,
        1..200 => cx.theme().success,
        200..800 => cx.theme().warning,
        _ => delay_neutral(cx),
    }
}

/// Graphical fill colors for non-text latency indicators (vertical pillar, gradient bar, tier tracks).
/// Kept separate from WCAG AA text tokens so fills stay softly muted and balanced in both themes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DelayBarColors {
    pub low: Hsla,
    pub slow: Hsla,
    pub failed: Hsla,
    pub untested: Hsla,
}

pub fn delay_bar_colors(cx: &App) -> DelayBarColors {
    let dark = cx.theme().is_dark();
    let pick = |dark_hex: u32, light_hex: u32| -> Hsla {
        rgb(if dark { dark_hex } else { light_hex }).into()
    };
    DelayBarColors {
        low: pick(0x62b488, 0x4b997a),
        slow: pick(0xcfa768, 0xc39452),
        failed: pick(0xcf7e8c, 0xc46b7b),
        untested: pick(0x6c7282, 0x999fad),
    }
}

/// Warm amber/copper accent for Tailscale outbound indicators, distinct from brand violet and direct green.
pub fn tailscale_outbound_color(cx: &App) -> Hsla {
    rgb(if cx.theme().is_dark() {
        0xe29d5b
    } else {
        0x9c4d18
    })
    .into()
}

/// Subtle Linear/Raycast micro-elevation for cards (top 1px specular sheen in dark mode).
pub fn panel_shadows(cx: &App) -> Vec<BoxShadow> {
    if cx.theme().is_dark() {
        vec![
            BoxShadow {
                color: Hsla::white().opacity(0.055),
                offset: point(px(0.), px(1.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
            BoxShadow {
                color: Hsla::black().opacity(0.32),
                offset: point(px(0.), px(2.)),
                blur_radius: px(8.),
                spread_radius: px(-2.),
                inset: false,
            },
        ]
    } else {
        vec![
            BoxShadow {
                color: Hsla::black().opacity(0.045),
                offset: point(px(0.), px(1.)),
                blur_radius: px(2.),
                spread_radius: px(0.),
                inset: false,
            },
            BoxShadow {
                color: Hsla::black().opacity(0.03),
                offset: point(px(0.), px(4.)),
                blur_radius: px(12.),
                spread_radius: px(-4.),
                inset: false,
            },
        ]
    }
}

/// Floating workspace shadow for the main content pane inside the window rail.
pub fn content_pane_shadows(cx: &App) -> Vec<BoxShadow> {
    if cx.theme().is_dark() {
        vec![
            BoxShadow {
                color: Hsla::white().opacity(0.05),
                offset: point(px(0.), px(1.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
            BoxShadow {
                color: Hsla::black().opacity(0.42),
                offset: point(px(0.), px(4.)),
                blur_radius: px(16.),
                spread_radius: px(-4.),
                inset: false,
            },
        ]
    } else {
        vec![BoxShadow {
            color: Hsla::black().opacity(0.055),
            offset: point(px(0.), px(2.)),
            blur_radius: px(10.),
            spread_radius: px(-2.),
            inset: false,
        }]
    }
}

/// Tactile elevated pill shadow for active segmented controls and selected badges.
pub fn elevated_pill_shadows(cx: &App) -> Vec<BoxShadow> {
    if cx.theme().is_dark() {
        vec![
            BoxShadow {
                color: Hsla::white().opacity(0.08),
                offset: point(px(0.), px(1.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
            BoxShadow {
                color: Hsla::black().opacity(0.35),
                offset: point(px(0.), px(1.)),
                blur_radius: px(3.),
                spread_radius: px(0.),
                inset: false,
            },
        ]
    } else {
        vec![BoxShadow {
            color: Hsla::black().opacity(0.08),
            offset: point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        }]
    }
}

/// Subtle violet emblem tile gradient for brand and hero icons.
pub fn emblem_surface(cx: &App) -> Background {
    let dark = cx.theme().is_dark();
    let start = cx
        .theme()
        .group_box
        .blend(cx.theme().primary.opacity(if dark { 0.26 } else { 0.14 }));
    let end = cx
        .theme()
        .group_box
        .blend(cx.theme().chart_2.opacity(if dark { 0.16 } else { 0.08 }));
    linear_gradient(
        135.,
        linear_color_stop(start, 0.),
        linear_color_stop(end, 1.),
    )
}

/// Recessed well fill inside elevated cards (eliminates double-boxed borders).
pub fn well_background(cx: &App) -> Hsla {
    if cx.theme().is_dark() {
        rgb(0x151822).into()
    } else {
        rgb(0xf4f6fc).into()
    }
}

pub fn apply(mode: ThemeMode, cx: &mut App) {
    let dark = mode == ThemeMode::Dark;
    let color = |dark_value, light_value| -> Hsla {
        rgb(if dark { dark_value } else { light_value }).into()
    };
    let theme = Theme::global_mut(cx);
    theme.mode = mode;
    theme.font_size = px(metrics::REM);
    theme.radius = px(6.);
    theme.radius_lg = px(metrics::PANEL_RADIUS);
    let c = &mut theme.colors;
    c.background = color(0x11131a, 0xfdfeff);
    c.foreground = color(0xf3f5fa, 0x131622);
    c.border = color(0x262b3b, 0xe1e5f0);
    c.input = color(0x2e3447, 0xd4dae8);
    c.muted = color(0x181b26, 0xeef0f7);
    c.muted_foreground = color(0x9ea3ba, 0x555b70);
    c.group_box = color(0x202433, 0xffffff);
    c.group_box_foreground = c.foreground;
    c.accordion = c.background;
    c.skeleton = c.muted;
    c.title_bar = color(0x0b0d13, 0xf3f5fb);
    c.title_bar_border = c.title_bar;
    c.status_bar = c.background;
    c.status_bar_border = c.border;
    c.sidebar = c.title_bar;
    c.sidebar_border = c.border;
    c.sidebar_foreground = c.muted_foreground;
    c.primary = color(BRAND_PURPLE_DARK, BRAND_PURPLE_LIGHT);
    c.primary_foreground = color(0x21182b, 0xffffff);
    c.primary_hover = color(0xd8bfef, 0x6e568a);
    c.primary_active = color(0xb898d6, 0x604977);
    c.sidebar_accent = color(0x282134, 0xf1edf6);
    c.sidebar_accent_foreground = c.primary;
    c.accent = color(0x292336, 0xf4f0f8);
    c.accent_foreground = c.primary;
    c.sidebar_primary = c.primary;
    c.sidebar_primary_foreground = c.primary_foreground;
    c.button_primary = c.primary;
    c.button_primary_foreground = c.primary_foreground;
    c.button_primary_hover = c.primary_hover;
    c.button_primary_active = c.primary_active;
    c.button = c.group_box;
    c.button_foreground = c.foreground;
    c.button_hover = color(0x272c3e, 0xf3f5fb);
    c.button_active = color(0x2e3448, 0xeef0f7);
    c.secondary = c.muted;
    c.secondary_foreground = c.foreground;
    c.secondary_hover = color(0x202433, 0xe5e8f3);
    c.secondary_active = color(0x272c3e, 0xdce0ee);
    c.button_secondary = c.secondary;
    c.button_secondary_foreground = c.secondary_foreground;
    c.button_secondary_hover = c.secondary_hover;
    c.button_secondary_active = c.secondary_active;
    c.list = c.background;
    c.list_head = c.secondary;
    c.list_even = color(0x141720, 0xf8f9fd);
    c.list_active = c.accent;
    c.list_active_border = color(0x856d9f, 0xc5b6d5);
    c.list_hover = color(0x1b1f2c, 0xf3f5fb);
    c.list_highlight_foreground = c.primary;
    c.table = c.background;
    c.table_head = c.secondary;
    c.table_head_foreground = c.muted_foreground;
    c.table_foot = c.secondary;
    c.table_foot_foreground = c.muted_foreground;
    c.table_even = c.list_even;
    c.table_active = c.list_active;
    c.table_active_border = c.list_active_border;
    c.table_hover = c.list_hover;
    c.table_row_border = c.border;
    c.description_list_label = c.table_head;
    c.description_list_label_foreground = c.muted_foreground;
    c.popover = c.group_box;
    c.popover_foreground = c.foreground;
    c.overlay = color(0x05070d, 0x0f172a).opacity(if dark { 0.56 } else { 0.24 });
    c.ring = c.primary;
    c.caret = c.primary;
    c.drag_border = c.primary;
    c.drop_target = c.primary.opacity(if dark { 0.2 } else { 0.14 });
    c.link = c.primary;
    c.link_hover = c.primary_hover;
    c.link_active = c.primary_active;
    c.progress_bar = c.primary;
    c.slider_bar = c.primary;
    c.slider_thumb = rgb(0xffffff).into();
    c.switch = color(0x3b4158, 0xcbd1e2);
    c.switch_thumb = rgb(0xffffff).into();
    c.selection = c.primary.opacity(0.22);
    c.tab = gpui_kit::transparent_black();
    c.tab_foreground = c.muted_foreground;
    c.tab_bar = c.muted;
    c.tab_bar_segmented = c.muted;
    c.tab_active = c.group_box;
    c.tab_active_foreground = c.accent_foreground;
    c.scrollbar_thumb = color(0x4a5068, 0xb8bfd1).opacity(0.75);
    c.scrollbar_thumb_hover = color(0x5f6682, 0x9aa3b8);
    c.window_border = c.border;
    // Semantic text must remain legible on neutral and tinted surfaces.
    c.success = color(0x4ade80, 0x0f6e3c);
    c.warning = color(0xfbbf24, 0x854d0e);
    c.danger = color(0xfd7c90, 0xbe123c);
    c.chart_1 = c.primary;
    c.chart_2 = color(0x60a5fa, 0x0369a1);
    c.chart_grid = c.border.opacity(0.6);
    theme.tokens = theme.colors.into();
    Theme::sync_base(cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Rgba, TestAppContext};

    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let luminance = |color: Hsla| {
            let c: Rgba = color.into();
            let linear = |v: f32| {
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
        };
        let a = luminance(a);
        let b = luminance(b);
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[gpui_kit::test]
    fn semantic_text_has_aa_contrast_in_delay_states(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, None, cx);
                apply(mode, cx);
                let t = cx.theme();
                let neutral = delay_neutral(cx);
                let opacities = if mode == ThemeMode::Dark {
                    [0., 0.09, 0.13, 0.16]
                } else {
                    [0., 0.04, 0.06, 0.08]
                };
                for fg in [t.success, t.warning, t.danger, neutral] {
                    for surface in [
                        t.group_box,
                        t.background,
                        t.table_head,
                        t.list_active,
                        t.list_hover,
                    ] {
                        for alpha in opacities {
                            let background =
                                Rgba::from(surface).blend(Rgba::from(fg.opacity(alpha)));
                            let ratio = contrast(fg, background.into());
                            assert!(ratio >= 4.5, "{mode:?}: {fg:?} contrast {ratio}");
                        }
                    }
                }
            }
        });
    }

    #[gpui_kit::test]
    fn brand_and_traffic_colors_stay_readable_in_both_themes(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, None, cx);
                apply(mode, cx);
                let t = cx.theme();
                for fg in [t.foreground, t.muted_foreground, t.primary, t.chart_2] {
                    for bg in [
                        t.group_box,
                        t.background,
                        t.table_head,
                        t.popover,
                        t.sidebar,
                        t.list_active,
                        t.list_hover,
                    ] {
                        assert!(contrast(fg, bg) >= 4.5, "{mode:?}: {fg:?} on {bg:?}");
                    }
                }
                assert!(contrast(t.sidebar_accent_foreground, t.sidebar_accent) >= 4.5);
                assert!(contrast(t.accent_foreground, t.accent) >= 4.5);
                for link in [t.link, t.link_hover, t.link_active] {
                    for bg in [t.background, t.group_box, t.list_active, t.sidebar_accent] {
                        assert!(contrast(link, bg) >= 4.5, "{mode:?}: {link:?} on {bg:?}");
                    }
                }
                for bg in [t.primary, t.primary_hover, t.primary_active] {
                    assert!(contrast(t.primary_foreground, bg) >= 4.5);
                }
                // Purple and blue remain at least 43 degrees apart.
                assert!((t.chart_1.h - t.chart_2.h).abs() > 0.12);
            }
        });
    }

    #[gpui_kit::test]
    fn apply_syncs_theme_mode_and_well_surface(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            apply(ThemeMode::Dark, cx);
            assert!(cx.theme().is_dark());
            assert!(contrast(cx.theme().foreground, well_background(cx)) >= 4.5);
            assert!(contrast(cx.theme().muted_foreground, well_background(cx)) >= 4.5);
            assert!(cx.theme().table_head.l > cx.theme().background.l);
            assert!(cx.theme().background.l > cx.theme().sidebar.l);
            assert!(cx.theme().popover.l > cx.theme().table_head.l);
            apply(ThemeMode::Light, cx);
            assert!(!cx.theme().is_dark());
            assert!(contrast(cx.theme().foreground, well_background(cx)) >= 4.5);
            assert!(contrast(cx.theme().muted_foreground, well_background(cx)) >= 4.5);
            assert_eq!(cx.theme().background, Hsla::from(rgb(0xfdfeff)));
            assert_eq!(cx.theme().table_head, Hsla::from(rgb(0xeef0f7)));
            assert_eq!(cx.theme().secondary, Hsla::from(rgb(0xeef0f7)));
            assert!(cx.theme().background.l > cx.theme().table_head.l);
            assert!(cx.theme().background.l > cx.theme().sidebar.l);
            assert!(cx.theme().popover.l >= cx.theme().background.l);
        });
    }

    #[gpui_kit::test]
    fn delay_bar_colors_stay_muted_and_distinct_in_both_themes(cx: &mut TestAppContext) {
        let hue_dist = |a: f32, b: f32| {
            let diff = (a - b).abs();
            diff.min(1.0 - diff)
        };
        cx.update(|cx| {
            gpui_kit::init(cx);
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, None, cx);
                apply(mode, cx);
                let t = cx.theme();
                let bars = delay_bar_colors(cx);
                assert!(
                    bars.slow.l >= 0.45 && (0.30..=0.60).contains(&bars.slow.s),
                    "{mode:?}: slow delay bar must stay softly muted warm amber, got {:?}",
                    bars.slow
                );
                if mode == ThemeMode::Light {
                    assert!(
                        bars.slow.l > t.warning.l + 0.15,
                        "light-mode slow delay bar must be brighter than WCAG AA warning text"
                    );
                }
                for active in [bars.low, bars.slow, bars.failed] {
                    assert!(
                        (0.28..=0.60).contains(&active.s),
                        "{mode:?}: active delay bar fill must stay softly desaturated yet clear: {active:?}"
                    );
                }
                assert!(hue_dist(bars.low.h, bars.slow.h) > 0.10);
                assert!(hue_dist(bars.slow.h, bars.failed.h) > 0.10);
                assert!(hue_dist(bars.low.h, bars.failed.h) > 0.10);
                assert!(
                    bars.untested.s <= 0.20,
                    "{mode:?}: untested delay bar fill should stay neutral: {:?}",
                    bars.untested
                );
                for fill in [bars.low, bars.slow, bars.failed, bars.untested] {
                    assert!(
                        contrast(fill, t.muted) >= 1.75,
                        "{mode:?}: {fill:?} vs muted"
                    );
                    assert!(
                        contrast(fill, t.background) >= 2.0,
                        "{mode:?}: {fill:?} vs background"
                    );
                }
            }
        });
    }

    #[gpui_kit::test]
    fn tailscale_outbound_color_is_warm_copper_and_aa_readable(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, None, cx);
                apply(mode, cx);
                let t = cx.theme();
                let ts = tailscale_outbound_color(cx);
                assert!(
                    (0.04..=0.14).contains(&ts.h),
                    "{mode:?}: tailscale outbound color must stay warm amber/copper, got {ts:?}"
                );
                let pill_alpha = if mode == ThemeMode::Dark { 0.16 } else { 0.09 };
                for surface in [
                    t.background,
                    t.group_box,
                    t.muted,
                    t.list_active,
                    t.list_hover,
                ] {
                    assert!(
                        contrast(ts, surface) >= 4.5,
                        "{mode:?}: {ts:?} on {surface:?}"
                    );
                    let tinted = Rgba::from(surface).blend(Rgba::from(ts.opacity(pill_alpha)));
                    assert!(
                        contrast(ts, tinted.into()) >= 4.5,
                        "{mode:?}: {ts:?} on tinted {surface:?}"
                    );
                }
            }
        });
    }

    #[gpui_kit::test]
    fn overlay_scrim_is_translucent_in_both_themes(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Light, None, cx);
            apply(ThemeMode::Light, cx);
            let light_overlay = cx.theme().overlay;
            assert!(
                light_overlay.a > 0.15 && light_overlay.a < 0.35,
                "light overlay scrim must stay softly translucent, got alpha={}",
                light_overlay.a
            );

            Theme::change(ThemeMode::Dark, None, cx);
            apply(ThemeMode::Dark, cx);
            let dark_overlay = cx.theme().overlay;
            assert!(
                dark_overlay.a > 0.45 && dark_overlay.a < 0.70,
                "dark overlay scrim must stay crisp and translucent, got alpha={}",
                dark_overlay.a
            );
            assert!(
                dark_overlay.a > light_overlay.a,
                "dark overlay scrim must be deeper than light overlay scrim"
            );
        });
    }
}
