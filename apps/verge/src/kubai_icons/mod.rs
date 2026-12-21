//! Production Kubai Line monochrome multi-part micro-motion icons for GPUI.
//!
//! Icon definitions (`data.rs`) and line motion equations (`motion.rs`, `render.rs`)
//! are ported from Kubai Icons (`https://github.com/kubai087/kubai-icons`,
//! `icons-line/`, `packages/core`, `packages/swift`) under the MIT License:
//!
//! Copyright (c) 2026 Kubai087 and the Kubai Icons contributors.

pub mod data;
pub mod element;
pub mod motion;
pub mod render;
pub mod schema;

pub use data::{KUBAI_ASSET_PATHS, KubaiLineIcon, resolve_asset_path};
pub use element::{
    KubaiIconSlot, KubaiIcons, ProxyGroupActionSlot, ToolbarIconSlot, attach_kubai_button_icon,
    kubai_button_content, kubai_hover_wrap, kubai_line_icon,
};
pub use render::build_static_svg;
pub use schema::DEFAULT_STROKE_WIDTH;
