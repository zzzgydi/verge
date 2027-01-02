//! [INPUT]: 依赖 gpui 的 PaintParticles、Particle、ParticleBlend、ParticleBurst、ParticleBurstId；父模块 directx_renderer 的 DirectXRenderer、
//!          update_buffer、create_buffer、create_buffer_view、create_constant_buffer；兄弟 bees 的着色器、不可变缓冲与 Add、Over 两种混合；src/particles.hlsl
//! [OUTPUT]: 提供 ParticleRenderer（实例缓冲缓存、reclaim）与 DirectXRenderer::draw_particles
//! [POS]: [bees] GPU 粒子的 DirectX 11 实现，gpui-pre-apple 的 metal_renderer/particles.rs 的同构移植。
//!        缓存：按 ParticleBurstId 存一块结构化缓冲（Particle 原样，五个 float4、80 字节一粒），首见即上传；至多 POOL_SLOTS 粒的小爆从池里取动态缓冲（WRITE_DISCARD 覆写），更大的开不可变缓冲；条目持 Weak，每帧开头扫一遍（与 mesh.rs 同法）。
//!        一爆一次 DrawInstanced：6 个单位顶点 × 粒数（批内按 ParticleBurstId 对槽 1 SRV 绑定去重）。顶点着色器按爆内时刻现算光痕的头与尾（阻尼加恒力的解析解），不在寿命里的实例退化成零面积。
//!        片元出预乘色，软边自己抗锯齿，所以直接画在帧上，不借 MSAA 中间纹理。两种混合：Add 是 one / one，Over 是预乘 over。
//!        每爆只交 64 字节参数（仿射、时刻、透明度、裁剪、视口）。设备丢失时随 DirectXRenderPipelines 整个重建。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use super::bees::*;
use super::*;
use gpui::{PaintParticles, Particle, ParticleBlend, ParticleBurst, ParticleBurstId};
use std::{collections::HashMap, sync::Weak};

/// 与 particles.hlsl 的 ParticleUniform 同布局（64 字节）
#[repr(C)]
struct ParticleUniform {
    /// 设备像素的仿射，行主序 2×2：m00 · m01 · m10 · m11
    rotation_scale: [f32; 4],
    /// 平移 x · y · 爆内时刻 · 透明度
    translation: [f32; 4],
    /// 裁剪框（设备像素）x · y · 宽 · 高
    clip: [f32; 4],
    /// 帧宽 · 帧高 · 留空 · 留空
    viewport: [f32; 4],
}

impl ParticleUniform {
    /// 裁后为空或全透明时不画（同 Metal）
    fn new(paint: &PaintParticles, viewport: [f32; 2]) -> Option<Self> {
        if paint.opacity <= 0.0 || paint.bounds.intersect(&paint.content_mask.bounds).is_empty() {
            return None;
        }
        let [[m00, m01], [m10, m11]] = paint.transform.rotation_scale;
        let [tx, ty] = paint.transform.translation;
        let clip = paint.content_mask.bounds;
        Some(Self {
            rotation_scale: [m00, m01, m10, m11],
            translation: [tx, ty, paint.time, paint.opacity.clamp(0.0, 1.0)],
            clip: [clip.origin.x.0, clip.origin.y.0, clip.size.width.0, clip.size.height.0],
            viewport: [viewport[0], viewport[1], 0.0, 0.0],
        })
    }
}

/// 池里一块缓冲装得下的粒数：播种一批至多约 70 粒；更大的爆另开不可变缓冲、不回收
const POOL_SLOTS: usize = 96;
/// 池里至多留几块（播种机同时保活 32 批）
const POOL_MAX: usize = 32;

struct CachedBurst {
    /// 主人还活着，缓冲就留着
    owner: Weak<ParticleBurst>,
    instances: ID3D11Buffer,
    view: Option<ID3D11ShaderResourceView>,
    count: u32,
}

pub(super) struct ParticleRenderer {
    vertex: ID3D11VertexShader,
    fragment: ID3D11PixelShader,
    additive: ID3D11BlendState,
    over: ID3D11BlendState,
    uniform: Option<ID3D11Buffer>,
    cache: HashMap<ParticleBurstId, CachedBurst>,
    /// 落下的动态小缓冲连同视图：每帧一批的播种不再逐批建缓冲与视图。复写走 WRITE_DISCARD，在途的帧由驱动换名保护
    pool: Vec<(ID3D11Buffer, Option<ID3D11ShaderResourceView>)>,
}

impl ParticleRenderer {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        Ok(Self {
            vertex: vertex_shader(device, "particles.hlsl", "particle_vertex")?,
            fragment: fragment_shader(device, "particles.hlsl", "particle_fragment")?,
            additive: create_additive_blend_state(device)?,
            over: create_premultiplied_over_blend_state(device)?,
            uniform: create_constant_buffer::<ParticleUniform>(device)?,
            cache: HashMap::new(),
            pool: Vec::new(),
        })
    }

    /// 落下主人已不在的缓冲。每帧调一次
    pub(super) fn reclaim(&mut self) {
        let pool = &mut self.pool;
        self.cache.retain(|_, cached| {
            let keep = cached.owner.strong_count() > 0;
            if !keep && cached.count as usize <= POOL_SLOTS && pool.len() < POOL_MAX {
                pool.push((cached.instances.clone(), cached.view.clone()));
            }
            keep
        });
    }

    fn instances(&mut self, device: &ID3D11Device, device_context: &ID3D11DeviceContext, burst: &Arc<ParticleBurst>) -> Result<&CachedBurst> {
        let id = burst.id();
        if !self.cache.contains_key(&id) {
            let particles: &[Particle] = burst.particles();
            let (buffer, view) = if particles.len() <= POOL_SLOTS {
                let (buffer, view) = match self.pool.pop() {
                    Some(slot) => slot,
                    None => {
                        let buffer = create_buffer(device, std::mem::size_of::<Particle>(), POOL_SLOTS)?;
                        let view = create_buffer_view(device, &buffer)?;
                        (buffer, view)
                    }
                };
                update_buffer(device_context, &buffer, particles)?;
                (buffer, view)
            } else {
                immutable_structured_buffer(device, particles)?
            };
            self.cache.insert(id, CachedBurst { owner: Arc::downgrade(burst), instances: buffer, view, count: particles.len() as u32 });
        }
        self.cache.get(&id).context("particle cache")
    }
}

impl DirectXRenderer {
    /// 在帧上画一批粒子爆
    pub(super) fn draw_particles(&mut self, batch: &[PaintParticles]) -> Result<()> {
        let devices = self.devices.as_ref().context("devices missing")?;
        let resources = self.resources.as_ref().context("resources missing")?;
        let renderer = &mut self.pipelines.particles;
        let device_context = &devices.device_context;
        let viewport = viewport_size(resources);
        let uniform_buffer = renderer.uniform.clone().context("particle uniform missing")?;
        bind_uniform(device_context, &renderer.uniform);
        let mut current: Option<ParticleBlend> = None;
        let mut bound_burst: Option<ParticleBurstId> = None;
        for paint in batch {
            let Some(uniform) = ParticleUniform::new(paint, viewport) else { continue };
            if current != Some(paint.blend) {
                let blend = match paint.blend {
                    ParticleBlend::Add => &renderer.additive,
                    ParticleBlend::Over => &renderer.over,
                };
                set_shaders(device_context, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, &renderer.vertex, &renderer.fragment, blend);
                current = Some(paint.blend);
            }
            update_buffer(device_context, &uniform_buffer, &[uniform])?;
            let burst_id = paint.burst.id();
            let cached = renderer.instances(&devices.device, device_context, &paint.burst)?;
            unsafe {
                if bound_burst != Some(burst_id) {
                    device_context.VSSetShaderResources(1, Some(slice::from_ref(&cached.view)));
                    bound_burst = Some(burst_id);
                }
                device_context.DrawInstanced(6, cached.count, 0, 0);
            }
        }
        // 解绑 VS t1，防止池化动态缓冲在后续帧 Map(WRITE_DISCARD) 时仍挂在顶点槽位上
        unsafe { device_context.VSSetShaderResources(1, Some(&[None])) };
        Ok(())
    }
}
