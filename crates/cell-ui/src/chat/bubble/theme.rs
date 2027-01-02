// [INPUT]: 依赖 gpui-kit（App、Global、Hsla），foundation::theme::is_dark，geometry::bubble::BubbleSide，同级 skin 与 color_math。
// [OUTPUT]: 提供 BubbleThemePreset、BubbleTheme、BubbleColors、set_bubble_theme、bubble_theme、bubble_colors 与 bubble_colors_in。
// [POS]: chat/bubble 的配色真相引擎（对齐 web chat/bubble-theme.ts）：支持 Cell Default 中性灰、蓝/绿/黄领衔 8 预设与自定义 Accent/Messages RGB，按 WCAG 2.1 自动推导亮暗双模五色皮。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::{App, Global, Hsla};

use super::color_math::{
    BLACK, INCOMING_DARK_BG, INCOMING_LIGHT_BG, INK_DARK, INK_LIGHT, WHITE, contrast_ratio,
    ensure_contrast, format_hex_str, hsl_to_srgb, lerp_srgb, parse_hex_str, parse_preset_hex,
    srgb_to_hsla, srgb_to_hsl, tone_hsla,
};
use super::skin;
use crate::foundation::theme::is_dark;
use crate::geometry::bubble::BubbleSide;

/// 推荐气泡配色预设（首选蓝、绿、黄，辅以星海蓝、星云紫、绯粉、碧青、珊瑚）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BubbleThemePreset {
    Blue,
    Green,
    Yellow,
    Indigo,
    Violet,
    Rose,
    Teal,
    Coral,
}

impl BubbleThemePreset {
    /// 全量 8 套预设，蓝、绿、黄领衔（与 Web BUBBLE_THEME_PRESETS 同序同值）
    pub const ALL: &'static [BubbleThemePreset] = &[
        Self::Blue,
        Self::Green,
        Self::Yellow,
        Self::Indigo,
        Self::Violet,
        Self::Rose,
        Self::Teal,
        Self::Coral,
    ];

    /// 持久化标识（与 Web BubbleThemePresetId 同名）
    pub const fn id(self) -> &'static str {
        match self {
            Self::Blue => "blue",
            Self::Green => "green",
            Self::Yellow => "yellow",
            Self::Indigo => "indigo",
            Self::Violet => "violet",
            Self::Rose => "rose",
            Self::Teal => "teal",
            Self::Coral => "coral",
        }
    }

    /// 从持久化标识恢复预设
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "blue" => Some(Self::Blue),
            "green" => Some(Self::Green),
            "yellow" => Some(Self::Yellow),
            "indigo" => Some(Self::Indigo),
            "violet" => Some(Self::Violet),
            "rose" => Some(Self::Rose),
            "teal" => Some(Self::Teal),
            "coral" => Some(Self::Coral),
            _ => None,
        }
    }

    pub const fn accent_hex(self) -> &'static str {
        match self {
            Self::Blue => "#2575F0",
            Self::Green => "#2E9B4E",
            Self::Yellow => "#C88910",
            Self::Indigo => "#2B61E5",
            Self::Violet => "#7B4DF2",
            Self::Rose => "#DE4276",
            Self::Teal => "#17948B",
            Self::Coral => "#DF5F37",
        }
    }

    pub const fn messages_hex(self) -> &'static str {
        match self {
            Self::Blue => "#D8ECFF",
            Self::Green => "#DBF4DC",
            Self::Yellow => "#FCF0C6",
            Self::Indigo => "#2456D6",
            Self::Violet => "#EAE1FF",
            Self::Rose => "#FDE0EB",
            Self::Teal => "#D6F3EE",
            Self::Coral => "#FFE4D9",
        }
    }

    /// 强调色 RGB（引用竖条、作者名、转发、链接），编译期从 accent_hex 唯一真值解算
    pub const fn accent_rgb(self) -> [u8; 3] {
        parse_preset_hex(self.accent_hex())
    }

    /// 我方气泡主色 RGB，编译期从 messages_hex 唯一真值解算
    pub const fn messages_rgb(self) -> [u8; 3] {
        parse_preset_hex(self.messages_hex())
    }
}

/// 气泡配色方案：缺省 Cell Default 为中性素灰，可选 8 套推荐预设或自定义 Accent + Messages RGB
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BubbleTheme {
    #[default]
    Default,
    Preset(BubbleThemePreset),
    Custom {
        accent: [u8; 3],
        messages: [u8; 3],
    },
}

impl BubbleTheme {
    pub const fn preset(preset: BubbleThemePreset) -> Self {
        Self::Preset(preset)
    }

    pub const fn custom(accent: [u8; 3], messages: [u8; 3]) -> Self {
        Self::Custom { accent, messages }
    }

    /// 由十六进制色串构造自定义气泡配色（支持 #RGB / #RRGGBB）
    pub fn custom_hex(accent: &str, messages: &str) -> Option<Self> {
        Some(Self::Custom {
            accent: Self::parse_hex(accent)?,
            messages: Self::parse_hex(messages)?,
        })
    }

    pub const fn is_default(self) -> bool {
        matches!(self, Self::Default)
    }

    /// 强调色 RGB（Default 时返回 Blue 强调色作为色盘初始种子）
    pub const fn accent_rgb(self) -> [u8; 3] {
        match self {
            Self::Default => BubbleThemePreset::Blue.accent_rgb(),
            Self::Preset(p) => p.accent_rgb(),
            Self::Custom { accent, .. } => accent,
        }
    }

    /// 我方气泡色 RGB（Default 时返回 Blue 气泡色作为色盘初始种子）
    pub const fn messages_rgb(self) -> [u8; 3] {
        match self {
            Self::Default => BubbleThemePreset::Blue.messages_rgb(),
            Self::Preset(p) => p.messages_rgb(),
            Self::Custom { messages, .. } => messages,
        }
    }

    /// 解析 #RGB / #RRGGBB 为 [r, g, b]
    pub fn parse_hex(raw: &str) -> Option<[u8; 3]> {
        parse_hex_str(raw)
    }

    /// 格式化 [r, g, b] 为大写 #RRGGBB
    pub fn format_hex(rgb: [u8; 3]) -> String {
        format_hex_str(rgb)
    }
}

/// 进程级激活的气泡配色（宿主经 set_bubble_theme 装入）
struct ActiveBubbleTheme(BubbleTheme);

impl Global for ActiveBubbleTheme {}

/// 安装当前气泡配色（随后宿主可调 cx.refresh_windows() 刷新全部窗口）
pub fn set_bubble_theme(theme: BubbleTheme, cx: &mut App) {
    cx.set_global(ActiveBubbleTheme(theme));
}

/// 读取当前全局气泡配色；未安装时缺省为 BubbleTheme::Default
pub fn bubble_theme(cx: &App) -> BubbleTheme {
    cx.try_global::<ActiveBubbleTheme>()
        .map_or(BubbleTheme::Default, |t| t.0)
}

/// 一侧气泡经当前主题与明暗推导后的完整配色
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BubbleColors {
    pub top: Hsla,
    pub bottom: Hsla,
    pub lit: Hsla,
    pub edge: Hsla,
    pub ink: Hsla,
    pub accent: Hsla,
    pub stamp: Hsla,
}

fn default_side_colors(side: BubbleSide, dark: bool) -> BubbleColors {
    let sk = skin(side);
    let text = tone_hsla(sk.ink, dark);
    BubbleColors {
        top: tone_hsla(sk.top, dark),
        bottom: tone_hsla(sk.bottom, dark),
        lit: tone_hsla(sk.lit, dark),
        edge: tone_hsla(sk.edge, dark),
        ink: text,
        accent: text,
        stamp: text,
    }
}

fn compute_light_outgoing(accent_srgb: [u8; 3], messages_srgb: [u8; 3]) -> BubbleColors {
    let (mh, ms, _) = srgb_to_hsl(messages_srgb);
    let incoming_accent = ensure_contrast(accent_srgb, INCOMING_LIGHT_BG, 3.8, false);
    let prefer_dark_ink =
        contrast_ratio(INK_DARK, messages_srgb) >= contrast_ratio(INK_LIGHT, messages_srgb);
    let raw_top = lerp_srgb(messages_srgb, WHITE, if prefer_dark_ink { 0.14 } else { 0.05 });
    let raw_bottom = lerp_srgb(
        messages_srgb,
        BLACK,
        if prefer_dark_ink { 0.05 } else { 0.09 },
    );
    let (ink_ref, lift) = if prefer_dark_ink {
        (INK_DARK, true)
    } else {
        (INK_LIGHT, false)
    };
    let top = ensure_contrast(raw_top, ink_ref, 4.6, lift);
    let bottom = ensure_contrast(raw_bottom, ink_ref, 4.6, lift);
    let lit = lerp_srgb(top, WHITE, if prefer_dark_ink { 0.52 } else { 0.24 });
    let edge = lerp_srgb(bottom, BLACK, if prefer_dark_ink { 0.14 } else { 0.22 });
    let tinted_dark_ink = hsl_to_srgb(mh, ms.min(0.34), 0.14);
    let text_srgb = if prefer_dark_ink {
        if contrast_ratio(tinted_dark_ink, top).min(contrast_ratio(tinted_dark_ink, bottom)) >= 7.0
        {
            tinted_dark_ink
        } else {
            INK_DARK
        }
    } else {
        INK_LIGHT
    };
    let outgoing_accent = if text_srgb != INK_LIGHT {
        ensure_contrast(incoming_accent, bottom, 4.6, false)
    } else {
        INK_LIGHT
    };
    BubbleColors {
        top: srgb_to_hsla(top),
        bottom: srgb_to_hsla(bottom),
        lit: srgb_to_hsla(lit),
        edge: srgb_to_hsla(edge),
        ink: srgb_to_hsla(text_srgb),
        accent: srgb_to_hsla(outgoing_accent),
        stamp: srgb_to_hsla(outgoing_accent),
    }
}

fn compute_dark_outgoing(accent_srgb: [u8; 3], messages_srgb: [u8; 3]) -> BubbleColors {
    let (mh, ms, ml) = srgb_to_hsl(messages_srgb);
    let dark_accent = ensure_contrast(accent_srgb, INCOMING_DARK_BG, 4.0, true);
    let raw_base_l = if ml > 0.56 {
        0.29
    } else {
        ml.clamp(0.22, 0.44)
    };
    let base_s = if ms < 0.08 {
        ms
    } else {
        (ms * 0.78).clamp(0.24, 0.64)
    };
    let dark_base = ensure_contrast(hsl_to_srgb(mh, base_s, raw_base_l), INK_LIGHT, 6.4, false);
    let (dh, ds, dl) = srgb_to_hsl(dark_base);
    let top = hsl_to_srgb(dh, ds, (dl + 0.035).clamp(0.14, 0.48));
    let bottom = hsl_to_srgb(dh, ds, (dl - 0.035).clamp(0.10, 0.42));
    let lit = hsl_to_srgb(dh, (ds * 0.9).clamp(0.0, 0.7), (dl + 0.11).clamp(0.24, 0.58));
    let edge = hsl_to_srgb(dh, (ds * 0.8).clamp(0.0, 0.6), (dl - 0.12).clamp(0.06, 0.22));
    let dark_outgoing_accent = ensure_contrast(dark_accent, top, 4.5, true);

    BubbleColors {
        top: srgb_to_hsla(top),
        bottom: srgb_to_hsla(bottom),
        lit: srgb_to_hsla(lit),
        edge: srgb_to_hsla(edge),
        ink: srgb_to_hsla(INK_LIGHT),
        accent: srgb_to_hsla(dark_outgoing_accent),
        stamp: srgb_to_hsla(INK_LIGHT),
    }
}

/// 按明暗模式与 BubbleTheme 推导一侧气泡的完整五色皮、强调色与时戳色（与 Web computeBubbleThemeVars 逐式同构）
pub fn bubble_colors(side: BubbleSide, theme: &BubbleTheme, dark: bool) -> BubbleColors {
    if theme.is_default() {
        return default_side_colors(side, dark);
    }

    let accent_srgb = theme.accent_rgb();
    let messages_srgb = theme.messages_rgb();

    if !dark {
        if side == BubbleSide::Incoming {
            let mut base = default_side_colors(BubbleSide::Incoming, false);
            base.accent = srgb_to_hsla(ensure_contrast(accent_srgb, INCOMING_LIGHT_BG, 3.8, false));
            return base;
        }
        return compute_light_outgoing(accent_srgb, messages_srgb);
    }

    if side == BubbleSide::Incoming {
        let mut base = default_side_colors(BubbleSide::Incoming, true);
        base.accent = srgb_to_hsla(ensure_contrast(accent_srgb, INCOMING_DARK_BG, 4.0, true));
        return base;
    }
    compute_dark_outgoing(accent_srgb, messages_srgb)
}

/// 按当前 App 明暗态推导气泡配色
pub fn bubble_colors_in(side: BubbleSide, theme: &BubbleTheme, cx: &App) -> BubbleColors {
    bubble_colors(side, theme, is_dark(cx))
}
