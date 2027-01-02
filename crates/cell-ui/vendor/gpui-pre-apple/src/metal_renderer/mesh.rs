//! [cell] 留在 GPU 上的三角网的 Metal 实现（scene 的 PaintMesh）。
//!
//! 缓存：按 MeshId 存一对缓冲（交错的顶点、u32 索引）。首见即上传，此后只认 id。
//! [bees] 上传把交错顶点直接写进新缓冲的 contents，不先拼临时 Vec（大网开网时的峰值少一份顶点）。
//! 条目同时持 MeshData 的 Weak。每帧开头扫一遍，强引用归零的条目连同缓冲一起落下。
//! 在途的命令缓冲保留它引用的资源，所以提前落下缓冲不影响还没画完的帧。
//!
//! [bees] 光栅化进预排图集（path_atlas.rs）：一帧的 Mesh 批与 Path 批在帧上的编码器开之前，按簇框（批内成员按框相交并成簇，见 path_atlas.rs）装进视口大小的页，
//! 每页一趟 MSAA（PATH_SAMPLE_COUNT，memoryless），逐枚 draw_indexed，平移与裁剪挪到页坐标，resolve 进页纹理。
//! 帧上，批在自己的画序处以 atlas_sprites 管线把并集从页上以预乘 over 复制回帧；帧上的编码器不为网断开。
//! 选这条路的理由：帧是单采样的 drawable，给整帧开 MSAA 要改每一条管线；而 Apple 的分块延迟渲染上，断开一次帧即整帧 store 加 load。
//! 一批里的网按 order 依次叠在页上同一块里（预乘 over 可结合）。批外没有图元插进它的 order 区间，
//! 所以复制回帧与画序一致。复制只做一次并集：同一层里的网同序且可能相交，逐枚复制会把交叠处复制两遍。
//! 每枚只交变换、透明度、裁剪与 [bees] 圆角内容遮罩（set_vertex_bytes 与 set_fragment_bytes，96 字节）。裁剪走 clip_distance，与 Path 同法，裁边同样按样本抗锯齿。
//! 着色器在 shaders.metal 末尾的同名一节，MeshVertex 与 MeshUniform 两侧逐字段同布局。

use super::*;
use gpui::{MeshData, MeshId, PaintMesh};
use std::{collections::HashMap, sync::Weak};

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 着色器布局：顶点是 packed_float2 + packed_float4，24 字节无填充；
// 参数是两个 float4 加一块 Bounds（4 个 float），48 字节；[bees] 再加 CornerMask（9 个 float）与 3 个 float 的 pad，96 字节
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

#[repr(C)]
struct MeshVertex {
    /// 网内单位
    position: [f32; 2],
    /// 预乘 RGBA
    color: [f32; 4],
}

#[repr(C)]
struct MeshUniform {
    /// 设备像素的仿射，行主序 2×2：m00 · m01 · m10 · m11
    rotation_scale: [f32; 4],
    /// 平移 x · y · 透明度 · 留空
    translation: [f32; 4],
    /// 裁剪框（设备像素）
    clip: Bounds<ScaledPixels>,
    /// [bees] 圆角内容遮罩（36 字节）；MSL 结构按 float4 补齐到 16 的倍数，pad 补同一位
    corner_mask: gpui::CornerMask<ScaledPixels>,
    _pad: [f32; 3],
}

impl MeshUniform {
    /// 裁后为空、全透明或没有三角形时不画
    fn new(mesh: &PaintMesh) -> Option<Self> {
        if mesh.mesh.is_empty() || mesh.opacity <= 0.0 || mesh.raster_bounds().is_empty() {
            return None;
        }
        let [[m00, m01], [m10, m11]] = mesh.transform.rotation_scale;
        let [tx, ty] = mesh.transform.translation;
        Some(Self {
            rotation_scale: [m00, m01, m10, m11],
            translation: [tx, ty, mesh.opacity.clamp(0.0, 1.0), 0.0],
            clip: mesh.content_mask.bounds,
            corner_mask: mesh.corner_mask,
            _pad: [0.0; 3],
        })
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 缓存与光栅化管线
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

struct CachedMesh {
    /// 主人还活着，缓冲就留着
    owner: Weak<MeshData>,
    vertices: metal::Buffer,
    indices: metal::Buffer,
    index_count: u64,
}

pub(super) struct MeshRenderer {
    /// 与 paths_rasterization 同一种 MSAA 预乘 over 管线，只换着色函数
    pipeline: metal::RenderPipelineState,
    cache: HashMap<MeshId, CachedMesh>,
}

/// [bees] 这张网这一帧画不画（裁后为空、全透明或没有三角形即不画）：预排图集按它取成员
pub(super) fn drawn(mesh: &PaintMesh) -> bool {
    MeshUniform::new(mesh).is_some()
}

impl MeshRenderer {
    pub(super) fn new(device: &metal::DeviceRef, library: &metal::LibraryRef) -> Self {
        Self {
            pipeline: build_path_rasterization_pipeline_state(
                device,
                library,
                "meshes",
                "mesh_vertex",
                "mesh_fragment",
                MTLPixelFormat::BGRA8Unorm,
                PATH_SAMPLE_COUNT,
            ),
            cache: HashMap::new(),
        }
    }

    /// 落下主人已不在的缓冲。每帧调一次：缓存不随丢弃的网无界增长
    pub(super) fn reclaim(&mut self) {
        self.cache.retain(|_, cached| cached.owner.strong_count() > 0);
    }

    /// 取这张网的缓冲；首见即上传
    fn buffers(&mut self, device: &metal::DeviceRef, unified_memory: bool, mesh: &Arc<MeshData>) -> &CachedMesh {
        self.cache
            .entry(mesh.id())
            .or_insert_with(|| upload(device, unified_memory, mesh))
    }
}

fn upload(device: &metal::DeviceRef, unified_memory: bool, mesh: &Arc<MeshData>) -> CachedMesh {
    let options = if unified_memory {
        MTLResourceOptions::StorageModeShared | MTLResourceOptions::CPUCacheModeWriteCombined
    } else {
        MTLResourceOptions::StorageModeManaged
    };
    // [bees] 交错顶点直接写进缓冲：不先拼一份 V × 24 字节的临时 Vec（草地的层上百万顶点，峰值多出几十 MB）
    let count = mesh.positions().len();
    let bytes = (count * mem::size_of::<MeshVertex>()) as u64;
    let vertices = device.new_buffer(bytes, options);
    let dst = vertices.contents() as *mut MeshVertex;
    for (i, (&position, &color)) in mesh.positions().iter().zip(mesh.colors()).enumerate() {
        // SAFETY: 缓冲按 count 个 MeshVertex 建，i < count
        unsafe { dst.add(i).write(MeshVertex { position, color }) };
    }
    if !unified_memory {
        vertices.did_modify_range(NSRange { location: 0, length: bytes });
    }
    let indices = mesh.indices();
    CachedMesh {
        owner: Arc::downgrade(mesh),
        vertices,
        indices: device.new_buffer_with_data(
            indices.as_ptr() as *const c_void,
            mem::size_of_val(indices) as u64,
            options,
        ),
        index_count: indices.len() as u64,
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// [bees] 光栅化进预排图集的一页；页、装箱与复制回帧归 path_atlas.rs
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

impl MetalRenderer {
    /// [bees] 在预排图集的一页上光栅化一批网：平移与裁剪框挪到页坐标，local 是页的渲染区。剪刀框由调用方设好
    pub(super) fn draw_meshes_on_page<'a>(
        &mut self,
        meshes: impl IntoIterator<Item = &'a PaintMesh>,
        (dx, dy): (f32, f32),
        local: Size<DevicePixels>,
        encoder: &metal::RenderCommandEncoderRef,
    ) {
        encoder.set_render_pipeline_state(&self.mesh.pipeline);
        encoder.set_vertex_bytes(2, mem::size_of_val(&local) as u64, &local as *const Size<DevicePixels> as *const c_void);
        for paint in meshes {
            let Some(mut uniform) = MeshUniform::new(paint) else { continue };
            uniform.translation[0] += dx;
            uniform.translation[1] += dy;
            uniform.clip.origin.x.0 += dx;
            uniform.clip.origin.y.0 += dy;
            uniform.corner_mask.bounds.origin.x.0 += dx;
            uniform.corner_mask.bounds.origin.y.0 += dy;
            let cached = self.mesh.buffers(&self.device, self.is_unified_memory, &paint.mesh);
            encoder.set_vertex_buffer(0, Some(&cached.vertices), 0);
            encoder.set_vertex_bytes(
                1,
                mem::size_of_val(&uniform) as u64,
                &uniform as *const MeshUniform as *const c_void,
            );
            // [bees] 片元按同一份参数取圆角内容遮罩
            encoder.set_fragment_bytes(
                1,
                mem::size_of_val(&uniform) as u64,
                &uniform as *const MeshUniform as *const c_void,
            );
            encoder.draw_indexed_primitives(
                metal::MTLPrimitiveType::Triangle,
                cached.index_count,
                metal::MTLIndexType::UInt32,
                &cached.indices,
                0,
            );
        }
    }
}
