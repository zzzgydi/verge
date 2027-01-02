//! [INPUT]: 依赖 gpui 的 PaintPassStage、PassStage；父模块 directx_renderer 的 DirectXRenderer、update_buffer、create_constant_buffer；
//!          兄弟 bees 的着色器与预乘 over 混合；src/pass_stage.hlsl
//! [OUTPUT]: 提供 PassStageRenderer 与 DirectXRenderer::draw_pass_stages
//! [POS]: [bees] 通行证舞台的 DirectX 11 实现，gpui-pre-apple 的 metal_renderer/pass_stage.rs 的同构移植。
//!        四趟依次是：背景 → 卡身 → 粒子 → 玻璃，同为预乘 over，直接画在帧上，不借 MSAA 中间纹理。
//!        没有缓冲要缓存：一枚只交一块 496 字节的参数（PassStage 加视口、裁剪、帧）。背景与卡各一次四顶点的三角带，粒子一次实例化绘制（4 顶点 × 列 × 行）。
//!        哪几趟要画与 Metal 同一套节拍判断：背景在最后一粒起飞后不再画，粒子在最后一粒化开后不再画。
//!        颜色与 Metal 同值：帧同为非 sRGB 的 BGRA8，着色器自己做 sRGB 编码并出预乘色，不经上游给字形用的 gamma 与 alpha 校正。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use super::bees::*;
use super::*;
use gpui::{PaintPassStage, PassStage};

/// 与 pass_stage.hlsl 的 PassStageUniform 同布局（31 个 float4）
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
    backdrop_vertex: ID3D11VertexShader,
    backdrop_fragment: ID3D11PixelShader,
    card_vertex: ID3D11VertexShader,
    card_fragment: ID3D11PixelShader,
    particle_vertex: ID3D11VertexShader,
    particle_fragment: ID3D11PixelShader,
    glass_fragment: ID3D11PixelShader,
    blend: ID3D11BlendState,
    uniform: Option<ID3D11Buffer>,
}

impl PassStageRenderer {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        const FILE: &str = "pass_stage.hlsl";
        Ok(Self {
            backdrop_vertex: vertex_shader(device, FILE, "pass_backdrop_vertex")?,
            backdrop_fragment: fragment_shader(device, FILE, "pass_backdrop_fragment")?,
            card_vertex: vertex_shader(device, FILE, "pass_card_vertex")?,
            card_fragment: fragment_shader(device, FILE, "pass_card_fragment")?,
            particle_vertex: vertex_shader(device, FILE, "pass_particle_vertex")?,
            particle_fragment: fragment_shader(device, FILE, "pass_particle_fragment")?,
            glass_fragment: fragment_shader(device, FILE, "pass_glass_fragment")?,
            blend: create_premultiplied_over_blend_state(device)?,
            uniform: create_constant_buffer::<PassStageFrame>(device)?,
        })
    }
}

impl DirectXRenderer {
    /// 在帧上画一批舞台
    pub(super) fn draw_pass_stages(&mut self, batch: &[PaintPassStage]) -> Result<()> {
        let devices = self.devices.as_ref().context("devices missing")?;
        let resources = self.resources.as_ref().context("resources missing")?;
        let renderer = &self.pipelines.pass_stage;
        let device_context = &devices.device_context;
        let [width, height] = viewport_size(resources);
        let uniform_buffer = renderer.uniform.clone().context("pass stage uniform missing")?;
        bind_uniform(device_context, &renderer.uniform);
        let quad = |vertex: &ID3D11VertexShader, fragment: &ID3D11PixelShader, instances: u32| {
            set_shaders(device_context, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, vertex, fragment, &renderer.blend);
            unsafe { device_context.DrawInstanced(4, instances, 0, 0) };
        };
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
                frame: [width, height, paint.opacity.clamp(0.0, 1.0), 0.0],
            };
            update_buffer(device_context, &uniform_buffer, &[frame])?;

            // 节拍与 Metal 同一套判断：背景在最后一粒起飞后不再有格子，粒子在最后一粒化开后不再有影
            let phase = stage.beat[3];
            let [sweep, scatter, skew, flight] = stage.flight;
            let last_launch = sweep + scatter + skew;
            let last_landing = last_launch + flight * 1.18 + stage.field[0];
            let backed = phase < 0.0 || phase < last_launch + 0.1;
            let flying = phase >= 0.0 && phase < last_landing + 0.1;
            let carded = stage.beat[0] > 0.0;
            let particles = stage.grid[0].saturating_mul(stage.grid[1]);

            if backed {
                quad(&renderer.backdrop_vertex, &renderer.backdrop_fragment, 1);
            }
            if carded {
                quad(&renderer.card_vertex, &renderer.card_fragment, 1);
            }
            if flying && particles > 0 {
                quad(&renderer.particle_vertex, &renderer.particle_fragment, particles);
            }
            if carded {
                quad(&renderer.card_vertex, &renderer.glass_fragment, 1);
            }
        }
        Ok(())
    }
}
