//! [cell] 磨砂玻璃高光的 Metal 实现（scene 的 PaintGlassLight，同序相邻的合成一批）。
//!
//! 一枚一次绘制：顶点铺 bounds ∩ 裁剪，片元按 shaders.metal 的 glass_light_fragment 求预乘白。
//! 管线是 one / one 加法（Plus Lighter）：只加光、不压暗，多枚叠加互不读帧，故可在同一编码器里连画。
//! 参数逐枚以 set_bytes 交给着色器（数量少，不进实例缓冲）。GlassLight 是逻辑像素，这里乘 scale_factor 换设备像素。
//! 着色器在 shaders.metal 末尾的同名一节，GlassLightUniform 两侧逐字段同布局。
//! [bees] 末尾带圆角内容遮罩 corner_mask（36 字节）与 3 个 f32 的 pad，整体 160 字节，补齐到 MSL 的 16 字节对齐。

use super::*;
use gpui::PaintGlassLight;

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 着色器参数：MSL 的 float4 按 16 对齐；两块 Bounds 共 32 字节，其后五个 float4 恰好落在 16 的倍数上，
// 整体 112 字节，Rust 侧以 [f32; 4] 排出同一布局
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

#[repr(C)]
struct GlassLightUniform {
    bounds: Bounds<ScaledPixels>,
    clip: Bounds<ScaledPixels>,
    /// 倒角带宽 · 最大倾角 · 求法线的圆角倍数 · 圆角
    bevel: [f32; 4],
    /// 光源 x · y · 高 · corner smoothing
    light: [f32; 4],
    /// 镜面峰值 · 衰减指数 · 背光亮边比 · 发丝浓度
    shade: [f32; 4],
    /// 光斑中心 x · y · 半径 · 强度
    touch: [f32; 4],
    /// 整面加亮 · 发丝宽 · 元素透明度 · 留空
    extra: [f32; 4],
    /// [bees] 圆角内容遮罩（36 字节）；MSL 结构按 float4 补齐到 16 的倍数，pad 补同一位
    corner_mask: gpui::CornerMask<ScaledPixels>,
    _pad: [f32; 3],
}

impl GlassLightUniform {
    /// 可见区为空或全透明时不画
    fn new(glass: &PaintGlassLight) -> Option<Self> {
        let clip = glass.bounds.intersect(&glass.content_mask.bounds);
        if clip.is_empty() || glass.opacity <= 0.0 {
            return None;
        }
        let s = glass.scale_factor;
        let l = &glass.light;
        Some(Self {
            bounds: glass.bounds,
            clip,
            bevel: [f32::from(l.bevel) * s, l.tilt, l.normal_scale, glass.corner_radius.0],
            light: [f32::from(l.light.x) * s, f32::from(l.light.y) * s, f32::from(l.light_height) * s, glass.corner_smoothing.clamp(0.0, 1.0)],
            shade: [l.specular, l.falloff, l.back_rim, l.rim],
            touch: [f32::from(l.touch.x) * s, f32::from(l.touch.y) * s, f32::from(l.touch_radius) * s, l.touch_strength],
            extra: [l.flash, f32::from(l.hairline) * s, glass.opacity.clamp(0.0, 1.0), 0.0],
            corner_mask: glass.corner_mask,
            _pad: [0.0; 3],
        })
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 渲染器：只持有一条加法管线
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

pub(super) struct GlassLightRenderer {
    pipeline: metal::RenderPipelineState,
}

impl GlassLightRenderer {
    pub(super) fn new(device: &metal::DeviceRef, library: &metal::LibraryRef) -> Self {
        Self { pipeline: build_additive_pipeline_state(device, library) }
    }

    /// 在帧上的编码器里逐枚画一批高光
    pub(super) fn draw(
        &self,
        lights: &[PaintGlassLight],
        viewport_size: Size<DevicePixels>,
        unit_vertices: &metal::BufferRef,
        encoder: &metal::RenderCommandEncoderRef,
    ) {
        encoder.set_render_pipeline_state(&self.pipeline);
        encoder.set_vertex_buffer(0, Some(unit_vertices), 0);
        encoder.set_vertex_bytes(
            2,
            mem::size_of_val(&viewport_size) as u64,
            &viewport_size as *const Size<DevicePixels> as *const c_void,
        );
        for glass in lights {
            let Some(uniform) = GlassLightUniform::new(glass) else { continue };
            let bytes = mem::size_of_val(&uniform) as u64;
            let ptr = &uniform as *const GlassLightUniform as *const c_void;
            encoder.set_vertex_bytes(1, bytes, ptr);
            encoder.set_fragment_bytes(1, bytes, ptr);
            encoder.draw_primitives(metal::MTLPrimitiveType::Triangle, 0, 6);
        }
    }
}

/// one / one 加法（CA 的 Plus Lighter）：色与 alpha 都直接相加，8 位帧自行饱和在 1
fn build_additive_pipeline_state(device: &metal::DeviceRef, library: &metal::LibraryRef) -> metal::RenderPipelineState {
    let vertex_fn = library
        .get_function("glass_light_vertex", None)
        .expect("error locating vertex function");
    let fragment_fn = library
        .get_function("glass_light_fragment", None)
        .expect("error locating fragment function");
    let descriptor = metal::RenderPipelineDescriptor::new();
    descriptor.set_label("glass_lights");
    descriptor.set_vertex_function(Some(vertex_fn.as_ref()));
    descriptor.set_fragment_function(Some(fragment_fn.as_ref()));
    let attachment = descriptor.color_attachments().object_at(0).unwrap();
    attachment.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
    attachment.set_blending_enabled(true);
    attachment.set_rgb_blend_operation(metal::MTLBlendOperation::Add);
    attachment.set_alpha_blend_operation(metal::MTLBlendOperation::Add);
    attachment.set_source_rgb_blend_factor(metal::MTLBlendFactor::One);
    attachment.set_source_alpha_blend_factor(metal::MTLBlendFactor::One);
    attachment.set_destination_rgb_blend_factor(metal::MTLBlendFactor::One);
    attachment.set_destination_alpha_blend_factor(metal::MTLBlendFactor::One);
    device
        .new_render_pipeline_state(&descriptor)
        .expect("could not create render pipeline state")
}
