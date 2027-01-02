// [INPUT]: 依赖子模块 tone、palette_gen、tokens_gen、timing_gen、limits_gen、prices_gen、storage_gen、storage_env、covers_gen、theme、motion、access、asset_tables、rules、control、icons、flags、weight、typeface、layer、name_color。
// [OUTPUT]: 提供 Tone 与子模块 palette、tokens、timing、limits、prices、storage、storage_env、covers、theme、motion、access、rules（宿主内核的规则）、control、icons、flags（国旗的数据面）、weight（字重两档）、typeface（字体：可选的界面字、等宽字与品牌字）、layer（浮层次序）、name_color（五档会员名字颜色真相与渲染助手）。
// [POS]: cell-ui 的最底层。它只依赖 gpui-kit 与生成的令牌（access 在 macOS 另直调 AppKit），不依赖本 crate 的其它层。上面各层的色、数、动效、系统无障碍读数与图标都从这里取。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 基础层：令牌、取色、字重、动效、系统无障碍、控件档与图标。

mod tone;

pub use tone::Tone;

/// 与 web CSS 变量同名的语义色（生成物）。
#[path = "palette_gen.rs"]
#[rustfmt::skip]
pub mod palette;
/// 与 web tokens.css 同源的数（生成物）。
#[path = "tokens_gen.rs"]
#[rustfmt::skip]
pub mod tokens;
/// 活动封面库（生成物，ui/covers）：分类、每张的 id 与两档公开地址，与 web、iOS、Android 同序同 id。
#[path = "covers_gen.rs"]
#[rustfmt::skip]
pub mod covers;
/// 国旗的数据面：地区码 → 资源路径与字节（build.rs deflate 第 9 档压缩、按需解压），资源源与组件都从这里取。
pub(crate) mod flags;
/// 客户端执行的上限（生成物，architecture/truth/limits 的 ui 塔）：撰写的字数与张数、内存与 mmap 预算、解码边长。整数是 u64，小数是 f64。
#[path = "limits_gen.rs"]
#[rustfmt::skip]
pub mod limits;
/// 动作的积分单价（生成物，architecture/truth/prices）。
#[path = "prices_gen.rs"]
#[rustfmt::skip]
pub mod prices;
/// 对象存储的公开根（生成物，architecture/truth/storage）：prod 与 dev 两台主机。
#[path = "storage_gen.rs"]
#[rustfmt::skip]
pub mod storage;
/// 存储环境的接线座：宿主装一次，covers 经它取本环境的主机。
pub mod storage_env;
/// 交互的行为计时（生成物，architecture/truth/timing 的 ui 塔）：长按、提示、自动隐藏、防抖与守卫，整数毫秒。
#[path = "timing_gen.rs"]
#[rustfmt::skip]
pub mod timing;

pub(crate) mod access;
pub(crate) mod asset_tables;
pub(crate) mod control;
pub(crate) mod icons;
pub mod layer;
pub mod motion;
pub mod name_color;
pub mod rules;
pub mod theme;
pub mod typeface;
pub mod weight;
