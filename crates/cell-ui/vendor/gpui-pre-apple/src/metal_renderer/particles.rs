//! [bees] GPU 粒子的 Metal 实现（scene 的 PaintParticles，同序相邻的合成一批）。
//!
//! 缓存：按 ParticleBurstId 存一块实例缓冲（Particle 原样，五个 float4、80 字节一粒）。首见即上传，此后只认 id。
//! 至多 POOL_SLOTS 粒的小爆从池里取缓冲，落下后凉过 POOL_COOL_FRAMES 帧再复用。
//! 条目持 ParticleBurst 的 Weak，每帧开头扫一遍，强引用归零的连同缓冲落下（与 mesh.rs 同法）。
//! 一爆一次 draw_primitives_instanced：6 个单位顶点 × 粒数（批内按 ParticleBurstId 对槽 1 缓冲绑定去重）。顶点着色器按爆内时刻现算光痕的头与尾（阻尼加恒力的解析解），
//! 不在寿命里的实例退化成零面积。片元出预乘色，软边自己抗锯齿，所以直接画在帧上，不借 MSAA 中间纹理。
//! 两条管线：Add 是 one / one 加法（glass_light 同一种），Over 是预乘 over。
//! 每爆只交 48 字节的参数（仿射、时刻、透明度、裁剪）。着色器在 shaders.metal 末尾的同名一节，
//! Particle 与 ParticleUniform 两侧逐字段同布局。

use super::*;
use gpui::{PaintParticles, Particle, ParticleBlend, ParticleBurst, ParticleBurstId};
use std::{
    collections::{HashMap, VecDeque},
    sync::Weak,
};

#[repr(C)]
struct ParticleUniform {
    /// 设备像素的仿射，行主序 2×2：m00 · m01 · m10 · m11
    rotation_scale: [f32; 4],
    /// 平移 x · y · 爆内时刻 · 透明度
    translation: [f32; 4],
    /// 裁剪框（设备像素）
    clip: Bounds<ScaledPixels>,
}

impl ParticleUniform {
    /// 裁后为空或全透明时不画
    fn new(paint: &PaintParticles) -> Option<Self> {
        if paint.opacity <= 0.0 || paint.bounds.intersect(&paint.content_mask.bounds).is_empty() {
            return None;
        }
        let [[m00, m01], [m10, m11]] = paint.transform.rotation_scale;
        let [tx, ty] = paint.transform.translation;
        Some(Self {
            rotation_scale: [m00, m01, m10, m11],
            translation: [tx, ty, paint.time, paint.opacity.clamp(0.0, 1.0)],
            clip: paint.content_mask.bounds,
        })
    }
}

/// 池里一块缓冲装得下的粒数：播种一批至多约 70 粒；更大的爆另开、不回收
const POOL_SLOTS: usize = 96;
/// 池里至多留几块（播种机同时保活 32 批）
const POOL_MAX: usize = 32;
/// 落下后隔这么多帧才复用：GPU 在途至多三帧，留足余量
const POOL_COOL_FRAMES: u64 = 8;
/// 没有粒子可画时，池里的缓冲闲过这么多帧即逐帧放掉一块
const POOL_IDLE_FRAMES: u64 = 360;

struct CachedBurst {
    /// 主人还活着，缓冲就留着
    owner: Weak<ParticleBurst>,
    instances: metal::Buffer,
    count: u64,
    last_used: std::time::Instant,
}

pub(super) struct ParticleRenderer {
    additive: metal::RenderPipelineState,
    over: metal::RenderPipelineState,
    cache: HashMap<ParticleBurstId, CachedBurst>,
    /// 落下的小缓冲（落下那一帧的序号）：每帧一批的播种不再逐批向驱动要新缓冲
    pool: VecDeque<(u64, metal::Buffer)>,
    frame: u64,
}

impl ParticleRenderer {
    pub(super) fn new(device: &metal::DeviceRef, library: &metal::LibraryRef) -> Self {
        Self {
            additive: build_particle_pipeline_state(device, library, ParticleBlend::Add),
            over: build_particle_pipeline_state(device, library, ParticleBlend::Over),
            cache: HashMap::new(),
            pool: VecDeque::new(),
            frame: 0,
        }
    }

    /// 落下主人已不在或闲置超过 IDLE_TRIM 的粒子缓冲。每帧调一次
    pub(super) fn reclaim(&mut self) {
        let now = std::time::Instant::now();
        self.frame += 1;
        let (frame, pool) = (self.frame, &mut self.pool);
        self.cache.retain(|_, cached| {
            let keep = cached.owner.strong_count() > 0 && now.saturating_duration_since(cached.last_used) < IDLE_TRIM;
            if !keep && cached.count as usize <= POOL_SLOTS && pool.len() < POOL_MAX {
                pool.push_back((frame, cached.instances.clone()));
            }
            keep
        });
        if self.cache.is_empty() && pool.front().is_some_and(|(at, _)| frame.saturating_sub(*at) > POOL_IDLE_FRAMES) {
            pool.pop_front();
        }
    }

    /// 在帧上的编码器里画一批粒子爆
    pub(super) fn draw(
        &mut self,
        device: &metal::DeviceRef,
        unified_memory: bool,
        batch: &[PaintParticles],
        viewport_size: Size<DevicePixels>,
        unit_vertices: &metal::BufferRef,
        encoder: &metal::RenderCommandEncoderRef,
    ) {
        encoder.set_vertex_buffer(0, Some(unit_vertices), 0);
        encoder.set_vertex_bytes(
            3,
            mem::size_of_val(&viewport_size) as u64,
            &viewport_size as *const Size<DevicePixels> as *const c_void,
        );
        let mut current: Option<ParticleBlend> = None;
        let mut bound_burst: Option<ParticleBurstId> = None;
        let now = std::time::Instant::now();
        for paint in batch {
            let Some(uniform) = ParticleUniform::new(paint) else { continue };
            if current != Some(paint.blend) {
                encoder.set_render_pipeline_state(match paint.blend {
                    ParticleBlend::Add => &self.additive,
                    ParticleBlend::Over => &self.over,
                });
                current = Some(paint.blend);
            }
            let burst_id = paint.burst.id();
            let (pool, frame) = (&mut self.pool, self.frame);
            let cached = self
                .cache
                .entry(burst_id)
                .or_insert_with(|| upload(device, unified_memory, &paint.burst, now, pool, frame));
            cached.last_used = now;
            if bound_burst != Some(burst_id) {
                encoder.set_vertex_buffer(1, Some(&cached.instances), 0);
                bound_burst = Some(burst_id);
            }
            encoder.set_vertex_bytes(
                2,
                mem::size_of_val(&uniform) as u64,
                &uniform as *const ParticleUniform as *const c_void,
            );
            encoder.draw_primitives_instanced(metal::MTLPrimitiveType::Triangle, 0, 6, cached.count);
        }
    }
}

fn upload(
    device: &metal::DeviceRef,
    unified_memory: bool,
    burst: &Arc<ParticleBurst>,
    now: std::time::Instant,
    pool: &mut VecDeque<(u64, metal::Buffer)>,
    frame: u64,
) -> CachedBurst {
    let options = if unified_memory {
        MTLResourceOptions::StorageModeShared | MTLResourceOptions::CPUCacheModeWriteCombined
    } else {
        MTLResourceOptions::StorageModeManaged
    };
    let particles: &[Particle] = burst.particles();
    let bytes = mem::size_of_val(particles) as u64;
    let instances = if particles.len() <= POOL_SLOTS {
        let buffer = match pool.front() {
            Some((at, _)) if frame.saturating_sub(*at) >= POOL_COOL_FRAMES => pool.pop_front().map(|(_, b)| b),
            _ => None,
        }
        .unwrap_or_else(|| device.new_buffer((POOL_SLOTS * mem::size_of::<Particle>()) as u64, options));
        // SAFETY: 缓冲按 POOL_SLOTS 粒开，bytes 不超；新开或已凉过 POOL_COOL_FRAMES 帧，GPU 不再读
        unsafe { std::ptr::copy_nonoverlapping(particles.as_ptr() as *const u8, buffer.contents() as *mut u8, bytes as usize) };
        if !unified_memory {
            buffer.did_modify_range(metal::NSRange::new(0, bytes));
        }
        buffer
    } else {
        device.new_buffer_with_data(particles.as_ptr() as *const c_void, bytes, options)
    };
    CachedBurst {
        owner: Arc::downgrade(burst),
        instances,
        count: particles.len() as u64,
        last_used: now,
    }
}

/// Add：色与 alpha 直接相加（Plus Lighter）。Over：预乘 over，源色 one、目标 one − 源 alpha
fn build_particle_pipeline_state(
    device: &metal::DeviceRef,
    library: &metal::LibraryRef,
    blend: ParticleBlend,
) -> metal::RenderPipelineState {
    let vertex_fn = library
        .get_function("particle_vertex", None)
        .expect("error locating vertex function");
    let fragment_fn = library
        .get_function("particle_fragment", None)
        .expect("error locating fragment function");
    let descriptor = metal::RenderPipelineDescriptor::new();
    descriptor.set_label(match blend {
        ParticleBlend::Add => "particles_add",
        ParticleBlend::Over => "particles_over",
    });
    descriptor.set_vertex_function(Some(vertex_fn.as_ref()));
    descriptor.set_fragment_function(Some(fragment_fn.as_ref()));
    let attachment = descriptor.color_attachments().object_at(0).unwrap();
    attachment.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
    attachment.set_blending_enabled(true);
    attachment.set_rgb_blend_operation(metal::MTLBlendOperation::Add);
    attachment.set_alpha_blend_operation(metal::MTLBlendOperation::Add);
    attachment.set_source_rgb_blend_factor(metal::MTLBlendFactor::One);
    attachment.set_source_alpha_blend_factor(metal::MTLBlendFactor::One);
    let destination = match blend {
        ParticleBlend::Add => metal::MTLBlendFactor::One,
        ParticleBlend::Over => metal::MTLBlendFactor::OneMinusSourceAlpha,
    };
    attachment.set_destination_rgb_blend_factor(destination);
    attachment.set_destination_alpha_blend_factor(destination);
    device
        .new_render_pipeline_state(&descriptor)
        .expect("could not create render pipeline state")
}
