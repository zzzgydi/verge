// [INPUT]: 依赖 gpui-kit（gpui 的 App、Hsla、Rgba、WindowAppearance，component 的 Theme、ThemeMode），foundation::palette 与 foundation::tokens 的令牌，foundation::typeface 的 set_language、family 与 MONO。
// [OUTPUT]: 提供 set_language、sync、is_dark、ink、ink_alpha、mix。sync是按窗口明暗切 gpui-kit 的主题并铺上 Cell 色、此刻的界面字族与等宽字族。set_language装界面语言并让主题换界面字族。ink是令牌 → 此刻的 Hsla。ink_alpha是同色改不透明度。mix是web color-mix 的 sRGB 插值。
// [POS]: foundation 层的取色入口：明暗的唯一真相是 gpui-kit的 Theme.mode，本 crate的组件与宿主一律经 ink 取色。gpui-kit 自带的件（输入框、菜单、滚动条、骨架）也穿上同一份令牌，桌面不另有一套配色：选区取蜂蜜 selection，滚动条拇指取 scrollbar · scrollbar-hover，角取 radius::MD 与 radius::LG（CellCode 输入面与菜单的角）。编辑器自带的光标调成看不见，光标由 components::caret 画。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 取色：令牌按此刻明暗落成颜色，并把 Cell 色铺进 gpui-kit 主题。

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Hsla, Rgba, WindowAppearance, px, rgba};

use crate::foundation::{Tone, palette as c, tokens, typeface};

/// 此刻是不是暗色（gpui-kit 的 Theme.mode 是唯一真相）
pub fn is_dark(cx: &App) -> bool {
    Theme::global(cx).is_dark()
}

/// 令牌 → 此刻明暗下的颜色
pub fn ink(t: Tone, cx: &App) -> Hsla {
    rgba(t.of(is_dark(cx))).into()
}

/// 同一个令牌色、另给不透明度（悬停叠层、淡底）
pub fn ink_alpha(t: Tone, alpha: f32, cx: &App) -> Hsla {
    let mut h = ink(t, cx);
    h.a *= alpha;
    h
}

/// color-mix(in srgb, a, b t)：两色按 sRGB 线性插值（t = b 的占比），alpha 同插
pub fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (x, y): (Rgba, Rgba) = (a.into(), b.into());
    let l = |p: f32, q: f32| p + (q - p) * t;
    Rgba {
        r: l(x.r, y.r),
        g: l(x.g, y.g),
        b: l(x.b, y.b),
        a: l(x.a, y.a),
    }
    .into()
}

/// 装界面语言：定界面字族（见 typeface），已铺好的主题随之换字族。宿主开窗前调一次，换语言再调
pub fn set_language(lang: &str, cx: &mut App) {
    typeface::set_language(lang, cx);
    if cx.has_global::<Theme>() {
        let family = typeface::family(cx);
        Theme::update(cx, |th| th.font_family = family);
    }
}

/// 按窗口明暗切主题，再把 Cell 的语义色铺进 gpui-kit 的主题（它的输入框、菜单、滚动条与骨架因此同色）
pub fn sync(appearance: WindowAppearance, cx: &mut App) {
    let dark = matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    if !cx.has_global::<Theme>() || Theme::global(cx).is_dark() != dark {
        Theme::change(mode, None, cx);
    }
    let k = |t: Tone| -> Hsla { rgba(t.of(dark)).into() };
    let family = typeface::family(cx);
    Theme::update(cx, |th| {
        // gpui-kit 的提示与搜索框显式写 Theme.font_family：与窗口根同一个界面字族。等宽字族恒是 Google Sans Code：代码块与代码面经 mono_font_family 取，不落 gpui-kit 的缺省等宽
        th.font_family = family;
        th.mono_font_family = typeface::MONO.into();
        th.background = k(c::BACKGROUND);
        th.foreground = k(c::FOREGROUND);
        th.border = k(c::BORDER);
        th.input = k(c::FIELD_BORDER);
        th.ring = k(c::RING);
        // 编辑器自带的光标让位给 components::caret 的光标动画：alpha 为 0 会被 gpui-kit 当成「未设」补回前景色，故取一个看不见的最小不透明度
        th.caret = Hsla {
            a: f32::MIN_POSITIVE,
            ..k(c::PRIMARY)
        };
        th.primary = k(c::PRIMARY);
        th.primary_hover = k(c::PRIMARY_HOVER);
        th.primary_active = k(c::PRIMARY_PRESSED);
        th.primary_foreground = k(c::PRIMARY_FOREGROUND);
        th.secondary = k(c::SECONDARY);
        th.secondary_hover = k(c::ACCENT);
        th.secondary_active = k(c::SECONDARY);
        th.secondary_foreground = k(c::FOREGROUND);
        th.muted = k(c::MUTED);
        th.muted_foreground = k(c::MUTED_FOREGROUND);
        th.accent = k(c::ACCENT);
        th.accent_foreground = k(c::FOREGROUND);
        th.popover = k(c::POPOVER);
        th.popover_foreground = k(c::FOREGROUND);
        th.danger = k(c::DESTRUCTIVE);
        th.danger_foreground = k(c::DESTRUCTIVE_FOREGROUND);
        th.sidebar = k(c::WINDOW);
        th.sidebar_foreground = k(c::SIDEBAR_FOREGROUND);
        th.sidebar_accent = k(c::SIDEBAR_SELECTED);
        th.sidebar_accent_foreground = k(c::SIDEBAR_ACCENT_FOREGROUND);
        th.sidebar_border = k(c::SIDEBAR_BORDER);
        th.list_hover = k(c::ACCENT);
        th.list_active = k(c::SECONDARY);
        th.skeleton = k(c::MUTED);
        // 文字选区取蜂蜜（CellCode selection，颜色律里兴奋色的一种用途）
        th.selection = k(c::SELECTION);
        // 滚动条（CellCode scrollbar 三态）：轨不铺底，拇指常态极淡、悬停微显；gpui-kit 没有拖拽态，scrollbar-active 留给自绘的件
        th.scrollbar = Hsla::transparent_black();
        th.scrollbar_thumb = k(c::SCROLLBAR);
        th.scrollbar_thumb_hover = k(c::SCROLLBAR_HOVER);
        // 缺省字号取 style::BASE。圆角照 CellCode：输入面 radius.md 6，菜单与大件 radius.lg 10
        th.font_size = px(tokens::style::BASE.size);
        th.radius = px(tokens::radius::MD);
        th.radius_lg = px(tokens::radius::LG);
    });
}
