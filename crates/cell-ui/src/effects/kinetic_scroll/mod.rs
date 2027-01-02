// [INPUT]: 依赖同级子模块 physics（滚动物理内核与控制器）与 view（GPUI 容器元素与浮动滚动条）
// [OUTPUT]: 导出 KineticScroll、KineticSurface 与 SurfaceFrame
// [POS]: effects::kinetic_scroll 的模块入口，聚合滚动物理与 GPUI 渲染壳，对外维持统一导出契约
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 桌面端一切纵向滚动面的轻阻尼滚动引擎与浮动滚动条。

mod physics;
mod view;

pub use physics::KineticScroll;
pub use view::{KineticSurface, SurfaceFrame};
