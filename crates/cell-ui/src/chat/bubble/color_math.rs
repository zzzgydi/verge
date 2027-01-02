// [INPUT]: 依赖 gpui-kit（Hsla、Rgba），foundation::{Tone, palette as c}。
// [OUTPUT]: 提供气泡配色引擎所需的纯色域数学与令牌通道解算（tone_srgb、tone_hsla、parse_preset_hex、parse_hex_str、format_hex_str、srgb_to_hsla、lerp_srgb、srgb_to_hsl、hsl_to_srgb、contrast_ratio、ensure_contrast 及自语义令牌推导的基准灰阶常量）。
// [POS]: chat/bubble 的无副作用色度与 WCAG 2.1 对比度计算子模块，仅被同级 theme.rs 调用。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::{Hsla, Rgba};

use crate::foundation::{Tone, palette as c};

pub(super) const WHITE: [u8; 3] = [u8::MAX; 3];
pub(super) const BLACK: [u8; 3] = [0; 3];
pub(super) const INK_LIGHT: [u8; 3] = tone_srgb(c::INVERSE, false);
pub(super) const INK_DARK: [u8; 3] = tone_srgb(c::FOREGROUND, false);
pub(super) const INCOMING_LIGHT_BG: [u8; 3] = blend_srgb_const(
    tone_srgb(c::BUBBLE_INCOMING_TOP, false),
    tone_srgb(c::BUBBLE_INCOMING_BOTTOM, false),
    3,
    8,
);
pub(super) const INCOMING_DARK_BG: [u8; 3] = tone_srgb(c::BUBBLE_INCOMING_BOTTOM, true);

pub(super) const fn tone_srgb(tone: Tone, dark: bool) -> [u8; 3] {
    let v = tone.of(dark);
    [(v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8]
}

const fn blend_ch(x: u8, y: u8, num: u16, den: u16) -> u8 {
    ((x as u16 * (den - num) + y as u16 * num + den / 2) / den) as u8
}

const fn blend_srgb_const(a: [u8; 3], b: [u8; 3], num: u16, den: u16) -> [u8; 3] {
    [
        blend_ch(a[0], b[0], num, den),
        blend_ch(a[1], b[1], num, den),
        blend_ch(a[2], b[2], num, den),
    ]
}

pub(super) fn tone_hsla(tone: Tone, dark: bool) -> Hsla {
    let v = tone.of(dark);
    Rgba {
        r: ((v >> 24) as u8) as f32 / 255.0,
        g: ((v >> 16) as u8) as f32 / 255.0,
        b: ((v >> 8) as u8) as f32 / 255.0,
        a: (v as u8) as f32 / 255.0,
    }
    .into()
}

const fn hex_nibble_const(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _ => 0,
    }
}

/// 编译期从规范 "#RRGGBB" 文本解析 [r, g, b]，确保预设色表单一真相
pub(super) const fn parse_preset_hex(s: &str) -> [u8; 3] {
    let b = s.as_bytes();
    [
        (hex_nibble_const(b[1]) << 4) | hex_nibble_const(b[2]),
        (hex_nibble_const(b[3]) << 4) | hex_nibble_const(b[4]),
        (hex_nibble_const(b[5]) << 4) | hex_nibble_const(b[6]),
    ]
}

/// 解析 #RGB / #RRGGBB 为 [r, g, b]
pub(super) fn parse_hex_str(raw: &str) -> Option<[u8; 3]> {
    let s = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    let bytes = s.as_bytes();
    let hex = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    match bytes.len() {
        3 => {
            let r = hex(bytes[0])?;
            let g = hex(bytes[1])?;
            let b = hex(bytes[2])?;
            Some([r * 17, g * 17, b * 17])
        }
        6 => {
            let r = (hex(bytes[0])? << 4) | hex(bytes[1])?;
            let g = (hex(bytes[2])? << 4) | hex(bytes[3])?;
            let b = (hex(bytes[4])? << 4) | hex(bytes[5])?;
            Some([r, g, b])
        }
        _ => None,
    }
}

/// 格式化 [r, g, b] 为大写 #RRGGBB
pub(super) fn format_hex_str([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

pub(super) fn srgb_to_hsla([r, g, b]: [u8; 3]) -> Hsla {
    Rgba {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: 1.0,
    }
    .into()
}

pub(super) fn lerp_srgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let k = t.clamp(0.0, 1.0);
    [
        (a[0] as f32 + (b[0] as f32 - a[0] as f32) * k)
            .round()
            .clamp(0.0, 255.0) as u8,
        (a[1] as f32 + (b[1] as f32 - a[1] as f32) * k)
            .round()
            .clamp(0.0, 255.0) as u8,
        (a[2] as f32 + (b[2] as f32 - a[2] as f32) * k)
            .round()
            .clamp(0.0, 255.0) as u8,
    ]
}

pub(super) fn srgb_to_hsl([r, g, b]: [u8; 3]) -> (f32, f32, f32) {
    let rn = r as f32 / 255.0;
    let gn = g as f32 / 255.0;
    let bn = b as f32 / 255.0;
    let max = rn.max(gn).max(bn);
    let min = rn.min(gn).min(bn);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d <= 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - rn).abs() <= 1e-6 {
        ((gn - bn) / d + if gn < bn { 6.0 } else { 0.0 }) * 60.0
    } else if (max - gn).abs() <= 1e-6 {
        ((bn - rn) / d + 2.0) * 60.0
    } else {
        ((rn - gn) / d + 4.0) * 60.0
    };
    h = (h + 360.0) % 360.0;
    (h, s, l)
}

pub(super) fn hsl_to_srgb(h: f32, s: f32, l: f32) -> [u8; 3] {
    let hn = ((h % 360.0) + 360.0) % 360.0;
    let sn = s.clamp(0.0, 1.0);
    let ln = l.clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * ln - 1.0).abs()) * sn;
    let x = c * (1.0 - (((hn / 60.0) % 2.0) - 1.0).abs());
    let m = ln - c * 0.5;
    let (r, g, b) = if hn < 60.0 {
        (c, x, 0.0)
    } else if hn < 120.0 {
        (x, c, 0.0)
    } else if hn < 180.0 {
        (0.0, c, x)
    } else if hn < 240.0 {
        (0.0, x, c)
    } else if hn < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [
        ((r + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

fn relative_luminance([r, g, b]: [u8; 3]) -> f32 {
    let lin = |ch: u8| {
        let n = ch as f32 / 255.0;
        if n <= 0.03928 {
            n / 12.92
        } else {
            ((n + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

pub(super) fn contrast_ratio(a: [u8; 3], b: [u8; 3]) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

pub(super) fn ensure_contrast(
    srgb: [u8; 3],
    bg: [u8; 3],
    min_ratio: f32,
    prefer_lighter: bool,
) -> [u8; 3] {
    if contrast_ratio(srgb, bg) >= min_ratio {
        return srgb;
    }
    let (h, s, l) = srgb_to_hsl(srgb);
    let sat = if s < 0.05 { 0.0 } else { s.clamp(0.35, 0.85) };
    let mut lo = if prefer_lighter { l } else { 0.06 };
    let mut hi = if prefer_lighter { 0.96 } else { l };
    let mut best = if prefer_lighter { INK_LIGHT } else { INK_DARK };
    for _ in 0..12 {
        let mid = (lo + hi) * 0.5;
        let cand = hsl_to_srgb(h, sat, mid);
        if contrast_ratio(cand, bg) >= min_ratio {
            best = cand;
            if prefer_lighter {
                hi = mid;
            } else {
                lo = mid;
            }
        } else if prefer_lighter {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    if contrast_ratio(best, bg) >= min_ratio {
        best
    } else if prefer_lighter {
        INK_LIGHT
    } else {
        INK_DARK
    }
}
