//! [bees] 通行证舞台的 Metal 实现（scene 的 PaintPassStage，同序相邻的合成一批）。
//!
//! iOS 的 CCPassStage 一帧走五趟：场画进纹理 → 计算着色器推粒子 → 点墨 → 墨迹扩散 → 合成。
//! 这里是无状态的一帧，所以只留合成的四趟，其余在着色器里解析地现算：场逐像素现算，粒子的位置由格号、种子与起吸后的秒算出，
//! 墨的浓度由六个晕点的落地量与散开度算出。四趟依次是：背景 → 卡身 → 粒子 → 玻璃，粒子进卡后走在玻璃下面。
//! 没有缓冲要缓存：一枚只交一块参数。背景与卡各一次四顶点的三角带，粒子一次实例化绘制（4 顶点 × 列 × 行）。
//! 四条管线同为预乘 over，片元乘元素透明度并按设备像素丢弃裁剪框外的像素，直接画在帧上，不借 MSAA 中间纹理。
//! 参数是 gpui 的 PassStage（28 个 float4，末一个是宿主老电视的撕裂与 RGB 分离）加视口、裁剪与帧三个 float4，着色器在 shaders.metal 末尾的同名一节，两侧逐字段同布局。

use super::*;
use gpui::{PaintPassStage, PassStage};

#[repr(C)]
struct PassStageFrame {
    stage: PassStage,
    /// 舞台视口（设备像素）x · y · 宽 · 高
    view: [f32; 4],
    /// 裁剪框（设备像素）x0 · y0 · x1 · y1
    clip: [f32; 4],
    /// 帧的视口宽 · 高 · 透明度 · 留空
    frame: [f32; 4],
}

pub(super) struct PassStageRenderer {
    backdrop: metal::RenderPipelineState,
    card: metal::RenderPipelineState,
    particle: metal::RenderPipelineState,
    glass: metal::RenderPipelineState,
}

impl PassStageRenderer {
    pub(super) fn new(device: &metal::DeviceRef, library: &metal::LibraryRef) -> Self {
        Self {
            backdrop: build_pipeline(device, library, "pass_backdrop", "pass_backdrop_vertex", "pass_backdrop_fragment"),
            card: build_pipeline(device, library, "pass_card", "pass_card_vertex", "pass_card_fragment"),
            particle: build_pipeline(device, library, "pass_particle", "pass_particle_vertex", "pass_particle_fragment"),
            glass: build_pipeline(device, library, "pass_glass", "pass_card_vertex", "pass_glass_fragment"),
        }
    }

    /// 在帧上的编码器里画一批舞台
    pub(super) fn draw(&self, batch: &[PaintPassStage], viewport_size: Size<DevicePixels>, encoder: &metal::RenderCommandEncoderRef) {
        for paint in batch {
            let clip = paint.bounds.intersect(&paint.content_mask.bounds);
            if paint.opacity <= 0.0 || clip.is_empty() {
                continue;
            }
            let stage = &paint.stage;
            let frame = PassStageFrame {
                stage: *stage,
                view: [paint.bounds.origin.x.0, paint.bounds.origin.y.0, paint.bounds.size.width.0, paint.bounds.size.height.0],
                clip: [clip.origin.x.0, clip.origin.y.0, clip.origin.x.0 + clip.size.width.0, clip.origin.y.0 + clip.size.height.0],
                frame: [viewport_size.width.0 as f32, viewport_size.height.0 as f32, paint.opacity.clamp(0.0, 1.0), 0.0],
            };
            let bytes = mem::size_of_val(&frame) as u64;
            let data = &frame as *const PassStageFrame as *const c_void;
            let quad = |pipeline: &metal::RenderPipelineState, instances: u64| {
                encoder.set_render_pipeline_state(pipeline);
                encoder.set_vertex_bytes(0, bytes, data);
                encoder.set_fragment_bytes(0, bytes, data);
                encoder.draw_primitives_instanced(metal::MTLPrimitiveType::TriangleStrip, 0, 4, instances);
            };

            // 节拍与 iOS 的 metalDisplayLink 同一套判断：背景在最后一粒起飞后不再有格子，粒子在最后一粒化开后不再有影
            let phase = stage.beat[3];
            let [sweep, scatter, skew, flight] = stage.flight;
            let last_launch = sweep + scatter + skew;
            let last_landing = last_launch + flight * 1.18 + stage.field[0];
            let backed = phase < 0.0 || phase < last_launch + 0.1;
            let flying = phase >= 0.0 && phase < last_landing + 0.1;
            let carded = stage.beat[0] > 0.0;
            let particles = stage.grid[0] as u64 * stage.grid[1] as u64;

            if backed {
                quad(&self.backdrop, 1);
            }
            if carded {
                quad(&self.card, 1);
            }
            if flying && particles > 0 {
                quad(&self.particle, particles);
            }
            if carded {
                quad(&self.glass, 1);
            }
        }
    }
}

/// 预乘 over：源色 one、目标 one − 源 alpha（与地形、粒子的 Over 同一种）
fn build_pipeline(device: &metal::DeviceRef, library: &metal::LibraryRef, label: &str, vertex: &str, fragment: &str) -> metal::RenderPipelineState {
    let vertex_fn = library.get_function(vertex, None).expect("error locating vertex function");
    let fragment_fn = library.get_function(fragment, None).expect("error locating fragment function");
    let descriptor = metal::RenderPipelineDescriptor::new();
    descriptor.set_label(label);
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
