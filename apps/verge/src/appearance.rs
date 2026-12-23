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

// Linear / Raycast inspired studio violet tuned for WCAG AA contrast on light surfaces.
const BRAND_PURPLE: u32 = 0x6d28d9;

/// OpenType tabular numerals (`tnum`) so live rates, delays, ports and counters stay rock-steady.
pub fn tabular_nums() -> FontFeatures {
    static FEATURES: OnceLock<FontFeatures> = OnceLock::new();
    FEATURES
        .get_or_init(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
        .clone()
}

pub fn delay_neutral(cx: &App) -> Hsla {
    rgb(if cx.theme().is_dark() {
        0xa6aac0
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
/// Kept separate from WCAG AA text tokens so light-mode amber/emerald/rose fills stay clean and vivid.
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
        low: pick(0x4ade80, 0x10b981),
        slow: pick(0xfbbf24, 0xf59e0b),
        failed: pick(0xfb7185, 0xf43f5e),
        untested: pick(0x6b728c, 0x9aa2b8),
    }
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
        rgb(0x13141b).into()
    } else {
        rgb(0xf6f7fb).into()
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
    c.background = color(0x111218, 0xf6f7fb);
    c.foreground = color(0xf3f4f8, 0x131520);
    c.border = color(0x262936, 0xe2e5ef);
    c.muted = color(0x1d1f2a, 0xebedf5);
    c.muted_foreground = color(0x989cb2, 0x565b70);
    c.group_box = color(0x171922, 0xffffff);
    c.group_box_foreground = c.foreground;
    c.title_bar = color(0x0c0d12, 0xeef0f6);
    c.title_bar_border = c.title_bar;
    c.status_bar = c.background;
    c.status_bar_border = c.border;
    c.sidebar = c.title_bar;
    c.sidebar_border = c.border;
    c.sidebar_foreground = c.muted_foreground;
    c.sidebar_accent = color(0x231d33, 0xefe9fc);
    c.sidebar_accent_foreground = color(0xdec2ff, BRAND_PURPLE);
    c.accent = c.sidebar_accent;
    c.accent_foreground = c.sidebar_accent_foreground;
    c.primary = color(0xc490ff, BRAND_PURPLE);
    c.primary_foreground = color(0x160a26, 0xffffff);
    c.primary_hover = color(0xd2a8ff, 0x7c3aed);
    c.primary_active = color(0xb274fb, 0x5b21b6);
    c.sidebar_primary = c.primary;
    c.sidebar_primary_foreground = c.primary_foreground;
    c.button_primary = c.primary;
    c.button_primary_foreground = c.primary_foreground;
    c.button_primary_hover = c.primary_hover;
    c.button_primary_active = c.primary_active;
    c.button = c.group_box;
    c.button_foreground = c.foreground;
    c.button_hover = c.muted;
    c.button_active = c.muted;
    c.secondary = c.muted;
    c.secondary_foreground = c.foreground;
    c.secondary_hover = c.muted;
    c.secondary_active = c.muted;
    c.button_secondary = c.secondary;
    c.button_secondary_foreground = c.secondary_foreground;
    c.button_secondary_hover = c.secondary_hover;
    c.button_secondary_active = c.secondary_active;
    c.input = c.border;
    c.list = c.group_box;
    c.list_active = color(0x231d33, 0xf1ecfd);
    c.list_active_border = color(0x7c54b8, 0xc0a8f5);
    c.list_hover = color(0x1e202c, 0xf1f3f9);
    c.table = c.group_box;
    c.table_head = color(0x151720, 0xf8f9fc);
    c.table_even = color(0x14161e, 0xf9fafd);
    c.table_active = c.list_active;
    c.table_active_border = c.list_active_border;
    c.table_hover = c.list_hover;
    c.table_row_border = c.border;
    c.popover = c.group_box;
    c.popover_foreground = c.foreground;
    c.ring = c.primary;
    c.caret = c.primary;
    c.link = c.primary;
    c.link_hover = c.primary_hover;
    c.link_active = c.primary_active;
    c.progress_bar = c.primary;
    c.slider_bar = c.primary;
    c.switch = color(0x3a3e52, 0xcfd4e3);
    c.switch_thumb = rgb(0xffffff).into();
    c.selection = c.primary.opacity(0.22);
    c.tab_active = c.accent;
    c.tab_active_foreground = c.accent_foreground;
    // Semantic text must remain legible on neutral and tinted surfaces.
    c.success = color(0x4ade80, 0x0f6e3c);
    c.warning = color(0xfbbf24, 0x854d0e);
    c.danger = color(0xfb7185, 0xbe123c);
    c.chart_1 = c.primary;
    c.chart_2 = color(0x60a5fa, 0x0369a1);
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
                    for surface in [t.group_box, t.background, t.list_active, t.list_hover] {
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
                    for bg in [t.group_box, t.background, t.list_active, t.list_hover] {
                        assert!(contrast(fg, bg) >= 4.5, "{mode:?}: {fg:?} on {bg:?}");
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
            apply(ThemeMode::Light, cx);
            assert!(!cx.theme().is_dark());
            assert!(contrast(cx.theme().foreground, well_background(cx)) >= 4.5);
            assert!(contrast(cx.theme().muted_foreground, well_background(cx)) >= 4.5);
        });
    }

    #[gpui_kit::test]
    fn delay_bar_colors_stay_vivid_and_distinct_in_both_themes(cx: &mut TestAppContext) {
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
                    bars.slow.l >= 0.45 && bars.slow.s >= 0.70,
                    "{mode:?}: slow delay bar must stay bright warm amber, got {:?}",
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
                        active.s >= 0.60,
                        "{mode:?}: active delay bar fill must remain vivid: {active:?}"
                    );
                }
                assert!(hue_dist(bars.low.h, bars.slow.h) > 0.10);
                assert!(hue_dist(bars.slow.h, bars.failed.h) > 0.10);
                assert!(hue_dist(bars.low.h, bars.failed.h) > 0.10);
                assert!(
                    bars.untested.s <= 0.25,
                    "{mode:?}: untested delay bar fill should stay neutral: {:?}",
                    bars.untested
                );
                for fill in [bars.low, bars.slow, bars.failed, bars.untested] {
                    assert!(
                        contrast(fill, t.muted) >= 1.75,
                        "{mode:?}: {fill:?} vs muted"
                    );
                }
            }
        });
    }
}
