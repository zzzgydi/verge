//! [INPUT]: 依赖父模块 directx_renderer 的 DirectXRenderer（devices、resources、pipelines 三个字段）、RawShaderBytes 与 ShaderModule、
//!          create_vertex_shader、create_fragment_shader、create_constant_buffer、update_buffer、create_blend_state_for_path_rasterization；
//!          gpui 的 BackdropBlur 与 PaintGlassLight；backdrop.hlsl 的四对入口
//! [OUTPUT]: 提供 BackdropRenderer（DirectXRenderPipelines 持有，随设备丢失整块重建），与 DirectXRenderer 的 draw_backdrop_blurs、draw_glass_lights
//! [POS]: [bees] gpui-pre-windows 的材质渲染：Metal 的 metal_renderer/backdrop_blur.rs 与 glass_light.rs 在 DirectX 11 上的同构移植。
//!        一枚模糊的流程：帧上取样区拷进帧拷贝（交换链的后台缓冲不能当 SRV）→ 降采样进 scratch A → 横向高斯 A → B → 纵向高斯 B → A
//!        → 回到帧上按角形 SDF × 竖向淡出 × 元素透明度把 A 预乘合成。取样区外扩 3σ、夹进视口与裁剪区，同 Metal 的 sample_region。
//!        d 取 2 的幂，使降采样后的 σ ≤ 4，大 σ 与小 σ 同价。纹理首次用到才建：一帧没有模糊即零开销。
//!        帧拷贝与视口同大，窗口尺寸一变即重建；scratch A、B 只增不减，跨帧复用。
//!        Metal 的跨批编组（plan_group）不移植：这里逐枚取样，读到的像素与 Metal 编组后的结果相同，只是多几次拷贝。
//!        玻璃高光逐枚一次绘制，one / one 加法，只加光、不读帧。三个 cbuffer 全以 float4 排布，与 backdrop.hlsl 逐字段同布局。
//!        [bees] 合成与高光的参数末尾多两个 float4（圆角内容遮罩的框与四角），K 占原留空位，同 Metal 按 corner_mask 乘覆盖率。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use super::*;

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 着色器参数：cbuffer 按 16 字节一格打包，Rust 侧以 [f32; 4] 或成对的 [f32; 2] 排出同一布局
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 降采样与高斯两趟的参数（backdrop.hlsl 的 BackdropPass），48 字节
#[repr(C)]
struct BackdropPass {
    src_origin: [f32; 2],
    src_size: [f32; 2],
    step: [f32; 2],
    limit: [f32; 2],
    sigma: f32,
    taps: f32,
    _pad: [f32; 2],
}

/// 合成一趟的参数（backdrop.hlsl 的 BackdropComposite），272 字节（17 × float4）
#[repr(C)]
struct BackdropComposite {
    bounds: [f32; 4],
    clip: [f32; 4],
    /// 左上 · 右上 · 右下 · 左下，与 Corners 同序
    corner_radii: [f32; 4],
    /// 降采样区在帧上的左上 · 1 / (d × 模糊纹理尺寸)
    region: [f32; 4],
    /// fade_from · fade_to · 元素透明度 · Figma corner smoothing
    fade: [f32; 4],
    /// 饱和度 · CSS corner-shape 的 K · [bees] 圆角内容遮罩的 K · 留空
    shape: [f32; 4],
    /// [bees] 圆角内容遮罩的框
    mask_bounds: [f32; 4],
    /// [bees] 圆角内容遮罩的四角，全 0 即没有遮罩
    mask_radii: [f32; 4],
    /// [cell] 有效模糊区在 scratch 纹理中的 UV 夹界 [u_min, v_min, u_max, v_max]
    uv_clamp: [f32; 4],
    /// [cell] 液态玻璃光学参数：enabled · bend · bevel · angle
    glass_optics: [f32; 4],
    /// [cell] 液态玻璃光照参数：spot_x · spot_y · light_pos · hairline
    glass_light: [f32; 4],
    /// [cell] 液态玻璃五色（非预乘 sRGB RGBA 0..1）
    glass_high: [f32; 4],
    glass_tint: [f32; 4],
    glass_edge: [f32; 4],
    glass_ray: [f32; 4],
    glass_reflection: [f32; 4],
    /// [cell] scale_factor · 留空 × 3
    glass_extra: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<BackdropComposite>() == 272);

/// 玻璃高光的参数（backdrop.hlsl 的 GlassLightUniform），144 字节，与 Metal 的同名结构同义
#[repr(C)]
struct GlassLightUniform {
    bounds: [f32; 4],
    clip: [f32; 4],
    bevel: [f32; 4],
    light: [f32; 4],
    shade: [f32; 4],
    touch: [f32; 4],
    /// 整面加亮 · 发丝宽 · 元素透明度 · [bees] 圆角内容遮罩的 K
    extra: [f32; 4],
    /// [bees] 圆角内容遮罩的框
    mask_bounds: [f32; 4],
    /// [bees] 圆角内容遮罩的四角，全 0 即没有遮罩
    mask_radii: [f32; 4],
}

fn rect(b: &Bounds<ScaledPixels>) -> [f32; 4] {
    [b.origin.x.0, b.origin.y.0, b.size.width.0, b.size.height.0]
}

/// [bees] 圆角内容遮罩的四角，与 Corners 同序
fn radii(m: &gpui::CornerMask<ScaledPixels>) -> [f32; 4] {
    let r = &m.corner_radii;
    [r.top_left.0, r.top_right.0, r.bottom_right.0, r.bottom_left.0]
}

impl GlassLightUniform {
    /// 可见区为空或全透明时不画。GlassLight 是逻辑像素，这里乘 scale_factor 换设备像素
    fn new(glass: &PaintGlassLight) -> Option<Self> {
        let clip = glass.bounds.intersect(&glass.content_mask.bounds);
        if clip.is_empty() || glass.opacity <= 0.0 {
            return None;
        }
        let s = glass.scale_factor;
        let l = &glass.light;
        Some(Self {
            bounds: rect(&glass.bounds),
            clip: rect(&clip),
            bevel: [f32::from(l.bevel) * s, l.tilt, l.normal_scale, glass.corner_radius.0],
            light: [f32::from(l.light.x) * s, f32::from(l.light.y) * s, f32::from(l.light_height) * s, glass.corner_smoothing.clamp(0.0, 1.0)],
            shade: [l.specular, l.falloff, l.back_rim, l.rim],
            touch: [f32::from(l.touch.x) * s, f32::from(l.touch.y) * s, f32::from(l.touch_radius) * s, l.touch_strength],
            extra: [l.flash, f32::from(l.hairline) * s, glass.opacity.clamp(0.0, 1.0), glass.corner_mask.corner_shape],
            mask_bounds: rect(&glass.corner_mask.bounds),
            mask_radii: radii(&glass.corner_mask),
        })
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 资源：一对着色器、一张可渲染又可取样的纹理
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

struct Shaders {
    vertex: ID3D11VertexShader,
    fragment: ID3D11PixelShader,
}

impl Shaders {
    fn new(device: &ID3D11Device, module: ShaderModule) -> Result<Self> {
        let vertex = {
            let raw = RawShaderBytes::new(module, ShaderTarget::Vertex)?;
            create_vertex_shader(device, raw.as_bytes())?
        };
        let fragment = {
            let raw = RawShaderBytes::new(module, ShaderTarget::Fragment)?;
            create_fragment_shader(device, raw.as_bytes())?
        };
        Ok(Self { vertex, fragment })
    }
}

#[derive(Clone)]
struct Target {
    texture: ID3D11Texture2D,
    rtv: Option<ID3D11RenderTargetView>,
    srv: Option<ID3D11ShaderResourceView>,
    width: u32,
    height: u32,
}

impl Target {
    fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: RENDER_TARGET_FORMAT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut texture = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture))? };
        let texture = texture.context("creating backdrop texture")?;
        let mut rtv = None;
        unsafe { device.CreateRenderTargetView(&texture, None, Some(&mut rtv))? };
        let mut srv = None;
        unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut srv))? };
        Ok(Self { texture, rtv, srv, width, height })
    }
}

/// 尺寸够就原样返回，不够就新建一张：宽高各取新旧的大者（scratch 只增不减）
fn grown(slot: &mut Option<Target>, device: &ID3D11Device, width: u32, height: u32) -> Result<Target> {
    if let Some(t) = slot.as_ref().filter(|t| t.width >= width && t.height >= height) {
        return Ok(t.clone());
    }
    let (ow, oh) = slot.as_ref().map_or((0, 0), |t| (t.width, t.height));
    let t = Target::new(device, width.max(ow), height.max(oh))?;
    *slot = Some(t.clone());
    Ok(t)
}

/// 与视口同大：窗口尺寸一变即重建（帧拷贝按帧上的绝对坐标存取）
fn exact(slot: &mut Option<Target>, device: &ID3D11Device, width: u32, height: u32) -> Result<Target> {
    if let Some(t) = slot.as_ref().filter(|t| t.width == width && t.height == height) {
        return Ok(t.clone());
    }
    let t = Target::new(device, width, height)?;
    *slot = Some(t.clone());
    Ok(t)
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 渲染器：四对着色器、三种混合、三个 cbuffer、一个夹边取样器；纹理首次用到才建
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

pub(super) struct BackdropRenderer {
    downsample: Shaders,
    gaussian: Shaders,
    composite: Shaders,
    glass: Shaders,
    /// 离屏几趟整块覆写 scratch，不混合
    opaque_blend: ID3D11BlendState,
    /// 合成：预乘 over，透明处糊出 (0,0,0,0)，合成后保持透明
    over_blend: ID3D11BlendState,
    /// 高光：one / one 加法（Plus Lighter）
    additive_blend: ID3D11BlendState,
    pass_params: Option<ID3D11Buffer>,
    composite_params: Option<ID3D11Buffer>,
    glass_params: Option<ID3D11Buffer>,
    sampler: Option<ID3D11SamplerState>,
    frame: Option<Target>,
    scratch: Option<Target>,
    spare: Option<Target>,
}

impl BackdropRenderer {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        let sampler = unsafe {
            let desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MipLODBias: 0.0,
                MaxAnisotropy: 1,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                BorderColor: [0.0; 4],
                MinLOD: 0.0,
                MaxLOD: D3D11_FLOAT32_MAX,
            };
            let mut output = None;
            device.CreateSamplerState(&desc, Some(&mut output))?;
            output
        };
        Ok(Self {
            downsample: Shaders::new(device, ShaderModule::BackdropDownsample)?,
            gaussian: Shaders::new(device, ShaderModule::BackdropGaussian)?,
            composite: Shaders::new(device, ShaderModule::BackdropComposite)?,
            glass: Shaders::new(device, ShaderModule::GlassLight)?,
            opaque_blend: blend_state(device, None)?,
            over_blend: create_blend_state_for_path_rasterization(device)?,
            additive_blend: blend_state(device, Some((D3D11_BLEND_ONE, D3D11_BLEND_ONE)))?,
            pass_params: create_constant_buffer::<BackdropPass>(device)?,
            composite_params: create_constant_buffer::<BackdropComposite>(device)?,
            glass_params: create_constant_buffer::<GlassLightUniform>(device)?,
            sampler,
            frame: None,
            scratch: None,
            spare: None,
        })
    }

    /// 一枚模糊：三趟离屏把帧上它之下的区域糊进 A，再回到帧上合成。区域为空或全透明时不画
    fn blur(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        frame: &ID3D11Texture2D,
        frame_view: &Option<ID3D11RenderTargetView>,
        viewport: &D3D11_VIEWPORT,
        blur: &BackdropBlur,
    ) -> Result<()> {
        let (vw, vh) = (viewport.Width, viewport.Height);
        let sigma = blur.blur_radius.0.max(0.0);
        let Some((clip, [x0, y0, x1, y1])) = sample_region(blur, sigma, vw, vh) else {
            return Ok(());
        };
        let d = downsample_factor(sigma);
        let tw = ((x1 - x0) / d).ceil().max(1.0) as u32;
        let th = ((y1 - y0) / d).ceil().max(1.0) as u32;

        // 0. 帧上的取样区 → 帧拷贝（同坐标）：后台缓冲正绑作渲染目标，也没有 SHADER_RESOURCE 绑定
        let copy = exact(&mut self.frame, device, vw as u32, vh as u32)?;
        unsafe {
            context.CopySubresourceRegion(
                &copy.texture,
                0,
                x0 as u32,
                y0 as u32,
                0,
                frame,
                0,
                Some(&D3D11_BOX { left: x0 as u32, top: y0 as u32, front: 0, right: x1 as u32, bottom: y1 as u32, back: 1 }),
            );
        }
        let a = grown(&mut self.scratch, device, tw, th)?;
        let b = grown(&mut self.spare, device, tw, th)?;

        // 1. 降采样：帧拷贝 → A
        let down = BackdropPass {
            src_origin: [x0, y0],
            src_size: [vw, vh],
            step: [d, d],
            limit: [x1, y1],
            sigma: 0.0,
            taps: (d / 2.0).max(1.0),
            _pad: [0.0; 2],
        };
        self.pass(context, &self.downsample, &down, &copy.srv, &a.rtv, tw, th)?;
        // 2–3. 横向 A → B，纵向 B → A；有效区是 tw × th（scratch 可能更大），src_size 各取源纹理自己的尺寸
        let gauss = |step, src: &Target| BackdropPass {
            src_origin: [0.0, 0.0],
            src_size: [src.width as f32, src.height as f32],
            step,
            limit: [tw as f32, th as f32],
            sigma: (sigma / d).max(0.01),
            taps: 0.0,
            _pad: [0.0; 2],
        };
        self.pass(context, &self.gaussian, &gauss([1.0, 0.0], &a), &a.srv, &b.rtv, tw, th)?;
        self.pass(context, &self.gaussian, &gauss([0.0, 1.0], &b), &b.srv, &a.rtv, tw, th)?;

        // 4. 回到帧上：预乘合成 A
        let r = blur.corner_radii;
        let lg = blur.liquid;
        let aw = a.width as f32;
        let ah = a.height as f32;
        let params = BackdropComposite {
            bounds: rect(&blur.bounds),
            clip: rect(&clip),
            corner_radii: [r.top_left.0, r.top_right.0, r.bottom_right.0, r.bottom_left.0],
            region: [x0, y0, 1.0 / (d * aw), 1.0 / (d * ah)],
            fade: [blur.fade_from, blur.fade_to, blur.opacity.clamp(0.0, 1.0), blur.corner_smoothing.clamp(0.0, 1.0)],
            shape: [blur.saturation.max(0.0), blur.corner_shape, blur.corner_mask.corner_shape, 0.0],
            mask_bounds: rect(&blur.corner_mask.bounds),
            mask_radii: radii(&blur.corner_mask),
            uv_clamp: [
                0.5 / aw,
                0.5 / ah,
                (tw as f32 - 0.5).max(0.5) / aw,
                (th as f32 - 0.5).max(0.5) / ah,
            ],
            glass_optics: [lg.enabled, lg.bend, lg.bevel, lg.angle],
            glass_light: [lg.spot[0], lg.spot[1], lg.light_pos, lg.hairline],
            glass_high: lg.high,
            glass_tint: lg.tint,
            glass_edge: lg.edge,
            glass_ray: lg.ray,
            glass_reflection: lg.reflection,
            glass_extra: [lg.scale_factor.max(1.0), 0.0, 0.0, 0.0],
        };
        update_buffer(context, self.composite_params.as_ref().context("composite params missing")?, slice::from_ref(&params))?;
        unsafe {
            context.OMSetRenderTargets(Some(slice::from_ref(frame_view)), None);
            context.RSSetViewports(Some(slice::from_ref(viewport)));
            context.VSSetConstantBuffers(2, Some(slice::from_ref(&self.composite_params)));
            context.PSSetConstantBuffers(2, Some(slice::from_ref(&self.composite_params)));
            context.PSSetShaderResources(0, Some(slice::from_ref(&a.srv)));
            context.PSSetSamplers(1, Some(slice::from_ref(&self.sampler)));
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            context.VSSetShader(&self.composite.vertex, None);
            context.PSSetShader(&self.composite.fragment, None);
            context.OMSetBlendState(&self.over_blend, None, 0xFFFFFFFF);
            context.Draw(4, 0);
            // 解绑 A：下一枚要把它绑作渲染目标
            context.PSSetShaderResources(0, Some(&[None]));
        }
        Ok(())
    }

    /// 离屏一趟：source 取样、整块覆写 target 的 [0, w) × [0, h)
    #[allow(clippy::too_many_arguments)]
    fn pass(
        &self,
        context: &ID3D11DeviceContext,
        shaders: &Shaders,
        params: &BackdropPass,
        source: &Option<ID3D11ShaderResourceView>,
        target: &Option<ID3D11RenderTargetView>,
        width: u32,
        height: u32,
    ) -> Result<()> {
        update_buffer(context, self.pass_params.as_ref().context("pass params missing")?, slice::from_ref(params))?;
        let viewport = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: width as f32,
            Height: height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        unsafe {
            // 先解绑上一趟的源：同一张纹理不能同时是 SRV 与 RTV
            context.PSSetShaderResources(0, Some(&[None]));
            context.OMSetRenderTargets(Some(slice::from_ref(target)), None);
            context.RSSetViewports(Some(slice::from_ref(&viewport)));
            context.PSSetConstantBuffers(2, Some(slice::from_ref(&self.pass_params)));
            context.PSSetShaderResources(0, Some(slice::from_ref(source)));
            context.PSSetSamplers(1, Some(slice::from_ref(&self.sampler)));
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            context.VSSetShader(&shaders.vertex, None);
            context.PSSetShader(&shaders.fragment, None);
            context.OMSetBlendState(&self.opaque_blend, None, 0xFFFFFFFF);
            context.Draw(4, 0);
        }
        Ok(())
    }

    /// 一批高光：逐枚一次绘制，加法叠在帧上
    fn glass_lights(&self, context: &ID3D11DeviceContext, lights: &[PaintGlassLight]) -> Result<()> {
        let buffer = self.glass_params.as_ref().context("glass params missing")?;
        unsafe {
            context.VSSetConstantBuffers(2, Some(slice::from_ref(&self.glass_params)));
            context.PSSetConstantBuffers(2, Some(slice::from_ref(&self.glass_params)));
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            context.VSSetShader(&self.glass.vertex, None);
            context.PSSetShader(&self.glass.fragment, None);
            context.OMSetBlendState(&self.additive_blend, None, 0xFFFFFFFF);
        }
        for light in lights {
            let Some(uniform) = GlassLightUniform::new(light) else { continue };
            update_buffer(context, buffer, slice::from_ref(&uniform))?;
            unsafe { context.Draw(4, 0) };
        }
        Ok(())
    }
}

impl DirectXRenderer {
    /// [bees] 一批 backdrop 模糊（scene 一枚一批，材质纪元保证取样时先画的都已在帧上）
    pub(super) fn draw_backdrop_blurs(&mut self, blurs: &[BackdropBlur]) -> Result<()> {
        let devices = self.devices.as_ref().context("devices missing")?;
        let resources = self.resources.as_ref().context("resources missing")?;
        let frame = resources.render_target.as_ref().context("render target missing")?;
        for blur in blurs {
            self.pipelines.backdrop.blur(
                &devices.device,
                &devices.device_context,
                frame,
                &resources.render_target_view,
                &resources.viewport,
                blur,
            )?;
        }
        Ok(())
    }

    /// [bees] 一批玻璃高光：只加光、不读帧，直接画在帧上
    pub(super) fn draw_glass_lights(&mut self, lights: &[PaintGlassLight]) -> Result<()> {
        let devices = self.devices.as_ref().context("devices missing")?;
        self.pipelines.backdrop.glass_lights(&devices.device_context, lights)
    }
}

/// 可见区与取样区 [x0, y0, x1, y1]：可见区外扩 3σ，夹进视口与裁剪区、取整到像素。
/// 裁剪区外的像素不进模糊，裁剪边上按边延伸（同 Metal 的 sample_region）。可见区为空、透明度为 0 或取样区为空时为 None
fn sample_region(blur: &BackdropBlur, sigma: f32, vw: f32, vh: f32) -> Option<(Bounds<ScaledPixels>, [f32; 4])> {
    let clip = blur.bounds.intersect(&blur.content_mask.bounds);
    if clip.is_empty() || blur.opacity <= 0.0 {
        return None;
    }
    let margin = (sigma * 3.0).ceil();
    let mask = blur.content_mask.bounds;
    let (mx0, my0) = (mask.origin.x.0.floor().max(0.0), mask.origin.y.0.floor().max(0.0));
    let (mx1, my1) = ((mask.origin.x.0 + mask.size.width.0).ceil().min(vw), (mask.origin.y.0 + mask.size.height.0).ceil().min(vh));
    let x0 = (clip.origin.x.0 - margin).floor().max(mx0);
    let y0 = (clip.origin.y.0 - margin).floor().max(my0);
    let x1 = (clip.origin.x.0 + clip.size.width.0 + margin).ceil().min(mx1);
    let y1 = (clip.origin.y.0 + clip.size.height.0 + margin).ceil().min(my1);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some((clip, [x0, y0, x1, y1]))
}

/// 降采样倍数 d（2 的幂，≤ 32）：让 σ / d ≤ 4
fn downsample_factor(sigma: f32) -> f32 {
    let mut d = 1.0;
    while sigma / d > 4.0 && d < 32.0 {
        d *= 2.0;
    }
    d
}

/// None 是不混合的整块覆写；Some((src, dst)) 是色与 alpha 同一对因子的相加
fn blend_state(device: &ID3D11Device, factors: Option<(D3D11_BLEND, D3D11_BLEND)>) -> Result<ID3D11BlendState> {
    let mut desc = D3D11_BLEND_DESC::default();
    let target = &mut desc.RenderTarget[0];
    if let Some((src, dst)) = factors {
        target.BlendEnable = true.into();
        target.BlendOp = D3D11_BLEND_OP_ADD;
        target.BlendOpAlpha = D3D11_BLEND_OP_ADD;
        target.SrcBlend = src;
        target.SrcBlendAlpha = src;
        target.DestBlend = dst;
        target.DestBlendAlpha = dst;
    }
    target.RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8;
    unsafe {
        let mut state = None;
        device.CreateBlendState(&desc, Some(&mut state))?;
        state.context("creating backdrop blend state")
    }
}
