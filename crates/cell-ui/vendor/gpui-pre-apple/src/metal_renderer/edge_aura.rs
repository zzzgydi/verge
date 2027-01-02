//! [cell] 浮卡贴边流光的 Metal 实现（scene 的 PaintEdgeAura，同序相邻的合成一批）。
//!
//! iOS 的 CCAura 把波前与贴边光画在一张全屏的舞台上；桌面只罩一张浮卡，所以一枚只画一个四顶点的三角带，盖住卡框外扩 outset 的一圈。
//! 片元逐像素现算卡的圆角距离场、贴边光带与一到两圈波前，自己抗锯齿，乘元素透明度以预乘 over 直接画在帧上，不借 MSAA 中间纹理。
//! 没有缓冲要缓存：一枚只交一块参数。参数是 gpui 的 EdgeAura（9 个 float4）加视口、裁剪与帧三个 float4，
//! 着色器在 shaders.metal 末尾的同名一节，两侧逐字段同布局。裁剪按设备像素的矩形丢弃，不读圆角内容遮罩。

use super::*;
use gpui::{EdgeAura, PaintEdgeAura};

#[repr(C)]
struct EdgeAuraFrame {
    aura: EdgeAura,
    /// 图元视口（设备像素，卡框外扩 outset）x · y · 宽 · 高
    view: [f32; 4],
    /// 裁剪框（设备像素）x0 · y0 · x1 · y1
    clip: [f32; 4],
    /// 帧的视口宽 · 高 · 透明度 · 留空
    frame: [f32; 4],
}

pub(super) struct EdgeAuraRenderer {
    pipeline: metal::RenderPipelineState,
}

impl EdgeAuraRenderer {
    pub(super) fn new(device: &metal::DeviceRef, library: &metal::LibraryRef) -> Self {
        Self { pipeline: build_edge_aura_pipeline_state(device, library) }
    }

    /// 在帧上的编码器里画一批贴边流光
    pub(super) fn draw(&self, batch: &[PaintEdgeAura], viewport_size: Size<DevicePixels>, encoder: &metal::RenderCommandEncoderRef) {
        encoder.set_render_pipeline_state(&self.pipeline);
        for paint in batch {
            let clip = paint.bounds.intersect(&paint.content_mask.bounds);
            if paint.opacity <= 0.0 || clip.is_empty() {
                continue;
            }
            let frame = EdgeAuraFrame {
                aura: paint.aura,
                view: [paint.bounds.origin.x.0, paint.bounds.origin.y.0, paint.bounds.size.width.0, paint.bounds.size.height.0],
                clip: [clip.origin.x.0, clip.origin.y.0, clip.origin.x.0 + clip.size.width.0, clip.origin.y.0 + clip.size.height.0],
                frame: [viewport_size.width.0 as f32, viewport_size.height.0 as f32, paint.opacity.clamp(0.0, 1.0), 0.0],
            };
            let bytes = mem::size_of_val(&frame) as u64;
            let data = &frame as *const EdgeAuraFrame as *const c_void;
            encoder.set_vertex_bytes(0, bytes, data);
            encoder.set_fragment_bytes(0, bytes, data);
            encoder.draw_primitives(metal::MTLPrimitiveType::TriangleStrip, 0, 4);
        }
    }
}

/// 预乘 over：源色 one、目标 one − 源 alpha（与地形、舞台的 Over 同一种）
fn build_edge_aura_pipeline_state(device: &metal::DeviceRef, library: &metal::LibraryRef) -> metal::RenderPipelineState {
    let vertex_fn = library.get_function("edge_aura_vertex", None).expect("error locating vertex function");
    let fragment_fn = library.get_function("edge_aura_fragment", None).expect("error locating fragment function");
    let descriptor = metal::RenderPipelineDescriptor::new();
    descriptor.set_label("edge_aura");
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
