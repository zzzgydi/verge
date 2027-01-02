//! [INPUT]: 依赖父模块 directx_renderer 的 create_vertex_shader、create_fragment_shader；windows 的 Direct3D11 与 Fxc；
//!          release 构建读 build.rs 由 fxc 编出的 OUT_DIR/bees_shaders_bytes.rs
//! [OUTPUT]: 提供 vertex_shader、fragment_shader（按 .hlsl 文件与入口名取着色器）、immutable_structured_buffer（不可变结构化缓冲与其 SRV）、
//!           immutable_index_buffer（u32 索引缓冲）、dynamic_index_buffer（逐帧覆写的 u32 索引缓冲，三角网的流式缓冲用）、create_additive_blend_state（one / one 加法）
//! [POS]: [bees] Metal 独有图元的 DirectX 管线（mesh、particles、terrain、pass_stage、pixel_image、fx 与 [cell] edge_aura 七个兄弟文件）共用的底座。
//!        上游的 ShaderModule 枚举只认 shaders.hlsl 的八对入口；这里另走一条按名取的路，四张 .hlsl 各自独立，不改上游枚举。
//!        debug 构建运行时编（同上游），release 构建取 build.rs 编好的字节。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use super::*;

/// 编一个顶点着色器：`file` 是 src/ 下的 .hlsl，`entry` 是入口名
pub(super) fn vertex_shader(device: &ID3D11Device, file: &str, entry: &str) -> Result<ID3D11VertexShader> {
    let bytes = shader_bytes(file, entry, "vs_4_1")?;
    create_vertex_shader(device, &bytes)
}

/// 编一个像素着色器
pub(super) fn fragment_shader(device: &ID3D11Device, file: &str, entry: &str) -> Result<ID3D11PixelShader> {
    let bytes = shader_bytes(file, entry, "ps_4_1")?;
    create_fragment_shader(device, &bytes)
}

// build.rs 生成：每个入口一个字节常量，加一个按名查的 bees_shader_bytes
#[cfg(not(debug_assertions))]
include!(concat!(env!("OUT_DIR"), "/bees_shaders_bytes.rs"));

#[cfg(not(debug_assertions))]
fn shader_bytes(_file: &str, entry: &str, _target: &str) -> Result<Vec<u8>> {
    bees_shader_bytes(entry)
        .map(<[u8]>::to_vec)
        .with_context(|| format!("[bees] 着色器 {entry} 没有在 build.rs 登记"))
}

#[cfg(debug_assertions)]
fn shader_bytes(file: &str, entry: &str, target: &str) -> Result<Vec<u8>> {
    use windows::{
        Win32::Graphics::{
            Direct3D::{
                Fxc::{D3DCOMPILE_DEBUG, D3DCOMPILE_SKIP_OPTIMIZATION, D3DCompileFromFile},
                ID3DInclude,
            },
            Hlsl::D3D_COMPILE_STANDARD_FILE_INCLUDE,
        },
        core::PCSTR,
    };
    let entry_cstr = format!("{entry}\0");
    let target_cstr = format!("{target}\0");
    let shader_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src").join(file).canonicalize()?;
    unsafe {
        let mut compile_blob = None;
        let mut error_blob = None;
        // 与上游 build_shader_blob 同一个取法：标准文件 include 处理器是哨兵值
        let include_handler = &std::mem::transmute::<usize, ID3DInclude>(D3D_COMPILE_STANDARD_FILE_INCLUDE as usize);
        let ret = D3DCompileFromFile(
            &HSTRING::from(shader_path.to_str().context("shader path")?),
            None,
            include_handler,
            PCSTR::from_raw(entry_cstr.as_ptr()),
            PCSTR::from_raw(target_cstr.as_ptr()),
            D3DCOMPILE_DEBUG | D3DCOMPILE_SKIP_OPTIMIZATION,
            0,
            &mut compile_blob,
            Some(&mut error_blob),
        );
        if ret.is_err() {
            let Some(error_blob) = error_blob else {
                return Err(anyhow::anyhow!("{ret:?}"));
            };
            let message = std::ffi::CStr::from_ptr(error_blob.GetBufferPointer() as *const i8).to_string_lossy();
            log::error!("[bees] {file}:{entry} 编译失败: {message}");
            return Err(anyhow::anyhow!("[bees] {file}:{entry} 编译失败: {message}"));
        }
        let blob = compile_blob.context("missing shader blob")?;
        Ok(std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize()).to_vec())
    }
}

/// 一块不可变的结构化缓冲（首见即上传，此后只读）与它的 SRV。`data` 不可为空
pub(super) fn immutable_structured_buffer<T>(device: &ID3D11Device, data: &[T]) -> Result<(ID3D11Buffer, Option<ID3D11ShaderResourceView>)> {
    anyhow::ensure!(!data.is_empty(), "[bees] 空缓冲不上传");
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: std::mem::size_of_val(data) as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
        StructureByteStride: std::mem::size_of::<T>() as u32,
    };
    let initial = D3D11_SUBRESOURCE_DATA { pSysMem: data.as_ptr() as *const std::ffi::c_void, SysMemPitch: 0, SysMemSlicePitch: 0 };
    let mut buffer = None;
    unsafe { device.CreateBuffer(&desc, Some(&initial), Some(&mut buffer)) }?;
    let buffer = buffer.context("creating structured buffer")?;
    let view = create_buffer_view(device, &buffer)?;
    Ok((buffer, view))
}

/// 一块不可变的 u32 索引缓冲。`indices` 不可为空
pub(super) fn immutable_index_buffer(device: &ID3D11Device, indices: &[u32]) -> Result<ID3D11Buffer> {
    anyhow::ensure!(!indices.is_empty(), "[bees] 空索引不上传");
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: std::mem::size_of_val(indices) as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_INDEX_BUFFER.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let initial = D3D11_SUBRESOURCE_DATA { pSysMem: indices.as_ptr() as *const std::ffi::c_void, SysMemPitch: 0, SysMemSlicePitch: 0 };
    let mut buffer = None;
    unsafe { device.CreateBuffer(&desc, Some(&initial), Some(&mut buffer)) }?;
    buffer.context("creating index buffer")
}

/// 一块可逐帧覆写的 u32 索引缓冲（Map 时 WRITE_DISCARD），容量按个数计
pub(super) fn dynamic_index_buffer(device: &ID3D11Device, capacity: usize) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: (capacity * std::mem::size_of::<u32>()) as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_INDEX_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut buffer = None;
    unsafe { device.CreateBuffer(&desc, None, Some(&mut buffer)) }?;
    buffer.context("creating dynamic index buffer")
}

/// one / one 加法（Plus Lighter）：色与 alpha 直接相加，同 Metal 的粒子 Add 管线
pub(super) fn create_additive_blend_state(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0].BlendEnable = true.into();
    desc.RenderTarget[0].BlendOp = D3D11_BLEND_OP_ADD;
    desc.RenderTarget[0].BlendOpAlpha = D3D11_BLEND_OP_ADD;
    desc.RenderTarget[0].SrcBlend = D3D11_BLEND_ONE;
    desc.RenderTarget[0].SrcBlendAlpha = D3D11_BLEND_ONE;
    desc.RenderTarget[0].DestBlend = D3D11_BLEND_ONE;
    desc.RenderTarget[0].DestBlendAlpha = D3D11_BLEND_ONE;
    desc.RenderTarget[0].RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8;
    unsafe {
        let mut state = None;
        device.CreateBlendState(&desc, Some(&mut state))?;
        state.context("creating additive blend state")
    }
}

/// 预乘 over：源 one、目标 one − 源 alpha（色与 alpha 同式），同 Metal 的地形、舞台与粒子 Over 管线。
/// 与上游的 path 光栅化混合同一组因子，所以直接借它
pub(super) fn create_premultiplied_over_blend_state(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    create_blend_state_for_path_rasterization(device)
}

/// 把一块 cbuffer 同时挂到 VS 与 PS 的 b2（[bees] 四条管线的私有参数槽；b0、b1 归上游）
pub(super) fn bind_uniform(device_context: &ID3D11DeviceContext, buffer: &Option<ID3D11Buffer>) {
    unsafe {
        device_context.VSSetConstantBuffers(2, Some(slice::from_ref(buffer)));
        device_context.PSSetConstantBuffers(2, Some(slice::from_ref(buffer)));
    }
}

/// 换着色器、拓扑与混合
pub(super) fn set_shaders(
    device_context: &ID3D11DeviceContext,
    topology: D3D_PRIMITIVE_TOPOLOGY,
    vertex: &ID3D11VertexShader,
    fragment: &ID3D11PixelShader,
    blend_state: &ID3D11BlendState,
) {
    unsafe {
        device_context.IASetPrimitiveTopology(topology);
        device_context.VSSetShader(vertex, None);
        device_context.PSSetShader(fragment, None);
        device_context.OMSetBlendState(blend_state, None, 0xFFFFFFFF);
    }
}

/// 帧的视口宽高（设备像素）
pub(super) fn viewport_size(resources: &DirectXResources) -> [f32; 2] {
    [resources.viewport.Width, resources.viewport.Height]
}
