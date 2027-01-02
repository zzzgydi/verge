// [INPUT]: 依赖 foundation、geometry、primitives、effects；依赖每个组件一个子模块。
// [OUTPUT]: 提供每个组件一个子模块。公开类型由 crate 根转出；paper、prefs（设置的版面原语）与 privacy（隐私模式的开关与面纱）整模块经 crate 根转出。window_bar 出拖窗的唯一实现 drag_region 与窗头 WindowBar。
// [POS]: cell-ui 的通用组件层。每件是 web ui/web/src/ui 一件原语的 GPUI 同形物。组件只认数据与回调，不认识可爱信、名册与网络。组件之间可以互相组合。chat 与 viewer 两个领域组合件建在它之上。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 通用组件：每件一个模块，与 web ui/ 一一对应。

pub(crate) mod aim;
pub(crate) mod avatar;
pub(crate) mod badge;
pub(crate) mod brand_tile;
pub(crate) mod button;
pub(crate) mod caret;
pub(crate) mod cell_logo;
pub(crate) mod chat_header_card;
pub(crate) mod count_badge;
pub(crate) mod dashboard_panel;
pub(crate) mod directory;
pub(crate) mod empty;
pub(crate) mod fixed_list;
pub(crate) mod flag;
pub(crate) mod glass_tile;
pub(crate) mod group_card;
pub(crate) mod input;
pub(crate) mod lamp;
pub(crate) mod listing_row;
pub(crate) mod membership_pass_card;
pub(crate) mod menu;
pub(crate) mod message_row;
pub(crate) mod modal;
pub(crate) mod nav_rail;
pub(crate) mod option_row;
pub(crate) mod page;
pub(crate) mod pane;
pub(crate) mod panel;
pub mod paper;
pub mod pass_band;
pub(crate) mod pass_card;
pub(crate) mod phone_field;
pub(crate) mod plan_coin;
pub(crate) mod popover;
pub mod prefs;
pub mod privacy;
pub(crate) mod remote_image;
pub(crate) mod ripple;
pub(crate) mod scroll;
pub(crate) mod search;
pub(crate) mod segmented;
pub(crate) mod select;
pub(crate) mod settings;
pub(crate) mod shared_items;
pub(crate) mod sidebar_button;
pub(crate) mod skeleton;
pub(crate) mod splitter;
pub(crate) mod cell_unit;
pub(crate) mod switch;
pub(crate) mod tab_bar;
pub(crate) mod tag;
pub(crate) mod text_field;
pub(crate) mod ticket;
pub(crate) mod tip;
pub(crate) mod toast;
pub(crate) mod window_bar;
