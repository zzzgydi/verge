//! [INPUT]: 依赖 gpui 的 PaintFx、FxMode 与 FxUniform（参数块由 scene.rs 求好）；父模块 directx_renderer 的 DirectXRenderer（devices、resources、pipelines）、
//!          update_buffer、create_constant_buffer；兄弟 bees 的着色器、b2 参数槽与预乘 over 混合；src/fx.hlsl
//! [OUTPUT]: 提供 FxRenderer（new、trim）与 DirectXRenderer::draw_fxs
//! [POS]: [bees] 牌的特效的 DirectX 11 实现，gpui-pre-apple 的 metal_renderer/fx.rs 的同构移植。每枚只交一块 224 字节的参数（14 个 float4，挂 b2）。
//!        两张与视口同大的拷贝纹理（只作 SRV），首次用到才建、尺寸一变即重建、各自闲过 IDLE_TRIM（3 秒）即落下：帧拷贝（多彩、负片画前 CopySubresourceRegion 进来）与快照（Snapshot 拷进来、其后的 Dissolve 读）；不读帧的模式（闪箔、全息、火焰、棱镜扫光、字符场、梦幻泡影）挂 1×1 零初始化占位纹理。
//!        交换链的后台缓冲没有 SRV 绑定，所以一律先拷再读（同 backdrop.rs 的帧拷贝）；片元按像素坐标 Load，挂 t0（借 shaders.hlsl 的 t_sprite），不经取样器。
//!        一枚一次四顶点的三角带，预乘 over，直接画在帧上；快照只拷不画。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use super::bees::*;
use super::*;
use gpui::{FxMode, FxUniform, PaintFx};

/// 一张只作 SRV 的拷贝纹理与它的宽高
#[derive(Clone)]
struct CopyTexture {
    texture: ID3D11Texture2D,
    srv: Option<ID3D11ShaderResourceView>,
    width: u32,
    height: u32,
}

pub(super) struct FxRenderer {
    vertex: ID3D11VertexShader,
    fragment: ID3D11PixelShader,
    blend: ID3D11BlendState,
    uniform: Option<ID3D11Buffer>,
    /// 读帧的两种在画前拷进这里
    frame: Option<CopyTexture>,
    /// 快照拷进这里，溶解读它
    snapshot: Option<CopyTexture>,
    /// [bees] 1×1 占位纹理：不读帧的模式（闪箔、全息、火焰、棱镜扫光、字符场、梦幻泡影）挂它，不再白占整窗 BGRA
    dummy: Option<CopyTexture>,
    /// [bees] 帧拷贝与快照各自独立记最近使用时刻，各自闲过 IDLE_TRIM 即落下
    frame_used: Option<std::time::Instant>,
    snapshot_used: Option<std::time::Instant>,
}

/// [bees] 两张视口拷贝闲置多久即落下（同 Metal 的 IDLE_TRIM）：再画特效时照原样重建，画面不变
const IDLE_TRIM: std::time::Duration = std::time::Duration::from_secs(3);

impl FxRenderer {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        Ok(Self {
            vertex: vertex_shader(device, "fx.hlsl", "fx_vertex")?,
            fragment: fragment_shader(device, "fx.hlsl", "fx_fragment")?,
            // 片元出预乘色
            blend: create_premultiplied_over_blend_state(device)?,
            uniform: create_constant_buffer::<FxUniform>(device)?,
            frame: None,
            snapshot: None,
            dummy: None,
            frame_used: None,
            snapshot_used: None,
        })
    }

    /// [bees] 每帧末调：帧拷贝与快照各自闲过 IDLE_TRIM 即落下，离开读帧特效后不再常驻整窗 BGRA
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

impl DirectXRenderer {
    /// 在帧上画一批特效：逐枚画；读帧的两种与快照先把牌框下的帧拷进各自的纹理（纪元保证先画的都已在帧上）
    pub(super) fn draw_fxs(&mut self, batch: &[PaintFx]) -> Result<()> {
        let devices = self.devices.as_ref().context("devices missing")?;
        let resources = self.resources.as_ref().context("resources missing")?;
        let frame = resources.render_target.as_ref().context("render target missing")?;
        let device = &devices.device;
        let device_context = &devices.device_context;
        let viewport = viewport_size(resources);
        let renderer = &mut self.pipelines.fx;
        let uniform_buffer = renderer.uniform.clone().context("fx uniform missing")?;
        let now = std::time::Instant::now();
        for paint in batch {
            let mode = paint.fx.mode;
            if mode.opens_epoch()
                && let Some([x0, y0, x1, y1]) = paint.sample_region(viewport)
            {
                let slot = if mode == FxMode::Snapshot {
                    renderer.snapshot_used = Some(now);
                    &mut renderer.snapshot
                } else {
                    renderer.frame_used = Some(now);
                    &mut renderer.frame
                };
                let copy = exact(slot, device, viewport[0] as u32, viewport[1] as u32)?;
                let (x1, y1) = (x1.min(copy.width), y1.min(copy.height));
                if x1 > x0 && y1 > y0 {
                    unsafe {
                        // 先解绑 t0：要写进去的这张可能正挂着
                        device_context.PSSetShaderResources(0, Some(&[None]));
                        device_context.CopySubresourceRegion(
                            &copy.texture,
                            0,
                            x0,
                            y0,
                            0,
                            frame,
                            0,
                            Some(&D3D11_BOX { left: x0, top: y0, front: 0, right: x1, bottom: y1, back: 1 }),
                        );
                    }
                }
            }
            if mode == FxMode::Snapshot || paint.opacity <= 0.0 || paint.bounds.intersect(&paint.content_mask.bounds).is_empty() {
                continue;
            }
            // 溶解读快照，多彩/负片读帧拷贝，其余不读帧的模式挂 1×1 占位纹理
            let copy = if mode == FxMode::Dissolve {
                renderer.snapshot_used = Some(now);
                exact(&mut renderer.snapshot, device, viewport[0] as u32, viewport[1] as u32)?
            } else if mode.reads_frame() {
                renderer.frame_used = Some(now);
                exact(&mut renderer.frame, device, viewport[0] as u32, viewport[1] as u32)?
            } else {
                dummy_texture(&mut renderer.dummy, device)?
            };
            let uniform = paint.uniform(viewport);
            update_buffer(device_context, &uniform_buffer, &[uniform])?;
            set_shaders(device_context, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, &renderer.vertex, &renderer.fragment, &renderer.blend);
            bind_uniform(device_context, &renderer.uniform);
            unsafe {
                device_context.PSSetShaderResources(0, Some(slice::from_ref(&copy.srv)));
                device_context.Draw(4, 0);
            }
        }
        // 解绑：下一枚的拷贝与上游的图集各自再挂
        unsafe { device_context.PSSetShaderResources(0, Some(&[None])) };
        Ok(())
    }
}

/// 1×1 零初始化占位纹理：不读帧的模式挂它，避免未初始化显存被驱动投机采样或校验层告警
fn dummy_texture(slot: &mut Option<CopyTexture>, device: &ID3D11Device) -> Result<CopyTexture> {
    if let Some(c) = slot.as_ref() {
        return Ok(c.clone());
    }
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 1,
        Height: 1,
        MipLevels: 1,
        ArraySize: 1,
        Format: RENDER_TARGET_FORMAT,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let zero = [0u8; 4];
    let init = D3D11_SUBRESOURCE_DATA { pSysMem: zero.as_ptr() as *const std::ffi::c_void, SysMemPitch: 4, SysMemSlicePitch: 0 };
    let mut texture = None;
    unsafe { device.CreateTexture2D(&desc, Some(&init), Some(&mut texture))? };
    let texture = texture.context("creating fx dummy texture")?;
    let mut srv = None;
    unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut srv))? };
    let c = CopyTexture { texture, srv, width: 1, height: 1 };
    *slot = Some(c.clone());
    Ok(c)
}

/// 与视口同大：尺寸一变即重建（拷贝按帧上的绝对坐标存取）
fn exact(slot: &mut Option<CopyTexture>, device: &ID3D11Device, width: u32, height: u32) -> Result<CopyTexture> {
    let (width, height) = (width.max(1), height.max(1));
    if let Some(c) = slot.as_ref().filter(|c| c.width == width && c.height == height) {
        return Ok(c.clone());
    }
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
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
    let texture = texture.context("creating fx copy texture")?;
    let mut srv = None;
    unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut srv))? };
    let c = CopyTexture { texture, srv, width, height };
    *slot = Some(c.clone());
    Ok(c)
}
