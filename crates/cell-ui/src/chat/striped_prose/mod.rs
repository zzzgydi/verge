// [INPUT]: 依赖同级子模块 bands（512px 分带切分与区间重映射）、cache（两代全局整形缓存）与 element（视口裁剪元素与绘制入口）
// [OUTPUT]: 导出 ROW_BAND_HEIGHT_PX，向 chat 模块提供 should_stripe 与 paint_striped_prose
// [POS]: chat::striped_prose 的模块入口，对外维持统一的分带常量与绘制契约
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 超长对话正文的 512px 垂直分带与整形缓存。

mod bands;
mod cache;
mod element;

pub use bands::ROW_BAND_HEIGHT_PX;
pub(super) use bands::should_stripe;
pub(super) use element::paint_striped_prose;
