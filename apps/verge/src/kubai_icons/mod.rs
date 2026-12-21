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

pub use data::KubaiLineIcon;
pub use element::{KubaiSidebarIcons, SidebarIconSlot, kubai_line_icon};
