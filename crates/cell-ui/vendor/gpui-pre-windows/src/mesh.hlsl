// [bees] 留在 GPU 上的三角网（PaintMesh）的 DirectX 11 着色器，shaders.metal 的同名一节逐式移植。
// 顶点是网内单位，按 MeshUniform 的仿射换到设备像素。颜色是预乘 RGBA，再乘透明度。
// 画在 Path 同一张 MSAA 中间纹理上（预乘 over），裁剪走 SV_ClipDistance，裁边同样按样本抗锯齿。
// 顶点来自两种缓冲：缓存的网各一块不可变缓冲（起点 0），首见的小网挤在一块流式缓冲里（起点由参数给）。
// 复制回帧不走整张 ResolveSubresource：mesh_resolve 只在一批的并集框里逐像素取 4 个样本求均值，以预乘 over 落帧。
// 上游的 Path 批次也走这条路（path_resolve_vertex 加同一个片元）：只在各条路径的整像素覆盖区里求均值，不再整窗解析。
// 结构与 directx_renderer/mesh.rs 的 MeshVertex、MeshUniform、MeshResolveUniform 逐字段同布局。
// [bees] 片元按圆角内容遮罩乘预乘色：#include shaders.hlsl 取 CornerMask 与 corner_mask_alpha（同 backdrop.hlsl 的取法）。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

#include "shaders.hlsl"

struct MeshVertex {
    float2 position; // 网内单位
    float4 color;    // 预乘 RGBA
};

cbuffer MeshUniform: register(b2) {
    float4 mesh_rotation_scale; // 行主序 2×2：m00 · m01 · m10 · m11
    float4 mesh_translation;    // 平移 x · y · 透明度 · 顶点起点（流式缓冲里这张网的第一个顶点；缓存的网为 0）
    float4 mesh_clip;           // 裁剪框（设备像素）x · y · 宽 · 高
    float4 mesh_viewport;       // 帧宽 · 帧高 · [bees] 圆角内容遮罩的 K · 留空
    float4 mesh_mask_bounds;    // [bees] 圆角内容遮罩的框 x · y · 宽 · 高
    float4 mesh_mask_radii;     // [bees] 圆角内容遮罩的四角（与 Corners 同序），全 0 即没有遮罩
};

StructuredBuffer<MeshVertex> mesh_vertices: register(t1);

struct MeshVertexOutput {
    float4 position: SV_Position;
    float4 color: COLOR;
    float4 clip_distance: SV_ClipDistance;
};

struct MeshFragmentInput {
    float4 position: SV_Position;
    float4 color: COLOR;
};

// 索引绘制里 SV_VertexID 即索引缓冲取出的值（BaseVertexLocation 恒 0）。索引相对这张网，起点由 mesh_translation.w 加上
MeshVertexOutput mesh_vertex(uint vertex_id: SV_VertexID) {
    MeshVertex v = mesh_vertices[vertex_id + (uint)mesh_translation.w];
    float2 xy = float2(dot(mesh_rotation_scale.xy, v.position), dot(mesh_rotation_scale.zw, v.position)) + mesh_translation.xy;
    MeshVertexOutput output;
    output.position = float4(xy / mesh_viewport.xy * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    output.color = v.color * mesh_translation.z;
    output.clip_distance = float4(
        xy.x - mesh_clip.x,
        mesh_clip.x + mesh_clip.z - xy.x,
        xy.y - mesh_clip.y,
        mesh_clip.y + mesh_clip.w - xy.y);
    return output;
}

float4 mesh_fragment(MeshFragmentInput input): SV_Target {
    // [bees] 圆角内容遮罩（中间纹理与帧同坐标）
    CornerMask mask;
    mask.bounds.origin = mesh_mask_bounds.xy;
    mask.bounds.size = mesh_mask_bounds.zw;
    mask.corner_radii.top_left = mesh_mask_radii.x;
    mask.corner_radii.top_right = mesh_mask_radii.y;
    mask.corner_radii.bottom_right = mesh_mask_radii.z;
    mask.corner_radii.bottom_left = mesh_mask_radii.w;
    mask.corner_shape = mesh_viewport.z;
    return input.color * corner_mask_alpha(input.position.xy, mask);
}

// ━━ 复制回帧：并集框里逐像素求 MSAA 样本的均值（与 ResolveSubresource 的盒式滤波同值）━━━━━━━━━━━━━━

cbuffer MeshResolveUniform: register(b2) {
    float4 resolve_rect;     // 并集框（设备像素）x · y · 宽 · 高
    float4 resolve_viewport; // 帧宽 · 帧高 · 留空 · 留空
};

Texture2DMS<float4, 4> mesh_msaa: register(t0);

float4 mesh_resolve_vertex(uint vertex_id: SV_VertexID): SV_Position {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    float2 xy = resolve_rect.xy + unit_vertex * resolve_rect.zw;
    return float4(xy / resolve_viewport.xy * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}

float4 mesh_resolve_fragment(float4 position: SV_Position): SV_Target {
    int2 pixel = int2(position.xy);
    float4 sum = mesh_msaa.Load(pixel, 0) + mesh_msaa.Load(pixel, 1) + mesh_msaa.Load(pixel, 2) + mesh_msaa.Load(pixel, 3);
    return sum * 0.25;
}

// ━━ 路径批次复制回帧：同一个求均值的片元，框逐枚取自结构化缓冲（实例化，一批一次绘制）━━━━━━━━━━━━━━
// 框是上游 PathSprite 的 Bounds（x · y · 宽 · 高，16 字节），由 directx_renderer.rs 写进 path sprite 的缓冲；只用 resolve_viewport

struct ResolveRect {
    float4 rect; // 设备像素 x · y · 宽 · 高
};

StructuredBuffer<ResolveRect> resolve_rects: register(t1);

float4 path_resolve_vertex(uint vertex_id: SV_VertexID, uint rect_id: SV_InstanceID): SV_Position {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    float4 rect = resolve_rects[rect_id].rect;
    float2 xy = rect.xy + unit_vertex * rect.zw;
    return float4(xy / resolve_viewport.xy * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}
