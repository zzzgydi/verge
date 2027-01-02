// [INPUT]: 依赖 gpui-kit 的 App、Global、Font、FontFeatures、FontFallbacks（from_fonts）、FontStyle，foundation::weight 的 REGULAR，foundation::tokens::style 的 SMALL_FEATURE，
//          cell-ui/fonts/ttf 的两枚 Cell Sans（Google Sans Flex + Noto Sans SC/KR）、两枚 Cell Sans Latin（同一副拉丁字，不含汉字与假名）与一枚 Google Sans Code（include_bytes）。
// [OUTPUT]: 提供 BRAND（Cell Sans）、LATIN（Cell Sans Latin）、MONO（Google Sans Code）、BRAND_MEDIUM（Cell Sans 中字重的字节，标注排字也用这一份）、set_language（装界面语言）、family（此刻的界面字族）、ui（窗口根的 Font，带后备字族）、
//           features（小字字形与等宽数字合成的特性表）、install_fonts。crate 根转出 install_fonts 与命名空间 typeface。
// [POS]: foundation 层的字体入口。界面语言定字族：ja 与 zh-Hant 首选 LATIN，汉字由系统的日文、繁体字族画，再后备 BRAND；其余语言用 BRAND。认界面语言，不认设备语言。
//        宿主开窗前调一次 install_fonts 与 theme::set_language，换语言再调 theme::set_language；主窗与登录窗的根都穿 ui(cx)。
//        theme::sync 把 family(cx) 写进 gpui-kit 主题的 font_family，把 MONO 写进 mono_font_family。字重不归这里。
//        后备字族只供字形，不动行框与基线：macOS 与 Windows 的行高、基线都取首选字族。macOS 上 Hiragino 比首选字重一档，由 gpui-pre-macos 的 open_type 选。
//        字号阶是整数 px：不做 size-adjust，渲染字号恒等于令牌字号（全部文字整数）。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 字体：随包字体装进 GPUI 的 text system，窗口根经 [`ui`] 按界面语言取界面字。
//!
//! 字节经 `include_bytes!` 进二进制、以借用交出：三平台同一条路，不解析路径，不读文件，不进堆。
//! 真相是 `cell-ui/fonts/ttf`。

use std::borrow::Cow;
use std::sync::{Arc, OnceLock};

use gpui_kit::{App, Font, FontFallbacks, FontFeatures, FontStyle, Global, SharedString};

use crate::foundation::{tokens::style::SMALL_FEATURE, weight};

/// 界面字族：Cell Sans（Google Sans Flex + Noto Sans SC/KR）
pub const BRAND: &str = "Cell Sans";

/// 只有拉丁字的 Cell Sans：字形、度量与特性同 [`BRAND`]，汉字与假名让给后备字族
pub const LATIN: &str = "Cell Sans Latin";

/// 等宽字族：随包 Google Sans Code。写进 gpui-kit 主题的 mono_font_family，代码块与查看器的代码面经它取。
pub const MONO: &str = "Google Sans Code";

const BRAND_REGULAR: &[u8] = include_bytes!("../../fonts/ttf/CellSans-Regular.ttf");
pub const BRAND_MEDIUM: &[u8] = include_bytes!("../../fonts/ttf/CellSans-Medium.ttf");
const LATIN_REGULAR: &[u8] = include_bytes!("../../fonts/ttf/CellSansLatin-Regular.ttf");
const LATIN_MEDIUM: &[u8] = include_bytes!("../../fonts/ttf/CellSansLatin-Medium.ttf");
const CODE_REGULAR: &[u8] = include_bytes!("../../fonts/ttf/GoogleSansCode-Regular.ttf");

/// 系统的日文与繁体字族
#[cfg(target_os = "macos")]
mod system {
    pub const JAPANESE: &str = "Hiragino Sans";
    pub const TRADITIONAL: &str = "PingFang TC";
}
#[cfg(target_os = "windows")]
mod system {
    pub const JAPANESE: &str = "Yu Gothic UI";
    pub const TRADITIONAL: &str = "Microsoft JhengHei UI";
}
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod system {
    pub const JAPANESE: &str = "Noto Sans CJK JP";
    pub const TRADITIONAL: &str = "Noto Sans CJK TC";
}

/// 汉字由谁画：None 是 Cell Sans 自带的，Some 是系统字族
#[derive(Clone, Copy, Default)]
struct Han(Option<&'static str>);

impl Global for Han {}

fn han(cx: &App) -> Option<&'static str> {
    cx.try_global::<Han>().copied().unwrap_or_default().0
}

/// 装界面语言（CCi18N 的语言码）。宿主经 `theme::set_language` 调
pub(crate) fn set_language(lang: &str, cx: &mut App) {
    cx.set_global(Han(match lang {
        "ja" => Some(system::JAPANESE),
        "zh-Hant" => Some(system::TRADITIONAL),
        _ => None,
    }));
}

/// 此刻的界面字族
pub fn family(cx: &App) -> SharedString {
    SharedString::new_static(if han(cx).is_some() { LATIN } else { BRAND })
}

/// 窗口根的字体：首选字族随界面语言，字重取 weight::REGULAR
pub fn ui(cx: &App) -> Font {
    Font {
        family: family(cx),
        features: FontFeatures::default(),
        // 系统字族缺的字（谚文、简体独有字）落 Cell Sans
        fallbacks: han(cx).map(|name| FontFallbacks::from_fonts(vec![name.to_owned(), BRAND.to_owned()])),
        weight: weight::REGULAR,
        style: FontStyle::Normal,
    }
}

/// 界面字的特性表：small 换拉丁字的小字字形，digits 开等宽数字。GPUI 整张替换特性表，所以两项一起给。
pub fn features(small: bool, digits: bool) -> FontFeatures {
    static TABLES: [OnceLock<FontFeatures>; 4] = [const { OnceLock::new() }; 4];
    TABLES[usize::from(small) * 2 + usize::from(digits)]
        .get_or_init(|| {
            let on = [(small, SMALL_FEATURE), (digits, "tnum")];
            FontFeatures(Arc::new(
                on.into_iter()
                    .filter(|(wanted, _)| *wanted)
                    .map(|(_, tag)| (tag.to_owned(), 1))
                    .collect(),
            ))
        })
        .clone()
}

/// 把随包字体（Cell Sans、Cell Sans Latin 与 Google Sans Code）装进 text system。失败时答人读的原因，由宿主记日志，界面落 GPUI 的回退字体栈。
pub fn install_fonts(cx: &App) -> Result<(), String> {
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(BRAND_REGULAR),
            Cow::Borrowed(BRAND_MEDIUM),
            Cow::Borrowed(LATIN_REGULAR),
            Cow::Borrowed(LATIN_MEDIUM),
            Cow::Borrowed(CODE_REGULAR),
        ])
        .map_err(|err| err.to_string())
}
