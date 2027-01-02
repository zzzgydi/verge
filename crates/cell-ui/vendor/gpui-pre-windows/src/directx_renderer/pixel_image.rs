//! [INPUT]: 依赖 gpui 的 PaintPixelImage 与 AtlasTextureId；父模块 directx_renderer 的 DirectXRenderer、图集 get_texture_view、全局线性取样器、
//!          create_blend_state、update_buffer、create_constant_buffer；兄弟 bees 的着色器与 b2 参数槽；src/pixel_image.hlsl
//! [OUTPUT]: 提供 PixelImageRenderer 与 DirectXRenderer::draw_pixel_images
//! [POS]: [bees] 像素化图片的 DirectX 11 实现，gpui-pre-apple 的 metal_renderer/pixel_image.rs 的同构移植。
//!        图在 sprite 图集里，每枚只交一块 160 字节的参数（10 个 float4，挂 b2）并把它所在的图集纹理挂到 t0，取样器是上游的 s0。
//!        一枚一次四顶点的三角带（光栅状态不剔除，翻面的卡照画）；混合与彩图（polychrome sprite）同一组因子，直接画在帧上。
//!        一批里同一张图集纹理只取一次 SRV 与宽高（GetResource、cast、GetDesc 三次 COM 调用）、只绑一次 t0：厂牌标迸发满载百余枚同图集的标，原先逐枚各做一遍。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use super::bees::*;
use super::*;
use gpui::{AtlasTextureId, PaintPixelImage};

/// 与 pixel_image.hlsl 的 PixelImageUniform 同布局（10 个 float4）
#[repr(C)]
struct PixelImageUniform {
    /// 局部矩形 x · y · 宽 · 高（局部单位）
    rect: [f32; 4],
    /// 仿射的 2×2，行主序 m00 · m01 · m10 · m11（x' = m00·x + m01·y）
    rotation_scale: [f32; 4],
    /// 平移 x · y（设备像素）· 帧宽 · 帧高
    translation: [f32; 4],
    /// 图在图集里的块 x · y · 宽 · 高（纹素）
    tile: [f32; 4],
    /// 图集宽 · 高 · 格宽 · 格高（纹素）
    atlas: [f32; 4],
    /// 色阶（0 即不量化）· 角半径（局部单位）· 角形 K · 透明度
    style: [f32; 4],
    /// 裁剪框 x0 · y0 · x1 · y1（设备像素）
    clip: [f32; 4],
    /// 圆角内容遮罩的框 x · y · 宽 · 高（设备像素）
    mask_bounds: [f32; 4],
    /// 圆角内容遮罩的四角，与 Corners 同序：左上 · 右上 · 右下 · 左下；全 0 即没有遮罩
    mask_radii: [f32; 4],
    /// 遮罩的 K · 灰度（0 或 1）· 留空 · 留空
    mask_style: [f32; 4],
}

pub(super) struct PixelImageRenderer {
    vertex: ID3D11VertexShader,
    fragment: ID3D11PixelShader,
    blend: ID3D11BlendState,
    uniform: Option<ID3D11Buffer>,
}

impl PixelImageRenderer {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        Ok(Self {
            vertex: vertex_shader(device, "pixel_image.hlsl", "pixel_image_vertex")?,
            fragment: fragment_shader(device, "pixel_image.hlsl", "pixel_image_fragment")?,
            // 与上游彩图管线同一组混合因子：片元出直通色，alpha 乘覆盖率
            blend: create_blend_state(device)?,
            uniform: create_constant_buffer::<PixelImageUniform>(device)?,
        })
    }
}

impl DirectXRenderer {
    /// 在帧上画一批像素图：逐枚换参数；图集纹理换了才重取宽高、重绑 t0
    pub(super) fn draw_pixel_images(&mut self, batch: &[PaintPixelImage]) -> Result<()> {
        let devices = self.devices.as_ref().context("devices missing")?;
        let resources = self.resources.as_ref().context("resources missing")?;
        let renderer = &self.pipelines.pixel_image;
        let device_context = &devices.device_context;
        let [width, height] = viewport_size(resources);
        let uniform_buffer = renderer.uniform.clone().context("pixel image uniform missing")?;
        set_shaders(device_context, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, &renderer.vertex, &renderer.fragment, &renderer.blend);
        bind_uniform(device_context, &renderer.uniform);
        unsafe { device_context.PSSetSamplers(0, Some(slice::from_ref(&self.globals.sampler))) };
        // 上一枚绑的图集纹理与它的宽高：同一张即不重取、不重绑
        let mut bound: Option<(AtlasTextureId, [f32; 2])> = None;
        for paint in batch {
            let clip = paint.bounds.intersect(&paint.content_mask.bounds);
            if paint.opacity <= 0.0 || clip.is_empty() {
                continue;
            }
            let id = paint.tile.texture_id;
            let atlas_size = match bound {
                Some((last, size)) if last == id => size,
                _ => {
                    let Some(texture_view) = self.atlas.get_texture_view(id) else {
                        continue;
                    };
                    let size = texture_size(&texture_view);
                    unsafe { device_context.PSSetShaderResources(0, Some(texture_view.as_slice())) };
                    bound = Some((id, size));
                    size
                }
            };
            let uniform = uniform(paint, atlas_size, clip, [width, height]);
            update_buffer(device_context, &uniform_buffer, &[uniform])?;
            unsafe { device_context.Draw(4, 0) };
        }
        Ok(())
    }
}

/// 图集纹理的宽高（纹素）：从 SRV 取回它的 Texture2D 读描述
fn texture_size(view: &[Option<ID3D11ShaderResourceView>; 1]) -> [f32; 2] {
    let Some(view) = view[0].as_ref() else {
        return [1.0, 1.0];
    };
    unsafe {
        // windows 0.62 的 GetResource 不收出参，直接答 Result<ID3D11Resource>
        let Some(texture) = view.GetResource().ok().and_then(|resource| resource.cast::<ID3D11Texture2D>().ok()) else {
            return [1.0, 1.0];
        };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut desc);
        [desc.Width.max(1) as f32, desc.Height.max(1) as f32]
    }
}

fn uniform(paint: &PaintPixelImage, atlas_size: [f32; 2], clip: Bounds<ScaledPixels>, viewport: [f32; 2]) -> PixelImageUniform {
    let [[m00, m01], [m10, m11]] = paint.transform.rotation_scale;
    let [tx, ty] = paint.transform.translation;
    let tile = paint.tile.bounds;
    let mask = &paint.corner_mask;
    PixelImageUniform {
        rect: [paint.rect.origin.x, paint.rect.origin.y, paint.rect.size.width, paint.rect.size.height],
        rotation_scale: [m00, m01, m10, m11],
        translation: [tx, ty, viewport[0], viewport[1]],
        tile: [tile.origin.x.0 as f32, tile.origin.y.0 as f32, tile.size.width.0 as f32, tile.size.height.0 as f32],
        atlas: [atlas_size[0], atlas_size[1], paint.cell[0], paint.cell[1]],
        style: [paint.levels, paint.corner_radius, paint.corner_shape, paint.opacity.clamp(0.0, 1.0)],
        clip: [clip.origin.x.0, clip.origin.y.0, clip.origin.x.0 + clip.size.width.0, clip.origin.y.0 + clip.size.height.0],
        mask_bounds: [mask.bounds.origin.x.0, mask.bounds.origin.y.0, mask.bounds.size.width.0, mask.bounds.size.height.0],
        mask_radii: [
            mask.corner_radii.top_left.0,
            mask.corner_radii.top_right.0,
            mask.corner_radii.bottom_right.0,
            mask.corner_radii.bottom_left.0,
        ],
        mask_style: [mask.corner_shape, if paint.grayscale { 1.0 } else { 0.0 }, 0.0, 0.0],
    }
}
