//! [bees] 等高线地形飞越的 Metal 实现（scene 的 PaintTerrain，同序相邻的合成一批）。
//!
//! 没有缓冲要缓存：网格由顶点号与实例号现算，噪声地貌在顶点着色器里现算，每枚只交一块参数。
//! 一枚一次 draw_primitives_instanced：三角带一行 2 × (列 / 步长 + 1) 个顶点，实例数是行数。
//! 实例从最远一行画到最近一行：相机只朝 +z 看，近行盖住远行，地面不透明，于是不要深度缓冲。
//! 片元按逐像素高度画等高线，自己抗锯齿，乘元素透明度以预乘 over 直接画在帧上，不借 MSAA 中间纹理。
//! 参数是 gpui 的 Terrain（17 个 float4）加视口与裁剪两个 float4，着色器在 shaders.metal 末尾的同名一节，两侧逐字段同布局。

use super::*;
use gpui::{PaintTerrain, Terrain};

#[repr(C)]
struct TerrainFrame {
    terrain: Terrain,
    /// 地形视口（设备像素）x · y · 宽 · 高
    view: [f32; 4],
    /// 裁剪框（设备像素）x0 · y0 · x1 · y1
    clip: [f32; 4],
    /// 帧的视口宽 · 高 · 透明度 · 留空
    frame: [f32; 4],
}

pub(super) struct TerrainRenderer {
    pipeline: metal::RenderPipelineState,
}

impl TerrainRenderer {
    pub(super) fn new(device: &metal::DeviceRef, library: &metal::LibraryRef) -> Self {
        Self { pipeline: build_terrain_pipeline_state(device, library) }
    }

    /// 在帧上的编码器里画一批地形
    pub(super) fn draw(&self, batch: &[PaintTerrain], viewport_size: Size<DevicePixels>, encoder: &metal::RenderCommandEncoderRef) {
        encoder.set_render_pipeline_state(&self.pipeline);
        for paint in batch {
            let clip = paint.bounds.intersect(&paint.content_mask.bounds);
            if paint.opacity <= 0.0 || clip.is_empty() {
                continue;
            }
            let [columns, rows, stride, _] = paint.terrain.grid;
            let stride = stride.max(1);
            let strip = 2 * ((columns + stride - 1) / stride + 1);
            let instances = (rows + stride - 1) / stride;
            if strip <= 0 || instances <= 0 {
                continue;
            }
            let frame = TerrainFrame {
                terrain: paint.terrain,
                view: [paint.bounds.origin.x.0, paint.bounds.origin.y.0, paint.bounds.size.width.0, paint.bounds.size.height.0],
                clip: [clip.origin.x.0, clip.origin.y.0, clip.origin.x.0 + clip.size.width.0, clip.origin.y.0 + clip.size.height.0],
                frame: [viewport_size.width.0 as f32, viewport_size.height.0 as f32, paint.opacity.clamp(0.0, 1.0), 0.0],
            };
            let bytes = mem::size_of_val(&frame) as u64;
            let data = &frame as *const TerrainFrame as *const c_void;
            encoder.set_vertex_bytes(0, bytes, data);
            encoder.set_fragment_bytes(0, bytes, data);
            encoder.draw_primitives_instanced(metal::MTLPrimitiveType::TriangleStrip, 0, strip as u64, instances as u64);
        }
    }
}

/// 预乘 over：源色 one、目标 one − 源 alpha（与粒子的 Over 同一种）
fn build_terrain_pipeline_state(device: &metal::DeviceRef, library: &metal::LibraryRef) -> metal::RenderPipelineState {
    let vertex_fn = library.get_function("terrain_vertex", None).expect("error locating vertex function");
    let fragment_fn = library.get_function("terrain_fragment", None).expect("error locating fragment function");
    let descriptor = metal::RenderPipelineDescriptor::new();
    descriptor.set_label("terrain");
    descriptor.set_vertex_function(Some(vertex_fn.as_ref()));
    descriptor.set_fragment_function(Some(fragment_fn.as_ref()));
    let attachment = descriptor.color_attachments().object_at(0).unwrap();
    attachment.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
    attachment.set_blending_enabled(true);
    attachment.set_rgb_blend_operation(metal::MTLBlendOperation::Add);
    attachment.set_alpha_blend_operation(metal::MTLBlendOperation::Add);
    attachment.set_source_rgb_blend_factor(metal::MTLBlendFactor::One);
    attachment.set_source_alpha_blend_factor(metal::MTLBlendFactor::One);
    attachment.set_destination_rgb_blend_factor(metal::MTLBlendFactor::OneMinusSourceAlpha);
    attachment.set_destination_alpha_blend_factor(metal::MTLBlendFactor::OneMinusSourceAlpha);
    device.new_render_pipeline_state(&descriptor).expect("could not create render pipeline state")
}
