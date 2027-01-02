// [INPUT]: 依赖 foundation 与 geometry；依赖子模块 paint、surface、skin、soft_edge、fade、backdrop、picture、dsl。
// [OUTPUT]: 提供子模块 paint、surface、skin、soft_edge（滚动内容的软边）、fade、backdrop、picture、dsl（Tailwind-for-GPUI 原子修饰、超椭圆面快捷方式、布局与分割列表原语）。
// [POS]: cell-ui 的绘制与声明式组合原语层。它把 geometry 的轮廓交给 GPUI，给出面、皮、渐隐、背景模糊、动态图片与零开销 UI 组合原语的唯一画法。它只依赖 foundation 与 geometry。components 及以上只经它画面、贴图与布局组合。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 绘制与声明式组合原语：路径、面、皮、渐隐、背景模糊、动态图片接缝与 Tailwind-for-GPUI 原语。

pub(crate) mod backdrop;
pub mod dsl;
pub(crate) mod fade;
pub mod paint;
pub mod picture;
pub mod skin;
pub mod soft_edge;
pub(crate) mod surface;
