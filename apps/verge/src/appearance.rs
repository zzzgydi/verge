//! Application palette backed 1:1 by the Cell Desktop GPUI design system (`cell_ui`).
pub mod metrics;

use crate::domain::AccentColor;
use cell_ui::palette as c;
use cell_ui::theme::{ink, ink_alpha};
use cell_ui::tokens::{depth as cell_depth, radius as cell_radius};
use cell_ui::typeface;
use gpui_kit::component::{
    ActiveTheme as _,
    theme::{Theme, ThemeMode},
};
use gpui_kit::{
    App, BoxShadow, FontFeatures, Hsla, Rgba, WindowAppearance, point, px, rgb, rgba,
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
    /// `None` selects Verge's Muted Violet primary brand palette (`#796295` light / `#C9ABE6` dark).
    pub color: Option<AccentColor>,
}

/// Compact curated accent presets anchored on Verge Muted Violet + optional chromatic accents.
pub const ACCENT_PRESETS: &[AccentPreset] = &[
    AccentPreset {
        id: "default",
        label_key: "settings.accent.preset.default",
        color: None,
    },
    AccentPreset {
        id: "blue",
        label_key: "settings.accent.preset.blue",
        color: Some(AccentColor::from_rgb_u32(0x007cff)),
    },
    AccentPreset {
        id: "teal",
        label_key: "settings.accent.preset.teal",
        color: Some(AccentColor::from_rgb_u32(0x2b7a78)),
    },
    AccentPreset {
        id: "green",
        label_key: "settings.accent.preset.green",
        color: Some(AccentColor::from_rgb_u32(0x2a9b4f)),
    },
    AccentPreset {
        id: "amber",
        label_key: "settings.accent.preset.amber",
        color: Some(AccentColor::from_rgb_u32(0xc76b00)),
    },
    AccentPreset {
        id: "rose",
        label_key: "settings.accent.preset.rose",
        color: Some(AccentColor::from_rgb_u32(0xcc215c)),
    },
];

pub fn default_accent_hsla(mode: ThemeMode) -> Hsla {
    rgba(c::PRIMARY.of(mode == ThemeMode::Dark)).into()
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
    ink(c::MUTED_FOREGROUND, cx)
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

/// Cell-semantic delay color mapped strictly from `cell_ui::palette`.
pub fn delay_color(delay: u32, cx: &App) -> Hsla {
    ink(crate::cell_bridge::delay_tone(delay), cx)
}

/// Graphical fill colors for non-text latency indicators (vertical pillar, gradient bar, tier tracks),
/// derived directly from `cell_ui::palette`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DelayBarColors {
    pub low: Hsla,
    pub slow: Hsla,
    pub high: Hsla,
    pub failed: Hsla,
    pub untested: Hsla,
}

pub fn delay_bar_colors(cx: &App) -> DelayBarColors {
    DelayBarColors {
        low: ink(c::SUCCESS, cx),
        slow: ink(c::WARNING, cx),
        high: ink(c::EXCITE_STRONG, cx),
        failed: ink(c::DESTRUCTIVE, cx),
        untested: ink(c::MUTED_FOREGROUND, cx),
    }
}

/// Warm amber/copper accent for Tailscale outbound indicators from Cell's sender palette.
pub fn tailscale_outbound_color(cx: &App) -> Hsla {
    ink(c::SENDER2, cx)
}

fn depth_shadows(d: cell_depth::Depth, cx: &App) -> Vec<BoxShadow> {
    let dark = cx.theme().is_dark();
    let layers = if dark { d.dark } else { d.light };
    layers
        .iter()
        .filter(|l| l.alpha > 0.0)
        .map(|l| {
            let base = match l.tint {
                cell_depth::Tint::Ink => ink(c::FOREGROUND, cx),
                cell_depth::Tint::Black => ink(c::MEDIA_STAGE, cx),
                cell_depth::Tint::White => ink(c::INVERSE, cx),
                cell_depth::Tint::Card => ink(c::CARD, cx),
            };
            BoxShadow {
                color: base.opacity(l.alpha),
                offset: point(px(l.x), px(l.y)),
                blur_radius: px(l.blur / 2.0),
                spread_radius: px(l.spread),
                inset: l.inset,
            }
        })
        .collect()
}

/// Cell card elevation shadows (`cell_ui::tokens::depth::CARD`).
pub fn panel_shadows(cx: &App) -> Vec<BoxShadow> {
    depth_shadows(cell_depth::CARD, cx)
}

/// Tactile elevated pill shadow (`cell_ui::tokens::depth::RAISED`).
pub fn elevated_pill_shadows(cx: &App) -> Vec<BoxShadow> {
    depth_shadows(cell_depth::RAISED, cx)
}

/// Recessed tonal well fill inside elevated cards (`cell_ui::palette::MUTED`).
pub fn well_background(cx: &App) -> Hsla {
    ink(c::MUTED, cx)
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

fn derive_accent_palette(mode: ThemeMode, accent: Option<AccentColor>, cx: &App) -> AccentPalette {
    let dark = mode == ThemeMode::Dark;
    let Some(seed) = accent else {
        // Default state: Verge Muted Violet brand primary (`c::PRIMARY`) + Cell neutral selection surfaces.
        return AccentPalette {
            primary: ink(c::PRIMARY, cx),
            primary_foreground: ink(c::PRIMARY_FOREGROUND, cx),
            primary_hover: ink(c::PRIMARY_HOVER, cx),
            primary_active: ink(c::PRIMARY_PRESSED, cx),
            sidebar_accent: ink(c::SIDEBAR_SELECTED, cx),
            accent: ink(c::ACCENT, cx),
            list_active_border: ink(c::HAIRLINE_STRONG, cx),
        };
    };

    // Slightly above 4.5 to absorb Rgba <-> Hsla rounding without losing WCAG AA compliance.
    const MIN_AA_TARGET: f32 = 4.65;

    let (r, g, b) = seed.to_rgb();
    let (seed_l, a, b_axis) = srgb_to_oklab(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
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
            0.18,
            if achromatic {
                0.0
            } else {
                (chroma * 0.25).min(0.032)
            },
            hue,
        );
        let surfaces: [Hsla; 7] = [
            ink(c::CARD, cx),
            ink(c::BACKGROUND, cx),
            ink(c::MUTED, cx),
            ink(c::WINDOW, cx),
            ink(c::POPOVER, cx),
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
        let primary_foreground: Hsla = ink(c::PRIMARY_FOREGROUND, cx);
        let surfaces: [Hsla; 6] = [
            ink(c::CARD, cx),
            ink(c::BACKGROUND, cx),
            ink(c::MUTED, cx),
            ink(c::WINDOW, cx),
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
    let appearance = if mode == ThemeMode::Dark {
        WindowAppearance::Dark
    } else {
        WindowAppearance::Light
    };
    apply_theme(appearance, accent, cx);
}

/// Sync `cell_ui` theme state and map all Verge semantic slots strictly from `cell_ui::palette`.
pub fn apply_theme(appearance: WindowAppearance, accent: Option<AccentColor>, cx: &mut App) {
    cell_ui::theme::sync(appearance, cx);

    let mode = ThemeMode::from(appearance);
    let dark = mode == ThemeMode::Dark;
    let ui_family = typeface::family(cx);
    let palette = derive_accent_palette(mode, accent, cx);

    let bg = ink(c::BACKGROUND, cx);
    let fg = ink(c::FOREGROUND, cx);
    let window_bg = ink(c::WINDOW, cx);
    let card = ink(c::CARD, cx);
    let popover = ink(c::POPOVER, cx);
    let pane = ink(c::PANE, cx);
    let muted = ink(c::MUTED, cx);
    let muted_fg = ink(c::MUTED_FOREGROUND, cx);
    let hairline = ink(c::HAIRLINE, cx);
    let hairline_strong = ink(c::HAIRLINE_STRONG, cx);
    let field_border = ink(c::FIELD_BORDER, cx);
    let border_strong = ink(c::BORDER_STRONG, cx);
    let sidebar_border = ink(c::SIDEBAR_BORDER, cx);
    let sidebar_fg = ink(c::SIDEBAR_FOREGROUND, cx);
    let sidebar_accent_fg = ink(c::SIDEBAR_ACCENT_FOREGROUND, cx);
    let sidebar_selected = ink(c::SIDEBAR_SELECTED, cx);
    let hover = ink(c::HOVER, cx);
    let accent_pressed = ink(c::ACCENT_PRESSED, cx);
    let secondary = ink(c::SECONDARY, cx);
    let secondary_hover = ink(c::SECONDARY_HOVER, cx);
    let secondary_pressed = ink(c::SECONDARY_PRESSED, cx);
    let ring = ink(c::RING, cx);
    let link_default = ink(c::BUBBLE_LINK, cx);
    let selection_default = ink(c::SELECTION, cx);
    let scrollbar_thumb = ink(c::SCROLLBAR, cx);
    let scrollbar_thumb_hover = ink(c::SCROLLBAR_HOVER, cx);
    let overlay = ink_alpha(c::SCRIM, if dark { 0.56 } else { 0.24 }, cx);
    let inverse = ink(c::INVERSE, cx);
    let success = ink(c::SUCCESS, cx);
    let warning = ink(c::WARNING, cx);
    let destructive = ink(c::DESTRUCTIVE, cx);
    let destructive_fg = ink(c::DESTRUCTIVE_FOREGROUND, cx);
    let chart_1 = ink(c::PRIMARY, cx);
    let chart_2 = ink(c::INFO, cx);

    let theme = Theme::global_mut(cx);
    theme.mode = mode;
    theme.font_family = ui_family;
    theme.mono_font_family = typeface::MONO.into();
    theme.font_size = px(metrics::REM);
    theme.radius = px(cell_radius::MD);
    #[cfg(target_os = "linux")]
    {
        theme.window_radius = px(12.);
    }
    theme.radius_lg = px(metrics::PANEL_RADIUS);

    let colors = &mut theme.colors;
    colors.background = bg;
    colors.foreground = fg;
    colors.border = hairline;
    colors.input = field_border;
    colors.muted = muted;
    colors.muted_foreground = muted_fg;
    colors.group_box = card;
    colors.group_box_foreground = fg;
    colors.accordion = bg;
    colors.skeleton = muted;
    colors.title_bar = window_bg;
    colors.title_bar_border = window_bg;
    colors.status_bar = bg;
    colors.status_bar_border = hairline;
    colors.sidebar = window_bg;
    colors.sidebar_border = sidebar_border;
    colors.sidebar_foreground = sidebar_fg;
    colors.primary = palette.primary;
    colors.primary_foreground = palette.primary_foreground;
    colors.primary_hover = palette.primary_hover;
    colors.primary_active = palette.primary_active;
    colors.sidebar_accent = palette.sidebar_accent;
    colors.sidebar_accent_foreground = if accent.is_some() {
        palette.primary
    } else {
        sidebar_accent_fg
    };
    colors.accent = palette.accent;
    colors.accent_foreground = if accent.is_some() {
        palette.primary
    } else {
        fg
    };
    colors.sidebar_primary = palette.primary;
    colors.sidebar_primary_foreground = palette.primary_foreground;
    colors.button_primary = palette.primary;
    colors.button_primary_foreground = palette.primary_foreground;
    colors.button_primary_hover = palette.primary_hover;
    colors.button_primary_active = palette.primary_active;
    colors.button = card;
    colors.button_foreground = fg;
    colors.button_hover = hover;
    colors.button_active = accent_pressed;
    colors.secondary = secondary;
    colors.secondary_foreground = fg;
    colors.secondary_hover = secondary_hover;
    colors.secondary_active = secondary_pressed;
    colors.button_secondary = secondary;
    colors.button_secondary_foreground = fg;
    colors.button_secondary_hover = secondary_hover;
    colors.button_secondary_active = secondary_pressed;
    colors.list = bg;
    colors.list_head = muted;
    colors.list_even = pane;
    colors.list_active = if accent.is_some() {
        palette.accent
    } else {
        sidebar_selected
    };
    colors.list_active_border = palette.list_active_border;
    colors.list_hover = hover;
    colors.table = bg;
    colors.table_head = muted;
    colors.table_head_foreground = muted_fg;
    colors.table_foot = muted;
    colors.table_foot_foreground = muted_fg;
    colors.table_even = pane;
    colors.table_active = colors.list_active;
    colors.table_active_border = colors.list_active_border;
    colors.table_hover = hover;
    colors.table_row_border = hairline;
    colors.description_list_label = muted;
    colors.description_list_label_foreground = muted_fg;
    colors.popover = popover;
    colors.popover_foreground = fg;
    colors.overlay = overlay;
    colors.ring = if accent.is_some() {
        palette.primary
    } else {
        ring
    };
    colors.caret = palette.primary;
    colors.drag_border = palette.primary;
    colors.drop_target = palette.primary.opacity(if dark { 0.2 } else { 0.14 });
    colors.link = if accent.is_some() {
        palette.primary
    } else {
        link_default
    };
    colors.link_hover = palette.primary_hover;
    colors.link_active = palette.primary_active;
    colors.progress_bar = palette.primary;
    colors.slider_bar = palette.primary;
    colors.slider_thumb = inverse;
    colors.switch = border_strong;
    colors.switch_thumb = inverse;
    colors.selection = if accent.is_some() {
        palette.primary.opacity(0.22)
    } else {
        selection_default
    };
    colors.tab = gpui_kit::transparent_black();
    colors.tab_foreground = muted_fg;
    colors.tab_bar = muted;
    colors.tab_bar_segmented = muted;
    colors.tab_active = card;
    colors.tab_active_foreground = colors.accent_foreground;
    colors.scrollbar = gpui_kit::transparent_black();
    colors.scrollbar_thumb = scrollbar_thumb;
    colors.scrollbar_thumb_hover = scrollbar_thumb_hover;
    colors.window_border = hairline_strong;
    colors.success = success;
    colors.warning = warning;
    colors.danger = destructive;
    colors.danger_foreground = destructive_fg;
    colors.chart_1 = chart_1;
    colors.chart_2 = chart_2;
    colors.chart_grid = hairline;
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
    fn cell_palette_tokens_map_cleanly_in_both_themes(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, None, cx);
                apply(mode, cx);
                let t = cx.theme();
                assert_eq!(t.background, ink(c::BACKGROUND, cx));
                assert_eq!(t.foreground, ink(c::FOREGROUND, cx));
                assert_eq!(t.sidebar, ink(c::WINDOW, cx));
                assert_eq!(t.group_box, ink(c::CARD, cx));
                assert_eq!(t.muted, ink(c::MUTED, cx));
                assert_eq!(t.border, ink(c::HAIRLINE, cx));
                assert_eq!(t.primary, ink(c::PRIMARY, cx));
                assert_eq!(
                    t.primary,
                    Hsla::from(rgb(if mode == ThemeMode::Dark {
                        BRAND_PURPLE_DARK
                    } else {
                        BRAND_PURPLE_LIGHT
                    }))
                );
                assert_eq!(t.primary_foreground, ink(c::PRIMARY_FOREGROUND, cx));
                assert_eq!(t.success, ink(c::SUCCESS, cx));
                assert_eq!(t.warning, ink(c::WARNING, cx));
                assert_eq!(t.danger, ink(c::DESTRUCTIVE, cx));
                assert_eq!(t.chart_1, ink(c::PRIMARY, cx));
                assert_eq!(t.chart_2, ink(c::INFO, cx));
                assert_eq!(t.font_family, typeface::family(cx));
                assert_eq!(t.mono_font_family, typeface::MONO);

                for fg in [t.foreground, t.muted_foreground] {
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
                for bg in [t.group_box, t.background, t.popover] {
                    assert!(contrast(t.primary, bg) >= 4.5, "{mode:?}: primary on {bg:?}");
                }
                for bg in [t.table_head, t.sidebar, t.list_active, t.list_hover] {
                    assert!(contrast(t.primary, bg) >= 3.0, "{mode:?}: primary on {bg:?}");
                }
                for bg in [t.primary, t.primary_hover, t.primary_active] {
                    assert!(contrast(t.primary_foreground, bg) >= 4.5);
                }
                assert!(contrast(t.sidebar_accent_foreground, t.sidebar_accent) >= 4.5);
                assert!(contrast(t.accent_foreground, t.accent) >= 4.5);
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
            assert_eq!(well_background(cx), ink(c::MUTED, cx));
            assert!(contrast(cx.theme().foreground, well_background(cx)) >= 4.5);
            assert!(contrast(cx.theme().muted_foreground, well_background(cx)) >= 4.5);
            apply(ThemeMode::Light, cx);
            assert!(!cx.theme().is_dark());
            assert_eq!(well_background(cx), ink(c::MUTED, cx));
            assert!(contrast(cx.theme().foreground, well_background(cx)) >= 4.5);
            assert!(contrast(cx.theme().muted_foreground, well_background(cx)) >= 4.5);
        });
    }

    #[gpui_kit::test]
    fn delay_colors_derive_from_cell_palette(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, None, cx);
                apply(mode, cx);
                assert_eq!(delay_color(0, cx), ink(c::DESTRUCTIVE, cx));
                assert_eq!(delay_color(80, cx), ink(c::SUCCESS, cx));
                assert_eq!(delay_color(350, cx), ink(c::WARNING, cx));
                assert_eq!(delay_color(950, cx), ink(c::EXCITE_STRONG, cx));
                assert_eq!(delay_neutral(cx), ink(c::MUTED_FOREGROUND, cx));

                let bars = delay_bar_colors(cx);
                assert_eq!(bars.low, ink(c::SUCCESS, cx));
                assert_eq!(bars.slow, ink(c::WARNING, cx));
                assert_eq!(bars.high, ink(c::EXCITE_STRONG, cx));
                assert_eq!(bars.failed, ink(c::DESTRUCTIVE, cx));
                assert_eq!(bars.untested, ink(c::MUTED_FOREGROUND, cx));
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
            assert!(light_overlay.a > 0.15 && light_overlay.a < 0.35);

            Theme::change(ThemeMode::Dark, None, cx);
            apply(ThemeMode::Dark, cx);
            let dark_overlay = cx.theme().overlay;
            assert!(dark_overlay.a > 0.45 && dark_overlay.a < 0.70);
            assert!(dark_overlay.a > light_overlay.a);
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
                    assert_ne!(t.primary, t.primary_hover);
                    assert_ne!(t.primary, t.primary_active);

                    let swatch = accent_to_hsla(*accent);
                    assert!(contrast(contrasting_swatch_ink(swatch), swatch) >= 4.5);
                }
            }
        });
    }

    #[gpui_kit::test]
    fn custom_accent_preserves_fixed_semantic_and_chart_colors(cx: &mut TestAppContext) {
        let custom = AccentColor::from_rgb_u32(0x2b7a78);
        cx.update(|cx| {
            gpui_kit::init(cx);
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, None, cx);
                apply_with_accent(mode, None, cx);
                let default_success = cx.theme().success;
                let default_warning = cx.theme().warning;
                let default_danger = cx.theme().danger;
                let default_chart_1 = cx.theme().chart_1;
                let default_chart_2 = cx.theme().chart_2;
                let default_delay_bars = delay_bar_colors(cx);
                let default_tailscale = tailscale_outbound_color(cx);
                let default_primary = cx.theme().primary;

                apply_with_accent(mode, Some(custom), cx);
                assert_ne!(cx.theme().primary, default_primary);
                assert_eq!(cx.theme().chart_1, default_chart_1);
                assert_eq!(cx.theme().chart_2, default_chart_2);
                assert_eq!(cx.theme().success, default_success);
                assert_eq!(cx.theme().warning, default_warning);
                assert_eq!(cx.theme().danger, default_danger);
                assert_eq!(delay_bar_colors(cx), default_delay_bars);
                assert_eq!(tailscale_outbound_color(cx), default_tailscale);
            }
        });
    }
}
