//! [INPUT]: 依赖 gpui 的 PaintPixelImage；父模块的 build_pipeline_state 与图集 MetalAtlas；shaders.metal 末尾的 pixel_image 一节
//! [OUTPUT]: 提供 PixelImageRenderer（new、draw）
//! [POS]: [bees] 像素化图片的 Metal 实现（scene 的 PaintPixelImage，同序相邻的合成一批）。
//!        没有缓冲要缓存：图在 sprite 图集里，每枚只交一块 160 字节的参数（10 个 float4）并挂上它所在的图集纹理。
//!        一枚一次四顶点的三角带：顶点按仿射把局部矩形换到设备像素，片元把纹素坐标吸到格心、四点取均值、可量化色阶，
//!        再乘局部圆角的覆盖率、透明度与圆角内容遮罩。混合与彩图（polychrome sprite）同一组因子，直接画在帧上。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use super::*;
use gpui::PaintPixelImage;

/// 与 shaders.metal 的 PixelImageUniform 逐字段同布局（10 个 float4）
#[repr(C)]
struct PixelImageUniform {
    /// 局部矩形 x · y · 宽 · 高（局部单位）
    rect: [f32; 4],
    /// 仿射的 2×2，行主序 m00 · m01 · m10 · m11（x' = m00·x + m01·y）
    rotation_scale: [f32; 4],
    /// 平移 x · y（设备像素）· 帧宽 · 帧高
    translation: [f32; 4],
    /// 图在图集里的块 x · y · 宽 · 高（纹素）
    tile: [f32; 4],
    /// 图集宽 · 高 · 格宽 · 格高（纹素）
    atlas: [f32; 4],
    /// 色阶（0 即不量化）· 角半径（局部单位）· 角形 K · 透明度
    style: [f32; 4],
    /// 裁剪框 x0 · y0 · x1 · y1（设备像素）
    clip: [f32; 4],
    /// 圆角内容遮罩的框 x · y · 宽 · 高（设备像素）
    mask_bounds: [f32; 4],
    /// 圆角内容遮罩的四角，与 Corners 同序：左上 · 右上 · 右下 · 左下；全 0 即没有遮罩
    mask_radii: [f32; 4],
    /// 遮罩的 K · 灰度（0 或 1）· 留空 · 留空
    mask_style: [f32; 4],
}

pub(super) struct PixelImageRenderer {
    pipeline: metal::RenderPipelineState,
}

impl PixelImageRenderer {
    pub(super) fn new(device: &metal::DeviceRef, library: &metal::LibraryRef) -> Self {
        Self {
            pipeline: build_pipeline_state(
                device,
                library,
                "pixel_images",
                "pixel_image_vertex",
                "pixel_image_fragment",
                MTLPixelFormat::BGRA8Unorm,
            ),
        }
    }

    /// 在帧上的编码器里画一批像素图：逐枚换参数与图集纹理
    pub(super) fn draw(
        &self,
        batch: &[PaintPixelImage],
        atlas: &MetalAtlas,
        viewport_size: Size<DevicePixels>,
        encoder: &metal::RenderCommandEncoderRef,
    ) {
        encoder.set_render_pipeline_state(&self.pipeline);
        for paint in batch {
            let clip = paint.bounds.intersect(&paint.content_mask.bounds);
            if paint.opacity <= 0.0 || clip.is_empty() {
                continue;
            }
            let Some(texture) = atlas.metal_texture(paint.tile.texture_id) else {
                continue;
            };
            let uniform = uniform(paint, [texture.width() as f32, texture.height() as f32], clip, viewport_size);
            let bytes = mem::size_of_val(&uniform) as u64;
            let data = &uniform as *const PixelImageUniform as *const c_void;
            encoder.set_vertex_bytes(0, bytes, data);
            encoder.set_fragment_bytes(0, bytes, data);
            encoder.set_fragment_texture(0, Some(&texture));
            encoder.draw_primitives(metal::MTLPrimitiveType::TriangleStrip, 0, 4);
        }
    }
}

fn uniform(paint: &PaintPixelImage, atlas_size: [f32; 2], clip: Bounds<ScaledPixels>, viewport_size: Size<DevicePixels>) -> PixelImageUniform {
    let [[m00, m01], [m10, m11]] = paint.transform.rotation_scale;
    let [tx, ty] = paint.transform.translation;
    let tile = paint.tile.bounds;
    let mask = &paint.corner_mask;
    PixelImageUniform {
        rect: [paint.rect.origin.x, paint.rect.origin.y, paint.rect.size.width, paint.rect.size.height],
        rotation_scale: [m00, m01, m10, m11],
        translation: [tx, ty, viewport_size.width.0 as f32, viewport_size.height.0 as f32],
        tile: [tile.origin.x.0 as f32, tile.origin.y.0 as f32, tile.size.width.0 as f32, tile.size.height.0 as f32],
        atlas: [atlas_size[0], atlas_size[1], paint.cell[0], paint.cell[1]],
        style: [paint.levels, paint.corner_radius, paint.corner_shape, paint.opacity.clamp(0.0, 1.0)],
        clip: [clip.origin.x.0, clip.origin.y.0, clip.origin.x.0 + clip.size.width.0, clip.origin.y.0 + clip.size.height.0],
        mask_bounds: [mask.bounds.origin.x.0, mask.bounds.origin.y.0, mask.bounds.size.width.0, mask.bounds.size.height.0],
        mask_radii: [
            mask.corner_radii.top_left.0,
            mask.corner_radii.top_right.0,
            mask.corner_radii.bottom_right.0,
            mask.corner_radii.bottom_left.0,
        ],
        mask_style: [mask.corner_shape, if paint.grayscale { 1.0 } else { 0.0 }, 0.0, 0.0],
    }
}
