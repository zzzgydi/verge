//! Windows notification-area tray icon renderer.
//!
//! The shared 32x32 monochrome tray PNG assets (`tray-logo.png`, `system-proxy.png`,
//! `tun.png`) are filled with light gray (`#D9D9D9`) for macOS template tinting.
//! Windows `Shell_NotifyIconW` draws raw `HICON` pixels directly onto the taskbar
//! without template tinting, so raw `#D9D9D9` loses contrast on light/translucent
//! taskbars. This module renders crisp DPI-matched RGBA icons from those shared
//! silhouettes with a thin near-black contour, clean light interior, transparent
//! background, and high-contrast `S`/`T` status cutouts that remain legible on both
//! light and dark Windows taskbars across 16/20/24/32 px (and higher DPIs).

use image::{Rgba, RgbaImage};

use super::TrayIndicator;

pub(crate) const TRAY_ICON_PNG: &[u8] = include_bytes!("../../../../assets/icons/tray-logo.png");
pub(crate) const SYSTEM_PROXY_ICON_PNG: &[u8] =
    include_bytes!("../../../../assets/icons/tray/system-proxy.png");
pub(crate) const TUN_ICON_PNG: &[u8] = include_bytes!("../../../../assets/icons/tray/tun.png");

pub(crate) const DEFAULT_ICON_SIZE: u32 = 32;
const MIN_ICON_SIZE: u32 = 16;
const MAX_ICON_SIZE: u32 = 64;
const SUPERSAMPLE: usize = 4;

/// Bright neutral interior so the silhouette stays crisp on dark taskbars and clean
/// inside its dark contour on light/translucent taskbars.
const FILL_RGB: [f32; 3] = [244.0, 246.0, 249.0];
/// Thin near-black contour + interior cutout color (`#121418`).
const OUTLINE_RGB: [f32; 3] = [18.0, 20.0, 24.0];

/// Normalize a Win32 small-icon metric (`SM_CXSMICON` / `SM_CYSMICON`) into a valid
/// square render size. Non-positive metrics fall back to `32` so an unavailable DPI
/// query never downgrades HiDPI taskbars to a blurry 16px bitmap.
pub(crate) fn normalize_icon_size(metric: i32) -> u32 {
    if metric <= 0 {
        DEFAULT_ICON_SIZE
    } else {
        (metric as u32).clamp(MIN_ICON_SIZE, MAX_ICON_SIZE)
    }
}

/// Outer contour radius in target pixels for a given square icon size.
/// Chosen to stay thin (~0.85px at 16px, ~1.05px at 24px, ~1.25px at 32px) so the
/// cat silhouette and ear notch stay sharp without bloating.
pub(crate) fn stroke_width_px(size: u32) -> f32 {
    (0.72 + size as f32 * 0.017).clamp(0.95, 2.2)
}

/// Render the Windows tray icon for `indicator` at `size x size` pixels (straight RGBA).
pub(crate) fn render_windows_tray_icon(indicator: TrayIndicator, size: u32) -> Option<RgbaImage> {
    let normal = image::load_from_memory(TRAY_ICON_PNG).ok()?.into_rgba8();
    let variant = match indicator {
        TrayIndicator::None => None,
        TrayIndicator::SystemProxy => {
            Some(image::load_from_memory(SYSTEM_PROXY_ICON_PNG).ok()?.into_rgba8())
        }
        TrayIndicator::Tun => Some(image::load_from_memory(TUN_ICON_PNG).ok()?.into_rgba8()),
    };
    render_from_sources(&normal, variant.as_ref(), size)
}

fn render_from_sources(
    normal: &RgbaImage,
    variant: Option<&RgbaImage>,
    size: u32,
) -> Option<RgbaImage> {
    let (src_w, src_h) = normal.dimensions();
    if src_w == 0 || src_h == 0 {
        return None;
    }
    if let Some(var) = variant
        && var.dimensions() != (src_w, src_h)
    {
        return None;
    }

    let size = size.clamp(MIN_ICON_SIZE, MAX_ICON_SIZE);
    let size_usize = size as usize;
    let grid = size_usize * SUPERSAMPLE;
    let stroke_px = stroke_width_px(size);
    // Reserve just enough margin around the 32x32 artwork so the outer contour never
    // clips at the ear tips (y=0), snout tip (x=30), or bottom tip (y=31).
    let pad_px = stroke_px + 0.15;
    let inner = (size as f32 - 2.0 * pad_px).max(1.0);

    let ss_f = SUPERSAMPLE as f32;
    let src_w_f = src_w as f32;
    let src_h_f = src_h as f32;
    let aa_half = 0.18;
    let cut_thresh = if size <= 16 {
        0.20
    } else if size <= 20 {
        0.24
    } else {
        0.30
    };

    let mut base_a = vec![0.0f32; grid * grid];
    let mut fill_a = vec![0.0f32; grid * grid];

    for gy in 0..grid {
        let ty = (gy as f32 + 0.5) / ss_f;
        let sy = (ty - pad_px) / inner * src_h_f - 0.5;
        let row_offset = gy * grid;
        for gx in 0..grid {
            let tx = (gx as f32 + 0.5) / ss_f;
            let sx = (tx - pad_px) / inner * src_w_f - 0.5;

            let an = sample_alpha(normal, sx, sy);
            // Steepening the source AA band around 0.5 keeps the dilated stroke width
            // accurate instead of inflating by the original 32px AA fringe, while the
            // 4x supersampling box-filter produces crisp subpixel antialiasing.
            let bn = smoothstep(0.5 - aa_half, 0.5 + aa_half, an);
            let idx = row_offset + gx;
            base_a[idx] = bn;

            if let Some(var) = variant {
                let av = sample_alpha(var, sx, sy);
                let cut = (an - av).max(0.0);
                let cut_mask = smoothstep(cut_thresh - 0.15, cut_thresh + 0.15, cut);
                fill_a[idx] = bn * (1.0 - cut_mask);
            } else {
                fill_a[idx] = bn;
            }
        }
    }

    // Euclidean circular disk kernel in subpixel space for smooth, isotropic outline dilation.
    let r_sub = stroke_px * ss_f;
    let ri = (r_sub + 0.5).ceil() as isize;
    let mut kernel: Vec<(isize, isize, f32)> = Vec::new();
    for dy in -ri..=ri {
        for dx in -ri..=ri {
            let dist = ((dx * dx + dy * dy) as f32).sqrt();
            if dist <= r_sub - 0.5 {
                kernel.push((dx, dy, 1.0));
            } else if dist < r_sub + 0.5 {
                kernel.push((dx, dy, (r_sub + 0.5) - dist));
            }
        }
    }

    let grid_i = grid as isize;
    let mut outline_a = vec![0.0f32; grid * grid];
    for gy in 0..grid {
        let gy_i = gy as isize;
        let row_offset = gy * grid;
        for gx in 0..grid {
            let idx = row_offset + gx;
            let mut max_a = base_a[idx];
            if max_a >= 1.0 {
                outline_a[idx] = 1.0;
                continue;
            }
            let gx_i = gx as isize;
            for &(dx, dy, weight) in &kernel {
                let nx = gx_i + dx;
                let ny = gy_i + dy;
                if nx >= 0 && nx < grid_i && ny >= 0 && ny < grid_i {
                    let candidate = base_a[ny as usize * grid + nx as usize] * weight;
                    if candidate > max_a {
                        max_a = candidate;
                        if max_a >= 1.0 {
                            max_a = 1.0;
                            break;
                        }
                    }
                }
            }
            outline_a[idx] = max_a;
        }
    }

    // Composite light interior over dark contour in premultiplied space, then 4x4 box-downsample
    // back to straight RGBA.
    let mut output = RgbaImage::new(size, size);
    let sample_area = (SUPERSAMPLE * SUPERSAMPLE) as f32;
    for y in 0..size_usize {
        for x in 0..size_usize {
            let mut sum_r = 0.0f32;
            let mut sum_g = 0.0f32;
            let mut sum_b = 0.0f32;
            let mut sum_a = 0.0f32;

            for sy in 0..SUPERSAMPLE {
                let row = (y * SUPERSAMPLE + sy) * grid + x * SUPERSAMPLE;
                for sx in 0..SUPERSAMPLE {
                    let idx = row + sx;
                    let fa = fill_a[idx];
                    let oa = outline_a[idx];
                    let a = fa.max(oa);
                    let rem = oa * (1.0 - fa);
                    sum_r += FILL_RGB[0] * fa + OUTLINE_RGB[0] * rem;
                    sum_g += FILL_RGB[1] * fa + OUTLINE_RGB[1] * rem;
                    sum_b += FILL_RGB[2] * fa + OUTLINE_RGB[2] * rem;
                    sum_a += a;
                }
            }

            let avg_a = sum_a / sample_area;
            let pixel = if avg_a <= 1e-6 {
                Rgba([0, 0, 0, 0])
            } else {
                let inv_a = 1.0 / (avg_a * sample_area);
                Rgba([
                    (sum_r * inv_a).round().clamp(0.0, 255.0) as u8,
                    (sum_g * inv_a).round().clamp(0.0, 255.0) as u8,
                    (sum_b * inv_a).round().clamp(0.0, 255.0) as u8,
                    (avg_a * 255.0).round().clamp(0.0, 255.0) as u8,
                ])
            };
            output.put_pixel(x as u32, y as u32, pixel);
        }
    }

    Some(output)
}

fn sample_alpha(image: &RgbaImage, sx: f32, sy: f32) -> f32 {
    let x0 = sx.floor() as i32;
    let y0 = sy.floor() as i32;
    let fx = sx - x0 as f32;
    let fy = sy - y0 as f32;
    let w = image.width() as i32;
    let h = image.height() as i32;
    let get = |x: i32, y: i32| -> f32 {
        if x >= 0 && y >= 0 && x < w && y < h {
            f32::from(image.get_pixel(x as u32, y as u32)[3]) / 255.0
        } else {
            0.0
        }
    };
    let top = get(x0, y0) * (1.0 - fx) + get(x0 + 1, y0) * fx;
    let bottom = get(x0, y0 + 1) * (1.0 - fx) + get(x0 + 1, y0 + 1) * fx;
    top * (1.0 - fy) + bottom * fy
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relative_luminance(rgb: [u8; 3]) -> f32 {
        let to_linear = |c: u8| {
            let s = f32::from(c) / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * to_linear(rgb[0]) + 0.7152 * to_linear(rgb[1]) + 0.0722 * to_linear(rgb[2])
    }

    fn contrast_ratio(a: [u8; 3], b: [u8; 3]) -> f32 {
        let la = relative_luminance(a);
        let lb = relative_luminance(b);
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    fn composite_over(fg: Rgba<u8>, bg: [u8; 3]) -> [u8; 3] {
        let a = f32::from(fg[3]) / 255.0;
        [
            (f32::from(fg[0]) * a + f32::from(bg[0]) * (1.0 - a)).round() as u8,
            (f32::from(fg[1]) * a + f32::from(bg[1]) * (1.0 - a)).round() as u8,
            (f32::from(fg[2]) * a + f32::from(bg[2]) * (1.0 - a)).round() as u8,
        ]
    }

    #[test]
    fn normalize_icon_size_handles_standard_dpi_metrics_and_invalid_values() {
        assert_eq!(normalize_icon_size(0), 32);
        assert_eq!(normalize_icon_size(-16), 32);
        assert_eq!(normalize_icon_size(8), 16);
        assert_eq!(normalize_icon_size(16), 16);
        assert_eq!(normalize_icon_size(20), 20);
        assert_eq!(normalize_icon_size(24), 24);
        assert_eq!(normalize_icon_size(32), 32);
        assert_eq!(normalize_icon_size(48), 48);
        assert_eq!(normalize_icon_size(128), 64);
    }

    #[test]
    fn rendered_icons_have_transparent_corners_dark_contour_and_high_contrast_across_sizes() {
        // Light Windows 11 taskbar, user's translucent mint taskbar, and dark Windows 11 taskbar.
        let backgrounds = [
            ("light_win11", [243, 243, 243]),
            ("light_mint", [201, 244, 238]),
            ("dark_win11", [32, 32, 32]),
        ];

        for size in [16u32, 20, 24, 32] {
            let normal = render_windows_tray_icon(TrayIndicator::None, size)
                .expect("normal Windows tray icon must render");
            let system_proxy = render_windows_tray_icon(TrayIndicator::SystemProxy, size)
                .expect("system-proxy Windows tray icon must render");
            let tun = render_windows_tray_icon(TrayIndicator::Tun, size)
                .expect("tun Windows tray icon must render");

            assert_eq!(normal.dimensions(), (size, size));
            assert_eq!(system_proxy.dimensions(), (size, size));
            assert_eq!(tun.dimensions(), (size, size));

            // Background outside the silhouette must remain fully transparent.
            for (label, icon) in [("none", &normal), ("proxy", &system_proxy), ("tun", &tun)] {
                for (cx, cy) in [(0, 0), (size - 1, 0), (0, size - 1), (size - 1, size - 1)] {
                    assert_eq!(
                        icon.get_pixel(cx, cy)[3],
                        0,
                        "{label} at {size}px corner ({cx},{cy}) must be transparent"
                    );
                }
            }

            // Must have both dark contour pixels and bright interior pixels.
            let contour_pixels = normal
                .pixels()
                .filter(|p| p[3] >= 160 && p[0] <= 90 && p[1] <= 90 && p[2] <= 90)
                .count();
            let solid_dark_pixels = normal
                .pixels()
                .filter(|p| p[3] >= 180 && p[0] <= 60 && p[1] <= 60 && p[2] <= 60)
                .count();
            let light_pixels = normal
                .pixels()
                .filter(|p| p[3] >= 220 && p[0] >= 220 && p[1] >= 220 && p[2] >= 220)
                .count();
            assert!(
                contour_pixels >= size as usize && solid_dark_pixels >= (size as usize) * 3 / 4,
                "size {size}px must have a clear dark contour, got contour={contour_pixels}, solid_dark={solid_dark_pixels}"
            );
            assert!(
                light_pixels >= (size as usize) * 2,
                "size {size}px must retain a clean light interior, got {light_pixels} light pixels"
            );

            // Against both light and dark taskbars, peak rendered contrast must be strong (>= 8:1).
            for (bg_name, bg) in backgrounds {
                let best_contrast = normal
                    .pixels()
                    .filter(|p| p[3] >= 180)
                    .map(|&p| contrast_ratio(composite_over(p, bg), bg))
                    .fold(0.0f32, f32::max);
                assert!(
                    best_contrast >= 8.0,
                    "size {size}px on {bg_name} must have strong contrast, got {best_contrast:.2}"
                );
            }

            // Running states (None, SystemProxy, Tun) must remain clearly distinct at every size,
            // while keeping the outer silhouette identical outside the status chest cutout.
            assert_ne!(normal, system_proxy, "SystemProxy must differ from None at {size}px");
            assert_ne!(normal, tun, "Tun must differ from None at {size}px");
            assert_ne!(
                system_proxy, tun,
                "SystemProxy and Tun must remain distinguishable at {size}px"
            );

            // Outer silhouette alpha must stay identical across all three states.
            for y in 0..size {
                for x in 0..size {
                    let a_n = normal.get_pixel(x, y)[3];
                    let a_s = system_proxy.get_pixel(x, y)[3];
                    let a_t = tun.get_pixel(x, y)[3];
                    assert_eq!(a_n, a_s, "alpha mismatch None vs SystemProxy at {size}px ({x},{y})");
                    assert_eq!(a_n, a_t, "alpha mismatch None vs Tun at {size}px ({x},{y})");
                }
            }

            // Status glyphs (`S` / `T`) must produce clearly dark pixels inside the lower-center chest.
            let x_lo = (size as f32 * 0.30).floor() as u32;
            let x_hi = (size as f32 * 0.70).ceil() as u32;
            let y_lo = (size as f32 * 0.55).floor() as u32;
            let y_hi = (size as f32 * 0.88).ceil() as u32;
            for (label, variant) in [("proxy", &system_proxy), ("tun", &tun)] {
                let mut darkest_delta = 0i32;
                for y in y_lo..y_hi {
                    for x in x_lo..x_hi {
                        let base_luma = i32::from(normal.get_pixel(x, y)[0]);
                        let var_luma = i32::from(variant.get_pixel(x, y)[0]);
                        darkest_delta = darkest_delta.max(base_luma - var_luma);
                    }
                }
                assert!(
                    darkest_delta >= 120,
                    "{label} cutout at {size}px must be clearly darker than base chest, max delta={darkest_delta}"
                );
            }
        }

        // Mixed-DPI fallback: even if Windows downscales a 32px HICON to 16px on a
        // secondary 100% display, contrast on both light and dark taskbars must stay clear.
        let icon_32 = render_windows_tray_icon(TrayIndicator::None, 32).unwrap();
        let downscaled_16 =
            image::imageops::resize(&icon_32, 16, 16, image::imageops::FilterType::Triangle);
        for (bg_name, bg) in backgrounds {
            let best_contrast = downscaled_16
                .pixels()
                .filter(|p| p[3] >= 160)
                .map(|&p| contrast_ratio(composite_over(p, bg), bg))
                .fold(0.0f32, f32::max);
            assert!(
                best_contrast >= 4.5,
                "downscaled 32->16px on {bg_name} must remain legible, got {best_contrast:.2}"
            );
        }
    }
}
