use gpui_kit::{Bounds, PathBuilder, Pixels, Point, point, px};

pub(crate) fn series_stroke(upload: bool) -> PathBuilder {
    if upload {
        PathBuilder::stroke(px(1.75)).dash_array(&[px(5.), px(4.)])
    } else {
        PathBuilder::stroke(px(2.))
    }
}

pub(super) fn series_glow_stroke() -> PathBuilder {
    PathBuilder::stroke(px(5.5))
}

pub(crate) fn sparkline_stroke(upload: bool) -> PathBuilder {
    if upload {
        PathBuilder::stroke(px(1.25)).dash_array(&[px(3.), px(2.5)])
    } else {
        PathBuilder::stroke(px(1.4))
    }
}

/// Evaluates the exact 120Hz right-edge point `(point, normalized_value)` on the scrolled
/// Hermite curve. Supports slight negative `scroll_progress` (`-0.35..0.0`) so early sample
/// arrivals maintain mathematical C1 position continuity with zero vertical/horizontal jump.
pub(super) fn last_point_with_energy(
    curves: &[[f64; 4]],
    bounds: Bounds<Pixels>,
    maximum: f64,
    capacity: usize,
    scroll_progress: f32,
) -> Option<(Point<Pixels>, f32)> {
    if capacity < 2 || curves.is_empty() {
        return None;
    }
    let maximum = maximum.max(1.);
    let ([c0, c1, c2, c3], u) = if scroll_progress < 0.0 && curves.len() >= 2 {
        (
            curves[curves.len() - 2],
            f64::from((1.0 + scroll_progress).clamp(0.0, 1.0)),
        )
    } else {
        (
            *curves.last()?,
            f64::from(scroll_progress.clamp(0.0, 1.0)),
        )
    };
    let inv = 1. - u;
    let value =
        inv.powi(3) * c0 + 3. * inv.powi(2) * u * c1 + 3. * inv * u * u * c2 + u.powi(3) * c3;
    let norm = (value / maximum).clamp(0., 1.) as f32;
    let y = bounds.bottom() - bounds.size.height * norm;
    Some((point(bounds.right(), y), norm))
}

#[cfg(test)]
pub(super) fn last_point_scrolled(
    curves: &[[f64; 4]],
    bounds: Bounds<Pixels>,
    maximum: f64,
    capacity: usize,
    scroll_progress: f32,
) -> Option<Point<Pixels>> {
    last_point_with_energy(curves, bounds, maximum, capacity, scroll_progress).map(|(pt, _)| pt)
}

pub(super) struct Axis {
    pub maximum: f64,
    pub unit: &'static str,
    divisor: f64,
}

impl Axis {
    pub fn new(peak: u64) -> Self {
        let peak = (peak as f64).max(1.);
        let (unit, divisor) = if peak >= 1024_f64.powi(3) {
            ("GB/s", 1024_f64.powi(3))
        } else if peak >= 1024_f64.powi(2) {
            ("MB/s", 1024_f64.powi(2))
        } else if peak >= 1024. {
            ("KB/s", 1024.)
        } else {
            ("B/s", 1.)
        };
        let target = peak / divisor * 1.1;
        let magnitude = 10_f64.powf(target.log10().floor());
        let step = [1., 2., 5., 10.]
            .into_iter()
            .find(|step| step * magnitude >= target)
            .unwrap_or(10.);
        Self {
            maximum: step * magnitude * divisor,
            unit,
            divisor,
        }
    }

    pub fn label(&self, fraction: f64) -> String {
        let value = self.maximum / self.divisor * fraction;
        if value.fract().abs() < 0.01 {
            format!("{value:.0}")
        } else {
            format!("{value:.1}")
        }
    }
}

#[cfg(test)]
std::thread_local! {
    pub(super) static SEGMENT_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

// Shape-preserving Hermite tangents: retain every sample and flatten at extrema.
// Unlike averaging or unconstrained splines, peaks are neither erased nor invented.
pub(super) fn segments(values: &[f64]) -> Vec<[f64; 4]> {
    if values.len() < 2 {
        return Vec::new();
    }
    #[cfg(test)]
    SEGMENT_BUILDS.set(SEGMENT_BUILDS.get() + 1);
    let slopes: Vec<_> = values.windows(2).map(|v| v[1] - v[0]).collect();
    let mut tangents = vec![0.; values.len()];
    tangents[0] = slopes[0];
    tangents[values.len() - 1] = slopes[slopes.len() - 1];
    for i in 1..values.len() - 1 {
        let (left, right) = (slopes[i - 1], slopes[i]);
        if left * right > 0. {
            let low = left.abs().min(right.abs());
            let high = left.abs().max(right.abs());
            tangents[i] = left.signum() * 2. * low / (1. + low / high);
        }
    }
    values
        .windows(2)
        .enumerate()
        .map(|(i, pair)| {
            [
                pair[0],
                pair[0] + tangents[i] / 3.,
                pair[1] - tangents[i + 1] / 3.,
                pair[1],
            ]
        })
        .collect()
}

pub(crate) fn curve(
    path: &mut PathBuilder,
    values: &[f64],
    bounds: Bounds<Pixels>,
    maximum: f64,
    capacity: usize,
    fill: bool,
) {
    curve_scrolled(path, &segments(values), bounds, maximum, capacity, 1., fill);
}

pub(super) fn curve_scrolled(
    path: &mut PathBuilder,
    curves: &[[f64; 4]],
    bounds: Bounds<Pixels>,
    maximum: f64,
    capacity: usize,
    scroll_progress: f32,
    fill: bool,
) {
    if curves.is_empty() || capacity < 2 {
        return;
    }
    let maximum = maximum.max(1.);
    let scroll = scroll_progress.clamp(-0.35, 1.);
    let step = bounds.size.width / (capacity - 1) as f32;
    let last_x = bounds.right() + step * (1. - scroll);
    let first_x = last_x - step * curves.len() as f32;
    let y = |value: f64| bounds.bottom() - bounds.size.height * (value / maximum) as f32;
    path.move_to(point(first_x, y(curves[0][0])));
    for (i, controls) in curves.iter().enumerate() {
        let x = first_x + step * i as f32;
        path.cubic_bezier_to(
            point(x + step, y(controls[3])),
            point(x + step / 3., y(controls[1])),
            point(x + step * (2. / 3.), y(controls[2])),
        );
    }
    if fill {
        path.line_to(point(last_x, bounds.bottom()));
        path.line_to(point(first_x, bounds.bottom()));
        path.close();
    }
}

pub(super) fn plot_bounds(bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    // Reserve 16px breathing room on the right so 120Hz expanding head-dot sonar ripples
    // radiate symmetrically in full 360° without clipping against the canvas edge.
    Bounds::new(
        bounds.origin + point(px(2.), px(6.)),
        bounds.size - gpui_kit::size(px(18.), px(12.)),
    )
}

#[cfg(test)]
mod tests {
    use super::{Axis, last_point_scrolled, segments};
    use gpui_kit::{Bounds, point, px, size};

    #[test]
    fn smooth_curve_preserves_samples_and_never_overshoots() {
        for values in [
            vec![],
            vec![0.],
            vec![0., 0.],
            vec![0., 1000., 0., 3., 3., 20.],
            vec![1., 2., 900., 901., 3., 0.],
            vec![u64::MAX as f64, 0., u64::MAX as f64],
        ] {
            let curves = segments(&values);
            assert_eq!(curves.len(), values.len().saturating_sub(1));
            for (i, [a, b, c, d]) in curves.into_iter().enumerate() {
                assert_eq!(a, values[i]);
                assert_eq!(d, values[i + 1]);
                for j in 0..=100 {
                    let t = f64::from(j) / 100.;
                    let u = 1. - t;
                    let y =
                        u.powi(3) * a + 3. * u.powi(2) * t * b + 3. * u * t * t * c + t.powi(3) * d;
                    assert!(y >= a.min(d) - 1e-6 && y <= a.max(d) * (1. + 1e-14) + 1e-6);
                }
            }
        }
    }

    #[test]
    fn axis_has_headroom_and_consistent_units() {
        for peak in [0, 1, 999, 1024, 42_500, 1024 * 1024, u64::MAX] {
            let axis = Axis::new(peak);
            assert!(axis.maximum > peak as f64);
            assert_eq!(axis.label(0.), "0");
        }
        let axis = Axis::new(42_500);
        assert_eq!(axis.unit, "KB/s");
        assert_eq!(axis.label(1.), "50");
        assert_eq!(axis.label(0.5), "25");
    }

    #[test]
    fn scrolled_last_point_is_continuous_across_sample_boundaries() {
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(390.), px(100.)));
        let before = segments(&[10., 20., 60., 40.]);
        let after = segments(&[20., 60., 40., 80.]);
        let end_before = last_point_scrolled(&before, bounds, 100., 40, 1.0).unwrap();
        let start_after = last_point_scrolled(&after, bounds, 100., 40, 0.0).unwrap();
        let mid_after = last_point_scrolled(&after, bounds, 100., 40, 0.5).unwrap();
        let end_after = last_point_scrolled(&after, bounds, 100., 40, 1.0).unwrap();

        assert_eq!(end_before.x, bounds.right());
        assert!((f32::from(end_before.y) - f32::from(start_after.y)).abs() < 1e-4);
        assert!(mid_after.y < start_after.y && mid_after.y > end_after.y);
        assert!((f32::from(end_after.y) - 20.0).abs() < 1e-4);
    }
}
