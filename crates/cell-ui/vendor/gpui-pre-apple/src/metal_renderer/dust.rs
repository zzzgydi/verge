//! [INPUT]: 依赖 gpui 的 DustId、DustMode、DustToken、DustUniform 与 PaintDust；父模块的 MetalRenderer 约定与 IDLE_TRIM；shaders.metal 末尾的 dust_quad 一节
//! [OUTPUT]: 提供 DustRenderer（new、reclaim、capture、draw）
//! [POS]: [cell] 粉尘溶解的 Metal 实现（scene 的 PaintDust，同序相邻合成一批）。
//!        Capture：断开帧编码器，以 MTLBlitCommandEncoder::copy_from_texture 把帧上紧贴 bounds 的设备像素拷入按 DustId 缓存的独立 Private 纹理（零 CPU 回读、零整窗拷贝）。
//!        Draw：无状态解析式实例四边形（TriangleStrip 4 顶点 × cols*rows，零可变粒子缓冲），片元按整数纹素坐标直取截取纹理、预乘 over 混合。
//!        条目持 DustToken 的 Weak，每帧开头 reclaim 释放已落下或闲过 IDLE_TRIM 的纹理。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use super::*;
use gpui::{DustId, DustMode, DustToken, DustUniform, PaintDust};
use std::{collections::HashMap, sync::Weak};

struct CachedDust {
    owner: Weak<DustToken>,
    texture: metal::Texture,
    last_used: std::time::Instant,
}

pub(super) struct DustRenderer {
    pipeline: metal::RenderPipelineState,
    cache: HashMap<DustId, CachedDust>,
}

impl DustRenderer {
    pub(super) fn new(device: &metal::DeviceRef, library: &metal::LibraryRef) -> Self {
        Self {
            pipeline: build_dust_pipeline_state(device, library),
            cache: HashMap::new(),
        }
    }

    /// 落下主人已不在或闲过 IDLE_TRIM 的粉尘截取纹理。每帧开头调一次
    pub(super) fn reclaim(&mut self) {
        let now = std::time::Instant::now();
        self.cache.retain(|_, cached| {
            cached.owner.strong_count() > 0
                && now.saturating_duration_since(cached.last_used) < IDLE_TRIM
        });
    }

    /// 把帧上紧贴 paint.bounds 的设备像素 blit 进该 DustToken 专属的紧凑 Private 纹理（需在断开帧编码器后调用）
    pub(super) fn capture(
        &mut self,
        device: &metal::DeviceRef,
        paint: &PaintDust,
        frame: &metal::TextureRef,
        command_buffer: &metal::CommandBufferRef,
    ) {
        if paint.mode != DustMode::Capture {
            return;
        }
        let (fw, fh) = (frame.width(), frame.height());
        if fw == 0 || fh == 0 {
            return;
        }
        let x0 = (paint.bounds.origin.x.0.floor().max(0.0) as u64).min(fw);
        let y0 = (paint.bounds.origin.y.0.floor().max(0.0) as u64).min(fh);
        let x1 = ((paint.bounds.origin.x.0 + paint.bounds.size.width.0)
            .ceil()
            .max(0.0) as u64)
            .min(fw);
        let y1 = ((paint.bounds.origin.y.0 + paint.bounds.size.height.0)
            .ceil()
            .max(0.0) as u64)
            .min(fh);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let (w, h) = (x1 - x0, y1 - y0);
        let desc = metal::TextureDescriptor::new();
        desc.set_width(w);
        desc.set_height(h);
        desc.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
        desc.set_storage_mode(metal::MTLStorageMode::Private);
        desc.set_usage(metal::MTLTextureUsage::ShaderRead);
        let target = device.new_texture(&desc);

        let blit = command_buffer.new_blit_command_encoder();
        blit.copy_from_texture(
            frame,
            0,
            0,
            metal::MTLOrigin { x: x0, y: y0, z: 0 },
            metal::MTLSize {
                width: w,
                height: h,
                depth: 1,
            },
            &target,
            0,
            0,
            metal::MTLOrigin { x: 0, y: 0, z: 0 },
        );
        blit.end_encoding();

        self.cache.insert(
            paint.token.id,
            CachedDust {
                owner: Arc::downgrade(&paint.token),
                texture: target,
                last_used: std::time::Instant::now(),
            },
        );
    }

    /// 在帧上的编码器里无状态绘制一枚粉尘溶解
    pub(super) fn draw(
        &mut self,
        paint: &PaintDust,
        viewport_size: Size<DevicePixels>,
        encoder: &metal::RenderCommandEncoderRef,
    ) {
        if paint.mode != DustMode::Draw {
            return;
        }
        let count = (paint.uniform.grid[0] as u64).saturating_mul(paint.uniform.grid[1] as u64);
        if count == 0 || paint.uniform.view[3] <= 0.0 {
            return;
        }
        let Some(cached) = self.cache.get_mut(&paint.token.id) else {
            return;
        };
        cached.last_used = std::time::Instant::now();

        let mut uniform = paint.uniform;
        uniform.view[0] = viewport_size.width.0 as f32;
        uniform.view[1] = viewport_size.height.0 as f32;

        let bytes = mem::size_of_val(&uniform) as u64;
        let data = &uniform as *const DustUniform as *const c_void;
        encoder.set_render_pipeline_state(&self.pipeline);
        encoder.set_vertex_bytes(0, bytes, data);
        encoder.set_fragment_bytes(0, bytes, data);
        encoder.set_fragment_texture(0, Some(&cached.texture));
        encoder.draw_primitives_instanced(metal::MTLPrimitiveType::TriangleStrip, 0, 4, count);
    }
}

/// 预乘 over：源色 one、目标 one − 源 alpha（与 edge_aura / pass_stage 同一种）
fn build_dust_pipeline_state(
    device: &metal::DeviceRef,
    library: &metal::LibraryRef,
) -> metal::RenderPipelineState {
    let vertex_fn = library
        .get_function("dust_quad_vertex", None)
        .expect("error locating dust_quad_vertex");
    let fragment_fn = library
        .get_function("dust_quad_fragment", None)
        .expect("error locating dust_quad_fragment");
    let descriptor = metal::RenderPipelineDescriptor::new();
    descriptor.set_label("dust_quad");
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
    device
        .new_render_pipeline_state(&descriptor)
        .expect("could not create dust_quad render pipeline state")
}
