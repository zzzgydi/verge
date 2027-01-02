//! [INPUT]: 依赖 gpui 的 PaintEdgeAura、EdgeAura；父模块 directx_renderer 的 DirectXRenderer、update_buffer、create_constant_buffer；
//!          兄弟 bees 的着色器与预乘 over 混合；src/edge_aura.hlsl
//! [OUTPUT]: 提供 EdgeAuraRenderer 与 DirectXRenderer::draw_edge_auras
//! [POS]: [cell] 浮卡贴边流光的 DirectX 11 实现，gpui-pre-apple 的 metal_renderer/edge_aura.rs 的同构移植。
//!        一枚一次四顶点的三角带，盖住卡框外扩 outset 的一圈；片元现算距离场、跑马灯光带与波前，以预乘 over 直接画在帧上。
//!        没有缓冲要缓存：一枚只交一块 192 字节的参数（EdgeAura 加视口、裁剪、帧）。裁剪按设备像素的矩形丢弃。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use super::bees::*;
use super::*;
use gpui::{EdgeAura, PaintEdgeAura};

/// 与 edge_aura.hlsl 的 EdgeAuraUniform 同布局（12 个 float4）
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
    vertex: ID3D11VertexShader,
    fragment: ID3D11PixelShader,
    blend: ID3D11BlendState,
    uniform: Option<ID3D11Buffer>,
}

impl EdgeAuraRenderer {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        Ok(Self {
            vertex: vertex_shader(device, "edge_aura.hlsl", "edge_aura_vertex")?,
            fragment: fragment_shader(device, "edge_aura.hlsl", "edge_aura_fragment")?,
            blend: create_premultiplied_over_blend_state(device)?,
            uniform: create_constant_buffer::<EdgeAuraFrame>(device)?,
        })
    }
}

impl DirectXRenderer {
    /// 在帧上画一批贴边流光
    pub(super) fn draw_edge_auras(&mut self, batch: &[PaintEdgeAura]) -> Result<()> {
        let devices = self.devices.as_ref().context("devices missing")?;
        let resources = self.resources.as_ref().context("resources missing")?;
        let renderer = &self.pipelines.edge_aura;
        let device_context = &devices.device_context;
        let [width, height] = viewport_size(resources);
        let uniform_buffer = renderer.uniform.clone().context("edge aura uniform missing")?;
        set_shaders(device_context, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, &renderer.vertex, &renderer.fragment, &renderer.blend);
        bind_uniform(device_context, &renderer.uniform);
        for paint in batch {
            let clip = paint.bounds.intersect(&paint.content_mask.bounds);
            if paint.opacity <= 0.0 || clip.is_empty() {
                continue;
            }
            let frame = EdgeAuraFrame {
                aura: paint.aura,
                view: [paint.bounds.origin.x.0, paint.bounds.origin.y.0, paint.bounds.size.width.0, paint.bounds.size.height.0],
                clip: [clip.origin.x.0, clip.origin.y.0, clip.origin.x.0 + clip.size.width.0, clip.origin.y.0 + clip.size.height.0],
                frame: [width, height, paint.opacity.clamp(0.0, 1.0), 0.0],
            };
            update_buffer(device_context, &uniform_buffer, &[frame])?;
            unsafe { device_context.Draw(4, 0) };
        }
        Ok(())
    }
}
