//! Strongly-typed static schema for Kubai Line icons and motion presets.

/// The four visual variants supported by Kubai Line icons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum KubaiLineVariant {
    #[default]
    Outline,
    LineDuo,
    Fill,
    SolidTint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerKind {
    Line,
    Shell,
    Solid,
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipKind {
    In,
    Out,
    Side,
    Strip,
}

#[derive(Clone, Copy, Debug)]
pub struct LineClip {
    pub key: &'static str,
    pub kind: ClipKind,
    pub area: Option<&'static str>,
}

#[derive(Clone, Copy, Debug)]
pub struct LineCut {
    pub path_data: &'static str,
    pub width: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct LineLayer {
    pub path_data: &'static str,
    pub kind: LayerKind,
    pub key: &'static str,
    pub part: Option<&'static str>,
    pub lit: bool,
    pub tint: bool,
    pub ghost: bool,
    pub gap: bool,
    pub occ: bool,
    pub host: Option<&'static str>,
    pub transform: Option<&'static str>,
    pub stroke_scale: Option<f64>,
    pub butt_cap: bool,
    pub cut_path: Option<&'static str>,
    pub cut_stroke: Option<LineCut>,
    pub clips: &'static [LineClip],
}

impl LineLayer {
    pub const LINE: Self = Self {
        path_data: "",
        kind: LayerKind::Line,
        key: "",
        part: None,
        lit: false,
        tint: false,
        ghost: false,
        gap: false,
        occ: false,
        host: None,
        transform: None,
        stroke_scale: None,
        butt_cap: false,
        cut_path: None,
        cut_stroke: None,
        clips: &[],
    };

    pub const SHELL: Self = Self {
        kind: LayerKind::Shell,
        ..Self::LINE
    };

    #[allow(dead_code)]
    pub const SOLID: Self = Self {
        kind: LayerKind::Solid,
        ..Self::LINE
    };
}

#[derive(Clone, Copy, Debug)]
pub struct LineArea {
    pub key: &'static str,
    pub path_data: &'static str,
    pub transform: Option<&'static str>,
}

#[derive(Clone, Copy, Debug)]
pub struct LineSnapshot {
    pub stroke: f64,
    pub outline: &'static [LineLayer],
    pub fill: &'static [LineLayer],
    pub extra_areas: &'static [LineArea],
    pub accent_areas: &'static [LineArea],
}

#[derive(Clone, Copy, Debug)]
pub enum FxTarget {
    All,
    Groups(&'static [&'static [&'static str]]),
}

#[derive(Clone, Copy, Debug)]
pub struct FromSpec {
    pub delay_ms: f64,
    pub by_group: bool,
    pub stagger_ms: f64,
    pub freq_hz: f64,
    pub damping: f64,
    pub translate_x: Option<f64>,
    pub translate_y: Option<f64>,
    pub rotate_deg: Option<f64>,
    pub scale: Option<f64>,
    pub scale_x: Option<f64>,
    pub scale_y: Option<f64>,
    pub geom_scale_x: Option<f64>,
    pub geom_scale_y: Option<f64>,
    pub opacity: Option<f64>,
}

#[derive(Clone, Copy, Debug)]
pub struct KeysSpec {
    pub duration_ms: Option<f64>,
    pub by_group: bool,
    pub stagger_ms: f64,
    pub ghost: bool,
    pub translate_x: &'static [f64],
    pub translate_y: &'static [f64],
    pub rotate_deg: &'static [f64],
    pub scale: &'static [f64],
    pub scale_x: &'static [f64],
    pub scale_y: &'static [f64],
    pub geom_scale_x: &'static [f64],
    pub geom_scale_y: &'static [f64],
    pub opacity: &'static [f64],
}

impl KeysSpec {
    pub const DEFAULT: Self = Self {
        duration_ms: None,
        by_group: false,
        stagger_ms: 70.0,
        ghost: false,
        translate_x: &[],
        translate_y: &[],
        rotate_deg: &[],
        scale: &[],
        scale_x: &[],
        scale_y: &[],
        geom_scale_x: &[],
        geom_scale_y: &[],
        opacity: &[],
    };
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub enum FxKind {
    Bounce {
        amp: f64,
        dir_down: bool,
        by_group: bool,
        stagger_ms: f64,
    },
    Beat {
        amp: f64,
    },
    Wiggle {
        deg: f64,
        hz: f64,
        delay_ms: f64,
    },
    Shake {
        amp_x: f64,
        duration_ms: f64,
    },
    Rotate {
        deg: f64,
        dip: f64,
    },
    Flip {
        turns: f64,
    },
    Orbit {
        turns: f64,
        radius: f64,
    },
    Draw {
        stagger_ms: f64,
    },
    Variable {
        iterative: bool,
        step_ms: f64,
    },
    From(FromSpec),
    Keys(KeysSpec),
    Turn {
        longitudes: &'static [f64],
        step_deg: f64,
        duration_ms: f64,
        edge_deg: [f64; 2],
        fill_edge_deg: Option<[f64; 2]>,
    },
    Leaf {
        duration_ms: f64,
        stagger_ms: f64,
        axis_y: bool,
    },
    Scan {
        duration_ms: f64,
        hold_ms: f64,
        axis_y: bool,
        start_pos: f64,
        end_pos: f64,
    },
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub struct FxSpec {
    pub target: FxTarget,
    pub origin: Option<[f64; 2]>,
    pub origin_from_badge: bool,
    pub kind: FxKind,
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub struct LineIconDef {
    pub name: &'static str,
    pub effects: &'static [FxSpec],
    pub snapshots: &'static [LineSnapshot],
}

pub const DEFAULT_STROKE_WIDTH: f64 = 2.0;

pub fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

pub fn normalize_stroke_width(stroke: f64) -> f64 {
    if stroke.is_finite() && stroke > 0.0 {
        round3(stroke)
    } else {
        DEFAULT_STROKE_WIDTH
    }
}

impl LineIconDef {
    /// Returns the snapshot whose authored stroke is nearest to `stroke` (first wins ties).
    pub fn snapshot_for(&self, stroke: f64) -> &'static LineSnapshot {
        let target = normalize_stroke_width(stroke);
        let mut best = &self.snapshots[0];
        for candidate in &self.snapshots[1..] {
            if (candidate.stroke - target).abs() < (best.stroke - target).abs() {
                best = candidate;
            }
        }
        best
    }
}
