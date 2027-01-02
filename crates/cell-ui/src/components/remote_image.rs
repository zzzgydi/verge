// [INPUT]: 依赖 gpui-kit 的 div，primitives::picture 的 Picture、Clip、PictureRequest、request、layer，primitives::surface 的 Look、Rounding、SurfaceExt（底与圆角预裁同一条平滑圆角），foundation::theme 的 ink，foundation::palette 的 muted。
// [OUTPUT]: 提供 RemoteImage。它是一张定尺寸的网络图，含 picture、size、radius、clip。radius 是平滑圆角：底按路径画，图交管线按同一轮廓预裁。
// [POS]: components 层的通用网络图。路径是 muted 底、占位、真图淡入。头像走 Avatar。对话媒体走 MediaAlbum。封面、应用图标、卡片配图用它。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::{palette as c, theme::ink};
use crate::primitives::{
    picture::{self, Clip, Picture, PictureRequest},
    surface::{Look, Rounding, SurfaceExt},
};
use std::sync::Arc;

/// 定尺寸的网络图：铺底、占位、真图淡入，形交图片管线预裁。
#[derive(IntoElement)]
pub struct RemoteImage {
    picture: Option<Picture>,
    size: (f32, f32),
    radius: f32,
    clip: Option<Clip>,
}

impl RemoteImage {
    /// 一张宽 × 高（逻辑像素）的图，铺满裁中；没有图只铺底
    pub fn new(picture: Option<Picture>, width: f32, height: f32) -> Self {
        Self {
            picture,
            size: (width, height),
            radius: 0.,
            clip: None,
        }
    }
    /// 平滑圆角（令牌平滑度）：底与图同一条轮廓
    pub fn radius(mut self, r: f32) -> Self {
        self.radius = r;
        self
    }
    /// 任意形：管线把轮廓预裁进 alpha（平滑角、舷窗这类 GPUI 圆角画不出的形）
    pub fn clip(mut self, clip: Clip) -> Self {
        self.clip = Some(clip);
        self
    }
}

impl RenderOnce for RemoteImage {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (w, h) = self.size;
        let rounding = Rounding::squircle(self.radius);
        // 没给形就按圆角预裁；给了形（舷窗这类）底由形自己定，不铺
        let clip = self.clip.clone().or_else(|| {
            (self.radius > 0.).then(|| Clip {
                id: format!("smooth:{w}x{h}r{}", rounding.radii[0]).into(),
                outline: Arc::new(rounding.rect(w, h).outline()),
                even_odd: false,
            })
        });
        let look = if self.clip.is_some() {
            Look::new()
        } else {
            Look::new().fill(ink(c::MUTED, cx))
        };
        let base = div()
            .relative()
            .flex_none()
            .w(px(w))
            .h(px(h))
            .overflow_hidden();
        let layer = self.picture.map(|pic| {
            let id = format!("img:{}@{w}x{h}", pic.uri);
            let state = picture::request(
                &PictureRequest {
                    picture: pic,
                    size: self.size,
                    clip,
                },
                window,
                cx,
            );
            picture::layer(id, &state)
        });
        base.children(layer).surface(rounding, look)
    }
}
