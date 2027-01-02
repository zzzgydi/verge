//! [INPUT]: 依赖 gpui 的 PaintFx、FxMode 与 FxUniform（参数块由 scene.rs 求好）；父模块的 build_pipeline_state_with_alpha 与帧上编码器的约定；shaders.metal 末尾的 fx 一节
//! [OUTPUT]: 提供 FxRenderer（new、capture、draw、trim）
//! [POS]: [bees] 牌的特效的 Metal 实现（scene 的 PaintFx，同序相邻的合成一批）。没有缓冲要缓存：每枚只交一块 224 字节的参数（14 个 float4）。
//!        两张与视口同大的纹理，首次用到才建、尺寸一变即重建、各自闲过 IDLE_TRIM（3 秒）即落下（trim）：帧拷贝（多彩与负片画前把牌框下的帧拷进来再读）与快照（Snapshot 拷进来、其后的 Dissolve 读）；不读帧的模式（闪箔、全息、火焰、棱镜扫光、字符场、梦幻泡影）挂 1×1 零初始化占位纹理。
//!        拷贝走 blit，所以要先结束帧上的编码器：父模块在 capture 前后断开再以 Load 重开（与 backdrop 模糊的组首同法）。片元按像素坐标 read 同一处，不经取样器。
//!        一枚一次四顶点的三角带，预乘 over，直接画在帧上；快照只拷不画。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use super::*;
use gpui::{FxMode, PaintFx};

pub(super) struct FxRenderer {
    pipeline: metal::RenderPipelineState,
    /// 读帧的两种在画前拷进这里
    frame: Option<metal::Texture>,
    /// 快照拷进这里，溶解读它
    snapshot: Option<metal::Texture>,
    /// [bees] 1×1 占位纹理（4 字节）：不读帧的模式（闪箔、全息、火焰、棱镜扫光、字符场、梦幻泡影）挂它，不再白占整窗 24–59 MB 显存
    dummy: Option<metal::Texture>,
    /// [bees] 帧拷贝与快照各自独立记最近使用时刻：字符场常开时不连带钉死快照，各自闲过 IDLE_TRIM 即落下
    frame_used: Option<std::time::Instant>,
    snapshot_used: Option<std::time::Instant>,
}

impl FxRenderer {
    pub(super) fn new(device: &metal::DeviceRef, library: &metal::LibraryRef) -> Self {
        Self {
            // 片元出预乘色
            pipeline: build_pipeline_state_with_alpha(device, library, "fxs", "fx_vertex", "fx_fragment", MTLPixelFormat::BGRA8Unorm, true),
            frame: None,
            snapshot: None,
            dummy: None,
            frame_used: None,
            snapshot_used: None,
        }
    }

    /// 这一枚画前要不要先从帧上拷：多彩、负片与快照，且取样区不空
    pub(super) fn wants_capture(paint: &PaintFx, viewport_size: Size<DevicePixels>) -> bool {
        paint.fx.mode.opens_epoch() && paint.sample_region(viewport(viewport_size)).is_some()
    }

    /// 帧上的编码器已结束：把取样区从帧 blit 进帧拷贝（多彩、负片）或快照（Snapshot），同坐标
    pub(super) fn capture(
        &mut self,
        device: &metal::DeviceRef,
        paint: &PaintFx,
        frame: &metal::TextureRef,
        viewport_size: Size<DevicePixels>,
        command_buffer: &metal::CommandBufferRef,
    ) {
        let Some([x0, y0, x1, y1]) = paint.sample_region(viewport(viewport_size)) else { return };
        let (w, h) = (viewport_size.width.0 as u64, viewport_size.height.0 as u64);
        let now = std::time::Instant::now();
        let slot = if paint.fx.mode == FxMode::Snapshot {
            self.snapshot_used = Some(now);
            &mut self.snapshot
        } else {
            self.frame_used = Some(now);
            &mut self.frame
        };
        let target = exact(device, slot, w, h);
        // 帧纹理可能比视口大一两像素（取整），区域再夹进两张纹理
        let x1 = (x1 as u64).min(frame.width()).min(target.width());
        let y1 = (y1 as u64).min(frame.height()).min(target.height());
        let (x0, y0) = (x0 as u64, y0 as u64);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let origin = metal::MTLOrigin { x: x0, y: y0, z: 0 };
        let extent = metal::MTLSize { width: x1 - x0, height: y1 - y0, depth: 1 };
        let blit = command_buffer.new_blit_command_encoder();
        blit.copy_from_texture(frame, 0, 0, origin, extent, &target, 0, 0, origin);
        blit.end_encoding();
    }

    /// 在帧上的编码器里画一枚：快照只拷不画；溶解读快照，多彩/负片读帧拷贝，其余不读帧的模式挂 1×1 占位纹理
    pub(super) fn draw(
        &mut self,
        device: &metal::DeviceRef,
        paint: &PaintFx,
        viewport_size: Size<DevicePixels>,
        encoder: &metal::RenderCommandEncoderRef,
    ) {
        if paint.fx.mode == FxMode::Snapshot || paint.opacity <= 0.0 || paint.bounds.intersect(&paint.content_mask.bounds).is_empty() {
            return;
        }
        let (w, h) = (viewport_size.width.0 as u64, viewport_size.height.0 as u64);
        let texture = if paint.fx.mode == FxMode::Dissolve {
            self.snapshot_used = Some(std::time::Instant::now());
            exact(device, &mut self.snapshot, w, h)
        } else if paint.fx.mode.reads_frame() {
            self.frame_used = Some(std::time::Instant::now());
            exact(device, &mut self.frame, w, h)
        } else {
            dummy_texture(device, &mut self.dummy)
        };
        let uniform = paint.uniform(viewport(viewport_size));
        let bytes = mem::size_of_val(&uniform) as u64;
        let data = &uniform as *const gpui::FxUniform as *const c_void;
        encoder.set_render_pipeline_state(&self.pipeline);
        encoder.set_vertex_bytes(0, bytes, data);
        encoder.set_fragment_bytes(0, bytes, data);
        encoder.set_fragment_texture(0, Some(&texture));
        encoder.draw_primitives(metal::MTLPrimitiveType::TriangleStrip, 0, 4);
    }

    /// [bees] 每帧末调：帧拷贝与快照各自闲过 IDLE_TRIM 即落下，再画读帧特效时 exact 照原样重建
    pub(super) fn trim(&mut self) {
        if self.frame_used.is_some_and(|t| t.elapsed() >= IDLE_TRIM) {
            self.frame = None;
            self.frame_used = None;
        }
        if self.snapshot_used.is_some_and(|t| t.elapsed() >= IDLE_TRIM) {
            self.snapshot = None;
            self.snapshot_used = None;
        }
    }
}

fn viewport(viewport_size: Size<DevicePixels>) -> [f32; 2] {
    [viewport_size.width.0 as f32, viewport_size.height.0 as f32]
}

/// [bees] 1×1 全透明占位纹理（显式清零 4 字节，杜绝未初始化显存脏数据）
fn dummy_texture(device: &metal::DeviceRef, slot: &mut Option<metal::Texture>) -> metal::Texture {
    if let Some(t) = slot.as_ref() {
        return t.clone();
    }
    let desc = metal::TextureDescriptor::new();
    desc.set_width(1);
    desc.set_height(1);
    desc.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
    desc.set_storage_mode(metal::MTLStorageMode::Shared);
    desc.set_usage(metal::MTLTextureUsage::ShaderRead);
    let t = device.new_texture(&desc);
    let zero = [0u8; 4];
    t.replace_region(
        metal::MTLRegion::new_2d(0, 0, 1, 1),
        0,
        zero.as_ptr() as *const c_void,
        4,
    );
    *slot = Some(t.clone());
    t
}

/// 与目标尺寸同大：尺寸一变即重建（拷贝按帧上的绝对坐标存取）
fn exact(device: &metal::DeviceRef, slot: &mut Option<metal::Texture>, w: u64, h: u64) -> metal::Texture {
    if let Some(t) = slot.as_ref().filter(|t| t.width() == w.max(1) && t.height() == h.max(1)) {
        return t.clone();
    }
    let desc = metal::TextureDescriptor::new();
    desc.set_width(w.max(1));
    desc.set_height(h.max(1));
    desc.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
    desc.set_storage_mode(metal::MTLStorageMode::Private);
    desc.set_usage(metal::MTLTextureUsage::ShaderRead);
    let t = device.new_texture(&desc);
    *slot = Some(t.clone());
    t
}
