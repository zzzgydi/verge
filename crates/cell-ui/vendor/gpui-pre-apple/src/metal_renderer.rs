//! [INPUT]: 依赖 [cell] [INPUT]: 依赖 GPUI Scene 图元、Metal 着色器与图集。
//! [OUTPUT]: 提供 窗口、无头 Metal 绘制，路径按完整 MSAA 像素覆盖区合成，[bees] Path 批与 Mesh 批先光栅化进预排图集（path_atlas.rs）再在画序处复制回帧；有视频透孔的帧让窗口层透明并随 CA 事务呈现；backdrop 模糊（可提饱和）、磨砂玻璃高光（加法管线）、三角网（按 id 缓存缓冲，与路径同进预排图集）、[bees] GPU 粒子（按 id 缓存实例缓冲，加法或预乘 over 直接画在帧上）、[bees] 等高线地形（参数现交、着色器现算网格与地貌，预乘 over 直接画在帧上）、[bees] 通行证舞台（参数现交，背景、卡身、粒子、玻璃四趟预乘 over 直接画在帧上）、[cell] 浮卡的贴边流光（edge_aura.rs：参数现交，一枚一个四边形，预乘 over 直接画在帧上）、[cell] 粉尘溶解（dust.rs：Capture 断开帧编码器 blit 局部纹理，Draw 无状态解析式实例四边形预乘 over）与 [bees] 像素化图片（图集纹理逐枚挂上，片元吸到格心、量化色阶，与彩图同混合）与 [bees] 牌的特效（fx.rs：读帧与快照的那几枚画前断开帧上的编码器 blit 一次，预乘 over）各由子模块画。
//! [POS]: macOS 渲染出口。几何裁剪在光栅化阶段完成，离屏复制不二次裁掉部分覆盖的像素。[bees] PathRasterizationVertex 与 SurfaceBounds 末尾带圆角内容遮罩 corner_mask，路径逐顶点交给片元，画进图集页时遮罩与裁剪框同平移。一帧的批次先收齐，[bees] Path 与 Mesh 批在帧上的编码器开之前画进图集页，帧上的编码器只在 backdrop 模糊组首处断开；backdrop 模糊按 plan_group 跨批编组，组首处一次取样、各枚原处合成；[bees] 底下与上一帧相同的组跨帧缓存命中（backdrop_blur::group_key），不断开编码器，探针记 cached。BEES_PERF 探针记墙钟与 GPU 执行跨度（GPUStartTime/GPUEndTime）、批数与图集页数，BEES_PERF_NOBLUR、NOPATH、NOMESH 跳过对应的批作 A/B。[bees] BEES_SNAPSHOT=<路径.png> 是开发自检的自拍：每秒至多把一帧从帧上拷出、回读成 PNG，不要屏幕录制权限。三角网与粒子爆每帧只交变换（粒子另交一个时刻），主人落下后下一帧回收缓冲。[bees] 可重建的离屏纹理（预排图集多出的页、牌特效的两张视口拷贝、模糊多出的槽）闲过 IDLE_TRIM（3 秒）即落下，再用到照原样重建，降常驻显存。[bees] presented_frames 计真交出去的帧（nextDrawable 落空不计），macOS 平台层的页面死活监督者凭它分辨「画了」与「呈现了」。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use crate::metal_atlas::MetalAtlas;
use anyhow::{Context as _, Result};
use block2::RcBlock;
use cocoa::{
    base::{NO, YES},
    foundation::{NSSize, NSUInteger},
    quartzcore::AutoresizingMask,
};
use gpui::{
    AtlasTextureId, BackdropBlur, Background, Bounds, ContentMask, DevicePixels, PaintSurface,
    Point, PrimitiveBatch, ScaledPixels, Scene, Size, point, size,
};
#[cfg(any(test, feature = "bench-support", feature = "test-support"))]
use image::RgbaImage;
use objc2::runtime::AnyObject;

use core_foundation::base::TCFType;
use core_video::{
    metal_texture::CVMetalTextureGetTexture, metal_texture_cache::CVMetalTextureCache,
    pixel_buffer::{kCVPixelFormatType_420YpCbCr8BiPlanarFullRange, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange},
};
use foreign_types::{ForeignType, ForeignTypeRef};
use metal::{
    CAMetalLayer, CommandQueue, MTLGPUFamily, MTLPixelFormat, MTLResourceOptions, NSRange,
};
use objc::{self, msg_send, sel, sel_impl};
use parking_lot::Mutex;

use std::{cell::Cell, ffi::c_void, mem, mem::MaybeUninit, ops::Range, ptr, slice, sync::Arc};

// [cell] backdrop 模糊：管线与 scratch 纹理归子模块，这里只持有、只分派
mod backdrop_blur;
// [cell] 磨砂玻璃高光：加法管线归子模块，这里只持有、只分派
mod glass_light;
// [cell] 留在 GPU 上的三角网：缓冲缓存与光栅化归子模块，借用路径的 MSAA 中间纹理
mod mesh;
// [bees] GPU 粒子：实例缓冲缓存与两条混合管线归子模块，直接画在帧上
mod particles;
// [bees] 等高线地形飞越：一条预乘 over 管线归子模块，网格与地貌在着色器里现算，直接画在帧上
mod terrain;
// [bees] 通行证舞台：四条预乘 over 管线归子模块，场、粒子与墨都在着色器里解析地现算，直接画在帧上
mod pass_stage;
// [cell] 浮卡的贴边流光：一条预乘 over 管线归子模块，距离场、光带与波前在片元里现算，直接画在帧上
mod edge_aura;
// [cell] 粉尘溶解：截帧 blit 进紧凑 Private 纹理 + 无状态解析式实例四边形预乘 over
mod dust;
// [bees] 像素化图片：一条与彩图同混合的管线归子模块，格心吸附与色阶量化在片元里做，直接画在帧上
mod pixel_image;
// [bees] 牌的特效：一条预乘 over 管线与两张视口大的拷贝纹理（帧拷贝、快照）归子模块；读帧的那几枚画前断开帧上的编码器拷一次
mod fx;
// [bees] Path 批与 Mesh 批的预排图集：帧外先光栅化完，帧上的编码器不为它们断开
mod path_atlas;
// [bees] 大块圆角 quad 拆成直角件与四只角盒，圆角之外走着色器的快路
mod quad_split;
#[cfg(test)]
mod corner_shape_tests;

// Exported to metal
pub(crate) type PointF = gpui::Point<f32>;

#[cfg(not(feature = "runtime_shaders"))]
const SHADERS_METALLIB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shaders.metallib"));
#[cfg(feature = "runtime_shaders")]
const SHADERS_SOURCE_FILE: &str = include_str!(concat!(env!("OUT_DIR"), "/stitched_shaders.metal"));
// Use 4x MSAA, all devices support it.
// https://developer.apple.com/documentation/metal/mtldevice/1433355-supportstexturesamplecount
const PATH_SAMPLE_COUNT: u32 = 4;
/// [bees] 可重建的离屏纹理闲置多久即落下：预排图集多出的页、牌特效的两张视口拷贝、模糊多出的槽。
/// 再用到时照原样重建，画面逐像素不变；只在有帧时检查（不画即不动），落下后 GPU 侧的占用随之还给系统
const IDLE_TRIM: std::time::Duration = std::time::Duration::from_secs(3);
/// Metal requires the offset a buffer is bound at to be 256-byte aligned.
const INSTANCE_BUFFER_ALIGNMENT: usize = 256;
const MAX_INSTANCE_BUFFER_SIZE: usize = 256 * 1024 * 1024;

pub type Context = Arc<Mutex<InstanceBufferPool>>;
pub type Renderer = MetalRenderer;

pub unsafe fn new_renderer(
    context: self::Context,
    _native_window: *mut c_void,
    _native_view: *mut c_void,
    _bounds: gpui::Size<f32>,
    transparent: bool,
) -> Renderer {
    MetalRenderer::new(context, transparent)
}

pub struct InstanceBufferPool {
    buffer_size: usize,
    buffers: Vec<metal::Buffer>,
}

impl Default for InstanceBufferPool {
    fn default() -> Self {
        Self {
            buffer_size: 2 * 1024 * 1024,
            buffers: Vec::new(),
        }
    }
}

pub(crate) struct InstanceBuffer {
    metal_buffer: metal::Buffer,
    size: usize,
}

impl InstanceBufferPool {
    pub(crate) fn reset(&mut self, buffer_size: usize) {
        self.buffer_size = buffer_size;
        self.buffers.clear();
    }

    pub(crate) fn acquire(
        &mut self,
        device: &metal::Device,
        unified_memory: bool,
    ) -> InstanceBuffer {
        let buffer = self.buffers.pop().unwrap_or_else(|| {
            let options = if unified_memory {
                MTLResourceOptions::StorageModeShared
                    // Buffers are write only which can benefit from the combined cache
                    // https://developer.apple.com/documentation/metal/mtlresourceoptions/cpucachemodewritecombined
                    | MTLResourceOptions::CPUCacheModeWriteCombined
            } else {
                MTLResourceOptions::StorageModeManaged
            };

            device.new_buffer(self.buffer_size as u64, options)
        });
        InstanceBuffer {
            metal_buffer: buffer,
            size: self.buffer_size,
        }
    }

    pub(crate) fn release(&mut self, buffer: InstanceBuffer) {
        if buffer.size == self.buffer_size {
            self.buffers.push(buffer.metal_buffer)
        }
    }
}

pub struct MetalRenderer {
    device: metal::Device,
    layer: Option<metal::MetalLayer>,
    is_apple_gpu: bool,
    is_unified_memory: bool,
    presents_with_transaction: bool,
    /// [bees] 真交出去的帧数（拿到 drawable 且已提交呈现）；平台层的页面死活监督者凭它分辨「画了」与「呈现了」
    presented_frames: u64,
    /// For headless rendering, tracks whether output should be opaque
    opaque: bool,
    command_queue: CommandQueue,
    paths_rasterization_pipeline_state: metal::RenderPipelineState,
    atlas_sprites_pipeline_state: metal::RenderPipelineState,
    shadows_pipeline_state: metal::RenderPipelineState,
    quads_pipeline_state: metal::RenderPipelineState,
    underlines_pipeline_state: metal::RenderPipelineState,
    monochrome_sprites_pipeline_state: metal::RenderPipelineState,
    polychrome_sprites_pipeline_state: metal::RenderPipelineState,
    surfaces_pipeline_state: metal::RenderPipelineState,
    // [cell] 原生视频底层的透孔管线；有透孔的帧让窗口层透明并随 CA 事务呈现
    underlay_pipeline_state: metal::RenderPipelineState,
    layer_transparent_for_underlay: bool,
    backdrop_blur: backdrop_blur::BackdropBlurRenderer,
    glass_light: glass_light::GlassLightRenderer,
    mesh: mesh::MeshRenderer,
    particles: particles::ParticleRenderer,
    terrain: terrain::TerrainRenderer,
    pass_stage: pass_stage::PassStageRenderer,
    edge_aura: edge_aura::EdgeAuraRenderer,
    dust: dust::DustRenderer,
    pixel_image: pixel_image::PixelImageRenderer,
    fx: fx::FxRenderer,
    unit_vertices: metal::Buffer,
    #[allow(clippy::arc_with_non_send_sync)]
    instance_buffer_pool: Arc<Mutex<InstanceBufferPool>>,
    sprite_atlas: Arc<MetalAtlas>,
    core_video_texture_cache: core_video::metal_texture_cache::CVMetalTextureCache,
    path_intermediate_texture: Option<metal::Texture>,
    path_intermediate_msaa_texture: Option<metal::Texture>,
    /// [bees] 预排图集的第 2 页起（第 1 页即 path_intermediate_texture）：懒建，随视口重建
    path_atlas_pages: Vec<metal::Texture>,
    /// [bees] 预排图集的跨帧记忆：稳定簇的页原样留用（path_atlas::Memo）
    atlas_memo: path_atlas::Memo,
    /// [bees] 上一次懒建的页全部用上的时刻：多出的页闲过 IDLE_TRIM 即落下（path_atlas::trim_atlas_pages）
    atlas_pages_full: std::time::Instant,
    path_sample_count: u32,
    /// Offscreen render target reused across `render_scene` calls when
    /// rendering headlessly without reading pixels back.
    #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
    headless_render_target: Option<metal::Texture>,
}

#[repr(C)]
pub struct PathRasterizationVertex {
    pub xy_position: Point<ScaledPixels>,
    pub st_position: Point<f32>,
    pub color: Background,
    pub bounds: Bounds<ScaledPixels>,
    /// [bees] 圆角内容遮罩，片元按它乘覆盖率（逐顶点重复，路径的顶点不多）
    pub corner_mask: gpui::CornerMask<ScaledPixels>,
}

impl MetalRenderer {
    /// Creates a new MetalRenderer with a CAMetalLayer for window-based rendering.
    pub fn new(instance_buffer_pool: Arc<Mutex<InstanceBufferPool>>, transparent: bool) -> Self {
        let device = Self::create_device();

        let layer = metal::MetalLayer::new();
        layer.set_device(&device);
        layer.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
        // Support direct-to-display rendering if the window is not transparent
        // https://developer.apple.com/documentation/metal/managing-your-game-window-for-metal-in-macos
        layer.set_opaque(!transparent);
        layer.set_maximum_drawable_count(3);
        // Allow texture reading for visual tests (captures screenshots without ScreenCaptureKit)
        #[cfg(any(test, feature = "test-support"))]
        layer.set_framebuffer_only(false);
        unsafe {
            let _: () = msg_send![&*layer, setAllowsNextDrawableTimeout: NO];
            let _: () = msg_send![&*layer, setNeedsDisplayOnBoundsChange: YES];
            let _: () = msg_send![
                &*layer,
                setAutoresizingMask: AutoresizingMask::WIDTH_SIZABLE
                    | AutoresizingMask::HEIGHT_SIZABLE
            ];
        }

        Self::new_internal(device, Some(layer), !transparent, instance_buffer_pool)
    }

    /// Creates a new headless MetalRenderer for offscreen rendering without a window.
    ///
    /// This renderer can render scenes to images without requiring a CAMetalLayer,
    /// window, or AppKit. Use `render_scene_to_image()` to render scenes.
    #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
    pub fn new_headless(instance_buffer_pool: Arc<Mutex<InstanceBufferPool>>) -> Self {
        let device = Self::create_device();
        Self::new_internal(device, None, true, instance_buffer_pool)
    }

    fn create_device() -> metal::Device {
        // Prefer low‐power integrated GPUs on Intel Mac. On Apple
        // Silicon, there is only ever one GPU, so this is equivalent to
        // `metal::Device::system_default()`.
        if let Some(d) = metal::Device::all()
            .into_iter()
            .min_by_key(|d| (d.is_removable(), !d.is_low_power()))
        {
            d
        } else {
            // For some reason `all()` can return an empty list, see https://github.com/zed-industries/zed/issues/37689
            // In that case, we fall back to the system default device.
            log::error!(
                "Unable to enumerate Metal devices; attempting to use system default device"
            );
            metal::Device::system_default().unwrap_or_else(|| {
                log::error!("unable to access a compatible graphics device");
                std::process::exit(1);
            })
        }
    }

    fn new_internal(
        device: metal::Device,
        layer: Option<metal::MetalLayer>,
        opaque: bool,
        instance_buffer_pool: Arc<Mutex<InstanceBufferPool>>,
    ) -> Self {
        #[cfg(feature = "runtime_shaders")]
        let library = device
            .new_library_with_source(&SHADERS_SOURCE_FILE, &metal::CompileOptions::new())
            .expect("error building metal library");
        #[cfg(not(feature = "runtime_shaders"))]
        let library = device
            .new_library_with_data(SHADERS_METALLIB)
            .expect("error building metal library");

        fn to_float2_bits(point: PointF) -> u64 {
            let mut output = point.y.to_bits() as u64;
            output <<= 32;
            output |= point.x.to_bits() as u64;
            output
        }

        // Shared memory can be used only if CPU and GPU share the same memory space.
        // https://developer.apple.com/documentation/metal/setting-resource-storage-modes
        let is_unified_memory = device.has_unified_memory();
        // Apple GPU families support memoryless textures, which can significantly reduce
        // memory usage by keeping render targets in on-chip tile memory instead of
        // allocating backing store in system memory.
        // https://developer.apple.com/documentation/metal/mtlgpufamily
        let is_apple_gpu = device.supports_family(MTLGPUFamily::Apple1);

        let unit_vertices = [
            to_float2_bits(point(0., 0.)),
            to_float2_bits(point(1., 0.)),
            to_float2_bits(point(0., 1.)),
            to_float2_bits(point(0., 1.)),
            to_float2_bits(point(1., 0.)),
            to_float2_bits(point(1., 1.)),
        ];
        let unit_vertices = device.new_buffer_with_data(
            unit_vertices.as_ptr() as *const c_void,
            mem::size_of_val(&unit_vertices) as u64,
            if is_unified_memory {
                MTLResourceOptions::StorageModeShared
                    | MTLResourceOptions::CPUCacheModeWriteCombined
            } else {
                MTLResourceOptions::StorageModeManaged
            },
        );

        let paths_rasterization_pipeline_state = build_path_rasterization_pipeline_state(
            &device,
            &library,
            "paths_rasterization",
            "path_rasterization_vertex",
            "path_rasterization_fragment",
            MTLPixelFormat::BGRA8Unorm,
            PATH_SAMPLE_COUNT,
        );
        // [bees] Path 批与 Mesh 批的复制回帧：从预排图集的页上按落点取样（path_atlas.rs）
        let atlas_sprites_pipeline_state = build_path_sprite_pipeline_state(
            &device,
            &library,
            "atlas_sprites",
            "atlas_sprite_vertex",
            "path_sprite_fragment",
            MTLPixelFormat::BGRA8Unorm,
        );
        let shadows_pipeline_state = build_pipeline_state(
            &device,
            &library,
            "shadows",
            "shadow_vertex",
            "shadow_fragment",
            MTLPixelFormat::BGRA8Unorm,
        );
        let quads_pipeline_state = build_pipeline_state(
            &device,
            &library,
            "quads",
            "quad_vertex",
            "quad_fragment",
            MTLPixelFormat::BGRA8Unorm,
        );
        let underlines_pipeline_state = build_pipeline_state(
            &device,
            &library,
            "underlines",
            "underline_vertex",
            "underline_fragment",
            MTLPixelFormat::BGRA8Unorm,
        );
        let monochrome_sprites_pipeline_state = build_pipeline_state(
            &device,
            &library,
            "monochrome_sprites",
            "monochrome_sprite_vertex",
            "monochrome_sprite_fragment",
            MTLPixelFormat::BGRA8Unorm,
        );
        let polychrome_sprites_pipeline_state = build_pipeline_state(
            &device,
            &library,
            "polychrome_sprites",
            "polychrome_sprite_vertex",
            "polychrome_sprite_fragment",
            MTLPixelFormat::BGRA8Unorm,
        );
        let surfaces_pipeline_state = build_pipeline_state_with_alpha(
            &device,
            &library,
            "surfaces",
            "surface_vertex",
            "surface_fragment",
            MTLPixelFormat::BGRA8Unorm,
            true,
        );

        let underlay_pipeline_state = build_underlay_pipeline_state(&device, &library, MTLPixelFormat::BGRA8Unorm);

        let backdrop_blur = backdrop_blur::BackdropBlurRenderer::new(&device, &library);
        let glass_light = glass_light::GlassLightRenderer::new(&device, &library);
        let mesh = mesh::MeshRenderer::new(&device, &library);
        let particles = particles::ParticleRenderer::new(&device, &library);
        let terrain = terrain::TerrainRenderer::new(&device, &library);
        let pass_stage = pass_stage::PassStageRenderer::new(&device, &library);
        let edge_aura = edge_aura::EdgeAuraRenderer::new(&device, &library);
        let dust = dust::DustRenderer::new(&device, &library);
        let pixel_image = pixel_image::PixelImageRenderer::new(&device, &library);
        let fx = fx::FxRenderer::new(&device, &library);

        let command_queue = device.new_command_queue();
        let sprite_atlas = Arc::new(MetalAtlas::new(device.clone(), is_apple_gpu));
        let core_video_texture_cache =
            CVMetalTextureCache::new(None, device.clone(), None).unwrap();

        Self {
            device,
            layer,
            presents_with_transaction: false,
            presented_frames: 0,
            is_apple_gpu,
            is_unified_memory,
            opaque,
            command_queue,
            paths_rasterization_pipeline_state,
            atlas_sprites_pipeline_state,
            shadows_pipeline_state,
            quads_pipeline_state,
            underlines_pipeline_state,
            monochrome_sprites_pipeline_state,
            polychrome_sprites_pipeline_state,
            surfaces_pipeline_state,
            underlay_pipeline_state,
            layer_transparent_for_underlay: false,
            backdrop_blur,
            glass_light,
            mesh,
            particles,
            terrain,
            pass_stage,
            edge_aura,
            dust,
            pixel_image,
            fx,
            unit_vertices,
            instance_buffer_pool,
            sprite_atlas,
            core_video_texture_cache,
            path_intermediate_texture: None,
            path_intermediate_msaa_texture: None,
            path_atlas_pages: Vec::new(),
            atlas_memo: path_atlas::Memo::default(),
            atlas_pages_full: std::time::Instant::now(),
            path_sample_count: PATH_SAMPLE_COUNT,
            #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
            headless_render_target: None,
        }
    }

    pub fn layer(&self) -> Option<&metal::MetalLayerRef> {
        self.layer.as_ref().map(|l| l.as_ref())
    }

    pub fn layer_ptr(&self) -> *mut CAMetalLayer {
        self.layer
            .as_ref()
            .map(|l| l.as_ptr())
            .unwrap_or(ptr::null_mut())
    }

    pub fn sprite_atlas(&self) -> &Arc<MetalAtlas> {
        &self.sprite_atlas
    }

    /// [bees] 真交出去的帧数；nextDrawable 落空或渲染出错的那次 draw 不计
    pub fn presented_frames(&self) -> u64 {
        self.presented_frames
    }

    pub fn set_presents_with_transaction(&mut self, presents_with_transaction: bool) {
        self.presents_with_transaction = presents_with_transaction;
        self.sync_layer_presentation();
    }

    // [cell] 窗口层的不透明与事务呈现 = 宿主设定 ∪ 本帧有无视频透孔；opaque 时合成器会忽略 alpha，
    // 透孔必须让窗口层透明，且 drawable 进当前 CA 事务，与同一主线程回合里移动的原生视频层原子提交。
    fn sync_layer_presentation(&self) {
        if let Some(layer) = &self.layer {
            layer.set_opaque(self.opaque && !self.layer_transparent_for_underlay);
            layer.set_presents_with_transaction(self.presents_with_transaction || self.layer_transparent_for_underlay);
        }
    }

    pub fn update_drawable_size(&mut self, size: Size<DevicePixels>) {
        if let Some(layer) = &self.layer {
            let ns_size = NSSize {
                width: size.width.0 as f64,
                height: size.height.0 as f64,
            };
            unsafe {
                let _: () = msg_send![
                    layer.as_ref(),
                    setDrawableSize: ns_size
                ];
            }
        }
        self.update_path_intermediate_textures(size);
    }

    fn update_path_intermediate_textures(&mut self, size: Size<DevicePixels>) {
        self.path_atlas_pages.clear();
        self.atlas_memo.clear();
        // We are uncertain when this happens, but sometimes size can be 0 here. Most likely before
        // the layout pass on window creation. Zero-sized texture creation causes SIGABRT.
        // https://github.com/zed-industries/zed/issues/36229
        if size.width.0 <= 0 || size.height.0 <= 0 {
            self.path_intermediate_texture = None;
            self.path_intermediate_msaa_texture = None;
            return;
        }

        let texture_descriptor = metal::TextureDescriptor::new();
        texture_descriptor.set_width(size.width.0 as u64);
        texture_descriptor.set_height(size.height.0 as u64);
        texture_descriptor.set_pixel_format(metal::MTLPixelFormat::BGRA8Unorm);
        texture_descriptor.set_storage_mode(metal::MTLStorageMode::Private);
        texture_descriptor
            .set_usage(metal::MTLTextureUsage::RenderTarget | metal::MTLTextureUsage::ShaderRead);
        self.path_intermediate_texture = Some(self.device.new_texture(&texture_descriptor));

        if self.path_sample_count > 1 {
            // https://developer.apple.com/documentation/metal/choosing-a-resource-storage-mode-for-apple-gpus
            // Rendering MSAA textures are done in a single pass, so we can use memory-less storage on Apple Silicon
            let storage_mode = if self.is_apple_gpu {
                metal::MTLStorageMode::Memoryless
            } else {
                metal::MTLStorageMode::Private
            };

            let msaa_descriptor = texture_descriptor;
            msaa_descriptor.set_texture_type(metal::MTLTextureType::D2Multisample);
            msaa_descriptor.set_storage_mode(storage_mode);
            msaa_descriptor.set_sample_count(self.path_sample_count as _);
            self.path_intermediate_msaa_texture = Some(self.device.new_texture(&msaa_descriptor));
        } else {
            self.path_intermediate_msaa_texture = None;
        }
    }

    pub fn update_transparency(&mut self, transparent: bool) {
        self.opaque = !transparent;
        self.sync_layer_presentation();
    }

    pub fn destroy(&self) {
        // nothing to do
    }

    pub fn draw(&mut self, scene: &Scene) {
        let layer = match &self.layer {
            Some(l) => l.clone(),
            None => {
                log::error!(
                    "draw() called on headless renderer - use render_scene_to_image() instead"
                );
                return;
            }
        };
        // [cell] 孔出现的那帧起切透明 + 事务呈现；孔消失的那帧仍走事务（宿主在同一回合拆掉视频层），呈现后才复原。
        let underlay = scene.has_video_underlay();
        if underlay && !self.layer_transparent_for_underlay {
            self.layer_transparent_for_underlay = true;
            self.sync_layer_presentation();
        }
        let viewport_size = layer.drawable_size();
        let viewport_size: Size<DevicePixels> = size(
            (viewport_size.width.ceil() as i32).into(),
            (viewport_size.height.ceil() as i32).into(),
        );
        let drawable = if let Some(drawable) = layer.next_drawable() {
            drawable
        } else {
            log::error!(
                "failed to retrieve next drawable, drawable size: {:?}",
                viewport_size
            );
            return;
        };

        let command_buffer = match self.render_frame(scene, drawable.texture(), viewport_size) {
            Ok(command_buffer) => command_buffer,
            Err(error) => {
                log::error!("failed to render: {error:#}");
                return;
            }
        };
        // [bees] 开发自检：BEES_SNAPSHOT 指向一个 PNG 路径时，每秒至多把一帧从帧上拷进一张可读纹理
        let snap = snapshot::due().then(|| {
            let texture = drawable.texture();
            let descriptor = metal::TextureDescriptor::new();
            descriptor.set_width(texture.width());
            descriptor.set_height(texture.height());
            descriptor.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
            descriptor.set_storage_mode(metal::MTLStorageMode::Managed);
            let copy = self.device.new_texture(&descriptor);
            let origin = metal::MTLOrigin { x: 0, y: 0, z: 0 };
            let extent = metal::MTLSize { width: texture.width(), height: texture.height(), depth: 1 };
            let blit = command_buffer.new_blit_command_encoder();
            blit.copy_from_texture(texture, 0, 0, origin, extent, &copy, 0, 0, origin);
            if !self.is_unified_memory {
                blit.synchronize_resource(&copy);
            }
            blit.end_encoding();
            copy
        });

        if self.presents_with_transaction || self.layer_transparent_for_underlay {
            command_buffer.commit();
            command_buffer.wait_until_scheduled();
            drawable.present();
        } else if probe::on() {
            // [bees] 量性能时等 GPU 画完再走：墙钟即这一帧的 GPU 耗时
            let start = std::time::Instant::now();
            command_buffer.present_drawable(drawable);
            command_buffer.commit();
            command_buffer.wait_until_completed();
            // [bees] GPU 上真执行的跨度：与墙钟之差即排队等别的进程
            let cb = command_buffer.as_ptr() as *mut objc::runtime::Object;
            let (begin, end): (f64, f64) = unsafe { (msg_send![cb, GPUStartTime], msg_send![cb, GPUEndTime]) };
            probe::gpu(start.elapsed(), std::time::Duration::from_secs_f64((end - begin).max(0.)));
        } else {
            command_buffer.present_drawable(drawable);
            command_buffer.commit();
        }
        self.presented_frames += 1;
        if let Some(copy) = snap {
            command_buffer.wait_until_completed();
            snapshot::write(&copy);
        }
        if !underlay && self.layer_transparent_for_underlay {
            self.layer_transparent_for_underlay = false;
            self.sync_layer_presentation();
        }
    }

    fn render_frame(
        &mut self,
        scene: &Scene,
        texture: &metal::TextureRef,
        viewport_size: Size<DevicePixels>,
    ) -> Result<metal::CommandBuffer> {
        // [cell] 主人已落下的三角网，缓冲在这一帧回收
        self.mesh.reclaim();
        // [bees] 主人已落下的粒子爆，实例缓冲同样在这一帧回收
        self.particles.reclaim();
        self.dust.reclaim();
        let mut writer = InstanceBufferWriter::new(
            &self.device,
            &self.instance_buffer_pool,
            self.is_unified_memory,
        );
        let instance_bindings = write_instances(scene, &mut writer).with_context(|| {
            format!(
                "scene too large: {} paths, {} shadows, {} quads, {} underlines, {} mono, {} poly, {} surfaces",
                scene.paths.len(),
                scene.shadows.len(),
                scene.quads.len(),
                scene.underlines.len(),
                scene.monochrome_sprites.len(),
                scene.polychrome_sprites.len(),
                scene.surfaces.len(),
            )
        })?;
        let command_buffer = self.draw_primitives_to_texture(
            scene,
            &instance_bindings,
            &mut writer,
            texture,
            viewport_size,
        )?;

        let instance_buffer_pool = self.instance_buffer_pool.clone();
        let instance_buffer = Cell::new(Some(writer.finish()));
        let block = RcBlock::new(move |_: ptr::NonNull<AnyObject>| {
            if let Some(instance_buffer) = instance_buffer.take() {
                instance_buffer_pool.lock().release(instance_buffer);
            }
        });
        // SAFETY: Both pointee types are opaque views of the same Objective-C block pointer ABI.
        unsafe {
            command_buffer.add_completed_handler(&*RcBlock::as_ptr(&block).cast());
        }

        Ok(command_buffer)
    }

    /// Renders the scene to a texture and returns the pixel data as an RGBA image.
    /// This does not present the frame to screen - useful for visual testing
    /// where we want to capture what would be rendered without displaying it.
    ///
    /// Note: This requires a layer-backed renderer. For headless rendering,
    /// use `render_scene_to_image()` instead.
    #[cfg(any(test, feature = "test-support"))]
    pub fn render_to_image(&mut self, scene: &Scene) -> Result<RgbaImage> {
        let layer = self
            .layer
            .clone()
            .ok_or_else(|| anyhow::anyhow!("render_to_image requires a layer-backed renderer"))?;
        let viewport_size = layer.drawable_size();
        let viewport_size: Size<DevicePixels> = size(
            (viewport_size.width.ceil() as i32).into(),
            (viewport_size.height.ceil() as i32).into(),
        );
        let drawable = layer
            .next_drawable()
            .ok_or_else(|| anyhow::anyhow!("Failed to get drawable for render_to_image"))?;

        let command_buffer = self.render_frame(scene, drawable.texture(), viewport_size)?;

        // Commit and wait for completion without presenting
        command_buffer.commit();
        command_buffer.wait_until_completed();

        read_texture_to_image(drawable.texture())
    }

    /// Renders a scene to an image without requiring a window or CAMetalLayer.
    ///
    /// This is the primary method for headless rendering. It creates an offscreen
    /// texture, renders the scene to it, and returns the pixel data as an RGBA image.
    #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
    pub fn render_scene_to_image(
        &mut self,
        scene: &Scene,
        size: Size<DevicePixels>,
    ) -> Result<RgbaImage> {
        if size.width.0 <= 0 || size.height.0 <= 0 {
            anyhow::bail!("Invalid size for render_scene_to_image: {:?}", size);
        }

        // Headless callers do not have a Cocoa event-loop pool to release
        // autoreleased command buffers and render-pass descriptors.
        objc2::rc::autoreleasepool(|_| {
            // Update path intermediate textures for this size
            self.update_path_intermediate_textures(size);

            // Create an offscreen texture as render target
            let texture_descriptor = metal::TextureDescriptor::new();
            texture_descriptor.set_width(size.width.0 as u64);
            texture_descriptor.set_height(size.height.0 as u64);
            texture_descriptor.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
            texture_descriptor.set_usage(
                metal::MTLTextureUsage::RenderTarget | metal::MTLTextureUsage::ShaderRead,
            );
            texture_descriptor.set_storage_mode(metal::MTLStorageMode::Managed);
            let target_texture = self.device.new_texture(&texture_descriptor);

            let command_buffer = self.render_frame(scene, &target_texture, size)?;

            // On discrete GPUs (non-unified memory), Managed textures require an
            // explicit blit synchronize before the CPU can read back the rendered
            // data. Without this, get_bytes returns stale zeros.
            if !self.is_unified_memory {
                let blit = command_buffer.new_blit_command_encoder();
                blit.synchronize_resource(&target_texture);
                blit.end_encoding();
            }

            // Commit and wait for completion
            command_buffer.commit();
            command_buffer.wait_until_completed();

            read_texture_to_image(&target_texture)
        })
    }

    /// Renders a scene to a reused offscreen texture without reading pixels
    /// back or blocking on GPU completion.
    ///
    /// This mirrors the CPU cost of presenting a frame to a window (scene
    /// encoding, instance buffer writes, command submission) and is used by
    /// headless benchmark rendering, where the produced pixels are never
    /// inspected.
    #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
    pub fn render_scene(&mut self, scene: &Scene, size: Size<DevicePixels>) -> Result<()> {
        if size.width.0 <= 0 || size.height.0 <= 0 {
            anyhow::bail!("Invalid size for render_scene: {:?}", size);
        }

        objc2::rc::autoreleasepool(|_| {
            self.update_path_intermediate_textures(size);

            let needs_new_target = self.headless_render_target.as_ref().is_none_or(|texture| {
                texture.width() != size.width.0 as u64 || texture.height() != size.height.0 as u64
            });
            if needs_new_target {
                let texture_descriptor = metal::TextureDescriptor::new();
                texture_descriptor.set_width(size.width.0 as u64);
                texture_descriptor.set_height(size.height.0 as u64);
                texture_descriptor.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
                texture_descriptor.set_usage(
                    metal::MTLTextureUsage::RenderTarget | metal::MTLTextureUsage::ShaderRead,
                );
                texture_descriptor.set_storage_mode(metal::MTLStorageMode::Private);
                self.headless_render_target = Some(self.device.new_texture(&texture_descriptor));
            }
            let target_texture = self
                .headless_render_target
                .clone()
                .expect("just ensured the render target exists");

            let command_buffer = self.render_frame(scene, &target_texture, size)?;

            // Commit without waiting, mirroring presentation to a real window where
            // the CPU doesn't block on the GPU.
            command_buffer.commit();
            Ok(())
        })
    }

    fn draw_primitives_to_texture(
        &mut self,
        scene: &Scene,
        instance_bindings: &InstanceBindings,
        writer: &mut InstanceBufferWriter,
        texture: &metal::TextureRef,
        viewport_size: Size<DevicePixels>,
    ) -> Result<metal::CommandBuffer> {
        let command_queue = self.command_queue.clone();
        let command_buffer = command_queue.new_command_buffer();
        let alpha = if self.opaque { 1. } else { 0. };

        // [bees] 先收齐一帧的批次：模糊分组要往后看。queue 是已糊好、还没合成的组员（模糊序号、槽、合成参数），按画序排
        let batches: Vec<PrimitiveBatch> = scene.batches().collect();
        // [bees] Path 批与 Mesh 批先在帧外光栅化进预排图集，帧上只在各自的画序处复制回来
        let atlas = path_atlas::plan(scene, &batches, viewport_size, &mut self.atlas_memo);
        self.draw_atlas_pages(scene, &batches, &atlas, writer, command_buffer)?;
        probe::pages(atlas.extents.len() - atlas.reuse);
        // [bees] 这一帧用不上的懒建页闲过 IDLE_TRIM 即落下：拖牌时 4 页，放手后 2 页，多出的每页即一张视口大的 BGRA
        self.trim_atlas_pages(atlas.extents.len());
        // [bees] 窗底折进清屏色：一帧的第一枚图元若是铺满视口、不透明、无圆角无描边无遮罩的纯色 quad，
        // 它就是清屏色本身。分块渲染的 GPU 上清屏不花片元；5K 下这一枚整窗 quad 每帧 800 万片元，拖牌掉帧的元凶之一
        let floor = if self.opaque { floor_quad(scene, &batches, viewport_size) } else { None };
        let clear = floor.map_or(metal::MTLClearColor::new(0., 0., 0., alpha), |(_, c)| c);

        let mut command_encoder = new_command_encoder_for_texture(
            command_buffer,
            texture,
            viewport_size,
            Some(clear),
        );

        // [bees] 这一帧下一组模糊的起槽（backdrop_blur 的跨帧缓存）
        let mut next_slot = 0usize;
        let mut queue: std::collections::VecDeque<(usize, usize, Option<backdrop_blur::BackdropBlurComposite>)> =
            std::collections::VecDeque::new();
        for (at, batch) in batches.iter().enumerate() {
            probe::batch(batch);
            match batch.clone() {
                // [bees] A/B：BEES_PERF_NOSHADOW、NOQUAD、NOTEXT、NOSPRITE、NOPIXEL 在场即跳过那一类批，量它们占多少（只在开着 BEES_PERF 量性能时有意义）
                PrimitiveBatch::Shadows(_) if probe::skip("BEES_PERF_NOSHADOW") => {}
                PrimitiveBatch::Quads(_) if probe::skip("BEES_PERF_NOQUAD") => {}
                PrimitiveBatch::MonochromeSprites { .. } if probe::skip("BEES_PERF_NOTEXT") => {}
                PrimitiveBatch::PolychromeSprites { .. } if probe::skip("BEES_PERF_NOSPRITE") => {}
                PrimitiveBatch::PixelImages(_) if probe::skip("BEES_PERF_NOPIXEL") => {}
                PrimitiveBatch::Shadows(range) => {
                    self.draw_shadows(range, instance_bindings, viewport_size, command_encoder)
                }
                // 折进清屏色的那一枚不再画
                PrimitiveBatch::Quads(range) => {
                    let range = if floor.is_some_and(|(i, _)| i == range.start) { range.start + 1..range.end } else { range };
                    if let Err(error) = self.draw_quad_batch(scene, range, writer, instance_bindings, viewport_size, command_encoder) {
                        command_encoder.end_encoding();
                        return Err(error);
                    }
                }
                // [bees] 光栅化已在帧外做完（path_atlas.rs），这里只从页上复制回帧，不断开帧上的编码器
                PrimitiveBatch::Paths(_) | PrimitiveBatch::Meshes(_) => {
                    for piece in &atlas.slots[at] {
                        if let Err(error) = self.draw_atlas_sprites(scene, batch, piece, writer, viewport_size, command_encoder) {
                            command_encoder.end_encoding();
                            return Err(error);
                        }
                    }
                }
                PrimitiveBatch::Underlines(range) => {
                    self.draw_underlines(range, instance_bindings, viewport_size, command_encoder)
                }
                PrimitiveBatch::MonochromeSprites { texture_id, range } => self
                    .draw_monochrome_sprites(
                        texture_id,
                        range,
                        instance_bindings,
                        viewport_size,
                        command_encoder,
                    ),
                PrimitiveBatch::PolychromeSprites { texture_id, range } => self
                    .draw_polychrome_sprites(
                        texture_id,
                        range,
                        instance_bindings,
                        viewport_size,
                        command_encoder,
                    ),
                PrimitiveBatch::Surfaces(range) => self.draw_surfaces(
                    &scene.surfaces[range.clone()],
                    range.start,
                    instance_bindings,
                    viewport_size,
                    command_encoder,
                ),
                PrimitiveBatch::BackdropBlurs(_) if probe::skip_blur() => {}
                PrimitiveBatch::BackdropBlurs(range) => {
                    // [bees] 一组只结束一次帧上的编码器：组首处把全组从同一帧糊进各自的槽，各枚仍在自己的画序处合成。
                    // 入组的条件与叠着的渐进层的方差和见 backdrop_blur.rs 的 plan_group
                    for index in range {
                        if queue.front().is_none_or(|(i, _, _)| *i != index) {
                            queue.clear();
                            let group = backdrop_blur::plan_group(scene, &batches, at, index, viewport_size);
                            // [bees] 槽按一帧里的组序连号，组与组不共槽：上一帧糊好的结果留到下一帧，跨帧缓存才有得取
                            let base = next_slot;
                            next_slot += group.len();
                            let key = backdrop_blur::group_key(scene, &batches, at, &group, base, viewport_size);
                            if key.is_some_and(|k| self.backdrop_blur.holds(base, group.len(), k)) {
                                // 命中：底下的东西与上一帧逐像素相同，不断开编码器、不再糊
                                probe::blur_cached();
                                for (j, (i, sigma)) in group.into_iter().enumerate() {
                                    let params = self.backdrop_blur.cached(&scene.backdrop_blurs[i], sigma, base + j, viewport_size);
                                    queue.push_back((i, base + j, params));
                                }
                            } else {
                                probe::blur_group();
                                command_encoder.end_encoding();
                                let n = group.len();
                                for (j, (i, sigma)) in group.into_iter().enumerate() {
                                    let params = self.backdrop_blur.blur(
                                        &self.device,
                                        &scene.backdrop_blurs[i],
                                        sigma,
                                        base + j,
                                        texture,
                                        viewport_size,
                                        &self.unit_vertices,
                                        command_buffer,
                                    );
                                    queue.push_back((i, base + j, params));
                                }
                                self.backdrop_blur.stamp(base, n, key);
                                command_encoder =
                                    new_command_encoder_for_texture(command_buffer, texture, viewport_size, None);
                            }
                        }
                        if let Some((_, slot, Some(params))) = queue.pop_front() {
                            self.backdrop_blur.composite(
                                &params,
                                slot,
                                viewport_size,
                                &self.unit_vertices,
                                command_encoder,
                            );
                        }
                    }
                }
                // [cell] 高光只加光、不读帧，在帧上的编码器里直接画
                PrimitiveBatch::GlassLights(range) => self.glass_light.draw(
                    &scene.glass_lights[range],
                    viewport_size,
                    &self.unit_vertices,
                    command_encoder,
                ),
                // [bees] 粒子只往帧上叠色、不读帧，在帧上的编码器里直接画
                PrimitiveBatch::Particles(range) => self.particles.draw(
                    &self.device,
                    self.is_unified_memory,
                    &scene.particles[range],
                    viewport_size,
                    &self.unit_vertices,
                    command_encoder,
                ),
                // [bees] 地形不读帧，整块不透明地画在帧上
                PrimitiveBatch::Terrains(range) => {
                    self.terrain.draw(&scene.terrains[range], viewport_size, command_encoder)
                }
                // [bees] 通行证舞台不读帧，四趟都直接画在帧上
                PrimitiveBatch::PassStages(range) => {
                    self.pass_stage.draw(&scene.pass_stages[range], viewport_size, command_encoder)
                }
                // [cell] 贴边流光不读帧，一枚一个四边形直接画在帧上
                PrimitiveBatch::EdgeAuras(range) => {
                    self.edge_aura.draw(&scene.edge_auras[range], viewport_size, command_encoder)
                }
                // [cell] 粉尘溶解：Capture 断开帧编码器把紧贴 bounds 的帧像素 blit 进独立纹理再以 Load 重开，Draw 无状态实例粒直画
                PrimitiveBatch::Dusts(range) => {
                    for paint in &scene.dusts[range] {
                        if paint.mode == gpui::DustMode::Capture {
                            command_encoder.end_encoding();
                            self.dust.capture(&self.device, paint, texture, command_buffer);
                            command_encoder = new_command_encoder_for_texture(command_buffer, texture, viewport_size, None);
                        } else {
                            self.dust.draw(paint, viewport_size, command_encoder);
                        }
                    }
                }
                // [bees] 像素图不读帧，逐枚挂上自己的图集纹理直接画在帧上
                PrimitiveBatch::PixelImages(range) => self.pixel_image.draw(
                    &scene.pixel_images[range],
                    &self.sprite_atlas,
                    viewport_size,
                    command_encoder,
                ),
                // [bees] 特效逐枚画：读帧的两种与快照先断开帧上的编码器、把牌框下的帧 blit 出来，再以 Load 重开（纪元保证先画的都已在帧上）
                PrimitiveBatch::Fxs(range) => {
                    for paint in &scene.fxs[range] {
                        if fx::FxRenderer::wants_capture(paint, viewport_size) {
                            command_encoder.end_encoding();
                            self.fx.capture(&self.device, paint, texture, viewport_size, command_buffer);
                            command_encoder = new_command_encoder_for_texture(command_buffer, texture, viewport_size, None);
                        }
                        self.fx.draw(&self.device, paint, viewport_size, command_encoder);
                    }
                }
                PrimitiveBatch::SubpixelSprites { .. } => unreachable!(),
            }
        }

        command_encoder.end_encoding();
        // [bees] 闲置的离屏纹理落下：牌特效的两张视口拷贝、这一帧没用到的模糊槽
        self.fx.trim();
        self.backdrop_blur.trim(next_slot);
        probe::frame();

        Ok(command_buffer.to_owned())
    }

    fn draw_shadows(
        &self,
        shadows: Range<usize>,
        instance_bindings: &InstanceBindings,
        viewport_size: Size<DevicePixels>,
        command_encoder: &metal::RenderCommandEncoderRef,
    ) {
        if shadows.is_empty() {
            return;
        }

        command_encoder.set_render_pipeline_state(&self.shadows_pipeline_state);
        command_encoder.set_vertex_buffer(
            ShadowInputIndex::Vertices as u64,
            Some(&self.unit_vertices),
            0,
        );
        command_encoder.set_vertex_buffer(
            ShadowInputIndex::Shadows as u64,
            Some(&instance_bindings.shadows.buffer),
            instance_bindings.shadows.offset as u64,
        );
        command_encoder.set_fragment_buffer(
            ShadowInputIndex::Shadows as u64,
            Some(&instance_bindings.shadows.buffer),
            instance_bindings.shadows.offset as u64,
        );
        command_encoder.set_vertex_bytes(
            ShadowInputIndex::ViewportSize as u64,
            mem::size_of_val(&viewport_size) as u64,
            &viewport_size as *const Size<DevicePixels> as *const _,
        );

        command_encoder.draw_primitives_instanced_base_instance(
            metal::MTLPrimitiveType::Triangle,
            0,
            6,
            shadows.len() as u64,
            shadows.start as u64,
        );
    }

    /// [bees] 一批 quad：有大块圆角的即拆（quad_split），拆出的件另写一段实例缓冲；没有即照原路画
    fn draw_quad_batch(
        &self,
        scene: &Scene,
        range: Range<usize>,
        writer: &mut InstanceBufferWriter,
        instance_bindings: &InstanceBindings,
        viewport_size: Size<DevicePixels>,
        command_encoder: &metal::RenderCommandEncoderRef,
    ) -> Result<()> {
        let quads = &scene.quads[range.clone()];
        if !quads.iter().any(quad_split::splittable) {
            self.draw_quads(range, instance_bindings, viewport_size, command_encoder);
            return Ok(());
        }
        let mut out = Vec::with_capacity(quads.len() + 6);
        for q in quads {
            if quad_split::splittable(q) {
                quad_split::split(q, &mut out);
            } else {
                out.push(*q);
            }
        }
        let binding = writer.write(&out)?;
        self.encode_quads(&binding.buffer, binding.offset, 0..out.len(), viewport_size, command_encoder);
        Ok(())
    }

    fn draw_quads(
        &self,
        quads: Range<usize>,
        instance_bindings: &InstanceBindings,
        viewport_size: Size<DevicePixels>,
        command_encoder: &metal::RenderCommandEncoderRef,
    ) {
        self.encode_quads(&instance_bindings.quads.buffer, instance_bindings.quads.offset, quads, viewport_size, command_encoder);
    }

    /// quad 管线画 buffer（自 offset 起）里的第 quads 枚
    fn encode_quads(
        &self,
        buffer: &metal::BufferRef,
        offset: usize,
        quads: Range<usize>,
        viewport_size: Size<DevicePixels>,
        command_encoder: &metal::RenderCommandEncoderRef,
    ) {
        if quads.is_empty() {
            return;
        }

        command_encoder.set_render_pipeline_state(&self.quads_pipeline_state);
        command_encoder.set_vertex_buffer(
            QuadInputIndex::Vertices as u64,
            Some(&self.unit_vertices),
            0,
        );
        command_encoder.set_vertex_buffer(QuadInputIndex::Quads as u64, Some(buffer), offset as u64);
        command_encoder.set_fragment_buffer(QuadInputIndex::Quads as u64, Some(buffer), offset as u64);
        command_encoder.set_vertex_bytes(
            QuadInputIndex::ViewportSize as u64,
            mem::size_of_val(&viewport_size) as u64,
            &viewport_size as *const Size<DevicePixels> as *const _,
        );

        command_encoder.draw_primitives_instanced_base_instance(
            metal::MTLPrimitiveType::Triangle,
            0,
            6,
            quads.len() as u64,
            quads.start as u64,
        );
    }

    fn draw_underlines(
        &self,
        underlines: Range<usize>,
        instance_bindings: &InstanceBindings,
        viewport_size: Size<DevicePixels>,
        command_encoder: &metal::RenderCommandEncoderRef,
    ) {
        if underlines.is_empty() {
            return;
        }

        command_encoder.set_render_pipeline_state(&self.underlines_pipeline_state);
        command_encoder.set_vertex_buffer(
            UnderlineInputIndex::Vertices as u64,
            Some(&self.unit_vertices),
            0,
        );
        command_encoder.set_vertex_buffer(
            UnderlineInputIndex::Underlines as u64,
            Some(&instance_bindings.underlines.buffer),
            instance_bindings.underlines.offset as u64,
        );
        command_encoder.set_fragment_buffer(
            UnderlineInputIndex::Underlines as u64,
            Some(&instance_bindings.underlines.buffer),
            instance_bindings.underlines.offset as u64,
        );
        command_encoder.set_vertex_bytes(
            UnderlineInputIndex::ViewportSize as u64,
            mem::size_of_val(&viewport_size) as u64,
            &viewport_size as *const Size<DevicePixels> as *const _,
        );

        command_encoder.draw_primitives_instanced_base_instance(
            metal::MTLPrimitiveType::Triangle,
            0,
            6,
            underlines.len() as u64,
            underlines.start as u64,
        );
    }

    fn draw_monochrome_sprites(
        &self,
        texture_id: AtlasTextureId,
        sprites: Range<usize>,
        instance_bindings: &InstanceBindings,
        viewport_size: Size<DevicePixels>,
        command_encoder: &metal::RenderCommandEncoderRef,
    ) {
        if sprites.is_empty() {
            return;
        }

        let Some(texture) = self.sprite_atlas.metal_texture(texture_id) else {
            return;
        };
        let texture_size = size(
            DevicePixels(texture.width() as i32),
            DevicePixels(texture.height() as i32),
        );
        command_encoder.set_render_pipeline_state(&self.monochrome_sprites_pipeline_state);
        command_encoder.set_vertex_buffer(
            SpriteInputIndex::Vertices as u64,
            Some(&self.unit_vertices),
            0,
        );
        command_encoder.set_vertex_buffer(
            SpriteInputIndex::Sprites as u64,
            Some(&instance_bindings.monochrome_sprites.buffer),
            instance_bindings.monochrome_sprites.offset as u64,
        );
        command_encoder.set_vertex_bytes(
            SpriteInputIndex::ViewportSize as u64,
            mem::size_of_val(&viewport_size) as u64,
            &viewport_size as *const Size<DevicePixels> as *const _,
        );
        command_encoder.set_vertex_bytes(
            SpriteInputIndex::AtlasTextureSize as u64,
            mem::size_of_val(&texture_size) as u64,
            &texture_size as *const Size<DevicePixels> as *const _,
        );
        command_encoder.set_fragment_buffer(
            SpriteInputIndex::Sprites as u64,
            Some(&instance_bindings.monochrome_sprites.buffer),
            instance_bindings.monochrome_sprites.offset as u64,
        );
        command_encoder.set_fragment_texture(SpriteInputIndex::AtlasTexture as u64, Some(&texture));

        command_encoder.draw_primitives_instanced_base_instance(
            metal::MTLPrimitiveType::Triangle,
            0,
            6,
            sprites.len() as u64,
            sprites.start as u64,
        );
    }

    fn draw_polychrome_sprites(
        &self,
        texture_id: AtlasTextureId,
        sprites: Range<usize>,
        instance_bindings: &InstanceBindings,
        viewport_size: Size<DevicePixels>,
        command_encoder: &metal::RenderCommandEncoderRef,
    ) {
        if sprites.is_empty() {
            return;
        }

        let Some(texture) = self.sprite_atlas.metal_texture(texture_id) else {
            return;
        };
        let texture_size = size(
            DevicePixels(texture.width() as i32),
            DevicePixels(texture.height() as i32),
        );
        command_encoder.set_render_pipeline_state(&self.polychrome_sprites_pipeline_state);
        command_encoder.set_vertex_buffer(
            SpriteInputIndex::Vertices as u64,
            Some(&self.unit_vertices),
            0,
        );
        command_encoder.set_vertex_buffer(
            SpriteInputIndex::Sprites as u64,
            Some(&instance_bindings.polychrome_sprites.buffer),
            instance_bindings.polychrome_sprites.offset as u64,
        );
        command_encoder.set_vertex_bytes(
            SpriteInputIndex::ViewportSize as u64,
            mem::size_of_val(&viewport_size) as u64,
            &viewport_size as *const Size<DevicePixels> as *const _,
        );
        command_encoder.set_vertex_bytes(
            SpriteInputIndex::AtlasTextureSize as u64,
            mem::size_of_val(&texture_size) as u64,
            &texture_size as *const Size<DevicePixels> as *const _,
        );
        command_encoder.set_fragment_buffer(
            SpriteInputIndex::Sprites as u64,
            Some(&instance_bindings.polychrome_sprites.buffer),
            instance_bindings.polychrome_sprites.offset as u64,
        );
        command_encoder.set_fragment_texture(SpriteInputIndex::AtlasTexture as u64, Some(&texture));

        command_encoder.draw_primitives_instanced_base_instance(
            metal::MTLPrimitiveType::Triangle,
            0,
            6,
            sprites.len() as u64,
            sprites.start as u64,
        );
    }

    fn draw_surfaces(
        &mut self,
        surfaces: &[PaintSurface],
        first_surface: usize,
        instance_bindings: &InstanceBindings,
        viewport_size: Size<DevicePixels>,
        command_encoder: &metal::RenderCommandEncoderRef,
    ) {
        if surfaces.is_empty() {
            return;
        }

        command_encoder.set_render_pipeline_state(&self.surfaces_pipeline_state);
        command_encoder.set_vertex_buffer(
            SurfaceInputIndex::Vertices as u64,
            Some(&self.unit_vertices),
            0,
        );
        command_encoder.set_vertex_buffer(
            SurfaceInputIndex::Surfaces as u64,
            Some(&instance_bindings.surfaces.buffer),
            instance_bindings.surfaces.offset as u64,
        );
        command_encoder.set_fragment_buffer(
            SurfaceInputIndex::Surfaces as u64,
            Some(&instance_bindings.surfaces.buffer),
            instance_bindings.surfaces.offset as u64,
        );
        command_encoder.set_vertex_bytes(
            SurfaceInputIndex::ViewportSize as u64,
            mem::size_of_val(&viewport_size) as u64,
            &viewport_size as *const Size<DevicePixels> as *const _,
        );

        for (index, surface) in surfaces.iter().enumerate() {
            // [cell] 透孔没有纹理：换 destination-out 管线擦薄已画内容，下一枚帧再换回。
            let Some(image_buffer) = &surface.image_buffer else {
                let no_texture = size(DevicePixels(0), DevicePixels(0));
                command_encoder.set_vertex_bytes(
                    SurfaceInputIndex::TextureSize as u64,
                    mem::size_of_val(&no_texture) as u64,
                    &no_texture as *const Size<DevicePixels> as *const _,
                );
                command_encoder.set_render_pipeline_state(&self.underlay_pipeline_state);
                command_encoder.draw_primitives_instanced_base_instance(
                    metal::MTLPrimitiveType::Triangle,
                    0,
                    6,
                    1,
                    (first_surface + index) as u64,
                );
                command_encoder.set_render_pipeline_state(&self.surfaces_pipeline_state);
                continue;
            };
            let texture_size = size(
                DevicePixels::from(image_buffer.get_width() as i32),
                DevicePixels::from(image_buffer.get_height() as i32),
            );

            // [cell] 两种NV12用相同纹理格式，range由每帧转换系数决定。
            let format = image_buffer.get_pixel_format();
            assert!(format == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange || format == kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);

            let y_texture = self
                .core_video_texture_cache
                .create_texture_from_image(
                    image_buffer.as_concrete_TypeRef(),
                    None,
                    MTLPixelFormat::R8Unorm,
                    image_buffer.get_width_of_plane(0),
                    image_buffer.get_height_of_plane(0),
                    0,
                )
                .unwrap();
            let cb_cr_texture = self
                .core_video_texture_cache
                .create_texture_from_image(
                    image_buffer.as_concrete_TypeRef(),
                    None,
                    MTLPixelFormat::RG8Unorm,
                    image_buffer.get_width_of_plane(1),
                    image_buffer.get_height_of_plane(1),
                    1,
                )
                .unwrap();

            command_encoder.set_vertex_bytes(
                SurfaceInputIndex::TextureSize as u64,
                mem::size_of_val(&texture_size) as u64,
                &texture_size as *const Size<DevicePixels> as *const _,
            );
            // let y_texture = y_texture.get_texture().unwrap().
            command_encoder.set_fragment_texture(SurfaceInputIndex::YTexture as u64, unsafe {
                let texture = CVMetalTextureGetTexture(y_texture.as_concrete_TypeRef());
                Some(metal::TextureRef::from_ptr(texture as *mut _))
            });
            command_encoder.set_fragment_texture(SurfaceInputIndex::CbCrTexture as u64, unsafe {
                let texture = CVMetalTextureGetTexture(cb_cr_texture.as_concrete_TypeRef());
                Some(metal::TextureRef::from_ptr(texture as *mut _))
            });

            command_encoder.draw_primitives_instanced_base_instance(
                metal::MTLPrimitiveType::Triangle,
                0,
                6,
                1,
                (first_surface + index) as u64,
            );
        }
    }
}

/// [bees] 能折进清屏色的窗底：第一批是 quad 批，它的第一枚铺满视口、裁剪框也铺满、纯色且不透明、
/// 四角与描边与圆角遮罩全为零。答它在 scene.quads 里的下标与清屏色（同着色器的 hsla_to_rgba，帧缓冲非 sRGB，不过伽马）
fn floor_quad(scene: &Scene, batches: &[PrimitiveBatch], viewport: Size<DevicePixels>) -> Option<(usize, metal::MTLClearColor)> {
    let PrimitiveBatch::Quads(range) = batches.first()? else { return None };
    let quad = scene.quads.get(range.start)?;
    let (w, h) = (viewport.width.0 as f32, viewport.height.0 as f32);
    let covers = |b: &Bounds<ScaledPixels>| b.origin.x.0 <= 0. && b.origin.y.0 <= 0. && b.origin.x.0 + b.size.width.0 >= w && b.origin.y.0 + b.size.height.0 >= h;
    let zero = |c: &gpui::Corners<ScaledPixels>| c.top_left.0 <= 0. && c.top_right.0 <= 0. && c.bottom_right.0 <= 0. && c.bottom_left.0 <= 0.;
    let e = &quad.border_widths;
    let plain = e.top.0 <= 0. && e.right.0 <= 0. && e.bottom.0 <= 0. && e.left.0 <= 0.;
    if !(covers(&quad.bounds) && covers(&quad.content_mask.bounds) && zero(&quad.corner_radii) && zero(&quad.corner_mask.corner_radii) && plain) {
        return None;
    }
    let solid = quad.background.as_solid().filter(|c| c.a >= 1.)?;
    let rgba = gpui::Rgba::from(solid);
    Some((range.start, metal::MTLClearColor::new(rgba.r as f64, rgba.g as f64, rgba.b as f64, 1.)))
}

fn new_command_encoder_for_texture<'a>(
    command_buffer: &'a metal::CommandBufferRef,
    texture: &'a metal::TextureRef,
    viewport_size: Size<DevicePixels>,
    clear_color: Option<metal::MTLClearColor>,
) -> &'a metal::RenderCommandEncoderRef {
    let render_pass_descriptor = metal::RenderPassDescriptor::new();
    let color_attachment = render_pass_descriptor
        .color_attachments()
        .object_at(0)
        .unwrap();
    color_attachment.set_texture(Some(texture));
    color_attachment.set_store_action(metal::MTLStoreAction::Store);
    if let Some(clear_color) = clear_color {
        color_attachment.set_load_action(metal::MTLLoadAction::Clear);
        color_attachment.set_clear_color(clear_color);
    } else {
        color_attachment.set_load_action(metal::MTLLoadAction::Load);
    }

    let command_encoder = command_buffer.new_render_command_encoder(render_pass_descriptor);
    command_encoder.set_viewport(metal::MTLViewport {
        originX: 0.0,
        originY: 0.0,
        width: i32::from(viewport_size.width) as f64,
        height: i32::from(viewport_size.height) as f64,
        znear: 0.0,
        zfar: 1.0,
    });
    command_encoder
}

// [bees] 开发自检的自拍：截图工具要系统的屏幕录制权限，应用回读自己的帧不要。
// BEES_SNAPSHOT=<路径.png> 打开；每秒至多一帧，原子换名落盘（先写 .tmp 再改名），读的一方不会读到半张图。
// 变量不设即一次判空，发布包里从来不设。
mod snapshot {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    static PATH: std::sync::LazyLock<Option<std::path::PathBuf>> = std::sync::LazyLock::new(|| std::env::var_os("BEES_SNAPSHOT").map(Into::into));
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);

    pub fn due() -> bool {
        if PATH.is_none() {
            return false;
        }
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return false;
        }
        *last = Some(Instant::now());
        true
    }

    pub fn write(texture: &metal::TextureRef) {
        let Some(path) = PATH.as_ref() else { return };
        let tmp = path.with_extension("tmp.png");
        match super::read_texture_to_image(texture).and_then(|img| img.save(&tmp).map_err(Into::into)) {
            Ok(()) => {
                let _ = std::fs::rename(&tmp, path);
            }
            Err(error) => log::error!("[bees] snapshot: {error:#}"),
        }
    }
}

fn read_texture_to_image(texture: &metal::TextureRef) -> Result<image::RgbaImage> {
    let width = texture.width() as u32;
    let height = texture.height() as u32;
    let bytes_per_row = width as usize * 4;
    let mut pixels = vec![0u8; height as usize * bytes_per_row];

    let region = metal::MTLRegion {
        origin: metal::MTLOrigin { x: 0, y: 0, z: 0 },
        size: metal::MTLSize {
            width: width as u64,
            height: height as u64,
            depth: 1,
        },
    };
    texture.get_bytes(
        pixels.as_mut_ptr() as *mut std::ffi::c_void,
        bytes_per_row as u64,
        region,
        0,
    );

    // Convert BGRA to RGBA (swap B and R channels)
    for chunk in pixels.chunks_exact_mut(4) {
        chunk.swap(0, 2);
    }

    image::RgbaImage::from_raw(width, height, pixels).context("failed to create RgbaImage from pixel data")
}

fn build_pipeline_state(
    device: &metal::DeviceRef,
    library: &metal::LibraryRef,
    label: &str,
    vertex_fn_name: &str,
    fragment_fn_name: &str,
    pixel_format: metal::MTLPixelFormat,
) -> metal::RenderPipelineState {
    build_pipeline_state_with_alpha(device, library, label, vertex_fn_name, fragment_fn_name, pixel_format, false)
}

// [cell] 视频片元与 backdrop 合成输出预乘alpha；其它既有图元维持原混合因子。
fn build_pipeline_state_with_alpha(
    device: &metal::DeviceRef,
    library: &metal::LibraryRef,
    label: &str,
    vertex_fn_name: &str,
    fragment_fn_name: &str,
    pixel_format: metal::MTLPixelFormat,
    premultiplied: bool,
) -> metal::RenderPipelineState {
    let vertex_fn = library
        .get_function(vertex_fn_name, None)
        .expect("error locating vertex function");
    let fragment_fn = library
        .get_function(fragment_fn_name, None)
        .expect("error locating fragment function");

    let descriptor = metal::RenderPipelineDescriptor::new();
    descriptor.set_label(label);
    descriptor.set_vertex_function(Some(vertex_fn.as_ref()));
    descriptor.set_fragment_function(Some(fragment_fn.as_ref()));
    let color_attachment = descriptor.color_attachments().object_at(0).unwrap();
    color_attachment.set_pixel_format(pixel_format);
    color_attachment.set_blending_enabled(true);
    color_attachment.set_rgb_blend_operation(metal::MTLBlendOperation::Add);
    color_attachment.set_alpha_blend_operation(metal::MTLBlendOperation::Add);
    color_attachment.set_source_rgb_blend_factor(if premultiplied { metal::MTLBlendFactor::One } else { metal::MTLBlendFactor::SourceAlpha });
    color_attachment.set_source_alpha_blend_factor(metal::MTLBlendFactor::One);
    color_attachment.set_destination_rgb_blend_factor(metal::MTLBlendFactor::OneMinusSourceAlpha);
    color_attachment.set_destination_alpha_blend_factor(if premultiplied { metal::MTLBlendFactor::OneMinusSourceAlpha } else { metal::MTLBlendFactor::One });

    device
        .new_render_pipeline_state(&descriptor)
        .expect("could not create render pipeline state")
}

// [cell] destination-out：dst ×= (1 − 覆盖率 × 透明度)，色与 alpha 同比擦薄，片元自身不着色。
fn build_underlay_pipeline_state(
    device: &metal::DeviceRef,
    library: &metal::LibraryRef,
    pixel_format: metal::MTLPixelFormat,
) -> metal::RenderPipelineState {
    let vertex_fn = library
        .get_function("surface_vertex", None)
        .expect("error locating vertex function");
    let fragment_fn = library
        .get_function("surface_underlay_fragment", None)
        .expect("error locating fragment function");
    let descriptor = metal::RenderPipelineDescriptor::new();
    descriptor.set_label("surface_underlays");
    descriptor.set_vertex_function(Some(vertex_fn.as_ref()));
    descriptor.set_fragment_function(Some(fragment_fn.as_ref()));
    let color_attachment = descriptor.color_attachments().object_at(0).unwrap();
    color_attachment.set_pixel_format(pixel_format);
    color_attachment.set_blending_enabled(true);
    color_attachment.set_rgb_blend_operation(metal::MTLBlendOperation::Add);
    color_attachment.set_alpha_blend_operation(metal::MTLBlendOperation::Add);
    color_attachment.set_source_rgb_blend_factor(metal::MTLBlendFactor::Zero);
    color_attachment.set_source_alpha_blend_factor(metal::MTLBlendFactor::Zero);
    color_attachment.set_destination_rgb_blend_factor(metal::MTLBlendFactor::OneMinusSourceAlpha);
    color_attachment.set_destination_alpha_blend_factor(metal::MTLBlendFactor::OneMinusSourceAlpha);
    device
        .new_render_pipeline_state(&descriptor)
        .expect("could not create render pipeline state")
}

fn build_path_sprite_pipeline_state(
    device: &metal::DeviceRef,
    library: &metal::LibraryRef,
    label: &str,
    vertex_fn_name: &str,
    fragment_fn_name: &str,
    pixel_format: metal::MTLPixelFormat,
) -> metal::RenderPipelineState {
    let vertex_fn = library
        .get_function(vertex_fn_name, None)
        .expect("error locating vertex function");
    let fragment_fn = library
        .get_function(fragment_fn_name, None)
        .expect("error locating fragment function");

    let descriptor = metal::RenderPipelineDescriptor::new();
    descriptor.set_label(label);
    descriptor.set_vertex_function(Some(vertex_fn.as_ref()));
    descriptor.set_fragment_function(Some(fragment_fn.as_ref()));
    let color_attachment = descriptor.color_attachments().object_at(0).unwrap();
    color_attachment.set_pixel_format(pixel_format);
    color_attachment.set_blending_enabled(true);
    color_attachment.set_rgb_blend_operation(metal::MTLBlendOperation::Add);
    color_attachment.set_alpha_blend_operation(metal::MTLBlendOperation::Add);
    color_attachment.set_source_rgb_blend_factor(metal::MTLBlendFactor::One);
    color_attachment.set_source_alpha_blend_factor(metal::MTLBlendFactor::One);
    color_attachment.set_destination_rgb_blend_factor(metal::MTLBlendFactor::OneMinusSourceAlpha);
    color_attachment.set_destination_alpha_blend_factor(metal::MTLBlendFactor::One);

    device
        .new_render_pipeline_state(&descriptor)
        .expect("could not create render pipeline state")
}

fn build_path_rasterization_pipeline_state(
    device: &metal::DeviceRef,
    library: &metal::LibraryRef,
    label: &str,
    vertex_fn_name: &str,
    fragment_fn_name: &str,
    pixel_format: metal::MTLPixelFormat,
    path_sample_count: u32,
) -> metal::RenderPipelineState {
    let vertex_fn = library
        .get_function(vertex_fn_name, None)
        .expect("error locating vertex function");
    let fragment_fn = library
        .get_function(fragment_fn_name, None)
        .expect("error locating fragment function");

    let descriptor = metal::RenderPipelineDescriptor::new();
    descriptor.set_label(label);
    descriptor.set_vertex_function(Some(vertex_fn.as_ref()));
    descriptor.set_fragment_function(Some(fragment_fn.as_ref()));
    if path_sample_count > 1 {
        descriptor.set_raster_sample_count(path_sample_count as _);
        descriptor.set_alpha_to_coverage_enabled(false);
    }
    let color_attachment = descriptor.color_attachments().object_at(0).unwrap();
    color_attachment.set_pixel_format(pixel_format);
    color_attachment.set_blending_enabled(true);
    color_attachment.set_rgb_blend_operation(metal::MTLBlendOperation::Add);
    color_attachment.set_alpha_blend_operation(metal::MTLBlendOperation::Add);
    color_attachment.set_source_rgb_blend_factor(metal::MTLBlendFactor::One);
    color_attachment.set_source_alpha_blend_factor(metal::MTLBlendFactor::One);
    color_attachment.set_destination_rgb_blend_factor(metal::MTLBlendFactor::OneMinusSourceAlpha);
    color_attachment.set_destination_alpha_blend_factor(metal::MTLBlendFactor::OneMinusSourceAlpha);

    device
        .new_render_pipeline_state(&descriptor)
        .expect("could not create render pipeline state")
}

#[derive(Clone)]
struct InstanceBinding {
    buffer: metal::Buffer,
    offset: usize,
}

struct InstanceBindings {
    quads: InstanceBinding,
    shadows: InstanceBinding,
    underlines: InstanceBinding,
    monochrome_sprites: InstanceBinding,
    polychrome_sprites: InstanceBinding,
    surfaces: InstanceBinding,
}

fn write_instances(scene: &Scene, writer: &mut InstanceBufferWriter) -> Result<InstanceBindings> {
    Ok(InstanceBindings {
        quads: writer.write(&scene.quads)?,
        shadows: writer.write(&scene.shadows)?,
        underlines: writer.write(&scene.underlines)?,
        monochrome_sprites: writer.write(&scene.monochrome_sprites)?,
        polychrome_sprites: writer.write(&scene.polychrome_sprites)?,
        surfaces: writer.write_iter(scene.surfaces.iter().map(|surface| SurfaceBounds {
            bounds: surface.bounds,
            content_mask: surface.content_mask,
            corner_radii: surface.corner_radii,
            corner_shape: surface.corner_shape,
            opacity: surface.opacity,
            uv_transform: surface.uv_transform,
            yuv_r: surface.yuv_rows[0],
            yuv_g: surface.yuv_rows[1],
            yuv_b: surface.yuv_rows[2],
            corner_mask: surface.corner_mask,
        }))?,
    })
}

struct InstanceBufferWriter {
    device: metal::Device,
    pool: Arc<Mutex<InstanceBufferPool>>,
    unified_memory: bool,
    filled: Vec<(InstanceBuffer, usize)>,
    current: InstanceBuffer,
    offset: usize,
}

impl InstanceBufferWriter {
    fn new(
        device: &metal::Device,
        pool: &Arc<Mutex<InstanceBufferPool>>,
        unified_memory: bool,
    ) -> Self {
        let current = pool.lock().acquire(device, unified_memory);
        Self {
            device: device.clone(),
            pool: pool.clone(),
            unified_memory,
            filled: Vec::new(),
            current,
            offset: 0,
        }
    }

    fn allocate<T>(&mut self, count: usize) -> Result<(InstanceBinding, &mut [MaybeUninit<T>])> {
        let size = mem::size_of::<T>() * count;
        let mut offset = self.offset.next_multiple_of(INSTANCE_BUFFER_ALIGNMENT);
        if offset + size > self.current.size {
            self.grow(size)?;
            offset = 0;
        }
        self.offset = offset + size;

        let binding = InstanceBinding {
            buffer: self.current.metal_buffer.clone(),
            offset,
        };
        // Safety: the reservation lies within a buffer this frame owns
        // exclusively, and never overlaps one handed out earlier.
        let values = unsafe {
            let start = (self.current.metal_buffer.contents() as *mut u8).add(offset);
            slice::from_raw_parts_mut(start.cast::<MaybeUninit<T>>(), count)
        };
        Ok((binding, values))
    }

    fn write<T>(&mut self, values: &[T]) -> Result<InstanceBinding> {
        let (binding, destination) = self.allocate::<T>(values.len())?;
        unsafe {
            ptr::copy_nonoverlapping(
                values.as_ptr(),
                destination.as_mut_ptr().cast::<T>(),
                values.len(),
            );
        }
        Ok(binding)
    }

    fn write_iter<T>(
        &mut self,
        values: impl ExactSizeIterator<Item = T>,
    ) -> Result<InstanceBinding> {
        let (binding, destination) = self.allocate::<T>(values.len())?;
        for (slot, value) in destination.iter_mut().zip(values) {
            slot.write(value);
        }
        Ok(binding)
    }

    fn grow(&mut self, required: usize) -> Result<()> {
        let mut pool = self.pool.lock();
        let buffer_size = (pool.buffer_size * 2)
            .max(required.next_power_of_two())
            .min(MAX_INSTANCE_BUFFER_SIZE);
        anyhow::ensure!(
            buffer_size >= required,
            "instance buffer needs {required} bytes, above the maximum of {MAX_INSTANCE_BUFFER_SIZE}"
        );
        anyhow::ensure!(
            buffer_size > self.current.size,
            "frame instance data exceeds the {MAX_INSTANCE_BUFFER_SIZE}-byte maximum"
        );
        if buffer_size != pool.buffer_size {
            log::info!("increased instance buffer size to {buffer_size}");
            pool.reset(buffer_size);
        }
        let buffer = pool.acquire(&self.device, self.unified_memory);
        drop(pool);

        let filled = mem::replace(&mut self.current, buffer);
        self.filled.push((filled, self.offset));
        self.offset = 0;
        Ok(())
    }

    fn finish(self) -> InstanceBuffer {
        let Self {
            unified_memory,
            filled,
            current,
            offset,
            ..
        } = self;

        if !unified_memory {
            for (buffer, written) in &filled {
                if *written == 0 {
                    continue;
                }
                buffer.metal_buffer.did_modify_range(NSRange {
                    location: 0,
                    length: *written as NSUInteger,
                });
            }
            if offset > 0 {
                current.metal_buffer.did_modify_range(NSRange {
                    location: 0,
                    length: offset as NSUInteger,
                });
            }
        }

        // Metal retains encoded resources until the command buffer completes.
        // Only the final, largest buffer is worth keeping in the pool.
        drop(filled);
        current
    }
}

#[repr(C)]
enum ShadowInputIndex {
    Vertices = 0,
    Shadows = 1,
    ViewportSize = 2,
}

#[repr(C)]
enum QuadInputIndex {
    Vertices = 0,
    Quads = 1,
    ViewportSize = 2,
}

#[repr(C)]
enum UnderlineInputIndex {
    Vertices = 0,
    Underlines = 1,
    ViewportSize = 2,
}

#[repr(C)]
enum SpriteInputIndex {
    Vertices = 0,
    Sprites = 1,
    ViewportSize = 2,
    AtlasTextureSize = 3,
    AtlasTexture = 4,
}

#[repr(C)]
enum SurfaceInputIndex {
    Vertices = 0,
    Surfaces = 1,
    ViewportSize = 2,
    TextureSize = 3,
    YTexture = 4,
    CbCrTexture = 5,
}

#[repr(C)]
enum PathRasterizationInputIndex {
    Vertices = 0,
    ViewportSize = 1,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[repr(C)]
pub struct PathSprite {
    pub bounds: Bounds<ScaledPixels>,
}

#[derive(Clone, Debug, PartialEq)]
#[repr(C)]
pub struct SurfaceBounds {
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub corner_radii: gpui::Corners<ScaledPixels>,
    /// [bees] 自身超椭圆角形 K（<= 1 圆弧，2.0 squircle）
    pub corner_shape: f32,
    pub opacity: f32,
    pub uv_transform: [f32; 6],
    pub yuv_r: [f32; 4],
    pub yuv_g: [f32; 4],
    pub yuv_b: [f32; 4],
    /// [bees] 圆角内容遮罩
    pub corner_mask: gpui::CornerMask<ScaledPixels>,
}

#[cfg(any(test, feature = "bench-support", feature = "test-support"))]
pub struct MetalHeadlessRenderer {
    renderer: MetalRenderer,
}

#[cfg(any(test, feature = "bench-support", feature = "test-support"))]
impl MetalHeadlessRenderer {
    pub fn new() -> Self {
        let instance_buffer_pool = Arc::new(Mutex::new(InstanceBufferPool::default()));
        let renderer = MetalRenderer::new_headless(instance_buffer_pool);
        Self { renderer }
    }
}

#[cfg(any(test, feature = "bench-support", feature = "test-support"))]
impl gpui::PlatformHeadlessRenderer for MetalHeadlessRenderer {
    fn render_scene_to_image(
        &mut self,
        scene: &Scene,
        size: Size<DevicePixels>,
    ) -> anyhow::Result<image::RgbaImage> {
        self.renderer.render_scene_to_image(scene, size)
    }

    fn render_scene(&mut self, scene: &Scene, size: Size<DevicePixels>) -> anyhow::Result<()> {
        self.renderer.render_scene(scene, size)
    }

    fn sprite_atlas(&self) -> Arc<dyn gpui::PlatformAtlas> {
        self.renderer.sprite_atlas().clone()
    }
}

// [bees] 性能探针：BEES_PERF 指向一个文件时，每两秒追加一行这一窗的帧数与各类批的趟数。
// 网与 Path 的每一批都是一整张 MSAA 中间纹理的清空与 resolve，趟数即成本；不设即零开销。
// 模糊记枚数与组数：一组是帧上编码器的一次结束与重开，即一次整帧存取

mod probe {
    use gpui::PrimitiveBatch;
    use std::cell::RefCell;
    use std::io::Write as _;
    use std::time::Instant;

    #[derive(Default)]
    struct Tally {
        frames: u32,
        mesh_batches: u32,
        meshes: u32,
        path_batches: u32,
        blurs: u32,
        blur_groups: u32,
        /// [bees] 跨帧缓存命中、没断开编码器的组
        blur_cached: u32,
        max_mesh_batches: u32,
        this_mesh_batches: u32,
        gpu: std::time::Duration,
        gpu_max: std::time::Duration,
        exec: std::time::Duration,
        exec_max: std::time::Duration,
        pages: u32,
        /// [bees] 这一帧与上一帧各自的批数：慢帧落盘时拿上一帧（GPU 刚画完的那帧）对照
        cur: [u32; 4],
        last: [u32; 4],
    }

    thread_local! {
        static STATE: RefCell<Option<(Instant, Tally)>> = const { RefCell::new(None) };
        static PATH: Option<std::path::PathBuf> = std::env::var_os("BEES_PERF").map(Into::into);
    }

    pub(super) fn on() -> bool {
        PATH.with(|p| p.is_some())
    }

    /// A/B：BEES_PERF_NOBLUR 在场即跳过全部 backdrop 模糊，量它们占多少
    pub(super) fn skip_blur() -> bool {
        thread_local! { static SKIP: bool = std::env::var_os("BEES_PERF_NOBLUR").is_some(); }
        SKIP.with(|s| *s)
    }

    /// A/B：名字给的变量在场即跳过那一类批（BEES_PERF_NOPATH、BEES_PERF_NOMESH），量它们占多少
    pub(super) fn skip(var: &'static str) -> bool {
        thread_local! { static SET: std::cell::RefCell<std::collections::HashMap<&'static str, bool>> = Default::default(); }
        SET.with(|m| *m.borrow_mut().entry(var).or_insert_with(|| std::env::var_os(var).is_some()))
    }

    /// 一帧的墙钟（提交到画完，含排队）与 GPU 上真执行的跨度
    pub(super) fn gpu(took: std::time::Duration, exec: std::time::Duration) {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let (_, t) = s.get_or_insert_with(|| (Instant::now(), Tally::default()));
            t.gpu += took;
            t.gpu_max = t.gpu_max.max(took);
            t.exec += exec;
            t.exec_max = t.exec_max.max(exec);
            // [bees] 慢帧（GPU 上执行过一拍的七成）逐帧落一行：网批、Path 批、图集页、模糊组，看尖峰跟着哪一类走
            if exec.as_secs_f32() > 0.012 {
                let [m, p, g, b] = t.last;
                let line = format!("slow exec {:.2}ms · mesh batches {m} · path batches {p} · atlas pages {g} · blur groups {b}\n", exec.as_secs_f32() * 1000.0);
                if let Some(path) = PATH.with(|p| p.clone())
                    && let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path)
                {
                    let _ = file.write_all(line.as_bytes());
                }
            }
        });
    }

    pub(super) fn batch(batch: &PrimitiveBatch) {
        if !on() {
            return;
        }
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let (_, t) = s.get_or_insert_with(|| (Instant::now(), Tally::default()));
            match batch {
                PrimitiveBatch::Meshes(r) => {
                    t.mesh_batches += 1;
                    t.this_mesh_batches += 1;
                    t.cur[0] += 1;
                    t.meshes += r.len() as u32;
                }
                PrimitiveBatch::Paths(_) => {
                    t.path_batches += 1;
                    t.cur[1] += 1;
                }
                PrimitiveBatch::BackdropBlurs(r) => t.blurs += r.len() as u32,
                _ => {}
            }
        });
    }

    /// 预排图集这一帧用了几页（每页一趟 MSAA）
    pub(super) fn pages(n: usize) {
        if !on() {
            return;
        }
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let (_, t) = s.get_or_insert_with(|| (Instant::now(), Tally::default()));
            t.pages += n as u32;
            t.cur[2] += n as u32;
        });
    }

    /// [bees] 模糊的一组跨帧缓存命中：没断开编码器、没再糊
    pub(super) fn blur_cached() {
        if !on() {
            return;
        }
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let (_, t) = s.get_or_insert_with(|| (Instant::now(), Tally::default()));
            t.blur_cached += 1;
        });
    }

    /// 模糊开一组：组首处记一次（BEES_PERF_NOBLUR 下不开组，记 0）
    pub(super) fn blur_group() {
        if !on() {
            return;
        }
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let (_, t) = s.get_or_insert_with(|| (Instant::now(), Tally::default()));
            t.blur_groups += 1;
            t.cur[3] += 1;
        });
    }

    pub(super) fn frame() {
        let Some(path) = PATH.with(|p| p.clone()) else { return };
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let (start, t) = s.get_or_insert_with(|| (Instant::now(), Tally::default()));
            t.frames += 1;
            t.max_mesh_batches = t.max_mesh_batches.max(t.this_mesh_batches);
            t.this_mesh_batches = 0;
            t.last = std::mem::take(&mut t.cur);
            let secs = start.elapsed().as_secs_f32();
            if secs >= 2.0 {
                let f = t.frames.max(1) as f32;
                let line = format!(
                    "gpu fps {:.1} · gpu {:.2}ms max {:.2}ms · exec {:.2}ms max {:.2}ms · mesh batches/frame {:.1} (max {}) · meshes/frame {:.1} · path batches/frame {:.1} · atlas pages/frame {:.1} · blurs/frame {:.1} in {:.1} groups (+{:.1} cached)\n",
                    t.frames as f32 / secs,
                    t.gpu.as_secs_f32() * 1000.0 / f,
                    t.gpu_max.as_secs_f32() * 1000.0,
                    t.exec.as_secs_f32() * 1000.0 / f,
                    t.exec_max.as_secs_f32() * 1000.0,
                    t.mesh_batches as f32 / f,
                    t.max_mesh_batches,
                    t.meshes as f32 / f,
                    t.path_batches as f32 / f,
                    t.pages as f32 / f,
                    t.blurs as f32 / f,
                    t.blur_groups as f32 / f,
                    t.blur_cached as f32 / f
                );
                if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                    let _ = file.write_all(line.as_bytes());
                }
                let last = t.last;
                *s = Some((Instant::now(), Tally { last, ..Tally::default() }));
            }
        });
    }
}
