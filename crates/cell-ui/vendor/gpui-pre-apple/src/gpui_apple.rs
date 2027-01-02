#![cfg(target_os = "macos")]
// [cell] 作为路径依赖时 rustc 不再压低外部 crate 的告警；上游对 cocoa 的弃用告警在这里收声
#![allow(deprecated)]
//! Shared Apple platform support for GPUI.
//!
//! This crate contains the Metal renderer and GPU resource management shared
//! by GPUI's Apple platform backends.

mod metal_atlas;
pub mod metal_renderer;
