//! [INPUT]: 依赖 gpui 的 MeshData、MeshId、PaintMesh；父模块 directx_renderer 的 DirectXRenderer（devices、resources 的 path MSAA 中间纹理）、
//!          update_buffer、create_constant_buffer、create_blend_state_for_path_sprite；兄弟 bees 的着色器与不可变缓冲；src/mesh.hlsl
//! [OUTPUT]: 提供 MeshRenderer（缓冲缓存、reclaim）与 DirectXRenderer::draw_meshes、resolve_paths（上游 Path 批次的覆盖区复制回帧）
//! [POS]: [bees] 留在 GPU 上的三角网的 DirectX 11 实现，gpui-pre-apple 的 metal_renderer/mesh.rs 的同构移植。
//!        缓存：按 MeshId 存一对不可变缓冲（交错顶点的结构化缓冲与 u32 索引）；条目持 MeshData 的 Weak，每帧开头扫一遍，强引用归零的连同缓冲落下。
//!        首见的小网（≤ STREAM_LIMIT 个顶点）不建资源：一批一次 Map(WRITE_DISCARD) 挤进流式缓冲，顶点起点经 MeshUniform.translation.w 交给着色器；
//!        下一帧还在才升进缓存，大网首见即进缓存。Metal 在共享内存里建缓冲几乎不花钱，D3D11 的 CreateBuffer 加 SRV 是驱动里的分配与上传，
//!        app 每帧现织的网（新 id）原先一帧建一对、下一帧毁一对，这是 Factory、Chips 呈现 p95 的头号嫌疑。
//!        光栅化借 Path 的 4× MSAA 中间纹理（与 Metal 同法）：清空，逐枚 DrawIndexed（预乘 over），每枚只交 96 字节参数（仿射、透明度、裁剪、视口、[bees] 圆角内容遮罩）。
//!        顶点 SRV 与索引缓冲只在换源时重绑：流式缓冲里的网共用一对，同一张缓存网连画多枚（筹码、钢珠）也不重绑，每枚只剩 Map 参数加一次 DrawIndexed。
//!        复制回帧不走整张 ResolveSubresource：mesh_resolve 只在一批的并集框里逐像素取 4 个样本求均值，以 path sprite 同一种混合落帧。
//!        这与 Metal 只在并集框里 resolve 等价：成本随网的覆盖面积涨，不随窗口大小涨。复制只做一次并集：同层的网可能相交，逐枚复制会复制两遍。
//!        上游的 Path 批次借同一个片元（resolve_paths）：框取各条路径的 raster_bounds（同序逐条、跨序一个并集，规则同上游），实例化一次画完，整窗 ResolveSubresource 不再发生。
//!        中间纹理的清空仍是整张 ClearRenderTargetView：桌面显卡上它是压缩元数据的快清，不写像素。
//!        设备丢失时 DirectXRenderPipelines 整个重建，缓存随之清空；窗口缩放换了中间纹理，SRV 按纹理身份重取。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use super::bees::*;
use super::*;
use gpui::{MeshData, MeshId, PaintMesh};
use std::{collections::HashMap, sync::Weak};

/// 网内单位的顶点与预乘色，24 字节，与 mesh.hlsl 的 MeshVertex 同布局
#[repr(C)]
struct MeshVertex {
    position: [f32; 2],
    color: [f32; 4],
}

/// 与 mesh.hlsl 的 MeshUniform 同布局（96 字节）
#[repr(C)]
struct MeshUniform {
    /// 设备像素的仿射，行主序 2×2：m00 · m01 · m10 · m11
    rotation_scale: [f32; 4],
    /// 平移 x · y · 透明度 · 顶点起点（流式缓冲里这张网的第一个顶点，f32 存整数；缓存的网为 0）
    translation: [f32; 4],
    /// 裁剪框（设备像素）x · y · 宽 · 高
    clip: [f32; 4],
    /// 帧宽 · 帧高 · [bees] 圆角内容遮罩的 K · 留空
    viewport: [f32; 4],
    /// [bees] 圆角内容遮罩的框 x · y · 宽 · 高
    mask_bounds: [f32; 4],
    /// [bees] 圆角内容遮罩的四角，与 Corners 同序；全 0 即没有遮罩
    mask_radii: [f32; 4],
}

/// 顶点数超过它的网首见即建不可变缓冲：大网（点阵底、静态层）几乎都是常驻的，不该把流式缓冲撑大
const STREAM_LIMIT: usize = 1 << 16;

/// 流式缓冲：首见的小网一批一次 Map(WRITE_DISCARD) 挤进去，不建资源。容量按个数计，只增不减
struct Stream {
    vertices: ID3D11Buffer,
    vertex_view: Option<ID3D11ShaderResourceView>,
    vertex_capacity: usize,
    indices: ID3D11Buffer,
    index_capacity: usize,
}

/// 一枚网这一批从哪里取顶点与索引
#[derive(Clone, Copy)]
enum Source {
    /// 不可变缓存，索引从 0 起
    Cached,
    /// 流式缓冲里的一段：顶点起点、索引起点与索引数
    Stream { vertex_base: u32, index_start: u32, index_count: u32 },
}

impl MeshUniform {
    /// 裁后为空、全透明或没有三角形时不画（同 Metal）
    fn new(mesh: &PaintMesh, viewport: [f32; 2]) -> Option<Self> {
        if mesh.mesh.is_empty() || mesh.opacity <= 0.0 || mesh.raster_bounds().is_empty() {
            return None;
        }
        let [[m00, m01], [m10, m11]] = mesh.transform.rotation_scale;
        let [tx, ty] = mesh.transform.translation;
        let clip = mesh.content_mask.bounds;
        let m = &mesh.corner_mask;
        Some(Self {
            rotation_scale: [m00, m01, m10, m11],
            translation: [tx, ty, mesh.opacity.clamp(0.0, 1.0), 0.0],
            clip: [clip.origin.x.0, clip.origin.y.0, clip.size.width.0, clip.size.height.0],
            viewport: [viewport[0], viewport[1], mesh.corner_mask.corner_shape, 0.0],
            mask_bounds: [m.bounds.origin.x.0, m.bounds.origin.y.0, m.bounds.size.width.0, m.bounds.size.height.0],
            mask_radii: [m.corner_radii.top_left.0, m.corner_radii.top_right.0, m.corner_radii.bottom_right.0, m.corner_radii.bottom_left.0],
        })
    }
}

/// 与 mesh.hlsl 的 MeshResolveUniform 同布局（32 字节）
#[repr(C)]
struct MeshResolveUniform {
    /// 并集框（设备像素）x · y · 宽 · 高
    rect: [f32; 4],
    /// 帧宽 · 帧高 · 留空 · 留空
    viewport: [f32; 4],
}

struct CachedMesh {
    /// 主人还活着，缓冲就留着
    owner: Weak<MeshData>,
    _vertices: ID3D11Buffer,
    vertex_view: Option<ID3D11ShaderResourceView>,
    indices: ID3D11Buffer,
    index_count: u32,
}

pub(super) struct MeshRenderer {
    raster_vertex: ID3D11VertexShader,
    raster_fragment: ID3D11PixelShader,
    /// 与 path 光栅化同一种预乘 over
    raster_blend: ID3D11BlendState,
    resolve_vertex: ID3D11VertexShader,
    /// Path 批次复制回帧：框逐枚取自 path sprite 的结构化缓冲，实例化一次画完；片元与网同一个 resolve_fragment
    path_resolve_vertex: ID3D11VertexShader,
    resolve_fragment: ID3D11PixelShader,
    /// 与 path sprite 同一种：色 one / one − 源 alpha，alpha one / one
    resolve_blend: ID3D11BlendState,
    uniform: Option<ID3D11Buffer>,
    resolve_uniform: Option<ID3D11Buffer>,
    /// MSAA 中间纹理的 SRV，按纹理身份缓存（缩放后纹理换新，SRV 随之重取）
    msaa_view: Option<(ID3D11Texture2D, Option<ID3D11ShaderResourceView>)>,
    cache: HashMap<MeshId, CachedMesh>,
    /// 走过流式缓冲的网与首见的帧号：下一帧还在才升进 cache；主人落下即删
    seen: HashMap<MeshId, (Weak<MeshData>, u64)>,
    stream: Option<Stream>,
    /// reclaim 每帧加一
    frame: u64,
}

impl MeshRenderer {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        Ok(Self {
            raster_vertex: vertex_shader(device, "mesh.hlsl", "mesh_vertex")?,
            raster_fragment: fragment_shader(device, "mesh.hlsl", "mesh_fragment")?,
            raster_blend: create_premultiplied_over_blend_state(device)?,
            resolve_vertex: vertex_shader(device, "mesh.hlsl", "mesh_resolve_vertex")?,
            path_resolve_vertex: vertex_shader(device, "mesh.hlsl", "path_resolve_vertex")?,
            resolve_fragment: fragment_shader(device, "mesh.hlsl", "mesh_resolve_fragment")?,
            resolve_blend: create_blend_state_for_path_sprite(device)?,
            uniform: create_constant_buffer::<MeshUniform>(device)?,
            resolve_uniform: create_constant_buffer::<MeshResolveUniform>(device)?,
            msaa_view: None,
            cache: HashMap::new(),
            seen: HashMap::new(),
            stream: None,
            frame: 0,
        })
    }

    /// 落下主人已不在的缓冲。每帧调一次：缓存不随丢弃的网无界增长
    pub(super) fn reclaim(&mut self) {
        self.frame += 1;
        self.cache.retain(|_, cached| cached.owner.strong_count() > 0);
        self.seen.retain(|_, (owner, _)| owner.strong_count() > 0);
    }

    /// 定一批网各从哪里取顶点。缓存里有的用缓存；首见的小网写进流式缓冲；
    /// 前一帧走过流式缓冲、这一帧还在的，与超过 STREAM_LIMIT 的大网，建不可变缓冲进缓存。
    /// Metal 的共享内存里建缓冲几乎不花钱，D3D11 的 CreateBuffer 加 SRV 却是驱动里的分配与上传；
    /// app 每帧现织的网（工厂的臂、爆的冲击波）一帧一换 id，这里只写流式缓冲，不建也不毁资源
    fn plan(&mut self, device: &ID3D11Device, context: &ID3D11DeviceContext, meshes: &[PaintMesh], viewport: [f32; 2]) -> Result<Vec<Option<Source>>> {
        let frame = self.frame;
        let mut sources = Vec::with_capacity(meshes.len());
        let mut placed: HashMap<MeshId, Source> = HashMap::new();
        let mut vertices: Vec<MeshVertex> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        for paint in meshes {
            if MeshUniform::new(paint, viewport).is_none() {
                sources.push(None);
                continue;
            }
            let mesh = &paint.mesh;
            let id = mesh.id();
            // 同一批里同一张网画两次：只写一次
            if let Some(source) = placed.get(&id) {
                sources.push(Some(*source));
                continue;
            }
            let lived = self.seen.get(&id).is_some_and(|(_, first)| *first < frame);
            let source = if self.cache.contains_key(&id) {
                Source::Cached
            } else if lived || mesh.positions().len() > STREAM_LIMIT {
                let cached = upload(device, mesh)?;
                self.cache.insert(id, cached);
                self.seen.remove(&id);
                Source::Cached
            } else {
                self.seen.entry(id).or_insert_with(|| (Arc::downgrade(mesh), frame));
                let source = Source::Stream {
                    vertex_base: vertices.len() as u32,
                    index_start: indices.len() as u32,
                    index_count: mesh.indices().len() as u32,
                };
                vertices.extend(mesh.positions().iter().zip(mesh.colors()).map(|(&position, &color)| MeshVertex { position, color }));
                indices.extend_from_slice(mesh.indices());
                source
            };
            placed.insert(id, source);
            sources.push(Some(source));
        }
        if !indices.is_empty() {
            let stream = self.stream(device, vertices.len(), indices.len())?;
            update_buffer(context, &stream.vertices, &vertices)?;
            update_buffer(context, &stream.indices, &indices)?;
        }
        Ok(sources)
    }

    /// 流式缓冲，容量不够即按 2 的幂重建（旧的随 COM 引用落下，在途的绘制不受影响）
    fn stream(&mut self, device: &ID3D11Device, vertices: usize, indices: usize) -> Result<&Stream> {
        let fits = self.stream.as_ref().is_some_and(|s| s.vertex_capacity >= vertices && s.index_capacity >= indices);
        if !fits {
            let (old_vertices, old_indices) = self.stream.as_ref().map_or((0, 0), |s| (s.vertex_capacity, s.index_capacity));
            let vertex_capacity = vertices.max(old_vertices).next_power_of_two().max(4096);
            let index_capacity = indices.max(old_indices).next_power_of_two().max(4096);
            let vertex_buffer = create_buffer(device, std::mem::size_of::<MeshVertex>(), vertex_capacity)?;
            let vertex_view = create_buffer_view(device, &vertex_buffer)?;
            self.stream = Some(Stream {
                vertices: vertex_buffer,
                vertex_view,
                vertex_capacity,
                indices: dynamic_index_buffer(device, index_capacity)?,
                index_capacity,
            });
        }
        self.stream.as_ref().context("mesh stream")
    }

    /// MSAA 中间纹理的 SRV：纹理没换就复用
    fn msaa_view(&mut self, device: &ID3D11Device, texture: &ID3D11Texture2D) -> Result<Option<ID3D11ShaderResourceView>> {
        if let Some((cached, view)) = &self.msaa_view
            && cached == texture
        {
            return Ok(view.clone());
        }
        let mut view = None;
        unsafe { device.CreateShaderResourceView(texture, None, Some(&mut view)) }?;
        self.msaa_view = Some((texture.clone(), view.clone()));
        Ok(view)
    }
}

fn upload(device: &ID3D11Device, mesh: &Arc<MeshData>) -> Result<CachedMesh> {
    let vertices: Vec<MeshVertex> = mesh
        .positions()
        .iter()
        .zip(mesh.colors())
        .map(|(&position, &color)| MeshVertex { position, color })
        .collect();
    let (vertex_buffer, vertex_view) = immutable_structured_buffer(device, &vertices)?;
    let indices = immutable_index_buffer(device, mesh.indices())?;
    Ok(CachedMesh {
        owner: Arc::downgrade(mesh),
        _vertices: vertex_buffer,
        vertex_view,
        indices,
        index_count: mesh.indices().len() as u32,
    })
}

/// 一批网在帧上的并集框（设备像素，取整、夹进视口）
fn union_rect(meshes: &[PaintMesh], viewport: [f32; 2]) -> Option<[f32; 4]> {
    let bounds = meshes
        .iter()
        .filter(|mesh| MeshUniform::new(mesh, viewport).is_some())
        .map(PaintMesh::raster_bounds)
        .reduce(|union, bounds| union.union(&bounds))?;
    let x0 = bounds.origin.x.0.floor().max(0.0);
    let y0 = bounds.origin.y.0.floor().max(0.0);
    let x1 = (bounds.origin.x.0 + bounds.size.width.0).ceil().min(viewport[0]);
    let y1 = (bounds.origin.y.0 + bounds.size.height.0).ceil().min(viewport[1]);
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

impl DirectXRenderer {
    /// 一批网：MSAA 中间纹理上光栅化 → 并集框里求样本均值，复制回帧
    pub(super) fn draw_meshes(&mut self, meshes: &[PaintMesh]) -> Result<()> {
        let devices = self.devices.as_ref().context("devices missing")?;
        let resources = self.resources.as_ref().context("resources missing")?;
        let renderer = &mut self.pipelines.meshes;
        let device_context = &devices.device_context;
        let viewport = viewport_size(resources);
        let Some(rect) = union_rect(meshes, viewport) else {
            return Ok(());
        };

        // ━━ 第零趟：首见的小网写进流式缓冲，活过一帧的与大网进不可变缓存 ━━
        let sources = renderer.plan(&devices.device, device_context, meshes, viewport)?;

        // ━━ 第一趟：中间纹理上光栅化 ━━
        unsafe {
            device_context.ClearRenderTargetView(resources.path_intermediate_msaa_view.as_ref().context("msaa view missing")?, &[0.0; 4]);
            device_context.OMSetRenderTargets(Some(slice::from_ref(&resources.path_intermediate_msaa_view)), None);
        }
        set_shaders(
            device_context,
            D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            &renderer.raster_vertex,
            &renderer.raster_fragment,
            &renderer.raster_blend,
        );
        bind_uniform(device_context, &renderer.uniform);
        let uniform_buffer = renderer.uniform.clone().context("mesh uniform missing")?;
        // 此刻绑着哪一对缓冲：Some(None) 是流式缓冲，Some(Some(id)) 是那张缓存网；同一对即不重绑
        let mut bound: Option<Option<MeshId>> = None;
        for (paint, source) in meshes.iter().zip(&sources) {
            let Some(source) = *source else { continue };
            let Some(mut uniform) = MeshUniform::new(paint, viewport) else { continue };
            let (owner, index_start, index_count) = match source {
                Source::Cached => {
                    let id = paint.mesh.id();
                    let cached = renderer.cache.get(&id).context("mesh cache")?;
                    if bound != Some(Some(id)) {
                        unsafe {
                            device_context.VSSetShaderResources(1, Some(slice::from_ref(&cached.vertex_view)));
                            device_context.IASetIndexBuffer(&cached.indices, DXGI_FORMAT_R32_UINT, 0);
                        }
                    }
                    (Some(id), 0, cached.index_count)
                }
                Source::Stream { vertex_base, index_start, index_count } => {
                    uniform.translation[3] = vertex_base as f32;
                    if bound != Some(None) {
                        let stream = renderer.stream.as_ref().context("mesh stream")?;
                        unsafe {
                            device_context.VSSetShaderResources(1, Some(slice::from_ref(&stream.vertex_view)));
                            device_context.IASetIndexBuffer(&stream.indices, DXGI_FORMAT_R32_UINT, 0);
                        }
                    }
                    (None, index_start, index_count)
                }
            };
            bound = Some(owner);
            update_buffer(device_context, &uniform_buffer, &[uniform])?;
            unsafe { device_context.DrawIndexed(index_count, index_start, 0) };
        }

        // ━━ 第二趟：回到帧上，并集框里求样本均值，预乘 over 落帧 ━━
        unsafe {
            device_context.OMSetRenderTargets(Some(slice::from_ref(&resources.render_target_view)), None);
        }
        let msaa = renderer.msaa_view(&devices.device, &resources.path_intermediate_msaa_texture)?;
        let resolve_buffer = renderer.resolve_uniform.clone().context("mesh resolve uniform missing")?;
        update_buffer(device_context, &resolve_buffer, &[MeshResolveUniform { rect, viewport: [viewport[0], viewport[1], 0.0, 0.0] }])?;
        set_shaders(
            device_context,
            D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
            &renderer.resolve_vertex,
            &renderer.resolve_fragment,
            &renderer.resolve_blend,
        );
        bind_uniform(device_context, &renderer.resolve_uniform);
        unsafe {
            device_context.PSSetShaderResources(0, Some(slice::from_ref(&msaa)));
            device_context.Draw(4, 0);
            // 解绑：下一批 Path 或网要把这张纹理当渲染目标
            device_context.PSSetShaderResources(0, Some(&[None]));
        }
        Ok(())
    }

    /// Path 批次复制回帧：draw_paths_from_intermediate 已把 count 个框（整像素覆盖区）写进 path sprite 的缓冲。
    /// 每个框里逐像素直读 4 个样本求均值，与整窗 ResolveSubresource 后再取样同值，混合同 path sprite（预乘 over）
    pub(super) fn resolve_paths(&mut self, count: u32) -> Result<()> {
        if count == 0 {
            return Ok(());
        }
        let devices = self.devices.as_ref().context("devices missing")?;
        let resources = self.resources.as_ref().context("resources missing")?;
        let rects = self.pipelines.path_sprite_pipeline.view.clone();
        let renderer = &mut self.pipelines.meshes;
        let device_context = &devices.device_context;
        let viewport = viewport_size(resources);
        let msaa = renderer.msaa_view(&devices.device, &resources.path_intermediate_msaa_texture)?;
        let resolve_buffer = renderer.resolve_uniform.clone().context("mesh resolve uniform missing")?;
        // rect 不用：框逐枚取自结构化缓冲，这里只交帧的宽高
        update_buffer(device_context, &resolve_buffer, &[MeshResolveUniform { rect: [0.0; 4], viewport: [viewport[0], viewport[1], 0.0, 0.0] }])?;
        set_shaders(
            device_context,
            D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
            &renderer.path_resolve_vertex,
            &renderer.resolve_fragment,
            &renderer.resolve_blend,
        );
        bind_uniform(device_context, &renderer.resolve_uniform);
        unsafe {
            device_context.VSSetShaderResources(1, Some(slice::from_ref(&rects)));
            device_context.PSSetShaderResources(0, Some(slice::from_ref(&msaa)));
            device_context.DrawInstanced(4, count, 0, 0);
            // 解绑：下一批 Path 或网要把这张纹理当渲染目标
            device_context.PSSetShaderResources(0, Some(&[None]));
        }
        Ok(())
    }
}
