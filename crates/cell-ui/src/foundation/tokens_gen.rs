// 由 cell-ui/scripts/gen-tokens.ts 从 tokens/ 生成，不手改；改令牌改令牌源再跑 bun run gen
// [INPUT]: 依赖 tokens/ 的 fontSize、textStyle、fontWeight、lineHeight、radius、iconSize、depth、rail、shellLayout、mediaViewer、home、bubble、chat*（big.yaml 的大端密度按叶覆写）、subpage、edgeBlur、motion、panel、role（大端一份）、avatarSize、glass 的静态角标、dust、capture 与 caption 段、mobile 段的头像与登录数与 discover 段（按端取，只出到桌面的叶子），依赖 foundation 的 Tone。生成者是 scripts/gen-tokens.ts。
// [OUTPUT]: 提供 font、weight、leading、style（文字样式）、radius、avatar_size、icon、depth、rail、shell_layout、media_viewer、space、width、caption、capture、home、chat、avatar、auth、discover、skeleton、ripple、motion、panel、role（大端角色，一组一个子 mod，row 嵌一层）、corner、edge、bubble、glass、dust 各组数。glass 只有静态角标一组。长度单位是 px，motion 是三档秒数与弹簧、转圈 SPIN、曲线表 motion::ease、crate 内的命名范式 motion::paradigm（Spec）、具名转场 motion::transition（落档 Transition::tier、挂范式 Transition::paradigm 与例外 Transition::exempt）、位移 motion::offset、呼吸 motion::pulse、光标动画 motion::caret 与桌面迎新开屏 motion::opening、motion::pass。bubble 含 tail。
// [POS]: foundation 层的令牌表，挂成 foundation::tokens。它与 web 的 tokens.css、chat/tokens.ts、avatar-tokens.ts 同源同值。产物不手改。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

/// web 的字号阶（令牌源 fontSize）：桌面的字号跟 web，不跟手机；整数 px（字阶整数律）；DISPLAY 26 是页首标题
pub mod font {
    pub const XS: f32 = 11.0;
    pub const SM: f32 = 12.0;
    pub const CHAT: f32 = 13.0;
    pub const TRAIL: f32 = 13.0;
    pub const BASE: f32 = 14.0;
    pub const LG: f32 = 16.0;
    pub const XL: f32 = 18.0;
    pub const _2XL: f32 = 22.0;
    pub const DISPLAY: f32 = 24.0;
    pub const _3XL: f32 = 28.0;
    pub const _4XL: f32 = 36.0;
    pub const _5XL: f32 = 48.0;
}

/// 五端统一的字重两档（令牌源 fontWeight）：REGULAR 400 正文缺省，MEDIUM 500 标题与一切强调；与 web 的 font-regular · font-medium 同值
pub mod weight {
    pub const REGULAR: f32 = 400.0;
    pub const MEDIUM: f32 = 500.0;
}

/// 行高五档（令牌源 lineHeight）：无单位比例，乘字号即行高；与 web 的 leading-<档> 同值
pub mod leading {
    pub const NONE: f32 = 1.0;
    pub const TIGHT: f32 = 1.25;
    pub const SNUG: f32 = 1.4;
    pub const NORMAL: f32 = 1.55;
    pub const RELAXED: f32 = 1.6;
}

/// 文字样式（令牌源 textStyle）：一个名字定下字号、行高（px）、字重与小字字形，元素经 `TwExt::type_style` 一次穿齐；与 web 的 type-<样式> 类同名同值。
/// GPUI 没有字距，所以拉丁字距不出到这里。
pub mod style {
    /// 拉丁字的小字字形：随包 Cell Sans 的 OpenType 特性
    pub const SMALL_FEATURE: &str = "ss20";

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct TypeStyle {
        pub size: f32,
        pub line: f32,
        pub weight: f32,
        /// 拉丁字取小字字形
        pub small: bool,
        /// 等宽数字
        pub digits: bool,
    }

    impl TypeStyle {
        /// 同一样式，数字等宽：时刻、计数与金额
        pub const fn tabular(self) -> Self {
            Self {
                digits: true,
                ..self
            }
        }
    }

    /// 11 / 16，regular
    pub const CAPTION: TypeStyle = TypeStyle {
        size: 11.0,
        line: 16.0,
        weight: super::weight::REGULAR,
        small: true,
        digits: false,
    };

    /// 11 / 16，medium
    pub const CAPTION_MEDIUM: TypeStyle = TypeStyle {
        size: 11.0,
        line: 16.0,
        weight: super::weight::MEDIUM,
        small: true,
        digits: false,
    };

    /// 12 / 16，regular
    pub const LABEL: TypeStyle = TypeStyle {
        size: 12.0,
        line: 16.0,
        weight: super::weight::REGULAR,
        small: true,
        digits: false,
    };

    /// 12 / 16，medium
    pub const LABEL_MEDIUM: TypeStyle = TypeStyle {
        size: 12.0,
        line: 16.0,
        weight: super::weight::MEDIUM,
        small: true,
        digits: false,
    };

    /// 12 / 18，regular
    pub const NOTE: TypeStyle = TypeStyle {
        size: 12.0,
        line: 18.0,
        weight: super::weight::REGULAR,
        small: true,
        digits: false,
    };

    /// 13 / 20，regular
    pub const CHAT: TypeStyle = TypeStyle {
        size: 13.0,
        line: 20.0,
        weight: super::weight::REGULAR,
        small: true,
        digits: false,
    };

    /// 13 / 20，medium
    pub const CHAT_MEDIUM: TypeStyle = TypeStyle {
        size: 13.0,
        line: 20.0,
        weight: super::weight::MEDIUM,
        small: true,
        digits: false,
    };

    /// 14 / 20，regular
    pub const BASE: TypeStyle = TypeStyle {
        size: 14.0,
        line: 20.0,
        weight: super::weight::REGULAR,
        small: true,
        digits: false,
    };

    /// 14 / 20，medium
    pub const BASE_MEDIUM: TypeStyle = TypeStyle {
        size: 14.0,
        line: 20.0,
        weight: super::weight::MEDIUM,
        small: true,
        digits: false,
    };

    /// 14 / 22，regular
    pub const BODY: TypeStyle = TypeStyle {
        size: 14.0,
        line: 22.0,
        weight: super::weight::REGULAR,
        small: true,
        digits: false,
    };

    /// 16 / 26，regular
    pub const PROSE: TypeStyle = TypeStyle {
        size: 16.0,
        line: 26.0,
        weight: super::weight::REGULAR,
        small: false,
        digits: false,
    };

    /// 16 / 22，medium
    pub const TITLE: TypeStyle = TypeStyle {
        size: 16.0,
        line: 22.0,
        weight: super::weight::MEDIUM,
        small: false,
        digits: false,
    };

    /// 22 / 28，regular
    pub const HEAD: TypeStyle = TypeStyle {
        size: 22.0,
        line: 28.0,
        weight: super::weight::REGULAR,
        small: false,
        digits: false,
    };

    /// 28 / 36，regular
    pub const PAGE: TypeStyle = TypeStyle {
        size: 28.0,
        line: 36.0,
        weight: super::weight::REGULAR,
        small: false,
        digits: false,
    };

    /// 36 / 44，regular
    pub const HERO: TypeStyle = TypeStyle {
        size: 36.0,
        line: 44.0,
        weight: super::weight::REGULAR,
        small: false,
        digits: false,
    };
}

/// 大端圆角阶（令牌源 big.yaml 的 radius）：平滑角半径，与 web 的 rounded-<档> 同名同值；FULL 是胶囊，其后是指向档的别名
pub mod radius {
    pub const XS: f32 = 2.0;
    pub const SM: f32 = 4.0;
    pub const MD: f32 = 6.0;
    pub const LG: f32 = 10.0;
    pub const XL: f32 = 14.0;
    pub const _2XL: f32 = 16.0;
    pub const _3XL: f32 = 24.0;
    pub const _4XL: f32 = 32.0;
    pub const FULL: f32 = 9999.0;
    pub const CARD: f32 = 14.0;
    pub const SURFACE: f32 = 24.0;
    pub const PEER: f32 = 10.0;
    pub const CONTROL: f32 = 10.0;
}

/// 大端头像阶（令牌源 big.yaml 的 avatarSize）：与 web 的 AVATAR_SIZE 同名同值；档 INLINE…POSTER
pub mod avatar_size {
    pub const INLINE: f32 = 16.0;
    pub const MENU: f32 = 20.0;
    pub const COMPACT: f32 = 24.0;
    pub const CARD: f32 = 28.0;
    pub const SMALL: f32 = 32.0;
    pub const ACCOUNT: f32 = 36.0;
    pub const MEDIUM: f32 = 42.0;
    pub const PANEL: f32 = 48.0;
    pub const STAGE: f32 = 56.0;
    pub const LARGE: f32 = 72.0;
    pub const POSTER: f32 = 108.0;
}

/// 模态卡宽档（令牌源 componentSize.modal）：与 web 的 MODAL_WIDTH 同名同值；ModalShell 只收档
pub mod modal_width {
    pub const CONFIRM: f32 = 480.0;
    pub const XS: f32 = 380.0;
    pub const SM: f32 = 400.0;
    pub const MD: f32 = 420.0;
    pub const LG: f32 = 440.0;
    pub const XL: f32 = 460.0;
    pub const FORM: f32 = 480.0;
    pub const _2XL: f32 = 500.0;
    pub const _3XL: f32 = 520.0;
    pub const _4XL: f32 = 560.0;
    pub const _5XL: f32 = 640.0;
    pub const _6XL: f32 = 720.0;
}

/// 品牌标档（令牌源 componentSize.logo）：与 web 的 LOGO_SIZE 同名同值
pub mod logo_size {
    pub const INLINE: f32 = 16.0;
    pub const HEADER: f32 = 26.0;
    pub const FOOTER: f32 = 30.0;
    pub const FACE: f32 = 32.0;
    pub const BADGE: f32 = 40.0;
    pub const HERO: f32 = 48.0;
    pub const STAGE: f32 = 56.0;
    pub const POSTER: f32 = 72.0;
    pub const SPLASH: f32 = 88.0;
}

/// 大端图标阶（令牌源 big.yaml 的 iconSize）：与 web 的 --icon-* 与 ICON_SIZE 同名同值；档 XS…_2XL，其后是别名 INLINE · ROW · HERO
pub mod icon {
    pub const XS: f32 = 12.0;
    pub const SM: f32 = 14.0;
    pub const MD: f32 = 16.0;
    pub const LG: f32 = 18.0;
    pub const XL: f32 = 20.0;
    pub const _2XL: f32 = 24.0;
    pub const INLINE: f32 = 14.0;
    pub const ROW: f32 = 16.0;
    pub const HERO: f32 = 20.0;
}

/// 厚度配方（令牌源 depth）：发丝线之外的影与高光，一副亮暗两张层表；层是 CSS box-shadow 的写法（blur 是 2σ），色 ink 前景墨 · black 纯黑 · white 恒白 · card 卡底色，alpha 乘在色上；与 web 的 --shadow-<名>、小端的 CCDepth 同名同值。primitives::skin 按明暗取一侧画成 Shadow
pub mod depth {
    /// 层的色：Ink 前景墨（foreground）· Black 纯黑（media-stage）· White 恒白（inverse）· Card 卡底色（card）
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Tint { Ink, Black, White, Card }
    /// 一层影：x · y · 模糊（CSS 的 2σ）· 扩展 · 色 · 浓度 · 内影
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Layer { pub x: f32, pub y: f32, pub blur: f32, pub spread: f32, pub tint: Tint, pub alpha: f32, pub inset: bool }
    /// 一副配方：亮暗各一张层表
    #[derive(Clone, Copy, Debug)]
    pub struct Depth { pub light: &'static [Layer], pub dark: &'static [Layer] }
    pub const FOCUS: Depth = Depth { light: &[Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 3.0, tint: Tint::Ink, alpha: 0.06, inset: false }, Layer { x: 0.0, y: 0.0, blur: 16.0, spread: 0.0, tint: Tint::Ink, alpha: 0.08, inset: false }], dark: &[Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 3.0, tint: Tint::White, alpha: 0.08, inset: false }, Layer { x: 0.0, y: 0.0, blur: 16.0, spread: 0.0, tint: Tint::White, alpha: 0.06, inset: false }] };
    pub const SELECTED: Depth = Depth { light: &[], dark: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.04, inset: true }] };
    pub const SUNKEN: Depth = Depth { light: &[Layer { x: 0.0, y: 2.0, blur: 12.0, spread: 0.0, tint: Tint::Ink, alpha: 0.08, inset: true }, Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Ink, alpha: 0.06, inset: true }, Layer { x: 0.0, y: -1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.8, inset: true }], dark: &[Layer { x: 0.0, y: 2.0, blur: 12.0, spread: 0.0, tint: Tint::Black, alpha: 0.55, inset: true }, Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Black, alpha: 0.4, inset: true }, Layer { x: 0.0, y: -1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.04, inset: true }] };
    pub const RAISED: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 6.0, spread: 0.0, tint: Tint::Ink, alpha: 0.08, inset: false }, Layer { x: 0.0, y: 1.0, blur: 4.0, spread: 0.0, tint: Tint::Ink, alpha: 0.04, inset: false }, Layer { x: 0.0, y: -1.0, blur: 0.0, spread: 0.0, tint: Tint::Ink, alpha: 0.04, inset: true }], dark: &[Layer { x: 0.0, y: 1.0, blur: 4.0, spread: 0.0, tint: Tint::Black, alpha: 0.5, inset: false }, Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.07, inset: true }] };
    pub const PRIMARY: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 4.0, spread: 0.0, tint: Tint::Ink, alpha: 0.16, inset: false }, Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.14, inset: true }, Layer { x: 0.0, y: -1.0, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.25, inset: true }], dark: &[Layer { x: 0.0, y: 1.0, blur: 4.0, spread: 0.0, tint: Tint::Black, alpha: 0.5, inset: false }, Layer { x: 0.0, y: -1.0, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.14, inset: true }] };
    pub const FLOAT: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.7, inset: true }, Layer { x: 0.0, y: -1.0, blur: 0.0, spread: 0.0, tint: Tint::Ink, alpha: 0.05, inset: true }, Layer { x: 0.0, y: 1.0, blur: 4.0, spread: 0.0, tint: Tint::Ink, alpha: 0.05, inset: false }, Layer { x: 0.0, y: 4.0, blur: 24.0, spread: -2.0, tint: Tint::Ink, alpha: 0.06, inset: false }, Layer { x: 0.0, y: 16.0, blur: 64.0, spread: -8.0, tint: Tint::Ink, alpha: 0.1, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.07, inset: true }, Layer { x: 0.0, y: -1.0, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.35, inset: true }, Layer { x: 0.0, y: 1.0, blur: 4.0, spread: 0.0, tint: Tint::Black, alpha: 0.4, inset: false }, Layer { x: 0.0, y: 2.0, blur: 12.0, spread: 0.0, tint: Tint::Black, alpha: 0.25, inset: false }] };
    pub const MODAL: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.8, inset: true }, Layer { x: 0.0, y: -1.0, blur: 0.0, spread: 0.0, tint: Tint::Ink, alpha: 0.06, inset: true }, Layer { x: 0.0, y: 1.0, blur: 4.0, spread: 0.0, tint: Tint::Ink, alpha: 0.06, inset: false }, Layer { x: 0.0, y: 8.0, blur: 48.0, spread: -4.0, tint: Tint::Ink, alpha: 0.1, inset: false }, Layer { x: 0.0, y: 24.0, blur: 128.0, spread: -12.0, tint: Tint::Ink, alpha: 0.18, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.09, inset: true }, Layer { x: 0.0, y: -1.0, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.4, inset: true }, Layer { x: 0.0, y: 1.0, blur: 4.0, spread: 0.0, tint: Tint::Black, alpha: 0.5, inset: false }, Layer { x: 0.0, y: 12.0, blur: 64.0, spread: -6.0, tint: Tint::Black, alpha: 0.45, inset: false }, Layer { x: 0.0, y: 32.0, blur: 160.0, spread: -16.0, tint: Tint::Black, alpha: 0.35, inset: false }] };
    pub const POPOVER: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 4.0, spread: 0.0, tint: Tint::Ink, alpha: 0.06, inset: false }, Layer { x: 0.0, y: 12.0, blur: 64.0, spread: -6.0, tint: Tint::Ink, alpha: 0.14, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 4.0, spread: 0.0, tint: Tint::Black, alpha: 0.4, inset: false }, Layer { x: 0.0, y: 2.0, blur: 12.0, spread: 0.0, tint: Tint::Black, alpha: 0.25, inset: false }] };
    pub const CARD: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 4.0, spread: 0.0, tint: Tint::Ink, alpha: 0.05, inset: false }, Layer { x: 0.0, y: 2.0, blur: 16.0, spread: 0.0, tint: Tint::Ink, alpha: 0.04, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 4.0, spread: 0.0, tint: Tint::Black, alpha: 0.35, inset: false }, Layer { x: 0.0, y: 0.0, blur: 2.0, spread: 0.0, tint: Tint::Black, alpha: 0.25, inset: false }, Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.04, inset: true }] };
    pub const TOAST: Depth = Depth { light: &[Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 2.0, tint: Tint::Card, alpha: 1.0, inset: false }, Layer { x: 0.0, y: 8.0, blur: 48.0, spread: 0.0, tint: Tint::Black, alpha: 0.08, inset: false }], dark: &[Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 2.0, tint: Tint::Card, alpha: 1.0, inset: false }, Layer { x: 0.0, y: 8.0, blur: 48.0, spread: 0.0, tint: Tint::Black, alpha: 0.4, inset: false }] };
    pub const CELL_PRIMARY: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.24, inset: true }, Layer { x: 0.0, y: -1.5, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.28, inset: true }, Layer { x: 0.0, y: 1.0, blur: 4.0, spread: 0.0, tint: Tint::Black, alpha: 0.16, inset: false }, Layer { x: 0.0, y: 2.0, blur: 8.0, spread: -1.0, tint: Tint::Black, alpha: 0.104, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.92, inset: true }, Layer { x: 0.0, y: -1.5, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.12, inset: true }, Layer { x: 0.0, y: 1.0, blur: 4.0, spread: 0.0, tint: Tint::Black, alpha: 0.34, inset: false }, Layer { x: 0.0, y: 2.0, blur: 8.0, spread: -1.0, tint: Tint::Black, alpha: 0.221, inset: false }] };
    pub const CELL_SECONDARY: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.94, inset: true }, Layer { x: 0.0, y: -1.5, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.045, inset: true }, Layer { x: 0.0, y: 1.0, blur: 4.0, spread: 0.0, tint: Tint::Black, alpha: 0.04, inset: false }, Layer { x: 0.0, y: 2.0, blur: 8.0, spread: -1.0, tint: Tint::Black, alpha: 0.026, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.11, inset: true }, Layer { x: 0.0, y: -1.5, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.36, inset: true }, Layer { x: 0.0, y: 1.0, blur: 4.0, spread: 0.0, tint: Tint::Black, alpha: 0.32, inset: false }, Layer { x: 0.0, y: 2.0, blur: 8.0, spread: -1.0, tint: Tint::Black, alpha: 0.208, inset: false }] };
    pub const CELL_DESTRUCTIVE: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.28, inset: true }, Layer { x: 0.0, y: -1.5, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.24, inset: true }, Layer { x: 0.0, y: 1.0, blur: 4.0, spread: 0.0, tint: Tint::Black, alpha: 0.16, inset: false }, Layer { x: 0.0, y: 2.0, blur: 8.0, spread: -1.0, tint: Tint::Black, alpha: 0.104, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.28, inset: true }, Layer { x: 0.0, y: -1.5, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.24, inset: true }, Layer { x: 0.0, y: 1.0, blur: 4.0, spread: 0.0, tint: Tint::Black, alpha: 0.42, inset: false }, Layer { x: 0.0, y: 2.0, blur: 8.0, spread: -1.0, tint: Tint::Black, alpha: 0.273, inset: false }] };
    pub const CELL_PRIMARY_HOVER: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.28, inset: true }, Layer { x: 0.0, y: -1.5, blur: 0.0, spread: 0.0, tint: Tint::Ink, alpha: 0.3, inset: true }, Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Ink, alpha: 0.2, inset: false }, Layer { x: 0.0, y: 8.0, blur: 16.0, spread: -5.0, tint: Tint::Ink, alpha: 0.32, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.96, inset: true }, Layer { x: 0.0, y: -1.5, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.14, inset: true }, Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Black, alpha: 0.36, inset: false }, Layer { x: 0.0, y: 8.0, blur: 16.0, spread: -5.0, tint: Tint::Black, alpha: 0.44, inset: false }] };
    pub const CELL_PRIMARY_ACTIVE: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Ink, alpha: 0.42, inset: true }, Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Ink, alpha: 0.0, inset: true }, Layer { x: 0.0, y: 1.0, blur: 1.0, spread: 0.0, tint: Tint::Ink, alpha: 0.2, inset: false }, Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Ink, alpha: 0.0, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Black, alpha: 0.22, inset: true }, Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.0, inset: true }, Layer { x: 0.0, y: 1.0, blur: 1.0, spread: 0.0, tint: Tint::Black, alpha: 0.3, inset: false }, Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.0, inset: false }] };
    pub const CELL_SECONDARY_HOVER: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.98, inset: true }, Layer { x: 0.0, y: -1.5, blur: 0.0, spread: 0.0, tint: Tint::Ink, alpha: 0.055, inset: true }, Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Ink, alpha: 0.06, inset: false }, Layer { x: 0.0, y: 8.0, blur: 16.0, spread: -5.0, tint: Tint::Ink, alpha: 0.11, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.16, inset: true }, Layer { x: 0.0, y: -1.5, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.38, inset: true }, Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Black, alpha: 0.34, inset: false }, Layer { x: 0.0, y: 8.0, blur: 16.0, spread: -5.0, tint: Tint::Black, alpha: 0.44, inset: false }] };
    pub const CELL_SECONDARY_ACTIVE: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Ink, alpha: 0.14, inset: true }, Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Ink, alpha: 0.0, inset: true }, Layer { x: 0.0, y: 1.0, blur: 1.0, spread: 0.0, tint: Tint::Ink, alpha: 0.06, inset: false }, Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.9, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Black, alpha: 0.42, inset: true }, Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.0, inset: true }, Layer { x: 0.0, y: 1.0, blur: 1.0, spread: 0.0, tint: Tint::Black, alpha: 0.28, inset: false }, Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.0, inset: false }] };
    pub const CELL_DESTRUCTIVE_HOVER: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.34, inset: true }, Layer { x: 0.0, y: -1.5, blur: 0.0, spread: 0.0, tint: Tint::Ink, alpha: 0.26, inset: true }, Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Ink, alpha: 0.2, inset: false }, Layer { x: 0.0, y: 8.0, blur: 16.0, spread: -5.0, tint: Tint::Ink, alpha: 0.3, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.34, inset: true }, Layer { x: 0.0, y: -1.5, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.26, inset: true }, Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Black, alpha: 0.2, inset: false }, Layer { x: 0.0, y: 8.0, blur: 16.0, spread: -5.0, tint: Tint::Black, alpha: 0.3, inset: false }] };
    pub const CELL_DESTRUCTIVE_ACTIVE: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Ink, alpha: 0.38, inset: true }, Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Ink, alpha: 0.0, inset: true }, Layer { x: 0.0, y: 1.0, blur: 1.0, spread: 0.0, tint: Tint::Ink, alpha: 0.22, inset: false }, Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Ink, alpha: 0.0, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Black, alpha: 0.38, inset: true }, Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.0, inset: true }, Layer { x: 0.0, y: 1.0, blur: 1.0, spread: 0.0, tint: Tint::Black, alpha: 0.22, inset: false }, Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.0, inset: false }] };
    pub const BTN_IDLE: Depth = Depth { light: &[Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Ink, alpha: 0.0, inset: true }, Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Ink, alpha: 0.0, inset: false }], dark: &[Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Ink, alpha: 0.0, inset: true }, Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Ink, alpha: 0.0, inset: false }] };
    pub const BTN_GHOST_ACTIVE: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Ink, alpha: 0.14, inset: true }, Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.85, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Black, alpha: 0.4, inset: true }, Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.0, inset: false }] };
    pub const BTN_MUTED_HOVER: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.7, inset: true }, Layer { x: 0.0, y: 6.0, blur: 14.0, spread: -5.0, tint: Tint::Ink, alpha: 0.1, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.1, inset: true }, Layer { x: 0.0, y: 6.0, blur: 14.0, spread: -5.0, tint: Tint::Black, alpha: 0.36, inset: false }] };
    pub const BTN_MUTED_ACTIVE: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Ink, alpha: 0.15, inset: true }, Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.85, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Black, alpha: 0.42, inset: true }, Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.0, inset: false }] };
    pub const BTN_SELECTED_HOVER: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.65, inset: true }, Layer { x: 0.0, y: 6.0, blur: 14.0, spread: -5.0, tint: Tint::Ink, alpha: 0.12, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.65, inset: true }, Layer { x: 0.0, y: 6.0, blur: 14.0, spread: -5.0, tint: Tint::Black, alpha: 0.12, inset: false }] };
    pub const BTN_SELECTED_ACTIVE: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Ink, alpha: 0.16, inset: true }, Layer { x: 0.0, y: 1.0, blur: 1.0, spread: 0.0, tint: Tint::Ink, alpha: 0.08, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Black, alpha: 0.16, inset: true }, Layer { x: 0.0, y: 1.0, blur: 1.0, spread: 0.0, tint: Tint::Black, alpha: 0.08, inset: false }] };
    pub const BTN_GLASS_HOVER: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.4, inset: true }, Layer { x: 0.0, y: 6.0, blur: 14.0, spread: -5.0, tint: Tint::Ink, alpha: 0.12, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.4, inset: true }, Layer { x: 0.0, y: 6.0, blur: 14.0, spread: -5.0, tint: Tint::Black, alpha: 0.12, inset: false }] };
    pub const BTN_GLASS_ACTIVE: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Ink, alpha: 0.18, inset: true }, Layer { x: 0.0, y: 1.0, blur: 1.0, spread: 0.0, tint: Tint::Ink, alpha: 0.08, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Black, alpha: 0.18, inset: true }, Layer { x: 0.0, y: 1.0, blur: 1.0, spread: 0.0, tint: Tint::Black, alpha: 0.08, inset: false }] };
    pub const ROUND_INK_HOVER: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.24, inset: true }, Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Ink, alpha: 0.2, inset: false }, Layer { x: 0.0, y: 8.0, blur: 16.0, spread: -5.0, tint: Tint::Ink, alpha: 0.3, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.24, inset: true }, Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Black, alpha: 0.2, inset: false }, Layer { x: 0.0, y: 8.0, blur: 16.0, spread: -5.0, tint: Tint::Black, alpha: 0.3, inset: false }] };
    pub const ROUND_INK_ACTIVE: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Ink, alpha: 0.4, inset: true }, Layer { x: 0.0, y: 1.0, blur: 1.0, spread: 0.0, tint: Tint::Ink, alpha: 0.2, inset: false }, Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Ink, alpha: 0.0, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, tint: Tint::Black, alpha: 0.4, inset: true }, Layer { x: 0.0, y: 1.0, blur: 1.0, spread: 0.0, tint: Tint::Black, alpha: 0.2, inset: false }, Layer { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, tint: Tint::Black, alpha: 0.0, inset: false }] };
    pub const SWITCH_TRACK: Depth = Depth { light: &[Layer { x: 0.0, y: 1.5, blur: 3.5, spread: 0.0, tint: Tint::Ink, alpha: 0.24, inset: true }, Layer { x: 0.0, y: 0.5, blur: 1.0, spread: 0.0, tint: Tint::Ink, alpha: 0.18, inset: true }, Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.65, inset: false }], dark: &[Layer { x: 0.0, y: 2.0, blur: 4.5, spread: 0.0, tint: Tint::Black, alpha: 0.78, inset: true }, Layer { x: 0.0, y: 0.5, blur: 1.0, spread: 0.0, tint: Tint::Black, alpha: 0.58, inset: true }, Layer { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, tint: Tint::White, alpha: 0.09, inset: false }] };
    pub const SWITCH_THUMB: Depth = Depth { light: &[Layer { x: 0.0, y: 1.0, blur: 1.0, spread: 0.0, tint: Tint::White, alpha: 0.96, inset: true }, Layer { x: 0.0, y: -1.0, blur: 1.5, spread: 0.0, tint: Tint::Ink, alpha: 0.16, inset: true }, Layer { x: 0.0, y: 2.0, blur: 4.0, spread: 0.0, tint: Tint::Ink, alpha: 0.36, inset: false }, Layer { x: 0.0, y: 0.5, blur: 1.0, spread: 0.0, tint: Tint::Ink, alpha: 0.26, inset: false }], dark: &[Layer { x: 0.0, y: 1.0, blur: 1.0, spread: 0.0, tint: Tint::White, alpha: 0.96, inset: true }, Layer { x: 0.0, y: -1.0, blur: 1.5, spread: 0.0, tint: Tint::Black, alpha: 0.16, inset: true }, Layer { x: 0.0, y: 2.0, blur: 4.0, spread: 0.0, tint: Tint::Black, alpha: 0.36, inset: false }, Layer { x: 0.0, y: 0.5, blur: 1.0, spread: 0.0, tint: Tint::Black, alpha: 0.26, inset: false }] };
    pub const SWITCH_DIMPLE: Depth = Depth { light: &[Layer { x: 0.0, y: 0.5, blur: 1.0, spread: 0.0, tint: Tint::Ink, alpha: 0.14, inset: true }], dark: &[Layer { x: 0.0, y: 0.5, blur: 1.0, spread: 0.0, tint: Tint::Black, alpha: 0.14, inset: true }] };
}

/// 壳的图标列（rail 段，几何是壳的图标轨）：与 web 的 --rail-* 同名同值
pub mod rail {
    pub const ITEM_GAP: f32 = 6.0;
    pub const BRAND_RADIUS_RATIO: f32 = 0.25;
    pub const NAV_WIDTH: f32 = 48.0;
    pub const NAV_PAD_H: f32 = 6.0;
    pub const NAV_TIP_OFFSET: f32 = 12.0;
    pub const NAV_TIP_PAD_V: f32 = 6.0;
    pub const NAV_TIP_PAD_H: f32 = 16.0;
    pub const ITEM: f32 = 36.0;
    pub const ROW: f32 = 28.0;
    pub const ICON: f32 = 14.0;
    pub const NAV_HOVER_FILL: f32 = 0.6;
}

/// 壳的栏（shellLayout 段）：主从布局的内容预算 DASHBOARD_MIN、栏间发丝竖线宽 DIVIDER、浮层离窗沿的 GAP、页面侧栏宽的退路 PANEL_MIN、应用页右侧 AI 面板的缺省宽与拖宽上下限 MAKER_PANEL*、拖宽热区 RESIZE_HANDLE 与 Lucy 缺省宽比 LUCY_RATIO、发现页定宽栏 FEED_COLUMN、设置模态 SETTINGS_*，主窗缺省大小 WINDOW_WIDTH · WINDOW_HEIGHT 与最小高 WINDOW_MIN_HEIGHT；与 web 同源
pub mod shell_layout {
    pub const PANEL_MIN: f32 = 320.0;
    pub const DASHBOARD_MIN: f32 = 480.0;
    pub const DIVIDER: f32 = 1.0;
    pub const GAP: f32 = 6.0;
    pub const MAKER_PANEL: f32 = 380.0;
    pub const MAKER_PANEL_MIN: f32 = 320.0;
    pub const MAKER_PANEL_MAX: f32 = 640.0;
    pub const RESIZE_HANDLE: f32 = 8.0;
    pub const LUCY_RATIO: f32 = 0.618;
    pub const WINDOW_WIDTH: f32 = 1280.0;
    pub const WINDOW_HEIGHT: f32 = 820.0;
    pub const WINDOW_MIN_HEIGHT: f32 = 600.0;
    pub const FEED_COLUMN: f32 = 640.0;
    pub const SETTINGS_CONTROL: f32 = 240.0;
}

/// 专用媒体查看器（mediaViewer 段）：比例无单位，几何为px，时长为秒；锚点过渡与web同源。
pub mod media_viewer {
    pub const RADIUS: f32 = 32.0;
    pub const OPEN_DURATION: f32 = 0.46;
    pub const CLOSE_DURATION: f32 = 0.46;
    pub const CHROME_INSET: f32 = 16.0;
    pub const CHROME_BUTTON: f32 = 40.0;
    pub const CHROME_ICON: f32 = 20.0;
    pub const BAR_INSET: f32 = 12.0;
    pub const BAR_RADIUS: f32 = 20.0;
    pub const BAR_PADDING: f32 = 8.0;
    pub const BAR_BLUR: f32 = 24.0;
    pub const BAR_BUTTON: f32 = 36.0;
    pub const BAR_ICON: f32 = 20.0;
    pub const BAR_BUTTON_GAP: f32 = 4.0;
    pub const BAR_CLUSTER_GAP: f32 = 8.0;
    pub const BAR_MIN_WIDTH: f32 = 320.0;
    pub const BAR_COMPACT_WIDTH: f32 = 400.0;
    pub const SCRUB_ROW: f32 = 20.0;
    pub const SCRUB_INSET: f32 = 8.0;
    pub const TRACK: f32 = 3.0;
    pub const TRACK_HOVER: f32 = 5.0;
    pub const THUMB: f32 = 12.0;
    pub const THUMB_DRAG: f32 = 14.0;
    pub const TIP_GAP: f32 = 8.0;
    pub const VOLUME_WIDTH: f32 = 64.0;
    pub const SPEED_PAD_H: f32 = 8.0;
    pub const CENTER_PLAY: f32 = 64.0;
    pub const REVEAL_DISTANCE: f32 = 5.0;
    pub const SEEK_STEP_LONG: f32 = 10.0;
    pub const VOLUME_STEP: f32 = 0.1;
    pub const EASE: [f32; 4] = [0.32, 0.72, 0.0, 1.0];
}

/// 间距阶（scale.space）：与 web 的 --space-* 同名同值；常量名是档的数，前缀下划线（space::_4）
pub mod space {
    pub const _2: f32 = 2.0;
    pub const _4: f32 = 4.0;
    pub const _6: f32 = 6.0;
    pub const _8: f32 = 8.0;
    pub const _10: f32 = 10.0;
    pub const _12: f32 = 12.0;
    pub const _14: f32 = 14.0;
    pub const _16: f32 = 16.0;
    pub const _20: f32 = 20.0;
    pub const _24: f32 = 24.0;
    pub const _28: f32 = 28.0;
    pub const _32: f32 = 32.0;
    pub const _40: f32 = 40.0;
    pub const _48: f32 = 48.0;
    pub const _64: f32 = 64.0;
}

/// 宽度阶（scale.width，十九档）：栏、卡、模态与空态的宽只取这几档，与 web 的 --width-* 同名同值；常量名是档的数，前缀下划线（width::_320）
pub mod width {
    pub const _160: f32 = 160.0;
    pub const _200: f32 = 200.0;
    pub const _240: f32 = 240.0;
    pub const _280: f32 = 280.0;
    pub const _320: f32 = 320.0;
    pub const _360: f32 = 360.0;
    pub const _380: f32 = 380.0;
    pub const _400: f32 = 400.0;
    pub const _420: f32 = 420.0;
    pub const _440: f32 = 440.0;
    pub const _460: f32 = 460.0;
    pub const _480: f32 = 480.0;
    pub const _520: f32 = 520.0;
    pub const _560: f32 = 560.0;
    pub const _640: f32 = 640.0;
    pub const _768: f32 = 768.0;
    pub const _920: f32 = 920.0;
    pub const _1024: f32 = 1024.0;
    pub const _1280: f32 = 1280.0;
}

/// 窗口钮（caption 段，只出到桌面，只在 Windows 画）：分段胶囊高 HEIGHT、段宽 BUTTON_WIDTH、段间竖线 DIVIDER 与 DIVIDER_ALPHA、墨的淡底 FILL、悬停 HOVER 与按下 PRESS，关闭段的 CLOSE_HOVER 与 CLOSE_PRESS
pub mod caption {
    pub const HEIGHT: f32 = 24.0;
    pub const DIVIDER: f32 = 12.0;
    pub const FILL: f32 = 0.04;
    pub const HOVER: f32 = 0.075;
    pub const PRESS: f32 = 0.11;
    pub const CLOSE_HOVER: f32 = 0.16;
    pub const CLOSE_PRESS: f32 = 0.24;
}

/// 截图浮层（capture 段，只出到桌面）：选区外压暗 DIM、窗框与选区描边 BORDER、八枚拉柄 HANDLE 与命中半径 GRAB、尺寸签 LABEL_*、工具条 BAR_*、单击判据 DRAG_SLOP 与选区最小边 MIN_SIDE
pub mod capture {
    pub const DIM: f32 = 0.5;
    pub const BORDER: f32 = 2.0;
    pub const HANDLE: f32 = 8.0;
    pub const GRAB: f32 = 8.0;
    pub const LABEL_GAP: f32 = 6.0;
    pub const LABEL_HEIGHT: f32 = 20.0;
    pub const LABEL_PAD: f32 = 6.0;
    pub const BAR_GAP: f32 = 8.0;
    pub const BAR_PAD: f32 = 4.0;
    pub const BAR_BUTTON_GAP: f32 = 4.0;
    pub const DRAG_SLOP: f32 = 4.0;
    pub const MIN_SIDE: f32 = 8.0;
}

/// 首页（联系人面板）的数：页头、搜索栏、分类栏、消息行与角标，与 web 的 --home-* 同名同值；另带分段两端渐隐比 SEG_FADE（搜索分类的防误点守卫在 cell_ui::timing）
pub mod home {
    pub const EDGE_INSET: f32 = 16.0;
    pub const SEARCH_HEIGHT: f32 = 44.0;
    pub const BAR_HEIGHT: f32 = 36.0;
    pub const ROW_AVATAR: f32 = 42.0;
    pub const ROW_AVATAR_GAP: f32 = 12.0;
    pub const ROW_NAME_PREVIEW_GAP: f32 = 2.0;
    pub const BADGE_HEIGHT: f32 = 16.0;
    pub const BADGE_PAD_H: f32 = 4.0;
    pub const BADGE_INSET: f32 = 5.0;
    pub const SEARCH_RECENT_TITLE: f32 = 36.0;
    pub const SEARCH_RECENT_ROW: f32 = 44.0;
    pub const SEARCH_RECENT_ICON: f32 = 22.0;
    pub const SEARCH_RECENT_ICON_GAP: f32 = 12.0;
    pub const SEG_ICON_GAP: f32 = 4.0;
    pub const SEG_ICON: f32 = 16.0;
    pub const SEG_FADE: f32 = 0.5;
    pub const BADGE_DOT: f32 = 8.0;
    pub const BADGE_RING: f32 = 2.0;
    pub const BADGE_SHEEN: f32 = 0.22;
}

/// 对话页的数（chat · chatInteract · chatVoice · chatBar 四段并成一个命名空间，大端密度在 big.yaml 按叶覆写）
pub mod chat {
    pub const PAGE_INSET_H: f32 = 12.0;
    pub const LINE_GAP: f32 = 8.0;
    pub const DISABLED_OPACITY: f32 = 0.5;
    pub const HAIRLINE: f32 = 0.5;
    pub const CARD_PADDING_H: f32 = 16.0;
    pub const CARD_PADDING_V: f32 = 12.0;
    pub const CARD_HEADER_GAP: f32 = 8.0;
    pub const TIME_GAP: f32 = 6.0;
    pub const TIME_OPACITY: f32 = 0.6;
    pub const READ_EYES: f32 = 11.0;
    pub const READ_EYES_GAP: f32 = 3.0;
    pub const READ_EYES_SHADOW_BLUR: f32 = 0.08;
    pub const READ_EYES_SHADOW_Y: f32 = 0.06;
    pub const READ_EYES_SHADOW_LIGHT: f32 = 0.18;
    pub const READ_EYES_SHADOW_DARK: f32 = 0.5;
    pub const FAIL_BADGE_GAP: f32 = 6.0;
    pub const FOLD_GAP: f32 = 6.0;
    pub const IMAGE_MIN_SIDE: f32 = 72.0;
    pub const IMAGE_MAX_ASPECT: f32 = 3.0;
    pub const UPLOAD_RING: f32 = 36.0;
    pub const UPLOAD_RING_WIDTH: f32 = 3.0;
    pub const APPEAR_RISE: f32 = 12.0;
    pub const REPLY_HEIGHT: f32 = 40.0;
    pub const REPLY_GAP: f32 = 8.0;
    pub const QUOTE_GAP: f32 = 6.0;
    pub const ROW_AVATAR_GAP: f32 = 2.0;
    pub const GROUP_NAME_GAP: f32 = 2.0;
    pub const GROUP_HEAD_TOP: f32 = 16.0;
    pub const VOICE_DOT: f32 = 8.0;
    pub const VOICE_DOT_GAP: f32 = 8.0;
    pub const BLOCK_SPACING: f32 = 8.0;
    pub const DIVIDER_PADDING_V: f32 = 8.0;
    pub const NOTE_PADDING_V: f32 = 4.0;
    pub const IMAGE_RADIUS: f32 = 16.0;
    pub const IMAGE_MAX_WIDTH: f32 = 220.0;
    pub const IMAGE_MAX_HEIGHT: f32 = 260.0;
    pub const ALBUM_GAP: f32 = 1.0;
    pub const GROUP_AVATAR: f32 = 32.0;
    pub const GROUP_AVATAR_GAP: f32 = 10.0;
    pub const LUCY_BUBBLE_MAX_RATIO: f32 = 0.618;
    pub const CARD_TRAILING_MIN: f32 = 8.0;
    pub const QUOTE_PAD_V: f32 = 4.0;
    pub const LINE_ICON: f32 = 14.0;
    pub const VIDEO_PLAY_SIZE: f32 = 44.0;
    pub const VIDEO_BADGE_INSET: f32 = 8.0;
    pub const MEDIA_PILL_PAD_H: f32 = 7.0;
    pub const MEDIA_PILL_PAD_V: f32 = 3.0;
    pub const MEDIA_PILL_SHADE: f32 = 0.42;
    pub const VIEWER_MAX_ZOOM: f32 = 4.0;
    pub const VIEWER_DOUBLE_TAP_ZOOM: f32 = 2.5;
    pub const VOICE_WAVE_BAR: f32 = 2.0;
    pub const VOICE_WAVE_GAP: f32 = 2.0;
    pub const VOICE_WAVE_HEIGHT: f32 = 18.0;
    pub const VOICE_WAVE_TRIM: f32 = 3.0;
    pub const VOICE_MIN_WIDTH: f32 = 120.0;
    pub const VOICE_MAX_WIDTH: f32 = 220.0;
    pub const INLINE_PLAY: f32 = 40.0;
    pub const INLINE_GLYPH: f32 = 18.0;
    pub const INLINE_GAP: f32 = 10.0;
    pub const INLINE_TRACK: f32 = 3.0;
    pub const INLINE_TRACK_WASH: f32 = 0.25;
    pub const INLINE_THUMB: f32 = 10.0;
    pub const INLINE_SCRUB_ROW: f32 = 16.0;
    pub const AUDIO_MIN_WIDTH: f32 = 240.0;
    pub const AUDIO_MAX_WIDTH: f32 = 320.0;
    pub const SPEED_CHIP_HEIGHT: f32 = 18.0;
    pub const SPEED_CHIP_PAD_H: f32 = 6.0;
    pub const SPEED_CHIP_WASH: f32 = 0.12;
    pub const BAR_HEIGHT: f32 = 48.0;
    pub const BAR_GAP: f32 = 8.0;
    pub const EDIT_PAD_TOP: f32 = 12.0;
    pub const EDIT_PAD_BOTTOM: f32 = 8.0;
    pub const EDIT_TOOLBAR: f32 = 36.0;
    pub const EDIT_MAX_HEIGHT: f32 = 260.0;
    pub const BAR_RADIUS: f32 = 24.0;
    pub const BAR_ICON: f32 = 24.0;
    pub const BAR_DOCK_TOP: f32 = 8.0;
    pub const LIST_GAP: f32 = 16.0;
    pub const METER_DOTS: f32 = 16.0;
    pub const METER_DOT_GAP: f32 = 3.0;
    pub const METER_PILL: f32 = 36.0;
    pub const METER_PILL_PAD_L: f32 = 2.0;
    pub const METER_BAR: f32 = 4.0;
    pub const METER_RISE: f32 = 12.0;
    pub const METER_REC_DOT: f32 = 8.0;
    pub const CARD_PAD_L: f32 = 12.0;
    pub const CARD_PAD_R: f32 = 10.0;
    pub const CARD_PAD_TOP: f32 = 12.0;
    pub const CARD_PAD_BOTTOM: f32 = 10.0;
    pub const CARD_GAP: f32 = 10.0;
    pub const METER_STOP: f32 = 10.0;
    pub const METER_BAR_ALPHA: f32 = 0.7;
    pub const FOLD_LINES: f32 = 40.0;
    pub const FOLD_KEEP: f32 = 24.0;
    pub const EDIT_MIN_LINES: f32 = 2.0;
    /// 行内倍速签的循环档（chatVoice.rates）
    pub const VOICE_RATES: [f32; 3] = [1.0, 1.5, 2.0];
}

/// 头像的形与厚度（mobile 段 avatar* 与列表脸 listAvatar，列表脸取大端的值；web 的 AVATAR 同名同值）
pub mod avatar {
    pub const AVATAR_BADGE: f32 = 0.42;
    pub const AVATAR_BADGE_GAP: f32 = 0.05;
    pub const AVATAR_PORTHOLE_ASPECT: f32 = 0.9202454;
    pub const AVATAR_PORTHOLE_LIFT: f32 = 4.0;
    pub const AVATAR_PORTHOLE_EXPONENT: f32 = 4.5;
    pub const AVATAR_PORTHOLE_SEGMENTS: f32 = 128.0;
    pub const AVATAR_BEVEL: f32 = 1.0;
    pub const AVATAR_HAIRLINE: f32 = 0.5;
    pub const AVATAR_PERSON_PORTHOLE_FRAME: f32 = 0.02;
    pub const AVATAR_PERSON_PORTHOLE_LIGHT: f32 = 0.5;
    pub const AVATAR_PORTHOLE_FRAME_ANGLE: f32 = 145.0;
    pub const AVATAR_PORTHOLE_LIGHT: f32 = 0.55;
    pub const LIST_AVATAR: f32 = 42.0;
}

/// 登录流（mobile 段里大端也读的那组，与 web 的 AUTH_NUMBER · AUTH_SECONDS 同名同值）：输入面边与投影、区号与国旗；秒数名带 SECONDS 后缀
pub mod auth {
    pub const FIELD_BORDER: f32 = 1.0;
    pub const FIELD_PREFIX_INSET: f32 = 12.0;
    pub const PHONE_CODE_WIDTH: f32 = 48.0;
    pub const FLAG_HEIGHT: f32 = 20.0;
    pub const AURA_IN_SECONDS: f32 = 0.6;
    pub const AURA_OUT_SECONDS: f32 = 0.46;
}

/// 朋友圈（discover 段里 web 也读的那组，与 --discover-* 同名同值，字号引大端字阶、头像取 big.yaml 的大端值）：帖子行、媒体条、底行、赞评卡与详情评论；比例与条数无单位，LIKE_DURATION 是秒；末尾 LIKE_PEAK、LIKE_SPLIT 是点赞迸发的峰值缩放与分段点，只桌面读
pub mod discover {
    pub const ROW_INSET_H: f32 = 10.0;
    pub const ROW_PAD_V: f32 = 16.0;
    pub const AVATAR_GAP: f32 = 12.0;
    pub const SECTION_GAP: f32 = 8.0;
    pub const PAGE_PILL_TOP: f32 = 6.0;
    pub const PAGE_PILL_HEIGHT: f32 = 20.0;
    pub const PAGE_PILL_PAD_H: f32 = 8.0;
    pub const MEDIA_RADIUS: f32 = 9.04;
    pub const MEDIA_STRIP_GAP: f32 = 8.0;
    pub const MEDIA_MAX_TALL: f32 = 1.25;
    pub const MEDIA_MIN_TALL: f32 = 0.5;
    pub const MEDIA_STRIP_TALL: f32 = 0.75;
    pub const MEDIA_STRIP_MIN_WIDE: f32 = 0.5;
    pub const MEDIA_STRIP_MAX_WIDE: f32 = 0.85;
    pub const ACTION_HEIGHT: f32 = 20.0;
    pub const SUMMARY_PAD_H: f32 = 10.0;
    pub const SUMMARY_PAD_V: f32 = 8.0;
    pub const SUMMARY_LINE_GAP: f32 = 6.0;
    pub const SUMMARY_ICON: f32 = 14.0;
    pub const SUMMARY_ICON_GAP: f32 = 6.0;
    pub const COMMENT_AVATAR: f32 = 32.0;
    pub const REPLY_AVATAR: f32 = 32.0;
    pub const BODY_MAX_LINES: f32 = 8.0;
    pub const SUMMARY_COMMENT_LINES: f32 = 3.0;
    pub const LIKE_DURATION: f32 = 0.55;
    pub const MAP_PILL_TOP: f32 = 8.0;
    pub const MAP_LOCATE_TOP: f32 = 12.0;
    pub const MAP_ME_RING: f32 = 3.0;
    pub const MAP_HALO_SCALE: f32 = 2.2;
    pub const MAP_HALO_REST: f32 = 1.5;
    pub const MAP_CHIP_GAP: f32 = 6.0;
    pub const MAP_CHIP_HEIGHT: f32 = 24.0;
    pub const MAP_CHIP_PAD_H: f32 = 10.0;
    pub const MAP_PANEL_GAP: f32 = 8.0;
    pub const MAP_PANEL_PAD: f32 = 12.0;
    pub const MAP_ME_ZOOM: f32 = 14.0;
    pub const MAP_HALO: f32 = 2.0;
    pub const LIKE_PEAK: f32 = 1.32;
    pub const LIKE_SPLIT: f32 = 0.4;
}

/// 骨架（mobile 段的 skeleton*）：条高 · 条距 · 多行的宽区间（元素宽的比例）· 桌面整块呼吸的不透明度两端 BREATH_LOW · BREATH_HIGH（foreground 的不透明度）、相邻条错相 BREATH_PHASE 与一周秒数 BREATH（CellCode ui/skeleton.rs）
pub mod skeleton {
    pub const LINE: f32 = 10.0;
    pub const TEXT_GAP: f32 = 8.0;
    pub const BODY_MIN: f32 = 0.7;
    pub const LAST_MIN: f32 = 0.35;
    pub const LAST_MAX: f32 = 0.65;
    pub const BREATH_LOW: f32 = 0.065;
    pub const BREATH_HIGH: f32 = 0.145;
    pub const BREATH_PHASE: f32 = 0.08;
    pub const BREATH: f32 = 1.6;
}

/// 涟漪光点（mobile 段的 ripple*，iOS CCRippleView 同值）：实心点边长 DOT · 涟漪胀到 SPREAD · 圈数 RINGS · 起始不透明度 OPACITY · 减弱动效时静止的一圈 REST · 一趟秒数 PERIOD（mobile.seconds.ripple）· 曲线 EASE（mobile.ease.ripple 引的曲线表 ease）
pub mod ripple {
    pub const DOT: f32 = 12.0;
    pub const SPREAD: f32 = 72.0;
    pub const REST: f32 = 24.0;
    pub const RINGS: f32 = 2.0;
    pub const OPACITY: f32 = 0.4;
    pub const PERIOD: f32 = 1.8;
    pub const EASE: [f32; 4] = [0.0, 0.0, 0.58, 1.0];
}

/// 大端动效（motion 段）：三档地基 + 命名范式。三档 = 手机全局三档 × speed——QUICK 提示 · 淡入，BASE 淡出 · 输入栏长高，PANEL 长行程与地图；
/// 命名范式 paradigm（CellCode 中央表：感知秒数、带过冲的贝塞尔、bouncy 弹簧、快出初速）给换页 · 壳布局 · 菜单 · 模态 · 分段 · Toast · 小控件；
/// 曲线表 ease、具名转场 transition（落档、挂范式与例外）、位移 offset、转圈 SPIN、呼吸 pulse与光标 caret；业务只以名取 transition 与 offset，三档、范式与弹簧只给 cell_ui::motion 内部
pub mod motion {
    pub const QUICK: f32 = 0.14;
    pub const BASE: f32 = 0.182;
    pub const PANEL: f32 = 0.322;
    /// 发送中扫光一趟的秒数（mobile.seconds.shimmerDuration，web 的 --chat-shimmer-duration）
    pub const SHIMMER: f32 = 1.6;
    /// 转圈一周的秒数（motion.spin，CellCode motion.agent.spin）：spin 经 motion::cycle 全应用同相位
    pub const SPIN: f32 = 0.9;
    /// 三档的弹簧 [刚度, 阻尼系数, 质量]（motion.spring）：阻尼比 = mobile.number.motionDamping，从静止走单位一步恰在档的秒数里落进 SPRING_SETTLE；GPUI 的 SpringConfig::new 依序收这三个数
    pub const SPRING_SETTLE: f32 = 0.001;
    pub const SPRING_QUICK: [f32; 3] = [4349.792, 131.906, 1.0];
    pub const SPRING_BASE: [f32; 3] = [2573.841, 101.466, 1.0];
    pub const SPRING_PANEL: [f32; 3] = [822.267, 57.35, 1.0];
    /// 曲线表（ease 段，桌面读到的一份：五端共读的加大端的全站单调曲线 MONOTONE）：三次贝塞尔 [x1, y1, x2, y2]，名字蛇形大写；转场与例外时间线只以名取
    pub mod ease {
        pub const SNAP: [f32; 4] = [0.2, 0.0, 0.0, 1.0];
        pub const STANDARD: [f32; 4] = [0.4, 0.0, 0.2, 1.0];
        pub const SETTLE: [f32; 4] = [0.22, 0.8, 0.36, 1.0];
        pub const SWEEP: [f32; 4] = [0.42, 0.0, 0.58, 1.0];
        pub const SHIMMER: [f32; 4] = [0.0, 0.0, 0.58, 1.0];
        pub const SEND_VERTICAL: [f32; 4] = [0.19919473, 0.010644531, 0.27920937, 0.9102539];
        pub const SEND_HORIZONTAL: [f32; 4] = [0.23, 1.0, 0.32, 1.0];
        pub const COUI_MOVE: [f32; 4] = [0.3, 0.0, 0.2, 1.0];
        pub const COUI_FADE: [f32; 4] = [0.33, 0.0, 0.67, 1.0];
        pub const KEYBOARD: [f32; 4] = [0.38, 0.7, 0.125, 1.0];
        pub const LINEAR: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
        pub const IN: [f32; 4] = [0.42, 0.0, 1.0, 1.0];
        pub const AURA: [f32; 4] = [0.3, 0.0, 0.1, 1.0];
        pub const VIEWER: [f32; 4] = [0.32, 0.72, 0.0, 1.0];
        pub const MONOTONE: [f32; 4] = [0.22, 0.9, 0.24, 1.0];
    }
    /// 命名范式（motion.paradigm，生成时已过闸）：[感知秒数, 贝塞尔, 弹簧 [刚度, 阻尼系数, 质量], 快出初速]。弹簧由 bouncy 解出：ω = 2π / 秒数，阻尼比 = 1 − bounce；
    /// 只在 crate 内可见，业务经 transition::<名> 吃到它
    pub(crate) mod paradigm {
        use crate::foundation::motion::Spec;
        pub const PAGE: Spec = Spec::new(0.28, [0.2, 0.98, 0.22, 1.06], [503.551, 41.29, 1.0], 1.4);
        pub const MENU: Spec = Spec::new(0.22, [0.18, 1.0, 0.22, 1.09], [815.67, 51.408, 1.0], 1.6);
        pub const MODAL: Spec = Spec::new(0.26, [0.2, 0.98, 0.22, 1.08], [584.0, 43.982, 1.0], 1.5);
        pub const MODAL_CLOSE: Spec = Spec::new(0.18, [0.26, 0.92, 0.24, 1.0], [1218.47, 69.813, 1.0], 0.0);
        pub const SEGMENT: Spec = Spec::new(0.24, [0.18, 1.0, 0.22, 1.1], [685.389, 46.6, 1.0], 1.7);
        pub const TOAST: Spec = Spec::new(0.34, [0.2, 0.98, 0.22, 1.1], [341.509, 32.525, 1.0], 1.3);
        pub const TOAST_BODY: Spec = Spec::new(0.22, [0.2, 0.96, 0.24, 1.02], [815.67, 54.835, 1.0], 0.8);
        pub const SHEET_CLOSE: Spec = Spec::new(0.26, [0.24, 0.92, 0.24, 1.0], [584.0, 48.332, 1.0], 0.0);
        pub const SIDEBAR: Spec = Spec::new(0.36, [0.2, 0.98, 0.22, 1.08], [304.617, 31.765, 1.0], 1.2);
        pub const CONTROL: Spec = Spec::new(0.18, [0.2, 0.95, 0.24, 1.04], [1218.47, 61.436, 1.0], 1.1);
        pub const DOCK: Spec = Spec::new(0.38, [0.2, 0.98, 0.22, 1.08], [273.396, 29.762, 1.0], 0.0);
    }
    /// 具名转场（生成时已过闸）：落档的取 motion.transitions，名 → 档 + 曲线，与 web 的 MOTION_TOKENS.transitions 同名同档；
    /// 挂范式的在桌面走入场与退场两组范式（Transition::paradigm）；例外的取 motion.exceptions，名 → 实秒 + 曲线，秒数不等于任一档。动画以名取转场，不按档名挑
    pub mod transition {
        use crate::foundation::motion::{Tier, Transition};
        use super::{ease, paradigm};
        pub const PAGE: Transition = Transition::paradigm(paradigm::PAGE, paradigm::MODAL_CLOSE);
        pub const LAYOUT: Transition = Transition::paradigm(paradigm::SIDEBAR, paradigm::SIDEBAR);
        pub const SIDE: Transition = Transition::paradigm(paradigm::PAGE, paradigm::MODAL_CLOSE);
        pub const SEGMENT: Transition = Transition::paradigm(paradigm::SEGMENT, paradigm::SEGMENT);
        pub const FADE_OUT: Transition = Transition::tier(Tier::Base, ease::SWEEP);
        pub const MENU: Transition = Transition::paradigm(paradigm::MENU, paradigm::MODAL_CLOSE);
        pub const TIP: Transition = Transition::tier(Tier::Quick, ease::MONOTONE);
        pub const MODAL: Transition = Transition::paradigm(paradigm::MODAL, paradigm::MODAL_CLOSE);
        pub const APPEAR: Transition = Transition::tier(Tier::Quick, ease::MONOTONE);
        pub const RISE: Transition = Transition::paradigm(paradigm::PAGE, paradigm::PAGE);
        pub const FADE_IN: Transition = Transition::tier(Tier::Quick, ease::LINEAR);
        pub const CONTROL: Transition = Transition::paradigm(paradigm::CONTROL, paradigm::CONTROL);
        pub const DOCK: Transition = Transition::paradigm(paradigm::DOCK, paradigm::DOCK);
        pub const TOAST: Transition = Transition::paradigm(paradigm::TOAST, paradigm::SHEET_CLOSE);
        pub const TOAST_BODY: Transition = Transition::paradigm(paradigm::TOAST_BODY, paradigm::TOAST_BODY);
        pub const SHAKE: Transition = Transition::tier(Tier::Panel, ease::MONOTONE);
        pub const MAP: Transition = Transition::tier(Tier::Panel, ease::MONOTONE);
        pub const ARRIVE: Transition = Transition::tier(Tier::Quick, ease::MONOTONE);
        pub const LOAD_LINE_FADE: Transition = Transition::tier(Tier::Base, ease::MONOTONE);
        pub const QUICK: Transition = Transition::tier(Tier::Quick, ease::MONOTONE);
        pub const GROW: Transition = Transition::tier(Tier::Base, ease::MONOTONE);
        pub const PANEL: Transition = Transition::tier(Tier::Panel, ease::MONOTONE);
        pub const VIEWER_OPEN: Transition = Transition::exempt(0.46, ease::VIEWER);
        pub const VIEWER_CLOSE: Transition = Transition::exempt(0.46, ease::VIEWER);
        pub const LOAD_LINE: Transition = Transition::exempt(2.4, ease::KEYBOARD);
        pub const AURA_IN: Transition = Transition::exempt(0.6, ease::AURA);
        pub const AURA_OUT: Transition = Transition::exempt(0.46, ease::AURA);
        pub const LIKE: Transition = Transition::exempt(0.55, ease::KEYBOARD);
    }
    /// 大端动效的位移（motion.offset，px）：入场与换页从多远来，与 web 的 MOTION_TOKENS.offset · --motion-offset-* 同名同值
    pub mod offset {
        pub const PAGE: f32 = 24.0;
        pub const SIDE: f32 = 12.0;
        pub const MENU: f32 = 8.0;
        pub const SUBMENU: f32 = 10.0;
        pub const MODAL: f32 = 4.0;
        pub const RISE: f32 = 8.0;
        pub const TOAST: f32 = 48.0;
        pub const APPEAR: f32 = 12.0;
    }
    /// 呼吸（motion.pulse）：Zed pulsating_between 的一趟秒数与不透明度上下限；web 的 --motion-pulse-* 与 MOTION_TOKENS.pulse 同值
    pub mod pulse {
        pub const PERIOD: f32 = 2.0;
        pub const MIN: f32 = 0.4;
        pub const MAX: f32 = 0.8;
    }
    /// 光标动画（motion.caret）：Zed cursor_animation 的物理常量，秒、光标宽数与像素；web 的 caret/tokens.ts 同名同值
    pub mod caret {
        pub const LENGTH: f32 = 0.125;
        pub const SHORT_LENGTH: f32 = 0.05;
        pub const SNAP_LENGTH: f32 = 0.02;
        pub const RESET_THRESHOLD: f32 = 0.075;
        pub const TRAIL_SIZE: f32 = 1.0;
        pub const RANK_FACTORS: [f32; 4] = [1.0, 0.9, 0.5, 0.3];
        pub const LEADING_ALIGNMENT: f32 = 0.5;
        pub const SHORT_MOVE_CELLS: f32 = 8.0;
        pub const MAX_FRAME: f32 = 0.033;
        pub const MAX_TRAIL: f32 = 100.0;
        pub const EPSILON_RESET: f32 = 0.001;
        pub const EPSILON_ACTIVE: f32 = 0.01;
        pub const EPSILON_CORNER: f32 = 0.5;
        pub const EPSILON_GEOMETRY: f32 = 0.01;
        pub const WIDTH: f32 = 2.0;
        pub const BLINK: f32 = 0.5;
    }
    /// 轻阻尼滚动（motion.kineticScroll，effects::kinetic_scroll 只读它）：零视差零模糊，滚轮短尾消化、触控板跟手加轻惯性；web 的 MOTION_TOKENS.kineticScroll 同名同值
    pub mod kinetic_scroll {
        pub const DECEL_NORMAL: f32 = 0.996;
        pub const MAX_VELOCITY: f32 = 8000.0;
        pub const MIN_COAST_VEL: f32 = 12.0;
        pub const WHEEL_PX_PER_LINE: f32 = 48.0;
        pub const WHEEL_DRAIN_RATE: f32 = 24.0;
        pub const NESTED_GUARD: f32 = 0.24;
        pub const BAR_ACTIVE: f32 = 0.9;
    }
    /// 隐私模式（motion.privacy）：开合过渡的秒数 SWEEP 与波头到波尾的比例 SPREAD（components/privacy）
    pub mod privacy {
        pub const SWEEP: f32 = 0.52;
        pub const SPREAD: f32 = 0.55;
    }
}

/// 面板（panel 段，web 的 --panel-* 同名同值）：卡（BORDER、GAP）· 页头（HEADER_*，标题在左）·
/// 页头的钮距、内缩与搜索页头的放大镜（ACTION_*，桌面只读 ACTION_ICON，页头几何在 role::modal）· 列表（LIST_*）、标题滚动淡入（TITLE_FADE）与内缩的选中行（ROW_INSET）；卡角在 tokens::radius::CARD
pub mod panel {
    pub const BORDER: f32 = 1.0;
    pub const ACTION_ICON: f32 = 16.0;
    pub const LIST_TOP: f32 = 8.0;
    pub const LIST_BOTTOM: f32 = 24.0;
    pub const TITLE_FADE: f32 = 24.0;
    pub const HEADER_HEIGHT: f32 = 48.0;
    pub const GAP: f32 = 6.0;
    pub const ROW_INSET: f32 = 8.0;
}

/// 大端角色（role 的大端一份）：一组一个子 mod（pane 页面侧栏、page dashboard 居中内容列、peer 私聊对方资料列、line 线、header 页头行高、shell 顶条、row 行高 item · group · chat、group 分组卡、sidebar 桌面侧栏、ticket 侧栏的票、control 控件高、focus 焦点环、state 交互态、scrim 压暗、modal 模态卡高上限、material 磨砂玻璃的材质、layer 层序、app_page 应用页、party、empty 空态、route 路由胶囊……），与 web 的 --<组>-<kebab> 同名同值；长度 px，layer · state · scrim · modal · material 无单位。
/// ticket 另并进导出几何（几何链，生成器由输入推出，不进令牌源）：KEY 键帽宽、BAND 色带高、BAND_TOP 色带顶离卡顶、FACE 与色带同高的头像边长、COLLAPSED 收起的票高、HEAD 撕线离卡顶（页头高）、BAND_RADIUS 色带的同心内角。
/// 行高多一层：tokens::role::row::item::HEIGHT。cell-ui/desktop 的 components::pane 与 components::page 只读 pane · page · peer · row
pub mod role {
    pub mod state {
        pub const DISABLED: f32 = 0.6;
    }
    pub mod chat_header {
        pub const LABEL_MAX: f32 = 260.0;
        pub const REACH: f32 = 88.0;
    }
    pub mod pane {
        pub const WIDTH: f32 = 320.0;
        pub const PAD_X: f32 = 8.0;
        pub const PAD_TOP: f32 = 16.0;
        pub const FADE: f32 = 8.0;
        pub const LIST_GAP: f32 = 2.0;
        pub const LABEL_PAD_TOP: f32 = 12.0;
        pub const LABEL_PAD_BOTTOM: f32 = 6.0;
    }
    pub mod page {
        pub const CONTENT_MAX: f32 = 768.0;
        pub const CONTENT_PAD_X: f32 = 32.0;
        pub const CONTENT_PAD_TOP: f32 = 56.0;
        pub const CONTENT_PAD_BOTTOM: f32 = 64.0;
        pub const HERO_TILE: f32 = 48.0;
        pub const HERO_GAP: f32 = 20.0;
        pub const SECTION_GAP: f32 = 16.0;
        pub const ROW_ICON: f32 = 16.0;
        pub const PROSE_MAX: f32 = 420.0;
    }
    pub mod peer {
        pub const WIDTH: f32 = 320.0;
        pub const PAD: f32 = 8.0;
        pub const PAD_X: f32 = 16.0;
    }
    pub mod line {
        pub const HAIRLINE: f32 = 1.0;
        pub const FRAME: f32 = 1.0;
    }
    pub mod header {
        pub const PANEL: f32 = 48.0;
        pub const SHELL: f32 = 48.0;
    }
    pub mod control {
        pub const SMALL: f32 = 36.0;
        pub const MEDIUM: f32 = 40.0;
        pub const LARGE: f32 = 48.0;
        pub const LARGE_WIDE: f32 = 48.0;
        pub const WIDE_FROM: f32 = 1280.0;
    }
    pub mod bevel {
        pub mod primary {
            pub const LIFT_LIGHT: f32 = 0.15;
            pub const LIFT_DARK: f32 = 0.65;
            pub const SHADE_LIGHT: f32 = 0.0;
            pub const SHADE_DARK: f32 = 0.06;
            pub const HOVER_LIFT_LIGHT: f32 = 0.28;
            pub const HOVER_LIFT_DARK: f32 = 0.85;
            pub const HOVER_SHADE_LIGHT: f32 = 0.0;
            pub const HOVER_SHADE_DARK: f32 = 0.03;
            pub const RING_LIFT_LIGHT: f32 = 0.0;
            pub const RING_LIFT_DARK: f32 = 0.14;
            pub const RING_SHADE_LIGHT: f32 = 0.12;
            pub const RING_SHADE_DARK: f32 = 0.0;
        }
        pub mod secondary {
            pub const LIFT_LIGHT: f32 = 0.72;
            pub const LIFT_DARK: f32 = 0.07;
            pub const SHADE_LIGHT: f32 = 0.035;
            pub const SHADE_DARK: f32 = 0.05;
            pub const HOVER_LIFT_LIGHT: f32 = 0.88;
            pub const HOVER_LIFT_DARK: f32 = 0.11;
            pub const HOVER_SHADE_LIGHT: f32 = 0.02;
            pub const HOVER_SHADE_DARK: f32 = 0.03;
        }
        pub mod destructive {
            pub const LIFT: f32 = 0.15;
            pub const HOVER_LIFT: f32 = 0.28;
            pub const RING_SHADE: f32 = 0.14;
        }
    }
    pub mod row {
        pub mod item {
            pub const HEIGHT: f32 = 36.0;
            pub const RADIUS: f32 = 6.0;
            pub const PAD_X: f32 = 8.0;
            pub const GAP: f32 = 6.0;
            pub const FACE: f32 = 44.0;
        }
        pub mod group {
            pub const HEIGHT: f32 = 48.0;
        }
        pub mod chat {
            pub const HEIGHT: f32 = 64.0;
        }
    }
    pub mod group {
        pub const INSET: f32 = 16.0;
        pub const GAP: f32 = 20.0;
        pub const ROW_INSET: f32 = 12.0;
        pub const ICON: f32 = 16.0;
        pub const ICON_GAP: f32 = 8.0;
        pub const LABEL_GAP: f32 = 6.0;
    }
    pub mod focus {
        pub const WIDTH: f32 = 2.0;
    }
    pub mod switch {
        pub const INSET: f32 = 4.0;
        pub mod small {
            pub const W: f32 = 36.0;
            pub const H: f32 = 20.0;
            pub const KNOB: f32 = 12.0;
        }
        pub mod medium {
            pub const W: f32 = 44.0;
            pub const H: f32 = 24.0;
            pub const KNOB: f32 = 16.0;
        }
        pub mod large {
            pub const W: f32 = 52.0;
            pub const H: f32 = 28.0;
            pub const KNOB: f32 = 20.0;
        }
    }
    pub mod scrim {
        pub const OPACITY: f32 = 0.85;
        pub const BADGE: f32 = 0.45;
        pub const VEIL_LIGHT: f32 = 0.28;
        pub const VEIL_DARK: f32 = 0.55;
        pub const DRAWER: f32 = 0.5;
    }
    pub mod modal {
        pub const MAX_HEIGHT: f32 = 0.618034;
        pub const HEADER_HEIGHT: f32 = 48.0;
        pub const HEADER_PAD_L: f32 = 16.0;
        pub const HEADER_PAD_R: f32 = 12.0;
    }
    pub mod material {
        pub const BLUR: f32 = 20.0;
        pub const HIGHLIGHT_LIGHT: f32 = 0.6;
        pub const HIGHLIGHT_DARK: f32 = 0.08;
        pub const SHADE_LIGHT: f32 = 0.08;
        pub const SHADE_DARK: f32 = 0.4;
    }
    pub mod layer {
        pub const BASE: f32 = 1.0;
        pub const RAISED: f32 = 10.0;
        pub const STICKY: f32 = 100.0;
        pub const MODAL: f32 = 1000.0;
        pub const MENU: f32 = 1500.0;
        pub const VIEWER: f32 = 2000.0;
        pub const TOAST: f32 = 3000.0;
    }
    pub mod sidebar {
        pub const WIDTH: f32 = 264.0;
    }
    pub mod ticket {
        pub const TITLE: f32 = 14.0;
        pub const PAD: f32 = 4.0;
        pub const GAP: f32 = 2.0;
        pub const PERF: f32 = 8.0;
        pub const RADIUS: f32 = 10.0;
        pub const NOTCH: f32 = 5.0;
        pub const DASH: f32 = 2.0;
        pub const TOOL_GAP: f32 = 6.0;
        pub const DASH_GAP: f32 = 3.0;
        pub const KEY: f32 = 36.0;
        pub const BAND: f32 = 39.12;
        pub const BAND_TOP: f32 = 5.0;
        pub const FACE: f32 = 35.12;
        pub const COLLAPSED: f32 = 49.12;
        pub const HEAD: f32 = 50.12;
        pub const BAND_RADIUS: f32 = 5.0;
    }
    pub mod shell {
        pub const TITLEBAR: f32 = 48.0;
        pub const TITLEBAR_PAD_X: f32 = 6.0;
        pub const CARD_INSET: f32 = 6.0;
        pub const TABBAR_PAD_X: f32 = 6.0;
        pub const TABBAR_GAP: f32 = 6.0;
        pub const TABBAR_TITLE: f32 = 36.0;
        pub const TABBAR_TITLE_PAD_X: f32 = 6.0;
        pub const TABBAR_CONTROL: f32 = 36.0;
        pub const ROW_PAD: f32 = 6.0;
        pub const DOCK_PAD: f32 = 6.0;
        pub const CHAT_EDGE: f32 = 0.5;
        pub const FLOAT_HEAD: f32 = 48.0;
        pub const FLOAT_HEAD_PAD_L: f32 = 12.0;
        pub const FLOAT_HEAD_PAD_R: f32 = 6.0;
        pub const FLOAT_PAD: f32 = 6.0;
        pub const FLOAT_INSET: f32 = 6.0;
        pub const FLOAT_WIDTH: f32 = 320.0;
    }
    pub mod download {
        pub const WIDTH: f32 = 520.0;
        pub const LABEL_GAP: f32 = 12.0;
        pub const SECTION_GAP: f32 = 24.0;
        pub const CARD_GAP: f32 = 12.0;
        pub const CARD_PAD: f32 = 16.0;
        pub const PLATFORM_ICON: f32 = 48.0;
        pub const NAME_GAP: f32 = 12.0;
    }
    pub mod sign_in_window {
        pub const WIDTH: f32 = 1280.0;
        pub const HEIGHT: f32 = 720.0;
    }
    pub mod menu {
        pub mod width {
            pub const DEFAULT: f32 = 240.0;
            pub const COMPACT: f32 = 208.0;
            pub const NARROW: f32 = 176.0;
            pub const SLIM: f32 = 140.0;
        }
        pub const GUTTER: f32 = 8.0;
        pub const SUB_GAP: f32 = 6.0;
        pub const AIM_EDGE: f32 = 14.0;
        pub const AIM_BRIDGE: f32 = 6.0;
    }
    pub mod app_page {
        pub const BEZEL: f32 = 10.0;
        pub const BAND: f32 = 48.0;
        pub const ROW: f32 = 36.0;
        pub const NAV: f32 = 240.0;
        pub const GAP: f32 = 8.0;
        pub const BODY_MAX: f32 = 1024.0;
    }
    pub mod scrollbar {
        pub const WIDTH: f32 = 4.0;
        pub const INSET: f32 = 4.0;
        pub const MIN_THUMB: f32 = 28.0;
    }
    pub mod code {
        pub const LINE: f32 = 20.0;
        pub const GUTTER: f32 = 48.0;
        pub const GUTTER_PAD: f32 = 16.0;
    }
    pub mod route {
        pub const HEIGHT: f32 = 36.0;
        pub const MIN_WIDTH: f32 = 224.0;
        pub const ICON: f32 = 20.0;
    }
    pub mod party {
        pub const ROW_COVER: f32 = 72.0;
        pub const COVER: f32 = 320.0;
        pub const COVER_CARD: f32 = 240.0;
        pub const ROW_FACE: f32 = 16.0;
    }
    pub mod empty {
        pub const MIN_HEIGHT_TALL: f32 = 380.0;
    }
    pub mod assist {
        pub const WIDTH: f32 = 512.0;
    }
    pub mod ask {
        pub const PAD_X: f32 = 20.0;
        pub const PAD_TOP: f32 = 16.0;
        pub const PAD_BOTTOM: f32 = 4.0;
    }
    pub mod profile {
        pub const COLUMN: f32 = 600.0;
        pub const PAGE_BOTTOM: f32 = 24.0;
        pub const CARD_ACTION_MARGIN: f32 = 28.0;
        pub const INFO_LABEL_GAP: f32 = 2.0;
        pub const SHELF_GAP: f32 = 8.0;
        pub const SHARED_GAP: f32 = 2.0;
        pub const SHARED_ROW_HEIGHT: f32 = 64.0;
        pub const SHARED_TILE: f32 = 44.0;
        pub const SHARED_TILE_RADIUS: f32 = 14.0;
        pub const STATUS_BONE: f32 = 144.0;
        pub const ME_AVATAR: f32 = 72.0;
        pub const INFO_AVATAR: f32 = 32.0;
        pub const ME_AVATAR_GAP: f32 = 14.0;
        pub const CARD_ACTION_ICON: f32 = 22.0;
        pub const INFO_PAD_V: f32 = 10.0;
    }
    pub mod field {
        pub const FOOTER_GAP: f32 = 8.0;
        pub const CLEAR: f32 = 20.0;
        pub const CLEAR_ICON: f32 = 12.0;
    }
    pub mod tool_capsule {
        pub const OUTPUT_MAX: f32 = 192.0;
    }
    pub mod trigger {
        pub const WIDE: f32 = 224.0;
        pub const PICK: f32 = 288.0;
        pub const DATE: f32 = 176.0;
        pub const NARROW: f32 = 128.0;
        pub const TIME: f32 = 144.0;
    }
    pub mod toast {
        pub const BORDER: f32 = 2.0;
        pub const BADGE: f32 = 40.0;
        pub const GLYPH: f32 = 22.0;
        pub const WIDTH: f32 = 360.0;
        pub const INSET: f32 = 20.0;
        pub const GAP: f32 = 12.0;
        pub const STEP: f32 = 0.1;
        pub const LIMIT: f32 = 3.0;
        pub const RISE: f32 = 1.5;
        pub const RING: f32 = 17.0;
        pub const MESSAGE: f32 = 0.68;
    }
    pub mod column {
        pub const ROW: f32 = 44.0;
        pub const FACE: f32 = 32.0;
    }
    pub mod tab_strip {
        pub const WIDTH: f32 = 132.0;
        pub const HEIGHT: f32 = 36.0;
        pub const GAP: f32 = 6.0;
        pub const RADIUS: f32 = 10.0;
        pub const CLOSE: f32 = 18.0;
        pub const RULE: f32 = 1.0;
    }
    pub mod browser {
        pub const PROGRESS: f32 = 2.0;
        pub const PROGRESS_MIN: f32 = 0.08;
    }
    pub mod terminal {
        pub const PAD: f32 = 8.0;
        pub const DIM: f32 = 0.7;
    }
    pub mod pass_card {
        pub const RADIUS: f32 = 10.0;
        pub const BAND_RADIUS: f32 = 5.0;
        pub const PAD: f32 = 4.0;
        pub const GAP: f32 = 2.0;
        pub const BAND_HEIGHT: f32 = 28.0;
        pub const STAMP: f32 = 20.0;
        pub const STAMP_RADIUS: f32 = 4.0;
        pub const STAT_HEIGHT: f32 = 20.0;
        pub const STAT_RADIUS: f32 = 4.0;
        pub const PERF: f32 = 8.0;
        pub const NOTCH: f32 = 4.5;
        pub const DASH: f32 = 2.0;
        pub const DASH_GAP: f32 = 3.0;
        pub const BEE_ROW: f32 = 20.0;
        pub const BEE_ICON: f32 = 14.0;
        pub const BEE_SLOTS: f32 = 6.0;
        pub const COLLAPSED: f32 = 38.0;
        pub const EXPANDED: f32 = 99.0;
        pub const IDLE_GRAY: f32 = 0.4;
        pub const STRIPE_PITCH: f32 = 14.0;
        pub const STRIPE_CYCLE: f32 = 0.24;
        pub const STRIPE_SLOW: f32 = 0.923;
        pub const STRIPE_ALPHA: f32 = 0.18;
        pub const BREATHE_PERIOD: f32 = 1.6;
        pub const BREATHE_DIM: f32 = 0.4;
    }
    pub mod maker {
        pub const COLUMN: f32 = 720.0;
        pub const HERO_MARK: f32 = 112.0;
        pub const SHINE_PERIOD: f32 = 1.6;
        pub const SHINE_BAND: f32 = 0.32;
        pub const LAUNCH_SECS: f32 = 0.62;
        pub const LAUNCH_BOUNCE: f32 = 0.28;
        pub const LAUNCH_JET_SECS: f32 = 0.42;
        pub const BUBBLE_MAX_RATIO: f32 = 0.85;
        pub const BUBBLE_FOLD_LINES: f32 = 10.0;
        pub const BUBBLE_FOLD_CHARS: f32 = 600.0;
        pub const DREAM_PAD_X: f32 = 16.0;
        pub const DREAM_PAD_Y: f32 = 10.0;
        pub const DREAM_BLEED: f32 = 20.0;
        pub const DREAM_SCALE_MIN: f32 = 0.12;
        pub const DREAM_CURSOR: f32 = 5.5;
        pub const DREAM_STREAM_CPS: f32 = 180.0;
        pub const DREAM_DOTS_FPS: f32 = 24.0;
        pub const ELBOW_WIDTH: f32 = 16.0;
        pub const SPOTLIGHT_ENTER: f32 = 0.22;
        pub const SPOTLIGHT_EXIT: f32 = 0.16;
        pub const TOOL_DETAIL_MAX: f32 = 220.0;
        pub const DIFF_GUTTER: f32 = 32.0;
        pub const DIFF_WASH: f32 = 0.1;
        pub const MOUND_FULL_HEIGHT: f32 = 152.0;
        pub const MOUND_ENTER: f32 = 0.3;
        pub const MOUND_EXIT: f32 = 0.62;
        pub const MOUND_OMEGA: f32 = 15.5;
        pub const MOUND_ZETA: f32 = 0.78;
        pub const PARTICLE_TOOL_SECS: f32 = 0.13;
        pub const PARTICLE_THINK_SECS: f32 = 0.2;
        pub const REVEAL_MAX_SECS: f32 = 0.7;
        pub const RAIL_WIDTH: f32 = 28.0;
        pub const RAIL_TICK: f32 = 2.0;
        pub const RAIL_TICK_REST: f32 = 6.0;
        pub const RAIL_TICK_ACTIVE: f32 = 9.5;
        pub const RAIL_TICK_PEAK: f32 = 22.0;
        pub const RAIL_IDLE_ALPHA: f32 = 0.42;
        pub const RAIL_IDLE_DELAY: f32 = 2.0;
        pub const COMPOSER_SHELF_HEIGHT: f32 = 32.0;
        pub const COMPOSER_RADIUS: f32 = 14.0;
        pub const COMPOSER_ACTION: f32 = 24.0;
        pub const COMPOSER_ATTACH: f32 = 56.0;
        pub const COMPOSER_METER_HEIGHT: f32 = 4.0;
        pub const HAND_PAD: f32 = 6.0;
        pub const HAND_HEADER: f32 = 38.0;
        pub const HAND_PERF: f32 = 14.0;
        pub const HAND_WIDTH: f32 = 310.0;
        pub const HAND_WIDE: f32 = 440.0;
        pub const HAND_DODGE: f32 = 34.0;
        pub const JUMP_LATEST: f32 = 28.0;
    }
}

/// 平滑圆角（corner 段）：SMOOTHING 是 Figma corner smoothing（geometry::corner::smooth_rect）；SQUIRCLE 把 CSS squircle 半径换成同轮廓的平滑角半径（geometry::corner::squircle）
pub mod corner {
    pub const SMOOTHING: f32 = 0.6;
    pub const SQUIRCLE: f32 = 0.565;
}

/// 对话页的两道软边（subpage 段的页顶软边与 edgeBlur 段下端的承托，与 --subpage-edge-* / --edge-blur-* 同值）；SUBPAGE_EDGE_CURVE 是页顶软边底色的缓出
pub mod edge {
    pub const SUBPAGE_EDGE_FADE: f32 = 28.0;
    pub const EDGE_BLUR_BAR_EXTRA: f32 = 8.0;
    pub const EDGE_BLUR_LIST: f32 = 14.0;
    pub const EDGE_BLUR_TEXT: f32 = 40.0;
    pub const SUBPAGE_EDGE_CURVE: &[f32] = &[1.0, 0.983, 0.941, 0.847, 0.689, 0.483, 0.286, 0.136, 0.053, 0.027, 0.0];
}

/// 气泡几何与节奏（bubble 段，大端密度在 big.yaml 按叶覆写）；tail 是私聊的楔（起点 + 三次贝塞尔，以单行胶囊高 H 为单位）
pub mod bubble {
    pub const CORNER_SMOOTHING: f32 = 0.6;
    pub const SKIN_LIT: f32 = 1.29;
    pub const SKIN_EDGE: f32 = 0.62;
    pub const TAIL_FILLET: f32 = 0.05;
    pub const MIN_INSET: f32 = 56.0;
    pub const CORNER_RADIUS: f32 = 17.0;
    pub const JOIN_RADIUS: f32 = 6.0;
    pub const PADDING_H: f32 = 12.0;
    pub const PADDING_V: f32 = 7.0;
    pub const MIN_WIDTH: f32 = 48.0;
    pub const STACK_SPACING: f32 = 3.0;
    pub const GROUP_SPACING: f32 = 4.0;
    pub mod tail {
        pub const START: [f32; 2] = [0.0038, 0.0];
        pub const CUBICS: &[[f32; 6]] = &[[0.0, 0.0231, 0.0038, 0.0615, 0.0077, 0.0846], [0.0115, 0.1269, 0.0462, 0.1177, 0.0846, 0.1423], [0.1, 0.1485, 0.1038, 0.1931, 0.0592, 0.1762], [-0.0038, 0.1769, -0.1077, 0.1423, -0.1962, 0.0577], [-0.2154, 0.0346, -0.2308, -0.0038, -0.2923, 0.0]];
    }
}

/// iOS 静态角标（CCCountBadge 烤的那枚玻璃，glass 段末组 + 强调玻璃的 prominentOpacity）：结构渐变、沿边一线高光（斜面 · 光照 · 静止光源方向）与形外轻阴影；增强对比度时的实线描边（outlineWidth · outlineOpacity）
pub mod glass {
    pub const PROMINENT_OPACITY: f32 = 0.92;
    pub const BEVEL_WIDTH: f32 = 2.0;
    pub const BEVEL_HEIGHT: f32 = 1.0;
    pub const GRADIENT_TOP: f32 = 0.05;
    pub const GRADIENT_BOTTOM: f32 = 0.015;
    pub const LIGHT_INTENSITY: f32 = 0.36;
    pub const SHININESS: f32 = 32.0;
    pub const AMBIENT: f32 = 0.16;
    pub const LIGHT_REST_X: f32 = -0.8;
    pub const LIGHT_REST_Y: f32 = -1.4;
    pub const SHADOW_OPACITY: f32 = 0.1;
    pub const SHADOW_RADIUS: f32 = 16.0;
    pub const SHADOW_Y: f32 = 5.0;
    pub const OUTLINE_WIDTH: f32 = 1.0;
    pub const OUTLINE_OPACITY: f32 = 0.6;
}

/// 删除消息的粉尘：算法与数照 Telegram-iOS 的 DustEffect——粒的边长、初速、重力、效果时间倍率、寿命与淡出、起飞窗，一批的粒数上限（常规 · 低端机），起飞窗扫过与行让位的时长；与 iOS CellDustTokens、web DUST 同名同值，长度单位 px，粒数是 u32，秒数带 _SECONDS 后缀
pub mod dust {
    pub const PITCH: f32 = 1.0;
    pub const SPEED_MIN: f32 = 0.1;
    pub const SPEED_MAX: f32 = 0.2;
    pub const SPEED_SCALE: f32 = 420.0;
    pub const GRAVITY: f32 = 120.0;
    pub const TIME_SCALE: f32 = 2.0;
    pub const LIFETIME_MIN: f32 = 0.7;
    pub const LIFETIME_MAX: f32 = 1.5;
    pub const FADE: f32 = 0.3;
    pub const SWEEP_WINDOW: f32 = 0.8;
    pub const MAX_HEIGHT: f32 = 1800.0;
    pub const MAX_PARTICLES: u32 = 120000;
    pub const MAX_PARTICLES_LOW: u32 = 30000;
    pub const SWEEP_SECONDS: f32 = 0.8;
    pub const COLLAPSE_SECONDS: f32 = 0.8;
}

