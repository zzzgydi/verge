// [INPUT]: 依赖 gpui-kit 的 Bounds、WeakEntity；依赖子模块 layout、chrome、slider。
// [OUTPUT]: 提供 Rect、MediaAnchor、Anchor、rect、anchor_bounds、anchor_radii，转出 layout、chrome、slider 的公开件。
// [POS]: cell-ui 的媒体查看器一族，属领域组合层。它只画查看器与控件，不认识媒体地址、下载与播放器。它与表单 Modal 完全分离。chat 的 MediaAlbum 登记活锚点，宿主 cell-desktop 的 viewer 读锚点做开合过渡。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 媒体查看器的几何、黑玻璃件与三层轨。

use gpui_kit::*;

mod chrome;
mod layout;
mod slider;

pub use chrome::{
    backdrop, bottom_bar, card, center, center_button, center_spinner,
    chrome_button, content, control, counter, edge, filmstrip, key_tip, layer, named, notice,
    overlay, pill, progress, stage_fill, surface, text_control, top_right, volume,
};
pub use layout::{bar_rect, clock, compact, remaining};
pub use slider::{SliderLook, ViewerSlider};

/// 盒：左、上、宽、高，逻辑像素。
pub type Rect = [f32; 4];

/// 实体只由缩略图的 keyed state 持有；viewer 保留弱引用，虚拟卸载后不能回旧坐标。
#[derive(Default)]
pub struct MediaAnchor {
    pub bounds: Option<Rect>,
    pub radii: [f32; 4],
}
/// 活锚点的弱引用：缩略图卸载后升不上来。
pub type Anchor = WeakEntity<MediaAnchor>;

/// GPUI 的盒换成 Rect。
pub fn rect(bounds: Bounds<Pixels>) -> Rect {
    [
        bounds.origin.x.into(),
        bounds.origin.y.into(),
        bounds.size.width.into(),
        bounds.size.height.into(),
    ]
}

/// 锚点此刻的盒；缩略图已卸载即 None。
pub fn anchor_bounds(anchor: &Anchor, cx: &App) -> Option<Rect> {
    anchor.upgrade().and_then(|a| a.read(cx).bounds)
}

/// 锚点此刻的四角半径；缩略图已卸载即 None。
pub fn anchor_radii(anchor: &Anchor, cx: &App) -> Option<[f32; 4]> {
    anchor
        .upgrade()
        .and_then(|a| a.read(cx).bounds.map(|_| a.read(cx).radii))
}
