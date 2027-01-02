// [bees] 像素化图片（PaintPixelImage）的 DirectX 11 着色器，shaders.metal 的同名一节逐式移植。
// 图集里的一张图按仿射画进局部矩形。格钉在图的纹素空间里（格宽由 CPU 的 pixel_cell_texels 求好），卡平移、旋转、翻面时像素随卡刚性地走。
// 片元把纹素坐标吸到所在格的格心（末格被图边截短，同 scene.rs 的 pixel_cell_span），在格心 ± 格宽 / 4 取四个线性样本求均值（格宽为 0 是平滑档：直取一个线性样本），
// 可转灰度、可按色阶量化，再乘局部圆角的覆盖率、透明度与圆角内容遮罩。局部圆角的 SDF 按它在屏幕上的梯度换成设备像素再抗锯齿。
// 输出与 polychrome_sprite_fragment 同义（直通色，alpha 乘覆盖率），管线取同一组混合因子。
// #include shaders.hlsl 取 t_sprite（t0）、s_sprite（s0）、corner_exponent 与 shaped_corner_sdf（同 mesh.hlsl 的取法）。
// 结构与 directx_renderer/pixel_image.rs 的 PixelImageUniform 逐字段同布局。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

#include "shaders.hlsl"

cbuffer PixelImageUniform: register(b2) {
    float4 pixel_rect;           // 局部矩形 x · y · 宽 · 高（局部单位）
    float4 pixel_rotation_scale; // 行主序 m00 · m01 · m10 · m11
    float4 pixel_translation;    // 平移 x · y（设备像素）· 帧宽 · 帧高
    float4 pixel_tile;           // 图在图集里的块 x · y · 宽 · 高（纹素）
    float4 pixel_atlas;          // 图集宽 · 高 · 格宽 · 格高（纹素）
    float4 pixel_style;          // 色阶 · 角半径（局部单位）· 角形 K · 透明度
    float4 pixel_clip;           // 裁剪框 x0 · y0 · x1 · y1（设备像素）
    float4 pixel_mask_bounds;    // 圆角内容遮罩的框 x · y · 宽 · 高
    float4 pixel_mask_radii;     // 左上 · 右上 · 右下 · 左下
    float4 pixel_mask_style;     // 遮罩 K · 灰度 · 留空 · 留空
};

struct PixelImageVertexOutput {
    float4 position: SV_Position;
    float2 local: TEXCOORD0; // 局部单位
    float2 texel: TEXCOORD1; // 图内纹素坐标（0..图的宽高，不含图集原点）
};

PixelImageVertexOutput pixel_image_vertex(uint vertex_id: SV_VertexID) {
    // 三角带：0 (0,0) · 1 (1,0) · 2 (0,1) · 3 (1,1)
    float2 unit_vertex = float2(float(vertex_id & 1u), float((vertex_id >> 1) & 1u));
    float2 local = pixel_rect.xy + unit_vertex * pixel_rect.zw;
    float2 device = float2(pixel_rotation_scale.x * local.x + pixel_rotation_scale.y * local.y,
                           pixel_rotation_scale.z * local.x + pixel_rotation_scale.w * local.y) +
                    pixel_translation.xy;
    PixelImageVertexOutput output;
    output.position = float4(device / pixel_translation.zw * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    output.local = local;
    output.texel = unit_vertex * pixel_tile.zw;
    return output;
}

// 圆角内容遮罩，与 corner_mask_alpha 逐式相同，只是参数从 float4 读
float pixel_image_mask_alpha(float2 p) {
    float4 r = pixel_mask_radii;
    if (all(r <= float4(0.0, 0.0, 0.0, 0.0))) {
        return 1.0;
    }
    float2 half_size = pixel_mask_bounds.zw * 0.5;
    float2 center_to_point = p - (pixel_mask_bounds.xy + half_size);
    float radius = center_to_point.x < 0.0 ? (center_to_point.y < 0.0 ? r.x : r.w)
                                            : (center_to_point.y < 0.0 ? r.y : r.z);
    float2 corner_center_to_point = abs(center_to_point) - half_size + radius;
    return saturate(0.5 - shaped_corner_sdf(corner_center_to_point, radius, corner_exponent(pixel_mask_style.x)));
}

float4 pixel_image_tap(float2 texel) {
    return t_sprite.SampleLevel(s_sprite, tile_uv(pixel_tile.xy + texel, pixel_tile.xy, pixel_tile.xy + pixel_tile.zw, pixel_atlas.xy), 0.0);
}

float4 pixel_image_fragment(PixelImageVertexOutput input): SV_Target {
    // 局部圆角的 SDF 与它在屏幕上的梯度：导数先于任何丢弃求
    float2 half_size = pixel_rect.zw * 0.5;
    float2 center_to_point = input.local - (pixel_rect.xy + half_size);
    float radius = pixel_style.y;
    float sdf = shaped_corner_sdf(abs(center_to_point) - half_size + radius, radius, corner_exponent(pixel_style.z));
    float gradient = max(length(float2(ddx(sdf), ddy(sdf))), 1e-4);
    float coverage = saturate(0.5 - sdf / gradient);

    float2 p = input.position.xy;
    if (p.x < pixel_clip.x || p.y < pixel_clip.y || p.x >= pixel_clip.z || p.y >= pixel_clip.w || coverage <= 0.0) {
        discard;
    }

    // 吸到格心：格从图的左上角起算，末格被图边截短
    float2 extent = pixel_tile.zw;
    float2 cell = max(pixel_atlas.zw, float2(1.0, 1.0));
    float2 t = clamp(input.texel, float2(0.0, 0.0), max(extent - 1e-3, float2(0.0, 0.0)));
    float2 low = floor(t / cell) * cell;
    float2 high = min(low + cell, extent);
    float2 center = (low + high) * 0.5;
    float2 quarter = (high - low) * 0.25;
    float4 color;
    if (pixel_atlas.z <= 0.0) {
        // 平滑档：不吸格，按纹素坐标直取一个线性样本
        color = pixel_image_tap(input.texel);
    } else {
        color = pixel_image_tap(center + float2(-quarter.x, -quarter.y));
        color += pixel_image_tap(center + float2(quarter.x, -quarter.y));
        color += pixel_image_tap(center + float2(-quarter.x, quarter.y));
        color += pixel_image_tap(center + float2(quarter.x, quarter.y));
        color *= 0.25;
    }

    if (pixel_mask_style.y > 0.5) {
        float gray = dot(color.rgb, float3(0.2126, 0.7152, 0.0722));
        color.rgb = float3(gray, gray, gray);
    }
    float levels = pixel_style.x;
    if (levels > 0.0) {
        color.rgb = floor(color.rgb * levels + 0.5) / levels;
    }
    color.a *= pixel_style.w * coverage * pixel_image_mask_alpha(p);
    return color;
}
