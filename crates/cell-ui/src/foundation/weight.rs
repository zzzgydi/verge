// [INPUT]: 依赖 gpui-kit 的 FontWeight 与 foundation::tokens 的 weight（令牌源 fontWeight，400 · 500）。
// [OUTPUT]: 提供五端统一的两档字重常量 REGULAR（400）与 MEDIUM（500），经 crate 根转出为命名空间 weight。
// [POS]: foundation 层的唯一字重入口。组件与宿主只取 weight::REGULAR 与 weight::MEDIUM，不写 FontWeight 字面档与数字（token-weight-rust 闸）。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 字重：五端统一令牌 fontWeight 的两档（400 · 500），包成 GPUI 的 [`FontWeight`]。

use gpui_kit::FontWeight;

use crate::foundation::tokens;

/// 界面与品牌正文字重（fontWeight.regular，400）
pub const REGULAR: FontWeight = FontWeight(tokens::weight::REGULAR);

/// 界面与品牌强调字重（fontWeight.medium，500）
pub const MEDIUM: FontWeight = FontWeight(tokens::weight::MEDIUM);
