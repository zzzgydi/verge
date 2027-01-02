//! [INPUT]: 依赖 gpui 的 DustId、DustMode、DustToken、DustUniform 与 PaintDust；父模块 directx_renderer 的 DirectXRenderer（devices、resources、pipelines）、
//!          update_buffer、create_constant_buffer；兄弟 bees 的着色器、b2 参数槽与预乘 over 混合；src/dust.hlsl
//! [OUTPUT]: 提供 DustRenderer（new、reclaim）与 DirectXRenderer::draw_dusts
//! [POS]: [cell] 粉尘溶解的 DirectX 11 实现，gpui-pre-apple 的 metal_renderer/dust.rs 的同构移植。
//!        Capture：以 CopySubresourceRegion 把帧上紧贴 bounds 的区域拷入按 DustId 缓存的紧凑 SRV 纹理（零 CPU 回读、零整窗拷贝）。
//!        Draw：无状态解析式实例四边形（DrawInstanced(4, cols*rows, 0, 0)），片元挂 t0 按整数纹素 Load，预乘 over 混合。
//!        条目持 DustToken 的 Weak，每帧开头 reclaim 释放已落下或闲过 IDLE_TRIM 的纹理。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use super::bees::*;
use super::*;
use gpui::{DustId, DustMode, DustToken, DustUniform, PaintDust};
use std::{collections::HashMap, sync::Weak};

const IDLE_TRIM: std::time::Duration = std::time::Duration::from_secs(3);

struct CachedDust {
    owner: Weak<DustToken>,
    _texture: ID3D11Texture2D,
    srv: Option<ID3D11ShaderResourceView>,
    last_used: std::time::Instant,
}

pub(super) struct DustRenderer {
    vertex: ID3D11VertexShader,
    fragment: ID3D11PixelShader,
    blend: ID3D11BlendState,
    uniform: Option<ID3D11Buffer>,
    cache: HashMap<DustId, CachedDust>,
}

impl DustRenderer {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        Ok(Self {
            vertex: vertex_shader(device, "dust.hlsl", "dust_quad_vertex")?,
            fragment: fragment_shader(device, "dust.hlsl", "dust_quad_fragment")?,
            blend: create_premultiplied_over_blend_state(device)?,
            uniform: create_constant_buffer::<DustUniform>(device)?,
            cache: HashMap::new(),
        })
    }

    /// 落下主人已不在或闲过 IDLE_TRIM 的粉尘截取纹理。每帧开头调一次
    pub(super) fn reclaim(&mut self) {
        let now = std::time::Instant::now();
        self.cache.retain(|_, cached| {
            cached.owner.strong_count() > 0
                && now.saturating_duration_since(cached.last_used) < IDLE_TRIM
        });
    }
}

impl DirectXRenderer {
    /// 在帧上执行一批粉尘图元：Capture 局部 CopySubresourceRegion，Draw 无状态实例粒绘制
    pub(super) fn draw_dusts(&mut self, batch: &[PaintDust]) -> Result<()> {
        let devices = self.devices.as_ref().context("devices missing")?;
        let resources = self.resources.as_ref().context("resources missing")?;
        let frame = resources.render_target.as_ref().context("render target missing")?;
        let device = &devices.device;
        let device_context = &devices.device_context;
        let [vp_w, vp_h] = viewport_size(resources);
        let (fw, fh) = (vp_w as u32, vp_h as u32);
        let renderer = &mut self.pipelines.dust;
        let uniform_buffer = renderer.uniform.clone().context("dust uniform missing")?;
        let now = std::time::Instant::now();

        for paint in batch {
            match paint.mode {
                DustMode::Capture => {
                    if fw == 0 || fh == 0 {
                        continue;
                    }
                    let x0 = (paint.bounds.origin.x.0.floor().max(0.0) as u32).min(fw);
                    let y0 = (paint.bounds.origin.y.0.floor().max(0.0) as u32).min(fh);
                    let x1 = ((paint.bounds.origin.x.0 + paint.bounds.size.width.0)
                        .ceil()
                        .max(0.0) as u32)
                        .min(fw);
                    let y1 = ((paint.bounds.origin.y.0 + paint.bounds.size.height.0)
                        .ceil()
                        .max(0.0) as u32)
                        .min(fh);
                    if x1 <= x0 || y1 <= y0 {
                        continue;
                    }
                    let desc = D3D11_TEXTURE2D_DESC {
                        Width: x1 - x0,
                        Height: y1 - y0,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: RENDER_TARGET_FORMAT,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                        CPUAccessFlags: 0,
                        MiscFlags: 0,
                    };
                    let mut texture = None;
                    unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture))? };
                    let texture = texture.context("creating dust capture texture")?;
                    let mut srv = None;
                    unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut srv))? };
                    unsafe {
                        device_context.PSSetShaderResources(0, Some(&[None]));
                        device_context.CopySubresourceRegion(
                            &texture,
                            0,
                            0,
                            0,
                            0,
                            frame,
                            0,
                            Some(&D3D11_BOX {
                                left: x0,
                                top: y0,
                                front: 0,
                                right: x1,
                                bottom: y1,
                                back: 1,
                            }),
                        );
                    }
                    renderer.cache.insert(
                        paint.token.id,
                        CachedDust {
                            owner: Arc::downgrade(&paint.token),
                            _texture: texture,
                            srv,
                            last_used: now,
                        },
                    );
                }
                DustMode::Draw => {
                    let count = paint.uniform.grid[0].saturating_mul(paint.uniform.grid[1]);
                    if count == 0 || paint.uniform.view[3] <= 0.0 {
                        continue;
                    }
                    let Some(cached) = renderer.cache.get_mut(&paint.token.id) else {
                        continue;
                    };
                    cached.last_used = now;

                    let mut uniform = paint.uniform;
                    uniform.view[0] = vp_w;
                    uniform.view[1] = vp_h;
                    update_buffer(device_context, &uniform_buffer, &[uniform])?;
                    set_shaders(
                        device_context,
                        D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
                        &renderer.vertex,
                        &renderer.fragment,
                        &renderer.blend,
                    );
                    bind_uniform(device_context, &renderer.uniform);
                    unsafe {
                        device_context.PSSetShaderResources(0, Some(slice::from_ref(&cached.srv)));
                        device_context.DrawInstanced(4, count, 0, 0);
                    }
                }
            }
        }
        unsafe { device_context.PSSetShaderResources(0, Some(&[None])) };
        Ok(())
    }
}
