// [INPUT]: 依赖同级子模块 ext（TwExt、TwSurfaceExt）与 builders（布局、交互、发丝线、分割列表与字行构造器）。
// [OUTPUT]: 统一转出 Tailwind-for-GPUI 全部公开原语，供 crate 根与 prelude 单入口导出。
// [POS]: primitives 层的声明式 UI 组合原语模块入口（Tailwind 原子修饰思想 × Cell 设计系统令牌），零运行时开销（全部 #[inline]），与既有 Surface/skin/tokens 严格同源。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! Tailwind-for-GPUI 声明式设计系统原语：零开销原子修饰、超椭圆面快捷方式、弹性布局与分割列表构造器。

mod builders;
mod ext;

pub use builders::{
    center, center_col, center_sq, click_center_sq, click_col, click_row, col, col_full,
    divided_col, faint_label, grow_col, grow_col_gap, grow_row, hrule,
    hrule_subtle, hrule_subtle_inset, hstack, label, muted_label, render_gradient_name, row, row_between, row_between_gap, row_full, spacer, tone_label, trunc_label, vstack, vstack_full, wrap_row,
};
pub use ext::{TwExt, TwSurfaceExt};

pub use crate::foundation::tokens::style::{self, TypeStyle};
