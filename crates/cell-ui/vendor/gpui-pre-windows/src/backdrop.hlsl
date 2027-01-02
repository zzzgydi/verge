// [INPUT]: 依赖 shaders.hlsl 的 GlobalParams（视口）、Bounds 与 Corners、quad_sdf、shaped_quad_sdf、quad_sdf_impl、pick_corner_radius、gaussian 与 to_device_position
// [OUTPUT]: 提供 [bees] backdrop 模糊的三趟离屏（backdrop_downsample、backdrop_gaussian）与合成（backdrop_composite），磨砂玻璃高光（glass_light）；各入口成对 _vertex / _fragment
// [POS]: gpui-pre-windows 的 DirectX 11 材质着色器，逐式移植 gpui-pre-apple/src/shaders.metal 的 backdrop 一节与玻璃高光一节。
//        directx_renderer/backdrop.rs 是唯一调用方，三个 cbuffer 与它的 BackdropPass、BackdropComposite、GlassLightUniform 逐字段同布局（全是 float4，不受 cbuffer 的 16 字节打包影响）。
//        合成走预乘 over，高光走 one / one 加法；取样一律 SampleLevel，循环里不用梯度。
//        [bees] 合成与高光按圆角内容遮罩乘覆盖率：cbuffer 末尾两个 float4（框、四角），K 占原留空位；corner_mask_from 拼回 CornerMask。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

#include "shaders.hlsl"

static const float M_SQRT2_F = 1.41421356f;

// 离屏几趟与合成的源纹理（帧的拷贝或 scratch），夹边线性取样器
Texture2D<float4> t_backdrop: register(t0);
SamplerState s_backdrop: register(s1);

// ---- 离屏三趟：降采样（帧拷贝 → A）、横向高斯（A → B）、纵向高斯（B → A）-------------

cbuffer BackdropPass: register(b2) {
    float2 pass_src_origin; // 源上有效区左上（源纹理像素）
    float2 pass_src_size;   // 源纹理尺寸（归一化取样用）
    float2 pass_step;       // 降采样：一个目标像素在源上的跨度 (d, d)；高斯：方向 (1,0) / (0,1)
    float2 pass_limit;      // 源上有效区右下（绝对像素），取样夹在 [src_origin, limit] 内
    float pass_sigma;       // 高斯 σ（本趟纹理的像素）
    float pass_taps;        // 降采样每轴的双线性取样数（d / 2，d = 1 时为 1）
    float2 pass_pad;
};

struct BackdropPassOutput {
    float4 position: SV_Position;
};

// 铺满渲染区的一条三角带
BackdropPassOutput backdrop_pass_vertex(uint vertex_id) {
    float2 u = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    BackdropPassOutput output;
    output.position = float4(u.x * 2. - 1., 1. - u.y * 2., 0., 1.);
    return output;
}

BackdropPassOutput backdrop_downsample_vertex(uint vertex_id: SV_VertexID) {
    return backdrop_pass_vertex(vertex_id);
}

BackdropPassOutput backdrop_gaussian_vertex(uint vertex_id: SV_VertexID) {
    return backdrop_pass_vertex(vertex_id);
}

float2 backdrop_clamp(float2 p) {
    return clamp(p, pass_src_origin + 0.5, pass_limit - 0.5);
}

float4 backdrop_downsample_fragment(BackdropPassOutput input): SV_Target {
    // 目标像素 (i, j) 覆盖源上 [origin + (i, j)·d, origin + (i+1, j+1)·d)
    float2 base = pass_src_origin + floor(input.position.xy) * pass_step;
    int n = int(pass_taps);
    if (n <= 1 && pass_step.x <= 1.) {
        return t_backdrop.SampleLevel(s_backdrop, backdrop_clamp(base + 0.5) / pass_src_size, 0);
    }
    // 每个双线性取样落在两像素的交界，恰好平均 2×2；n×n 个取样铺满 d×d 块
    float4 sum = float4(0., 0., 0., 0.);
    [loop]
    for (int y = 0; y < n; y++) {
        [loop]
        for (int x = 0; x < n; x++) {
            float2 p = base + float2(2 * x + 1, 2 * y + 1);
            sum += t_backdrop.SampleLevel(s_backdrop, backdrop_clamp(p) / pass_src_size, 0);
        }
    }
    return sum / float(n * n);
}

float4 backdrop_gaussian_fragment(BackdropPassOutput input): SV_Target {
    float2 center = input.position.xy;
    int radius = min(int(ceil(pass_sigma * 3.)), 32);
    float4 sum = float4(0., 0., 0., 0.);
    float total = 0.;
    [loop]
    for (int i = -radius; i <= radius; i++) {
        float w = gaussian(float(i), pass_sigma);
        float2 p = backdrop_clamp(center + pass_step * float(i));
        sum += t_backdrop.SampleLevel(s_backdrop, p / pass_src_size, 0) * w;
        total += w;
    }
    return sum / total;
}

// ---- Figma 平滑角的精确 SDF（shaders.metal 同名一节的逐式移植）----------------------
// 改写自 gpui-ce 的 corner_smoothing.rs 精确档（Apache-2.0）；角的构造源自 figma-squircle（MIT，Copyright (c) 2021 Tien Pham）。

struct SmoothCorner {
    float r;
    float p;
    float a;
    float b;
    float c;
    float d;
    float sweep;
};

SmoothCorner smooth_corner(float radius, float smoothing, float budget) {
    float s = saturate(smoothing);
    float r = clamp(radius, 0., budget);
    float sweep = 0.5 * M_PI_F * (1. - s);
    float beta = 0.25 * M_PI_F * s;
    float arc = sin(0.5 * sweep) * M_SQRT2_F * r;
    float join = tan(0.5 * beta) * r;
    float c = join * cos(beta);
    float d = join * sin(beta);
    float p = (1. + s) * r;
    float b = (p - arc - c - d) / 3.;
    float a = 2. * b;
    if (p > budget) {
        float room = budget - d - arc - c;
        b = min(b, room - room / 6.);
        a = room - b;
        p = budget;
    }
    SmoothCorner k;
    k.r = r;
    k.p = p;
    k.a = a;
    k.b = b;
    k.c = c;
    k.d = d;
    k.sweep = sweep;
    return k;
}

float2 smooth_cubic(SmoothCorner k, float t) {
    float x1 = 3. * k.a;
    float x2 = 3. * (k.b - k.a);
    float x3 = k.a - 2. * k.b + k.c;
    return float2(t * (x1 + t * (x2 + t * x3)), k.d * t * t * t);
}

float2 smooth_cubic_tangent(SmoothCorner k, float t) {
    float x1 = 3. * k.a;
    float x2 = 3. * (k.b - k.a);
    float x3 = k.a - 2. * k.b + k.c;
    return float2(x1 + 2. * x2 * t + 3. * x3 * t * t, 3. * k.d * t * t);
}

float2 smooth_cubic_curvature(SmoothCorner k, float t) {
    float x2 = 3. * (k.b - k.a);
    float x3 = k.a - 2. * k.b + k.c;
    return float2(2. * x2 + 6. * x3 * t, 6. * k.d * t);
}

// 一角的有符号距离：corner_to_point 以角点为原点、面内两轴皆负；外正内负
float smooth_corner_sdf(float2 corner_to_point, SmoothCorner k) {
    if (k.r <= 1e-4) {
        return max(corner_to_point.x, corner_to_point.y);
    }
    // 沿对角线对折到横边一侧（y ≥ x），最近点必在同侧
    float2 q = corner_to_point.x > corner_to_point.y ? corner_to_point.yx : corner_to_point;
    if (q.x + k.p <= 0.) {
        return max(q.x, q.y);
    }
    float2 h = float2(k.p + q.x, -q.y);

    // 圆弧：圆心 (p - r, r)，自爬升段终点起正向扫 sweep
    float2 center = float2(k.p - k.r, k.r);
    float2 start = (float2(k.a + k.b + k.c, k.d) - center) / k.r;
    float2 to_point = h - center;
    float to_length = length(to_point);
    float2 direction = to_length > 1e-5 ? to_point / to_length : start;
    float angle = clamp(atan2(start.x * direction.y - start.y * direction.x, dot(start, direction)), 0., k.sweep);
    float2 normal = float2(cos(angle) * start.x - sin(angle) * start.y,
                           sin(angle) * start.x + cos(angle) * start.y);
    float2 arc_delta = h - (center + k.r * normal);
    float arc_distance = dot(arc_delta, normal) >= 0. ? length(arc_delta) : -length(arc_delta);
    if (k.d <= 1e-5) {
        return arc_distance;
    }

    // 爬升段：两个初值取近者，四步牛顿，再与两端比
    float2 chord = smooth_cubic(k, 1.);
    float y_seed = h.y > 0. ? pow(saturate(h.y / k.d), 1. / 3.) : 0.;
    float chord_seed = saturate(dot(h, chord) / max(dot(chord, chord), 1e-6));
    float2 chord_gap = smooth_cubic(k, chord_seed) - h;
    float2 y_gap = smooth_cubic(k, y_seed) - h;
    float t = dot(chord_gap, chord_gap) < dot(y_gap, y_gap) ? chord_seed : y_seed;
    [unroll]
    for (int i = 0; i < 4; i++) {
        float2 delta = smooth_cubic(k, t) - h;
        float2 tangent = smooth_cubic_tangent(k, t);
        float denominator = dot(tangent, tangent) + dot(delta, smooth_cubic_curvature(k, t));
        if (abs(denominator) > 1e-6) {
            t = saturate(t - dot(delta, tangent) / denominator);
        }
    }
    float2 closest = smooth_cubic(k, t);
    float closest_distance = length(h - closest);
    if (length(h) < closest_distance) {
        t = 0.;
        closest = float2(0., 0.);
        closest_distance = length(h);
    }
    if (length(h - chord) < closest_distance) {
        t = 1.;
        closest = chord;
        closest_distance = length(h - chord);
    }
    float2 tangent = smooth_cubic_tangent(k, t);
    float2 outward = float2(tangent.y, -tangent.x);
    float cubic_distance = dot(h - closest, outward) >= 0. ? closest_distance : -closest_distance;
    return abs(cubic_distance) <= abs(arc_distance) ? cubic_distance : arc_distance;
}

// 平滑角矩形的有符号距离：按象限取角，预算是短边一半
float smooth_quad_sdf(float2 pt, Bounds bounds, Corners corner_radii, float smoothing) {
    float2 half_size = bounds.size / 2.;
    float2 center = bounds.origin + half_size;
    float2 center_to_point = pt - center;
    float radius = pick_corner_radius(center_to_point, corner_radii);
    SmoothCorner k = smooth_corner(radius, smoothing, min(half_size.x, half_size.y));
    return smooth_corner_sdf(abs(center_to_point) - half_size, k);
}

Bounds bounds_from(float4 v) {
    Bounds b;
    b.origin = v.xy;
    b.size = v.zw;
    return b;
}

// [bees] cbuffer 里全是 float4：圆角内容遮罩拆成框、四角与一个 K，这里拼回 shaders.hlsl 的 CornerMask
CornerMask corner_mask_from(float4 b, float4 r, float shape) {
    CornerMask mask;
    mask.bounds = bounds_from(b);
    mask.corner_radii.top_left = r.x;
    mask.corner_radii.top_right = r.y;
    mask.corner_radii.bottom_right = r.z;
    mask.corner_radii.bottom_left = r.w;
    mask.corner_shape = shape;
    return mask;
}

// ---- 合成：按角形 SDF × 竖向淡出 × 元素透明度把糊开的 A 预乘盖回帧上 -------------------

cbuffer BackdropComposite: register(b2) {
    float4 comp_bounds;       // 模糊区 x · y · w · h
    float4 comp_clip;         // 模糊区 ∩ 裁剪：顶点只铺这块
    float4 comp_corner_radii; // 左上 · 右上 · 右下 · 左下（与 Corners 同序）
    float4 comp_region;       // 降采样区在帧上的左上 xy · 1 / (d × 模糊纹理尺寸) zw
    float4 comp_fade;         // fade_from · fade_to · 元素透明度 · Figma corner smoothing
    float4 comp_shape;        // 饱和度 · CSS corner-shape 的 K · [bees] 圆角内容遮罩的 K · 留空
    float4 comp_mask_bounds;  // [bees] 圆角内容遮罩的框 x · y · w · h
    float4 comp_mask_radii;   // [bees] 圆角内容遮罩的四角（与 Corners 同序），全 0 即没有遮罩
    float4 comp_uv_clamp;     // [cell] 有效模糊区 UV 夹界 (u_min, v_min, u_max, v_max)
    float4 comp_glass_optics; // [cell] enabled · bend · bevel · angle
    float4 comp_glass_light;  // [cell] spot_x · spot_y · light_pos · hairline
    float4 comp_glass_high;   // [cell] --glass-high (sRGB RGBA)
    float4 comp_glass_tint;   // [cell] --glass-tint (sRGB RGBA)
    float4 comp_glass_edge;   // [cell] --glass-edge (sRGB RGBA)
    float4 comp_glass_ray;    // [cell] --glass-ray (sRGB RGBA)
    float4 comp_glass_refl;   // [cell] --glass-reflection (--azure)
    float4 comp_glass_extra;  // [cell] scale_factor · 0 · 0 · 0
};

struct BackdropCompositeOutput {
    float4 position: SV_Position;
};

BackdropCompositeOutput backdrop_composite_vertex(uint vertex_id: SV_VertexID) {
    float2 u = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    BackdropCompositeOutput output;
    output.position = to_device_position(u, bounds_from(comp_clip));
    return output;
}

// [cell] Web 液态玻璃辅助函数（与 Metal shaders.metal 与 Web glass-optics.ts + glass.css 逐公式同构）
float4 liquid_premul(float4 c) {
    return float4(c.rgb * c.a, c.a);
}

float4 liquid_over_premul(float4 dst, float4 src_premul) {
    return src_premul + dst * (1.0 - src_premul.a);
}

float4 liquid_mix_stop(float4 c0, float4 c1, float t) {
    return lerp(liquid_premul(c0), liquid_premul(c1), saturate(t));
}

float liquid_radial_weight(float2 local, float2 size, float2 center_norm, float stop) {
    float2 c = center_norm * size;
    float dx_far = max(abs(c.x), abs(size.x - c.x));
    float dy_far = max(abs(c.y), abs(size.y - c.y));
    float rx = max(dx_far * M_SQRT2_F, 1e-4);
    float ry = max(dy_far * M_SQRT2_F, 1e-4);
    float u = length(float2((local.x - c.x) / rx, (local.y - c.y) / ry));
    return 1.0 - saturate(u / max(stop, 1e-4));
}

float liquid_linear_t(float2 local, float2 size, float2 dir) {
    float L = abs(size.x * dir.x) + abs(size.y * dir.y);
    return 0.5 + dot(local - 0.5 * size, dir) / max(L, 1e-4);
}

float4 liquid_before_conic(float a, float4 ray, float4 edge) {
    float4 clear = float4(0., 0., 0., 0.);
    if (a < 0.12) return liquid_mix_stop(ray, edge, a / 0.12);
    if (a < 0.21) return liquid_mix_stop(edge, clear, (a - 0.12) / 0.09);
    if (a < 0.32) return liquid_mix_stop(clear, ray, (a - 0.21) / 0.11);
    if (a < 0.52) return liquid_mix_stop(ray, edge, (a - 0.32) / 0.20);
    if (a < 0.63) return liquid_mix_stop(edge, ray, (a - 0.52) / 0.11);
    if (a < 0.78) return liquid_mix_stop(ray, clear, (a - 0.63) / 0.15);
    return liquid_mix_stop(clear, ray, (a - 0.78) / 0.22);
}

float4 liquid_after_conic(float a, float4 ray, float4 edge, float4 refl18) {
    float4 clear = float4(0., 0., 0., 0.);
    if (a < 0.11) return liquid_mix_stop(clear, edge, a / 0.11);
    if (a < 0.22) return liquid_mix_stop(edge, ray, (a - 0.11) / 0.11);
    if (a < 0.39) return liquid_mix_stop(ray, clear, (a - 0.22) / 0.17);
    if (a < 0.51) return liquid_mix_stop(clear, refl18, (a - 0.39) / 0.12);
    if (a < 0.61) return liquid_mix_stop(refl18, clear, (a - 0.51) / 0.10);
    if (a < 0.71) return liquid_mix_stop(clear, ray, (a - 0.61) / 0.10);
    if (a < 0.91) return liquid_mix_stop(ray, clear, (a - 0.71) / 0.20);
    return clear;
}

float4 backdrop_composite_fragment(BackdropCompositeOutput input): SV_Target {
    float2 p = input.position.xy;
    Bounds bounds = bounds_from(comp_bounds);
    Corners radii;
    radii.top_left = comp_corner_radii.x;
    radii.top_right = comp_corner_radii.y;
    radii.bottom_right = comp_corner_radii.z;
    radii.bottom_left = comp_corner_radii.w;
    float corner_shape = comp_shape.y;
    float smoothing = comp_fade.w;
    // K > 1：与 quad_fragment 的 outer_sdf 同一个距离，模糊与 squircle 面逐像素同覆盖率
    float sdf = corner_shape > 1.
        ? shaped_quad_sdf(p, bounds, radii, corner_shape)
        : smoothing > 0.
        ? smooth_quad_sdf(p, bounds, radii, smoothing)
        : quad_sdf(p, bounds, radii);
    float alpha = saturate(0.5 - sdf) * comp_fade.z;
    if (comp_fade.x != comp_fade.y) {
        bool horiz = comp_fade.x >= 1.5 || comp_fade.y >= 1.5;
        float ff = horiz ? comp_fade.x - 2.0 : comp_fade.x;
        float ft = horiz ? comp_fade.y - 2.0 : comp_fade.y;
        float t = horiz
            ? (p.x - bounds.origin.x) / bounds.size.x
            : (p.y - bounds.origin.y) / bounds.size.y;
        float k = saturate((t - ff) / (ft - ff));
        alpha *= 1. - k * k * (3. - 2. * k);
    }
    // 糊开的是预乘值，整份乘覆盖率输出（管线 One / OneMinusSourceAlpha）：透明处 (0,0,0,0) 原样留空
    // [bees] 圆角内容遮罩
    alpha *= corner_mask_alpha(p, corner_mask_from(comp_mask_bounds, comp_mask_radii, comp_shape.z));

    bool liquid = comp_glass_optics.x > 0.5;
    float2 sample_uv = (p - comp_region.xy) * comp_region.zw;
    float rim_mask = 0.0;
    float2 size_l = float2(1.0, 1.0);
    float2 local_l = float2(0.0, 0.0);
    float sf = max(comp_glass_extra.x, 1.0);

    if (liquid) {
        size_l = bounds.size / sf;
        local_l = (p - bounds.origin) / sf;
        float min_dim = min(size_l.x, size_l.y);
        float r_raw = max(max(radii.top_left, radii.top_right),
                          max(radii.bottom_left, radii.bottom_right)) / sf;
        float r = min(r_raw, min_dim * 0.5);
        bool smooth_c = corner_shape > 1.0 || smoothing > 0.0;
        float eff_bevel = max(4.0, min(comp_glass_optics.z, min_dim * 0.36));

        float dx = clamp(local_l.x, r, size_l.x - r) - local_l.x;
        float dy = clamp(local_l.y, r, size_l.y - r) - local_l.y;
        float dist_o = smooth_c ? sqrt(length(float2(dx * dx, dy * dy))) : length(float2(dx, dy));
        float nx = smooth_c ? (dx * dx * dx) : dx;
        float ny = smooth_c ? (dy * dy * dy) : dy;
        float mag = length(float2(nx, ny));
        if (mag < 1e-6) {
            mag = 1.0;
        }
        float unit = (smooth_c && dist_o > 1e-6) ? ((dist_o * dist_o * dist_o) / mag) : 1.0;
        float depth = saturate(((r - dist_o) * unit) / eff_bevel);
        float cosine = sqrt(max(depth * (2.0 - depth), 0.0));
        float one_minus_cos = 1.0 - cosine;

        float2 disp_dev = (float2(nx, ny) / mag) * (one_minus_cos * comp_glass_optics.y * sf);
        sample_uv = clamp((p + disp_dev - comp_region.xy) * comp_region.zw,
                          comp_uv_clamp.xy, comp_uv_clamp.zw);

        float g_term = (depth - 0.28) / 0.17;
        rim_mask = saturate(one_minus_cos * one_minus_cos + 0.54 * exp(-(g_term * g_term)));
    }

    float4 color = t_backdrop.SampleLevel(s_backdrop, sample_uv, 0);
    // 提饱和：亮度保持的线性矩阵（Rec.709 权重），与高斯可交换；夹回 [0, a] 保持合法预乘
    float saturation = comp_shape.x;
    if (saturation != 1.) {
        float luma = dot(color.rgb, GRAYSCALE_FACTORS);
        color.rgb = clamp(lerp(float3(luma, luma, luma), color.rgb, saturation), 0., color.a);
    }

    if (liquid) {
        float4 high = comp_glass_high;
        float4 tint = comp_glass_tint;
        float4 edge = comp_glass_edge;
        float4 ray = comp_glass_ray;
        float4 refl = comp_glass_refl;

        // 2. 三层体色（glass.css:18-21）
        float t_body = liquid_linear_t(local_l, size_l, float2(0.58778525, 0.80901699));
        color = liquid_over_premul(color, liquid_mix_stop(high, tint, t_body));

        float w_edge = liquid_radial_weight(local_l, size_l, float2(0.50, 1.18), 0.56);
        color = liquid_over_premul(color, liquid_premul(float4(edge.rgb, edge.a * w_edge)));

        float w_refl = liquid_radial_weight(local_l, size_l, float2(0.76, -0.20), 0.54);
        color = liquid_over_premul(color, liquid_premul(float4(refl.rgb, 0.14 * w_refl)));

        // 3. ::before 倒角斜面高光 + 指针追光 + 115deg 扫光带
        float2 rel = local_l - 0.5 * size_l;
        float theta = length(rel) > 1e-6 ? atan2(rel.x, -rel.y) : 0.0;
        float angle = comp_glass_optics.w;
        float a_before = frac((theta - angle) / (2.0 * M_PI_F));
        float4 before_col = liquid_before_conic(a_before, ray, edge);

        float w_spot = liquid_radial_weight(local_l, size_l, comp_glass_light.xy, 0.64);
        before_col = liquid_over_premul(before_col, liquid_premul(float4(ray.rgb, ray.a * w_spot)));

        float t_sheen = liquid_linear_t(local_l, size_l, float2(0.90630779, 0.42261826));
        float sheen_w = 1.0 - saturate(abs(t_sheen - comp_glass_light.z) / 0.22);
        before_col = liquid_over_premul(before_col, liquid_premul(float4(ray.rgb, ray.a * sheen_w)));

        color = liquid_over_premul(color, before_col * rim_mask);

        // 4. ::after 1px 玻璃切面环绕反光边
        float hairline_dev = max(comp_glass_light.w * sf, 1.0);
        float ring = 1.0 - saturate(0.5 - (sdf + hairline_dev));
        if (ring > 0.0) {
            float a_after = frac((theta - (angle + 0.31415927)) / (2.0 * M_PI_F));
            float4 refl18 = float4(refl.rgb, 0.18);
            float4 after_col = liquid_after_conic(a_after, ray, edge, refl18);
            color = liquid_over_premul(color, after_col * ring);
        }
    }

    return color * alpha;
}

// ---- 磨砂玻璃高光（PaintGlassLight，ccLinearGlassLight 的移植）-----------------------
// 输出预乘白（rgb = a），管线 one / one 加法（Plus Lighter），只加光、不压暗。全部长度是设备像素。

cbuffer GlassLightUniform: register(b2) {
    float4 glass_bounds; // 形的框 x · y · w · h
    float4 glass_clip;   // 框 ∩ 裁剪：顶点只铺这块
    float4 glass_bevel;  // 倒角带宽 · 最大倾角 · 求法线的圆角倍数 · 圆角
    float4 glass_light;  // 光源 x · y · 高 · corner smoothing
    float4 glass_shade;  // 镜面峰值 · 衰减指数 · 背光亮边比 · 发丝浓度
    float4 glass_touch;  // 光斑中心 x · y · 半径 · 强度
    float4 glass_extra;  // 整面加亮 · 发丝宽 · 元素透明度 · [bees] 圆角内容遮罩的 K
    float4 glass_mask_bounds; // [bees] 圆角内容遮罩的框 x · y · w · h
    float4 glass_mask_radii;  // [bees] 圆角内容遮罩的四角（与 Corners 同序），全 0 即没有遮罩
};

struct GlassLightOutput {
    float4 position: SV_Position;
};

// 同形 SDF 的外向单位梯度：角区沿圆心放射，直边区取近的那条边的法向
float2 glass_round_rect_gradient(float2 p, float2 b, float r) {
    float2 s = float2(p.x < 0. ? -1. : 1., p.y < 0. ? -1. : 1.);
    float2 q = abs(p) - b + r;
    float2 g = (q.x > 0. && q.y > 0.) ? normalize(q) : (q.x > q.y ? float2(1., 0.) : float2(0., 1.));
    return g * s;
}

float glass_falloff(float x, float e) {
    return x > 0. ? pow(x, e) : 0.;
}

GlassLightOutput glass_light_vertex(uint vertex_id: SV_VertexID) {
    float2 u = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    GlassLightOutput output;
    output.position = to_device_position(u, bounds_from(glass_clip));
    return output;
}

float4 glass_light_fragment(GlassLightOutput input): SV_Target {
    float2 position = input.position.xy;
    Bounds bounds = bounds_from(glass_bounds);
    float2 half_size = bounds.size * 0.5;
    float2 center = bounds.origin + half_size;
    float2 p = position - center;
    float short_half = min(half_size.x, half_size.y);
    float r = clamp(glass_bevel.w, 0., short_half);
    float smoothing = glass_light.w;

    // 形：覆盖率与到轮廓的距离同出一个 SDF
    float sdf;
    if (smoothing > 0.) {
        Corners radii;
        radii.top_left = r;
        radii.top_right = r;
        radii.bottom_right = r;
        radii.bottom_left = r;
        sdf = smooth_quad_sdf(position, bounds, radii, smoothing);
    } else {
        sdf = quad_sdf_impl(abs(p) - half_size + r, r);
    }
    // [bees] 圆角内容遮罩
    float coverage = saturate(0.5 - sdf) * corner_mask_alpha(position, corner_mask_from(glass_mask_bounds, glass_mask_radii, glass_extra.w));
    if (coverage <= 0.) {
        return float4(0., 0., 0., 0.);
    }
    float d = max(-sdf, 0.);

    // 倒角：轮廓处 t = 1、带内沿 t = 0；圆弧剖面 1 − √(1 − t²)
    float tilt = clamp(glass_bevel.y, 0., 0.95);
    float t = glass_bevel.x > 0. ? saturate(1. - d / glass_bevel.x) : 0.;
    float k = tilt * (1. - sqrt(1. - t * t));
    float2 g = glass_round_rect_gradient(p, half_size, clamp(r * glass_bevel.z, 0., short_half));
    float3 n = float3(g * k, sqrt(1. - k * k));

    // 点光源：只算比平面多出的那份；迎光一侧取法线本身，背光一侧取镜像法线的弱亮边
    float3 L = normalize(float3(glass_light.xy - position, max(glass_light.z, 0.001)));
    float lift = max(1. - L.z, 0.001);
    float front = glass_falloff((dot(n, L) - L.z) / lift, glass_shade.y);
    float back = glass_falloff((dot(float3(-n.xy, n.z), L) - L.z) / lift, glass_shade.y);
    float2 to_light = glass_light.xy - center;
    float facing = dot(g, to_light / max(length(to_light), 1.));
    float side = smoothstep(-0.25, 0.25, facing);
    float spec = glass_shade.x * lerp(glass_shade.z * back, front, side);

    // 整圈发丝
    float rim = glass_shade.w * (1. - smoothstep(0., max(glass_extra.y, 0.001), d));

    // 手指光斑：半径内半段满强、外半段淡尽
    float glow = (glass_touch.w > 0. && glass_touch.z > 0.)
        ? glass_touch.w * (1. - smoothstep(glass_touch.z * 0.5, glass_touch.z, distance(position, glass_touch.xy)))
        : 0.;

    float a = saturate(spec + rim + glow + glass_extra.x) * coverage * glass_extra.z;
    return float4(a, a, a, a);
}
