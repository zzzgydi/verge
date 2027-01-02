//! [INPUT]: 依赖 gpui 的 PaintTerrain、Terrain；父模块 directx_renderer 的 DirectXRenderer、update_buffer、create_constant_buffer；
//!          兄弟 bees 的着色器与预乘 over 混合；src/terrain.hlsl
//! [OUTPUT]: 提供 TerrainRenderer 与 DirectXRenderer::draw_terrains
//! [POS]: [bees] 等高线地形飞越的 DirectX 11 实现，gpui-pre-apple 的 metal_renderer/terrain.rs 的同构移植。
//!        没有缓冲要缓存：网格由顶点号与实例号现算，噪声地貌在顶点着色器里现算，每枚只交一块 320 字节的参数（Terrain 加视口、裁剪、帧）。
//!        一枚一次 DrawInstanced：三角带一行 2 × (列 / 步长 + 1) 个顶点，实例数是行数，从最远一行画到最近一行，不要深度缓冲。
//!        片元自己抗锯齿，乘元素透明度以预乘 over 直接画在帧上。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use super::bees::*;
use super::*;
use gpui::{PaintTerrain, Terrain};

/// 与 terrain.hlsl 的 TerrainUniform 同布局（20 个 float4）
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
    vertex: ID3D11VertexShader,
    fragment: ID3D11PixelShader,
    blend: ID3D11BlendState,
    uniform: Option<ID3D11Buffer>,
}

impl TerrainRenderer {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        Ok(Self {
            vertex: vertex_shader(device, "terrain.hlsl", "terrain_vertex")?,
            fragment: fragment_shader(device, "terrain.hlsl", "terrain_fragment")?,
            blend: create_premultiplied_over_blend_state(device)?,
            uniform: create_constant_buffer::<TerrainFrame>(device)?,
        })
    }
}

impl DirectXRenderer {
    /// 在帧上画一批地形
    pub(super) fn draw_terrains(&mut self, batch: &[PaintTerrain]) -> Result<()> {
        let devices = self.devices.as_ref().context("devices missing")?;
        let resources = self.resources.as_ref().context("resources missing")?;
        let renderer = &self.pipelines.terrain;
        let device_context = &devices.device_context;
        let [width, height] = viewport_size(resources);
        let uniform_buffer = renderer.uniform.clone().context("terrain uniform missing")?;
        set_shaders(device_context, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, &renderer.vertex, &renderer.fragment, &renderer.blend);
        bind_uniform(device_context, &renderer.uniform);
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
                frame: [width, height, paint.opacity.clamp(0.0, 1.0), 0.0],
            };
            update_buffer(device_context, &uniform_buffer, &[frame])?;
            unsafe { device_context.DrawInstanced(strip as u32, instances as u32, 0, 0) };
        }
        Ok(())
    }
}
