//! Application palette. Component behavior continues to come from GPUI Kit.
pub mod metrics;
use crate::domain::AccentColor;
use gpui_kit::component::{
    ActiveTheme as _,
    theme::{Theme, ThemeMode},
};
use gpui_kit::{
    App, Background, BoxShadow, FontFeatures, Hsla, Rgba, linear_color_stop, linear_gradient,
    point, px, rgb,
};
use std::sync::{Arc, OnceLock};

// Shared with the MCP authorization page, which renders outside GPUI.
pub(crate) const BRAND_PURPLE_LIGHT: u32 = 0x796295;
pub(crate) const BRAND_PURPLE_DARK: u32 = 0xc9abe6;

/// A curated theme accent option shown in Settings -> General.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AccentPreset {
    pub id: &'static str,
    pub label_key: &'static str,
    /// `None` selects Verge's adaptive Version A brand palette (`#796295` light / `#c9abe6` dark).
    pub color: Option<AccentColor>,
}

/// Compact curated accent presets aligned with Verge's restrained desktop craft.
pub const ACCENT_PRESETS: &[AccentPreset] = &[
    AccentPreset {
        id: "default",
        label_key: "settings.accent.preset.default",
        color: None,
    },
    AccentPreset {
        id: "blue",
        label_key: "settings.accent.preset.blue",
        color: Some(AccentColor::from_rgb_u32(0x3b6cb7)),
    },
    AccentPreset {
        id: "teal",
        label_key: "settings.accent.preset.teal",
        color: Some(AccentColor::from_rgb_u32(0x2b7a78)),
    },
    AccentPreset {
        id: "green",
        label_key: "settings.accent.preset.green",
        color: Some(AccentColor::from_rgb_u32(0x3d7a5a)),
    },
    AccentPreset {
        id: "amber",
        label_key: "settings.accent.preset.amber",
        color: Some(AccentColor::from_rgb_u32(0xa66321)),
    },
    AccentPreset {
        id: "rose",
        label_key: "settings.accent.preset.rose",
        color: Some(AccentColor::from_rgb_u32(0xb04868)),
    },
];

pub fn default_accent_hsla(mode: ThemeMode) -> Hsla {
    rgb(if mode == ThemeMode::Dark {
        BRAND_PURPLE_DARK
    } else {
        BRAND_PURPLE_LIGHT
    })
    .into()
}

pub fn accent_to_hsla(color: AccentColor) -> Hsla {
    rgb(color.rgb_u32()).into()
}

pub fn hsla_to_accent(color: Hsla) -> AccentColor {
    let rgba = Rgba::from(color);
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    AccentColor::from_rgb(channel(rgba.r), channel(rgba.g), channel(rgba.b))
}

pub fn preset_swatch_hsla(preset: &AccentPreset, mode: ThemeMode) -> Hsla {
    match preset.color {
        Some(color) => accent_to_hsla(color),
        None => default_accent_hsla(mode),
    }
}

/// High-contrast checkmark ink for color swatches.
pub fn contrasting_swatch_ink(swatch: Hsla) -> Hsla {
    let light_ink = Hsla::white();
    let dark_ink = Hsla::black();
    if contrast_ratio(light_ink, swatch) >= contrast_ratio(dark_ink, swatch) {
        light_ink
    } else {
        dark_ink
    }
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DelayTier {
    Failed,
    Low,
    Slow,
    High,
}

pub(crate) fn delay_tier(delay: u32) -> DelayTier {
    match delay {
        0 => DelayTier::Failed,
        1..200 => DelayTier::Low,
        200..800 => DelayTier::Slow,
        _ => DelayTier::High,
    }
}

pub fn delay_color(delay: u32, cx: &App) -> Hsla {
    match delay_tier(delay) {
        DelayTier::Failed => cx.theme().danger,
        DelayTier::Low => cx.theme().success,
        DelayTier::Slow => cx.theme().warning,
        DelayTier::High => rgb(if cx.theme().is_dark() {
            0xff9966
        } else {
            0xa4370d
        })
        .into(),
    }
}

/// Graphical fill colors for non-text latency indicators (vertical pillar, gradient bar, tier tracks).
/// Kept separate from WCAG AA text tokens so fills stay softly muted and balanced in both themes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DelayBarColors {
    pub low: Hsla,
    pub slow: Hsla,
    pub high: Hsla,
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
        high: pick(0xd68965, 0xc47049),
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

#[derive(Clone, Copy, Debug, PartialEq)]
struct AccentPalette {
    primary: Hsla,
    primary_foreground: Hsla,
    primary_hover: Hsla,
    primary_active: Hsla,
    sidebar_accent: Hsla,
    accent: Hsla,
    list_active_border: Hsla,
}

fn srgb_to_linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(channel: f32) -> f32 {
    let c = channel.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

fn relative_luminance(color: Hsla) -> f32 {
    let c: Rgba = color.into();
    0.2126 * srgb_to_linear(c.r) + 0.7152 * srgb_to_linear(c.g) + 0.0722 * srgb_to_linear(c.b)
}

fn contrast_ratio(a: Hsla, b: Hsla) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

fn srgb_to_oklab(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let lr = srgb_to_linear(r);
    let lg = srgb_to_linear(g);
    let lb = srgb_to_linear(b);

    let l = 0.412_221_46 * lr + 0.536_332_55 * lg + 0.051_445_995 * lb;
    let m = 0.211_903_5 * lr + 0.680_699_5 * lg + 0.107_396_96 * lb;
    let s = 0.088_302_46 * lr + 0.281_718_85 * lg + 0.629_978_7 * lb;

    let l_ = l.cbrt();
    let m_ = m.cbrt();
    let s_ = s.cbrt();

    let lightness = 0.210_454_26 * l_ + 0.793_617_8 * m_ - 0.004_072_047 * s_;
    let a = 1.977_998_5 * l_ - 2.428_592_2 * m_ + 0.450_593_7 * s_;
    let b_axis = 0.025_904_037 * l_ + 0.782_771_77 * m_ - 0.808_675_77 * s_;
    (lightness, a, b_axis)
}

fn oklab_to_linear_rgb(lightness: f32, a: f32, b_axis: f32) -> (f32, f32, f32) {
    let l_ = lightness + 0.396_337_78 * a + 0.215_803_76 * b_axis;
    let m_ = lightness - 0.105_561_346 * a - 0.063_854_17 * b_axis;
    let s_ = lightness - 0.089_484_18 * a - 1.291_485_5 * b_axis;

    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;

    let r = 4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s;
    let g = -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s;
    let b = -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s;
    (r, g, b)
}

fn in_srgb_gamut(r: f32, g: f32, b: f32) -> bool {
    const EPS: f32 = 1e-4;
    (-EPS..=1.0 + EPS).contains(&r)
        && (-EPS..=1.0 + EPS).contains(&g)
        && (-EPS..=1.0 + EPS).contains(&b)
}

/// Converts OKLCH `(lightness, chroma, hue)` to an in-gamut opaque `Hsla`, reducing chroma
/// along constant `(lightness, hue)` whenever the target lies outside sRGB.
fn oklch_to_hsla(lightness: f32, chroma: f32, hue: f32) -> Hsla {
    let l = lightness.clamp(0.0, 1.0);
    let c = chroma.max(0.0);
    let (sin_h, cos_h) = hue.sin_cos();
    let (mut lr, mut lg, mut lb) = oklab_to_linear_rgb(l, c * cos_h, c * sin_h);
    if !in_srgb_gamut(lr, lg, lb) {
        let mut lo = 0.0_f32;
        let mut hi = c;
        for _ in 0..18 {
            let mid = 0.5 * (lo + hi);
            let (tr, tg, tb) = oklab_to_linear_rgb(l, mid * cos_h, mid * sin_h);
            if in_srgb_gamut(tr, tg, tb) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (lr, lg, lb) = oklab_to_linear_rgb(l, lo * cos_h, lo * sin_h);
    }
    Rgba {
        r: linear_to_srgb(lr),
        g: linear_to_srgb(lg),
        b: linear_to_srgb(lb),
        a: 1.0,
    }
    .into()
}

fn derive_accent_palette(mode: ThemeMode, accent: Option<AccentColor>) -> AccentPalette {
    let dark = mode == ThemeMode::Dark;
    let Some(seed) = accent else {
        // Default brand state: preserve Version A palette bit-for-bit.
        let pick = |dark_value, light_value| -> Hsla {
            rgb(if dark { dark_value } else { light_value }).into()
        };
        return AccentPalette {
            primary: pick(BRAND_PURPLE_DARK, BRAND_PURPLE_LIGHT),
            primary_foreground: pick(0x21182b, 0xffffff),
            primary_hover: pick(0xd8bfef, 0x6e568a),
            primary_active: pick(0xb898d6, 0x604977),
            sidebar_accent: pick(0x282134, 0xf1edf6),
            accent: pick(0x292336, 0xf4f0f8),
            list_active_border: pick(0x856d9f, 0xc5b6d5),
        };
    };

    // Slightly above 4.5 to absorb Rgba <-> Hsla rounding without losing WCAG AA compliance.
    const MIN_AA_TARGET: f32 = 4.65;

    let (r, g, b) = seed.to_rgb();
    let (seed_l, a, b_axis) = srgb_to_oklab(
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    let chroma = a.hypot(b_axis);
    let hue = b_axis.atan2(a);
    let achromatic = chroma < 0.012;

    if dark {
        let accent_bg = oklch_to_hsla(
            0.272,
            if achromatic {
                0.0
            } else {
                (chroma * 0.38).min(0.048)
            },
            hue,
        );
        let sidebar_accent = oklch_to_hsla(
            0.262,
            if achromatic {
                0.0
            } else {
                (chroma * 0.38).min(0.048)
            },
            hue,
        );
        let list_active_border = oklch_to_hsla(
            if achromatic { 0.52 } else { 0.565 },
            if achromatic {
                0.0
            } else {
                (chroma * 0.65).min(0.095)
            },
            hue,
        );
        let primary_foreground = oklch_to_hsla(
            0.20,
            if achromatic {
                0.0
            } else {
                (chroma * 0.25).min(0.032)
            },
            hue,
        );
        let surfaces: [Hsla; 7] = [
            rgb(0x202433).into(),
            rgb(0x11131a).into(),
            rgb(0x181b26).into(),
            rgb(0x0b0d13).into(),
            rgb(0x1b1f2c).into(),
            accent_bg,
            sidebar_accent,
        ];
        let passes = |candidate: Hsla| {
            contrast_ratio(candidate, primary_foreground) >= MIN_AA_TARGET
                && surfaces
                    .iter()
                    .all(|&surface| contrast_ratio(candidate, surface) >= MIN_AA_TARGET)
        };
        let mut lo = 0.0_f32;
        let mut hi = 0.96_f32;
        for _ in 0..22 {
            let mid = 0.5 * (lo + hi);
            if passes(oklch_to_hsla(mid, chroma, hue)) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        let min_l_active = hi;
        let max_l_primary = if achromatic { 0.90 } else { 0.87 };
        let min_l_primary = (min_l_active + 0.055).min(max_l_primary);
        let target_l = seed_l.clamp(min_l_primary, max_l_primary);
        let l_active = (target_l - 0.055).max(min_l_active);
        let floor_l_primary = (l_active + 0.055).min(max_l_primary);
        let l_primary = target_l.clamp(floor_l_primary, max_l_primary);
        let l_hover = (l_primary + 0.050).min(if achromatic { 0.96 } else { 0.925 });

        AccentPalette {
            primary: oklch_to_hsla(l_primary, chroma, hue),
            primary_foreground,
            primary_hover: oklch_to_hsla(l_hover, chroma, hue),
            primary_active: oklch_to_hsla(l_active, chroma, hue),
            sidebar_accent,
            accent: accent_bg,
            list_active_border,
        }
    } else {
        let accent_bg = oklch_to_hsla(
            if achromatic { 0.952 } else { 0.958 },
            if achromatic {
                0.0
            } else {
                (chroma * 0.22).min(0.024)
            },
            hue,
        );
        let sidebar_accent = oklch_to_hsla(
            if achromatic { 0.935 } else { 0.946 },
            if achromatic {
                0.0
            } else {
                (chroma * 0.24).min(0.026)
            },
            hue,
        );
        let list_active_border = oklch_to_hsla(
            if achromatic { 0.76 } else { 0.790 },
            if achromatic {
                0.0
            } else {
                (chroma * 0.45).min(0.060)
            },
            hue,
        );
        let primary_foreground: Hsla = rgb(0xffffff).into();
        let surfaces: [Hsla; 6] = [
            rgb(0xffffff).into(),
            rgb(0xfdfeff).into(),
            rgb(0xeef0f7).into(),
            rgb(0xf3f5fb).into(),
            accent_bg,
            sidebar_accent,
        ];
        let passes = |candidate: Hsla| {
            contrast_ratio(candidate, primary_foreground) >= MIN_AA_TARGET
                && surfaces
                    .iter()
                    .all(|&surface| contrast_ratio(candidate, surface) >= MIN_AA_TARGET)
        };
        let mut lo = 0.0_f32;
        let mut hi = 1.0_f32;
        for _ in 0..22 {
            let mid = 0.5 * (lo + hi);
            if passes(oklch_to_hsla(mid, chroma, hue)) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let max_l = lo;
        let min_l = 0.22_f32.min(max_l);
        let l_primary = seed_l.clamp(min_l, max_l);
        let (l_hover, l_active) = if l_primary >= 0.30 {
            ((l_primary - 0.045).max(0.0), (l_primary - 0.090).max(0.0))
        } else {
            (
                (l_primary + 0.065).min(max_l),
                (l_primary + 0.125).min(max_l),
            )
        };

        AccentPalette {
            primary: oklch_to_hsla(l_primary, chroma, hue),
            primary_foreground,
            primary_hover: oklch_to_hsla(l_hover, chroma, hue),
            primary_active: oklch_to_hsla(l_active, chroma, hue),
            sidebar_accent,
            accent: accent_bg,
            list_active_border,
        }
    }
}

#[cfg(test)]
pub fn apply(mode: ThemeMode, cx: &mut App) {
    apply_with_accent(mode, None, cx);
}

pub fn apply_with_accent(mode: ThemeMode, accent: Option<AccentColor>, cx: &mut App) {
    let dark = mode == ThemeMode::Dark;
    let color = |dark_value, light_value| -> Hsla {
        rgb(if dark { dark_value } else { light_value }).into()
    };
    let palette = derive_accent_palette(mode, accent);
    let theme = Theme::global_mut(cx);
    theme.mode = mode;
    theme.font_size = px(metrics::REM);
    theme.radius = px(6.);
    #[cfg(target_os = "linux")]
    {
        theme.window_radius = px(12.);
    }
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
    c.primary = palette.primary;
    c.primary_foreground = palette.primary_foreground;
    c.primary_hover = palette.primary_hover;
    c.primary_active = palette.primary_active;
    c.sidebar_accent = palette.sidebar_accent;
    c.sidebar_accent_foreground = c.primary;
    c.accent = palette.accent;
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
    c.list_active_border = palette.list_active_border;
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
    // Traffic and routing colors must stay distinct even for blue or green accents.
    c.chart_1 = default_accent_hsla(mode);
    c.chart_2 = color(0x60a5fa, 0x0369a1);
    c.chart_grid = c.border.opacity(0.6);
    theme.tokens = theme.colors.into();
    Theme::sync_base(cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;

    fn contrast(a: Hsla, b: Hsla) -> f32 {
        contrast_ratio(a, b)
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
                for fg in [
                    t.success,
                    t.warning,
                    delay_color(800, cx),
                    t.danger,
                    neutral,
                ] {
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

    #[cfg(target_os = "linux")]
    #[gpui_kit::test]
    fn client_frame_keeps_rounded_corners_after_theme_changes(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, None, cx);
                apply(mode, cx);
                assert_eq!(cx.theme().window_radius, px(12.));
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
                for active in [bars.low, bars.slow, bars.high, bars.failed] {
                    assert!(
                        (0.28..=0.60).contains(&active.s),
                        "{mode:?}: active delay bar fill must stay softly desaturated yet clear: {active:?}"
                    );
                }
                assert!(hue_dist(bars.high.h, bars.slow.h) > 0.04);
                assert!(hue_dist(bars.high.h, bars.failed.h) > 0.04);
                assert!(hue_dist(bars.low.h, bars.slow.h) > 0.10);
                assert!(hue_dist(bars.slow.h, bars.failed.h) > 0.10);
                assert!(hue_dist(bars.low.h, bars.failed.h) > 0.10);
                assert!(
                    bars.untested.s <= 0.20,
                    "{mode:?}: untested delay bar fill should stay neutral: {:?}",
                    bars.untested
                );
                for fill in [bars.low, bars.slow, bars.high, bars.failed, bars.untested] {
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

    #[gpui_kit::test]
    fn default_accent_preserves_exact_version_a_brand_palette(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Light, None, cx);
            apply_with_accent(ThemeMode::Light, None, cx);
            let light = cx.theme();
            assert_eq!(light.primary, Hsla::from(rgb(BRAND_PURPLE_LIGHT)));
            assert_eq!(light.primary_foreground, Hsla::from(rgb(0xffffff)));
            assert_eq!(light.primary_hover, Hsla::from(rgb(0x6e568a)));
            assert_eq!(light.primary_active, Hsla::from(rgb(0x604977)));
            assert_eq!(light.sidebar_accent, Hsla::from(rgb(0xf1edf6)));
            assert_eq!(light.accent, Hsla::from(rgb(0xf4f0f8)));
            assert_eq!(light.list_active_border, Hsla::from(rgb(0xc5b6d5)));

            Theme::change(ThemeMode::Dark, None, cx);
            apply_with_accent(ThemeMode::Dark, None, cx);
            let dark = cx.theme();
            assert_eq!(dark.primary, Hsla::from(rgb(BRAND_PURPLE_DARK)));
            assert_eq!(dark.primary_foreground, Hsla::from(rgb(0x21182b)));
            assert_eq!(dark.primary_hover, Hsla::from(rgb(0xd8bfef)));
            assert_eq!(dark.primary_active, Hsla::from(rgb(0xb898d6)));
            assert_eq!(dark.sidebar_accent, Hsla::from(rgb(0x282134)));
            assert_eq!(dark.accent, Hsla::from(rgb(0x292336)));
            assert_eq!(dark.list_active_border, Hsla::from(rgb(0x856d9f)));
        });
    }

    #[gpui_kit::test]
    fn custom_accent_presets_and_extreme_colors_meet_wcag_aa_in_both_themes(
        cx: &mut TestAppContext,
    ) {
        let mut candidates: Vec<AccentColor> = ACCENT_PRESETS
            .iter()
            .filter_map(|preset| preset.color)
            .collect();
        candidates.extend(
            [
                0x000000, 0xffffff, 0xffff00, 0x00ffff, 0x00ff00, 0xff0000, 0x0000ff, 0xff00ff,
                0x111111, 0xf0f0f0, 0x808080, 0x796295, 0xc9abe6,
            ]
            .into_iter()
            .map(AccentColor::from_rgb_u32),
        );

        cx.update(|cx| {
            gpui_kit::init(cx);
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                let opacities = if mode == ThemeMode::Dark {
                    [0.0, 0.09, 0.13, 0.16]
                } else {
                    [0.0, 0.04, 0.06, 0.08]
                };
                for accent in &candidates {
                    Theme::change(mode, None, cx);
                    apply_with_accent(mode, Some(*accent), cx);
                    let t = cx.theme();
                    for bg in [
                        t.group_box,
                        t.background,
                        t.table_head,
                        t.popover,
                        t.sidebar,
                        t.list_active,
                        t.list_hover,
                        t.sidebar_accent,
                    ] {
                        for fg in [t.primary, t.link, t.link_hover, t.link_active] {
                            let ratio = contrast(fg, bg);
                            assert!(
                                ratio >= 4.5,
                                "{mode:?} {accent}: accent text {fg:?} on {bg:?} contrast {ratio:.2}"
                            );
                        }
                    }
                    for btn_bg in [t.primary, t.primary_hover, t.primary_active] {
                        let ratio = contrast(t.primary_foreground, btn_bg);
                        assert!(
                            ratio >= 4.5,
                            "{mode:?} {accent}: button fg on {btn_bg:?} contrast {ratio:.2}"
                        );
                    }
                    assert!(contrast(t.accent_foreground, t.accent) >= 4.5);
                    assert!(contrast(t.sidebar_accent_foreground, t.sidebar_accent) >= 4.5);
                    assert_ne!(
                        t.primary, t.primary_hover,
                        "{mode:?} {accent}: hover must differ from resting primary"
                    );
                    assert_ne!(
                        t.primary, t.primary_active,
                        "{mode:?} {accent}: active must differ from resting primary"
                    );

                    // Semantic text and Tailscale indicator must remain readable on derived active rows.
                    let neutral = delay_neutral(cx);
                    let tailscale = tailscale_outbound_color(cx);
                    for fg in [t.success, t.warning, delay_color(800, cx), t.danger, neutral, tailscale] {
                        for alpha in opacities {
                            let bg = Rgba::from(t.list_active).blend(Rgba::from(fg.opacity(alpha)));
                            let ratio = contrast(fg, bg.into());
                            assert!(
                                ratio >= 4.5,
                                "{mode:?} {accent}: semantic {fg:?} on tinted active row contrast {ratio:.2}"
                            );
                        }
                    }

                    // Swatch checkmark ink must always be WCAG AA readable.
                    let swatch = accent_to_hsla(*accent);
                    assert!(contrast(contrasting_swatch_ink(swatch), swatch) >= 4.5);
                }
            }
        });
    }

    #[gpui_kit::test]
    fn custom_accent_preserves_fixed_semantic_and_secondary_chart_colors(cx: &mut TestAppContext) {
        let custom = AccentColor::from_rgb_u32(0x2b7a78);
        cx.update(|cx| {
            gpui_kit::init(cx);
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, None, cx);
                apply_with_accent(mode, None, cx);
                let default_success = cx.theme().success;
                let default_warning = cx.theme().warning;
                let default_danger = cx.theme().danger;
                let default_chart_2 = cx.theme().chart_2;
                let default_delay_bars = delay_bar_colors(cx);
                let default_tailscale = tailscale_outbound_color(cx);
                let default_primary = cx.theme().primary;

                apply_with_accent(mode, Some(custom), cx);
                assert_ne!(cx.theme().primary, default_primary);
                assert_eq!(cx.theme().chart_1, default_primary);
                assert_eq!(cx.theme().success, default_success);
                assert_eq!(cx.theme().warning, default_warning);
                assert_eq!(cx.theme().danger, default_danger);
                assert_eq!(cx.theme().chart_2, default_chart_2);
                assert_eq!(delay_bar_colors(cx), default_delay_bars);
                assert_eq!(tailscale_outbound_color(cx), default_tailscale);
            }
        });
    }
}
