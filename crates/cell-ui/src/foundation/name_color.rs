// [INPUT]: 依赖 gpui-kit（App、Background、Hsla、Rgba、linear_color_stop、linear_gradient），foundation::palette（FOREGROUND、NEON）与 foundation::theme（ink、ink_alpha）。
// [OUTPUT]: 提供 NameColorTier（Free / Plus / Pro / Super / Ultra 五档会员分级）、NameColorPaint（Default / Solid / 3-stop Gradient）、NameColorSpec（零名称字段，仅 id + tier + paint）、NAME_COLORS（18 组策划色预设）、name_color_by_id、name_color_default、name_colors_in_tier、rgb_hsla、sample_gradient_3、swatch_fill与 aura_background。
// [POS]: foundation 层的五档会员名字颜色唯一真相源（与 Web 1:1 同构）：Free 平庸克制、Plus 日常清爽、Pro 鲜明个性、Super 现眼包高能、Ultra 最高级会员专属三色渐变；零颜色名称字段、零硬编码 hex 字符串，供资料编辑与名片大卡共同消费。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 五档会员名字颜色真相表与 GPUI 纯渲染助手。

use gpui_kit::{
    App, Background, Hsla, Rgba, linear_color_stop, linear_gradient,
};

use crate::foundation::palette as c;
use crate::foundation::theme::{ink, ink_alpha};

/// 名字颜色所属会员等级（Free → Ultra 严格递增）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NameColorTier {
    #[default]
    Free,
    Plus,
    Pro,
    Super,
    Ultra,
}

impl NameColorTier {
    /// 五档会员全集，按从低到高排序
    pub const ALL: &'static [Self] = &[
        Self::Free,
        Self::Plus,
        Self::Pro,
        Self::Super,
        Self::Ultra,
    ];

    /// 等级序号（0..=4）
    pub const fn rank(self) -> u8 {
        match self {
            Self::Free => 0,
            Self::Plus => 1,
            Self::Pro => 2,
            Self::Super => 3,
            Self::Ultra => 4,
        }
    }

    /// 会员等级标签（唯一允许出现在色板分组的文字）
    pub const fn label(self) -> &'static str {
        match self {
            Self::Free => "Free",
            Self::Plus => "Plus",
            Self::Pro => "Pro",
            Self::Super => "Super",
            Self::Ultra => "Ultra",
        }
    }

    /// 从会话 / 后端资料的 tier 字段解析会员等级（兼容 free / plus / pro / super / ultra / max）
    pub fn from_session_tier(raw: Option<&str>) -> Self {
        let Some(s) = raw else {
            return Self::Free;
        };
        match s.trim().to_ascii_lowercase().as_str() {
            "ultra" | "max" => Self::Ultra,
            "super" => Self::Super,
            "pro" => Self::Pro,
            "plus" => Self::Plus,
            _ => Self::Free,
        }
    }

    /// 当前等级是否已解锁目标等级的颜色
    pub const fn unlocks(self, required: Self) -> bool {
        self.rank() >= required.rank()
    }
}

/// 名字颜色的涂装形态：默认前景色、单色 RGB、或 Ultra 专属三色渐变
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NameColorPaint {
    Default,
    Solid([u8; 3]),
    Gradient([[u8; 3]; 3]),
}

/// 一项名字颜色规格：只含持久化 id、会员等级与涂装，不携带前端颜色名称
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NameColorSpec {
    pub id: &'static str,
    pub tier: NameColorTier,
    pub paint: NameColorPaint,
}

impl NameColorSpec {
    pub const fn is_default(&self) -> bool {
        matches!(self.paint, NameColorPaint::Default)
    }

    pub const fn is_gradient(&self) -> bool {
        matches!(self.paint, NameColorPaint::Gradient(_))
    }
}

/// 18 组策划名字颜色预设（从 Free 平庸克制递进至 Super 现眼包高能与 Ultra 三色渐变）
pub const NAME_COLORS: &[NameColorSpec] = &[
    // Free (平庸克制)
    NameColorSpec {
        id: "default",
        tier: NameColorTier::Free,
        paint: NameColorPaint::Default,
    },
    NameColorSpec {
        id: "slate",
        tier: NameColorTier::Free,
        paint: NameColorPaint::Solid([0x64, 0x74, 0x8B]),
    },
    NameColorSpec {
        id: "stone",
        tier: NameColorTier::Free,
        paint: NameColorPaint::Solid([0x78, 0x71, 0x6C]),
    },
    // Plus (日常清爽)
    NameColorSpec {
        id: "sage",
        tier: NameColorTier::Plus,
        paint: NameColorPaint::Solid([0x4D, 0x7C, 0x6F]),
    },
    NameColorSpec {
        id: "steel",
        tier: NameColorTier::Plus,
        paint: NameColorPaint::Solid([0x4A, 0x6F, 0xA5]),
    },
    NameColorSpec {
        id: "ochre",
        tier: NameColorTier::Plus,
        paint: NameColorPaint::Solid([0x9A, 0x6B, 0x32]),
    },
    // Pro (鲜明个性)
    NameColorSpec {
        id: "cobalt",
        tier: NameColorTier::Pro,
        paint: NameColorPaint::Solid([0x25, 0x63, 0xEB]),
    },
    NameColorSpec {
        id: "emerald",
        tier: NameColorTier::Pro,
        paint: NameColorPaint::Solid([0x10, 0xB9, 0x81]),
    },
    NameColorSpec {
        id: "amber",
        tier: NameColorTier::Pro,
        paint: NameColorPaint::Solid([0xD9, 0x77, 0x06]),
    },
    NameColorSpec {
        id: "violet",
        tier: NameColorTier::Pro,
        paint: NameColorPaint::Solid([0x7C, 0x3A, 0xED]),
    },
    // Super (现眼包高能)
    NameColorSpec {
        id: "neon",
        tier: NameColorTier::Super,
        paint: NameColorPaint::Solid([0xFF, 0x2D, 0x87]),
    },
    NameColorSpec {
        id: "crimson",
        tier: NameColorTier::Super,
        paint: NameColorPaint::Solid([0xEF, 0x44, 0x44]),
    },
    NameColorSpec {
        id: "cyber",
        tier: NameColorTier::Super,
        paint: NameColorPaint::Solid([0x06, 0xB6, 0xD4]),
    },
    NameColorSpec {
        id: "gold",
        tier: NameColorTier::Super,
        paint: NameColorPaint::Solid([0xEA, 0xB3, 0x08]),
    },
    // Ultra (最高级会员专属三色渐变)
    NameColorSpec {
        id: "grad_aurora",
        tier: NameColorTier::Ultra,
        paint: NameColorPaint::Gradient([
            [0xFF, 0x2D, 0x87],
            [0x7C, 0x3A, 0xED],
            [0x06, 0xB6, 0xD4],
        ]),
    },
    NameColorSpec {
        id: "grad_sunset",
        tier: NameColorTier::Ultra,
        paint: NameColorPaint::Gradient([
            [0xFF, 0x3B, 0x5C],
            [0xF9, 0x73, 0x16],
            [0xFA, 0xCC, 0x15],
        ]),
    },
    NameColorSpec {
        id: "grad_ocean",
        tier: NameColorTier::Ultra,
        paint: NameColorPaint::Gradient([
            [0x25, 0x63, 0xEB],
            [0x06, 0xB6, 0xD4],
            [0x10, 0xB9, 0x81],
        ]),
    },
    NameColorSpec {
        id: "grad_prism",
        tier: NameColorTier::Ultra,
        paint: NameColorPaint::Gradient([
            [0xEC, 0x48, 0x99],
            [0x8B, 0x5C, 0xF6],
            [0x3B, 0x82, 0xF6],
        ]),
    },
];

/// 按持久化 id 查找名字颜色规格
pub fn name_color_by_id(id: &str) -> Option<&'static NameColorSpec> {
    NAME_COLORS.iter().find(|spec| spec.id == id)
}

/// 默认名字颜色规格（Free 档 default）
pub fn name_color_default() -> &'static NameColorSpec {
    &NAME_COLORS[0]
}

/// 迭代某个会员等级下的全部名字颜色规格
pub fn name_colors_in_tier(tier: NameColorTier) -> impl Iterator<Item = &'static NameColorSpec> {
    NAME_COLORS.iter().filter(move |spec| spec.tier == tier)
}

/// 将 RGB 字节数组与不透明度转换为 GPUI Hsla
pub fn rgb_hsla([r, g, b]: [u8; 3], alpha: f32) -> Hsla {
    Hsla::from(Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: alpha.clamp(0.0, 1.0),
    })
}

fn lerp_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let k = t.clamp(0.0, 1.0);
    [
        (f32::from(a[0]) + (f32::from(b[0]) - f32::from(a[0])) * k)
            .round()
            .clamp(0.0, 255.0) as u8,
        (f32::from(a[1]) + (f32::from(b[1]) - f32::from(a[1])) * k)
            .round()
            .clamp(0.0, 255.0) as u8,
        (f32::from(a[2]) + (f32::from(b[2]) - f32::from(a[2])) * k)
            .round()
            .clamp(0.0, 255.0) as u8,
    ]
}

/// 在三色渐变 stops（c0 → c1 → c2）上按归一化位置 t ∈ [0, 1] 线性采样 RGB
pub fn sample_gradient_3(stops: [[u8; 3]; 3], t: f32) -> [u8; 3] {
    let u = t.clamp(0.0, 1.0);
    if u <= 0.5 {
        lerp_rgb(stops[0], stops[1], u * 2.0)
    } else {
        lerp_rgb(stops[1], stops[2], (u - 0.5) * 2.0)
    }
}

/// 圆形色板 / 尾标圆点填充（Default 走前景色，Solid 走纯色，Gradient 走 135° 双端线性渐变）
pub fn swatch_fill(spec: &NameColorSpec, cx: &App) -> Background {
    match spec.paint {
        NameColorPaint::Default => ink(c::FOREGROUND, cx).into(),
        NameColorPaint::Solid(rgb) => rgb_hsla(rgb, 1.0).into(),
        NameColorPaint::Gradient([c0, _, c2]) => linear_gradient(
            135.,
            linear_color_stop(rgb_hsla(c0, 1.0), 0.),
            linear_color_stop(rgb_hsla(c2, 1.0), 1.),
        ),
    }
}

/// 个人主页与预览卡顶部氛围带渐变底（Default 走克制品牌柔光，Solid/Gradient 按所选色柔染）
pub fn aura_background(spec: Option<&NameColorSpec>, angle: f32, cx: &App) -> Background {
    match spec.map(|s| s.paint) {
        Some(NameColorPaint::Solid(rgb)) => linear_gradient(
            angle,
            linear_color_stop(rgb_hsla(rgb, 0.22), 0.),
            linear_color_stop(rgb_hsla(rgb, 0.05), 1.),
        ),
        Some(NameColorPaint::Gradient([c0, _, c2])) => linear_gradient(
            angle,
            linear_color_stop(rgb_hsla(c0, 0.24), 0.),
            linear_color_stop(rgb_hsla(c2, 0.14), 1.),
        ),
        None | Some(NameColorPaint::Default) => linear_gradient(
            angle,
            linear_color_stop(ink_alpha(c::FOREGROUND, 0.05, cx), 0.),
            linear_color_stop(ink_alpha(c::NEON, 0.12, cx), 1.),
        ),
    }
}
