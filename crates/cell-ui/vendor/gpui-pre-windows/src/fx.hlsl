// [bees] 牌的特效（PaintFx）的 DirectX 11 着色器，shaders.metal 的 fx 一节逐式移植。
// 一块按仿射摆放的牌框，片元按模式现算，出预乘色、预乘 over 混合。模式号与 scene.rs 的 FxMode 同序：
// 0 闪箔 · 1 全息 · 2 多彩 · 3 负片 · 4 溶解 · 5 火焰（6 快照只拷不画，到不了这里）· 7 全窗棱镜扫光 · 8 GPU 硬件字符场（FxMode::GlyphField）· 9 梦幻泡影（FxMode::DreamBubble）。各模式的手法见 shaders.metal 的同名一节。
// #include shaders.hlsl 取 t_sprite（t0，这里挂帧拷贝或快照，按像素坐标 Load）、corner_exponent 与 shaped_corner_sdf（同 pixel_image.hlsl 的取法）。
// 结构与 scene.rs 的 FxUniform 逐字段同布局。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

#include "shaders.hlsl"

cbuffer FxParams: register(b2) {
    float4 fx_rect;           // 局部矩形 x · y · 宽 · 高（局部单位）
    float4 fx_quad;           // 实际画的四边形 x · y · 宽 · 高（局部单位）
    float4 fx_rotation_scale; // 行主序 m00 · m01 · m10 · m11
    float4 fx_translation;    // 平移 x · y（设备像素）· 帧宽 · 帧高
    float4 fx_style;          // 角半径（局部单位）· 角形 K · 透明度 · 模式
    float4 fx_params;         // 相位 · 秒 · 种子 · 量
    float4 fx_colors[3];      // 三种颜色（sRGB 直通）
    float4 fx_clip;           // 裁剪框 x0 · y0 · x1 · y1（设备像素）
    float4 fx_mask_bounds;    // 圆角内容遮罩的框
    float4 fx_mask_radii;     // 左上 · 右上 · 右下 · 左下
    float4 fx_mask_style;     // 遮罩 K · 留空 · 留空 · 留空
};

struct FxVertexOutput {
    float4 position: SV_Position;
    float2 local: TEXCOORD0; // 局部单位
};

FxVertexOutput fx_vertex(uint vertex_id: SV_VertexID) {
    // 三角带：0 (0,0) · 1 (1,0) · 2 (0,1) · 3 (1,1)
    float2 unit_vertex = float2(float(vertex_id & 1u), float((vertex_id >> 1) & 1u));
    float2 local = fx_quad.xy + unit_vertex * fx_quad.zw;
    float2 device = float2(fx_rotation_scale.x * local.x + fx_rotation_scale.y * local.y,
                           fx_rotation_scale.z * local.x + fx_rotation_scale.w * local.y) +
                    fx_translation.xy;
    FxVertexOutput output;
    output.position = float4(device / fx_translation.zw * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    output.local = local;
    return output;
}

// 圆角内容遮罩，与 corner_mask_alpha 逐式相同，只是参数从 float4 读
float fx_mask_alpha(float2 p) {
    float4 r = fx_mask_radii;
    if (all(r <= float4(0.0, 0.0, 0.0, 0.0))) {
        return 1.0;
    }
    float2 half_size = fx_mask_bounds.zw * 0.5;
    float2 center_to_point = p - (fx_mask_bounds.xy + half_size);
    float radius = center_to_point.x < 0.0 ? (center_to_point.y < 0.0 ? r.x : r.w)
                                            : (center_to_point.y < 0.0 ? r.y : r.z);
    float2 corner_center_to_point = abs(center_to_point) - half_size + radius;
    return saturate(0.5 - shaped_corner_sdf(corner_center_to_point, radius, corner_exponent(fx_mask_style.x)));
}

float fx_hash(float2 p) {
    p = frac(p * float2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return frac(p.x * p.y);
}

// 值噪声，0..1
float fx_noise(float2 p) {
    float2 i = floor(p);
    float2 f = frac(p);
    f = f * f * (3.0 - 2.0 * f);
    float a = fx_hash(i);
    float b = fx_hash(i + float2(1.0, 0.0));
    float c = fx_hash(i + float2(0.0, 1.0));
    float d = fx_hash(i + float2(1.0, 1.0));
    return lerp(lerp(a, b, f.x), lerp(c, d, f.x), f.y);
}

// 四个八度的分形噪声，0..1
float fx_fbm(float2 p) {
    float sum = 0.0;
    float amp = 0.5;
    [unroll] for (int i = 0; i < 4; i++) {
        sum += amp * fx_noise(p);
        p = p * 2.03 + float2(17.1, 9.7);
        amp *= 0.5;
    }
    return sum / 0.9375;
}

// 三中心波场，约 0..1
float fx_field(float2 q, float t) {
    float2 c1 = float2(0.5 + 0.4 * sin(t * 0.71), 0.4 + 0.3 * cos(t * 0.53));
    float2 c2 = float2(0.3 + 0.3 * cos(t * 0.37 + 1.3), 0.8 + 0.3 * sin(t * 0.61 + 0.4));
    float2 c3 = float2(1.0 + 0.4 * sin(t * 0.29 + 2.1), 0.2 + 0.4 * cos(t * 0.47 + 3.0));
    float v = cos(length(q - c1) * 6.0) + cos(length(q - c2) * 4.5) * sin(length(q - c3) * 5.5);
    return saturate(0.5 + 0.25 * v);
}

// 色相环：h 一圈 0..1 → 饱和的 RGB
float3 fx_hue(float h) {
    return saturate(abs(frac(h + float3(0.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0) - 1.0);
}

// 绕灰轴转色相（Rodrigues 旋转），turns 是圈数
float3 fx_rotate_hue(float3 c, float turns) {
    float a = turns * 6.2831853;
    float3 k = float3(0.57735027, 0.57735027, 0.57735027);
    float ca = cos(a);
    float sa = sin(a);
    return c * ca + cross(k, c) * sa + k * dot(k, c) * (1.0 - ca);
}

// 两层预乘叠：先罩、再线（rgb 乘 gain 作微弱的加光）
float4 fx_layers(float3 tint, float ta, float3 line_color, float la, float gain) {
    float a = ta + la - ta * la;
    return float4(tint * ta * (1.0 - la) + line_color * la * gain, a);
}

float4 fx_foil(float2 uv, float aspect, float phase, float seed, float amount, float4 c0, float4 c1) {
    float2 q = float2((uv.x - 0.4) * aspect, uv.y - 0.5);
    float r = length(q);
    float ring = smoothstep(0.8, 0.97, sin(r * 135.0 - 3.0 * phase));
    float wave = 0.5 + 0.5 * sin(r * 9.0 - 2.0 * phase + seed * 6.2831853);
    float sweep = smoothstep(0.6, 1.0, sin(4.0 * phase + 5.0 * uv.x - 3.0 * uv.y));
    float line_value = ring * (0.3 + 0.7 * wave) + sweep * 0.25;
    return fx_layers(c1.rgb, 0.3 * amount, c0.rgb, saturate(line_value * 0.6 * amount), 1.25);
}

float4 fx_holo(float2 uv, float aspect, float phase, float seed, float amount, float4 c0) {
    float2 g = float2(uv.x * aspect, uv.y) * 26.0;
    float3 rows = float3(g.y, dot(g, float2(0.866, 0.5)), dot(g, float2(0.866, -0.5)));
    float3 dist = abs(frac(rows + phase * float3(0.11, 0.07, -0.09)) - 0.5);
    float3 lines = smoothstep((float3)0.41, (float3)0.5, dist);
    float lattice = max(lines.x, max(lines.y, lines.z));
    float f = fx_field(float2(uv.x * aspect, uv.y) * 2.2 + seed * 2.0, phase + seed * 10.0);
    float3 rainbow = lerp(fx_hue(frac(f * 1.2 + uv.x * 0.6 + uv.y * 0.4 + phase * 0.35)), (float3)1.0, 0.25);
    return fx_layers(c0.rgb, 0.24 * amount, rainbow, saturate(lattice * (0.45 + 0.35 * f) * amount), 1.1);
}

float4 fx_poly(float2 uv, float aspect, float phase, float seed, float amount, float4 below) {
    float3 c = below.a > 0.0 ? below.rgb / below.a : (float3)0.0;
    float f = fx_field(float2(uv.x * aspect, uv.y) * 1.6 + seed * 2.0, phase + seed * 10.0);
    float turns = 0.22 + 0.35 * f + 0.25 * uv.x - 0.15 * uv.y + phase * 0.15;
    float3 r = fx_rotate_hue(c, turns);
    float gray = dot(r, float3(0.299, 0.587, 0.114));
    r = saturate(gray + (r - gray) * 1.8);
    float white = smoothstep(0.75, 1.0, min(c.r, min(c.g, c.b)));
    r = lerp(r, r * lerp((float3)1.0, fx_hue(frac(turns + 0.5 * f)), 0.3), white);
    float3 out_c = lerp(c, r, saturate(amount));
    return float4(out_c * below.a, below.a);
}

float4 fx_negative(float2 uv, float aspect, float phase, float amount, float4 below, float4 c0, float4 c1) {
    float3 c = below.a > 0.0 ? below.rgb / below.a : (float3)0.0;
    float3 inv = (1.0 - c) * lerp((float3)1.0, c0.rgb, 0.45) * 0.85 + c0.rgb * 0.12;
    float d = (uv.x * aspect + uv.y) * 2.2 - phase * 0.8;
    float band = pow(0.5 + 0.5 * sin(d * 6.2831853), 3.0);
    float3 shine = fx_hue(frac(d * 0.5 + 0.15)) * lerp((float3)1.0, c1.rgb, 0.4);
    inv = saturate(inv + shine * band * 0.28);
    float3 out_c = lerp(c, inv, saturate(amount));
    return float4(out_c * below.a, below.a);
}

float4 fx_dissolve(float2 local, float4 rect, float2 uv, float seed, float amount, float4 snapshot, float4 c0, float4 c1) {
    float d = saturate(amount);
    float threshold = d * 1.2 - 0.1;
    // [bees] 连续的噪声（不再 floor 成 48 格的像素块）：牌面已去掉像素化，烧线也是一条顺滑的纸边。四边先烂、中心后烂
    float2 p = (local - rect.xy) / max(rect.w / 48.0, 1e-3);
    float n = fx_fbm(p * 0.11 + seed * 37.0);
    float2 e2 = abs(uv - 0.5) * 2.0;
    float res = n * 0.8 + (1.0 - max(e2.x, e2.y)) * 0.35 - 0.1;
    // [bees] 燃烧边在进度过半时最宽、两端收窄；进度 0 时没有边（整张牌原样，不在开烧前冒出零星的火点）
    float band = (0.05 + 0.15 * (0.5 - abs(threshold - 0.5))) * saturate(d * 12.0);
    float edge = res - threshold;
    // [bees] 烧线按屏幕上一个像素的宽抗锯齿：烧过的露出快照（桌面），没烧到的一点不碰
    float aa = max(fwidth(edge), 1e-4);
    float burnt = 1.0 - smoothstep(-aa, aa, edge);
    if (edge >= band + aa) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }
    // [bees] 烧边一圈黑体色：烧线上白热，往外依次过燃烧芯 c0、燃烧边 c1 到暗红的余烬，最外一段渐隐进牌面
    float k = saturate(edge / max(band, 1e-4));
    float3 ember = c1.rgb * float3(0.55, 0.2, 0.1);
    float3 hot;
    if (k < 0.2) {
        hot = lerp(float3(1.0, 1.0, 1.0), c0.rgb, k / 0.2);
    } else if (k < 0.55) {
        hot = lerp(c0.rgb, c1.rgb, (k - 0.2) / 0.35);
    } else {
        hot = lerp(c1.rgb, ember, (k - 0.55) / 0.45);
    }
    float a = (1.0 - smoothstep(0.7, 1.0, k)) * saturate(d * 12.0);
    return snapshot * burnt + float4(hot * a, a) * (1.0 - burnt);
}

float4 fx_flame(float2 local, float4 rect, float sdf, float t, float seed, float amount, float4 c0, float4 c1, float4 c2) {
    float h_unit = max(rect.w, 1e-3);
    float h = sdf / h_unit;
    float intensity = max(amount, 0.0);
    float up = smoothstep(0.15, 0.45, (rect.y + rect.w * 0.5 - local.y) / h_unit);
    // [bees] 火只从上沿往上窜：窗的左右两侧之外很快收住，不向旁边横烧（原作的火舌只长在读窗顶上）
    float side = max(max(rect.x - local.x, local.x - (rect.x + rect.z)), 0.0) / h_unit;
    up *= 1.0 - smoothstep(0.02, 0.1, side);
    float reach = 0.55 * saturate(intensity) + 0.12 * saturate(intensity - 1.0);
    float s = local.x / h_unit;
    s += 0.12 * h * sin(t * 3.1 + s * 2.3 + seed * 6.2831853);
    float density = 3.2 + 1.6 * saturate(intensity);
    float n1 = fx_noise(float2(s * density, h * 1.5 - t * 2.6) + seed * 19.0);
    float n2 = fx_noise(float2(s * density * 2.1 + 7.3, h * 3.0 - t * 4.1));
    float tongue = pow(0.5 + 0.5 * sin(s * density * 6.2831853 + n1 * 3.0 + t * 1.3), 1.5);
    float height = reach * (0.35 + 0.65 * tongue) * (0.75 + 0.5 * n2) * (0.9 + 0.1 * sin(t * 7.3 + s * 11.0));
    float body = h / max(height, 1e-3);
    float flame = (1.0 - smoothstep(0.88, 1.0, body)) * smoothstep(0.0, 0.015, h) * up;
    float2 grid = float2(s * density * 2.0, h * 7.0 - t * 3.4);
    float2 cell = floor(grid);
    float2 offset = float2(fx_hash(cell + 3.1), fx_hash(cell + 5.7)) - 0.5;
    float dot_value = 1.0 - smoothstep(0.12, 0.2, length(frac(grid) - 0.5 - offset * 0.5));
    float spark = step(0.9, fx_hash(cell + seed * 13.0)) * dot_value * up * saturate(intensity) *
                  smoothstep(reach * 0.4, reach * 0.8, h) * (1.0 - smoothstep(reach * 1.1, reach * 1.6, h));
    float3 rgb = flame >= spark ? lerp(c0.rgb, c1.rgb, 1.0 - smoothstep(0.38, 0.48, body)) : c2.rgb;
    float alpha = max(flame, spark) * saturate(intensity * 5.0);
    return float4(rgb * alpha, alpha);
}

// 7 · 全窗棱镜扫光：逐式移植 Laper glimm@0.1.4，配色对齐 Cell 蜂蜜柑橘设计系统；空像素早退省 GPU 带宽
float4 fx_prism_sweep(float2 uv, float progress, float time, float alpha) {
    float pos = -0.20 + progress * 1.40;
    float tw = time * 0.8;
    float wave_x = (sin(uv.y * 6.0 + tw * 1.3) * 0.020
                  + sin(uv.y * 13.0 - tw * 0.9 + 1.4) * 0.012
                  + sin(uv.y * 21.0 + tw * 1.7 + 2.6) * 0.006) * 0.55;
    float d = (uv.x - pos) - wave_x;
    if (d > 0.42 || d < -0.58) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }
    float band = exp(-d * d * 18.0);
    float dh = -2.0 * d * 18.0 * band;
    float3 n = normalize(float3(-dh * 0.18, 0.0, 1.0));
    float trail = pow(saturate(0.5 - d * 1.3), 2.5) * 0.30;
    float intensity = max(band * 0.95, trail);
    float vfade = smoothstep(0.0, 0.015, uv.y) * smoothstep(1.0, 0.985, uv.y);
    float t = n.x * 0.45 + uv.x * 1.4 + uv.y * 0.35 + time * 0.04;
    float3 pal_a = float3(0.76, 0.62, 0.46);
    float3 pal_b = float3(0.24, 0.28, 0.34);
    float3 pal_d = float3(0.02, 0.18, 0.42);
    float3 col = saturate(pal_a + pal_b * cos(6.2831853 * (t + pal_d))) * 0.88;
    float3 h = normalize(normalize(float3(0.35, 0.55, 0.9)) + float3(0.0, 0.0, 1.0));
    float ndoth = saturate(dot(n, h));
    float ndotv = saturate(n.z);
    float fresnel = pow(1.0 - ndotv, 3.0);
    float spec = pow(ndoth, 80.0);
    float entry_fade = lerp(0.2, 1.0, 4.0 * progress * (1.0 - progress));
    float body_a = intensity * vfade * alpha * entry_fade;
    float3 body_pm = col * body_a;
    float high_mask = band * vfade * alpha * entry_fade;
    float3 high_emit = (col * fresnel * 0.55 + (float3)spec * 1.1) * high_mask;
    float high_a = (fresnel * 0.4 + spec * 0.9) * high_mask;
    return float4(body_pm + high_emit, min(body_a + high_a, 1.0));
}

// 8 · GPU 硬件字符场（FxMode::GlyphField）：内置 26 枚 5×7 等宽 ASCII 点阵字形表，按视觉墨密度递增排列，亚像素抗锯齿，预乘 RGBA
float3 fx_mod289_3(float3 x) {
    return x - floor(x * (1.0 / 289.0)) * 289.0;
}

float2 fx_mod289_2(float2 x) {
    return x - floor(x * (1.0 / 289.0)) * 289.0;
}

float3 fx_permute(float3 x) {
    return fx_mod289_3(((x * 34.0) + 1.0) * x);
}

float fx_snoise(float2 v) {
    const float4 C = float4(
        0.211324865405187, 0.366025403784439,
        -0.577350269189626, 0.024390243902439
    );
    float2 i = floor(v + dot(v, C.yy));
    float2 x0 = v - i + dot(i, C.xx);
    float2 i1 = (x0.x > x0.y) ? float2(1.0, 0.0) : float2(0.0, 1.0);
    float4 x12 = x0.xyxy + C.xxzz;
    x12.xy -= i1;
    i = fx_mod289_2(i);

    float3 p = fx_permute(
        fx_permute(i.y + float3(0.0, i1.y, 1.0))
        + i.x + float3(0.0, i1.x, 1.0)
    );

    float3 m = max(
        0.5 - float3(
            dot(x0, x0),
            dot(x12.xy, x12.xy),
            dot(x12.zw, x12.zw)
        ),
        float3(0.0, 0.0, 0.0)
    );
    m = m * m;
    m = m * m;

    float3 x = 2.0 * frac(p * C.www) - 1.0;
    float3 h = abs(x) - 0.5;
    float3 ox = floor(x + 0.5);
    float3 a0 = x - ox;
    m *= 1.79284291400159 - 0.85373472095314 * (a0 * a0 + h * h);

    float3 g;
    g.x = a0.x * x0.x + h.x * x0.y;
    g.yz = a0.yz * x12.xz + h.yz * x12.yw;
    return 130.0 * dot(m, g);
}

// 26 枚 5×7 等宽 ASCII 点阵（lo 存第 0..4 行 25bit，hi 存第 5..6 行 10bit；按视觉墨密度从 ' ' 到 '@' 严格单调递增，仅 208 字节常驻寄存器）
static const uint2 kFxGlyphs[26] = {
    uint2(0x0000000u, 0x000u), //  0 ' '
    uint2(0x0000000u, 0x004u), //  1 '.'
    uint2(0x0401000u, 0x000u), //  2 ':'
    uint2(0x0070000u, 0x000u), //  3 '-'
    uint2(0x00C9800u, 0x000u), //  4 '~'
    uint2(0x0471000u, 0x000u), //  5 '+'
    uint2(0x0E03800u, 0x000u), //  6 '='
    uint2(0x0222110u, 0x022u), //  7 '/'
    uint2(0x0210888u, 0x104u), //  8 '('
    uint2(0x010B800u, 0x00Eu), //  9 'c'
    uint2(0x019B400u, 0x001u), // 10 'r'
    uint2(0x0454400u, 0x22Au), // 11 'x'
    uint2(0x0843008u, 0x0C9u), // 12 'j'
    uint2(0x118C400u, 0x01Eu), // 13 'u'
    uint2(0x118B800u, 0x00Eu), // 14 'o'
    uint2(0x1E83800u, 0x3D1u), // 15 'a'
    uint2(0x0519531u, 0x229u), // 16 'K'
    uint2(0x107062Eu, 0x1D1u), // 17 'S'
    uint2(0x0221173u, 0x33Au), // 18 '%'
    uint2(0x14717C4u, 0x08Fu), // 19 '$'
    uint2(0x117462Eu, 0x1D1u), // 20 '8'
    uint2(0x1F57D4Au, 0x14Au), // 21 '#'
    uint2(0x117C62Fu, 0x1F1u), // 22 'B'
    uint2(0x1BAD631u, 0x23Bu), // 23 'W'
    uint2(0x15AFF71u, 0x231u), // 24 'M'
    uint2(0x1DAF62Eu, 0x3C1u), // 25 '@'
};

float fx_glyph_bit(int idx, int x, int y) {
    if (x < 0 || x >= 5 || y < 0 || y >= 7 || idx <= 0) {
        return 0.0;
    }
    uint2 bits = kFxGlyphs[clamp(idx, 0, 25)];
    uint word = (y < 5) ? bits.x : bits.y;
    uint shift = (y < 5) ? ((uint)y * 5u + (uint)x) : ((uint)(y - 5) * 5u + (uint)x);
    return float((word >> shift) & 1u);
}

// 亚像素抗锯齿采样 5×7 点阵字形：2×2 解析盒滤 + 笔画塑形（亮色防浅灰发虚，斜线字形刀锋锐利）
float fx_sample_glyph(int idx, float2 cell_uv, float2 texel_fw, bool is_dark) {
    if (idx <= 0) {
        return 0.0;
    }
    float2 t = float2((cell_uv.x - 0.10) * (5.0 / 0.80), (cell_uv.y - 0.12) * (7.0 / 0.76));
    if (t.x < -0.75 || t.x > 5.75 || t.y < -0.75 || t.y > 7.75) {
        return 0.0;
    }
    float2 tc = t - 0.5;
    float2 i0 = floor(tc);
    float2 f = tc - i0;
    float2 hw = clamp(texel_fw * 0.42, float2(0.08, 0.08), float2(0.36, 0.36));
    float2 w = smoothstep(0.5 - hw, 0.5 + hw, f);
    int x0 = (int)i0.x;
    int y0 = (int)i0.y;
    float s00 = fx_glyph_bit(idx, x0, y0);
    float s10 = fx_glyph_bit(idx, x0 + 1, y0);
    float s01 = fx_glyph_bit(idx, x0, y0 + 1);
    float s11 = fx_glyph_bit(idx, x0 + 1, y0 + 1);
    float cov = lerp(lerp(s00, s10, w.x), lerp(s01, s11, w.x), w.y);
    float shaped = smoothstep(0.14, 0.84, cov);
    return is_dark ? shaped : pow(max(shaped, 0.0), 0.85);
}

// 子模式 0（phase >= 0）：底部左对齐半峰乱码字符山丘（贴左起峰、向右渐落的阶梯波浪，纵向阻尼滑移流体形变 + 半衰本体明度与下半部渐隐 + 向上热对流 + 压缩态内聚蓝波，与 shaders.metal 逐式同构）
float4 fx_glyph_mound(float2 uv, float2 rect_size, float time, float fade, float tool_p, float crest_u, float4 c0, float4 c1, float4 c2, float2 pt_step) {
    float f = saturate(fade);
    if (f <= 0.001) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }
    float energy = saturate(c0.a);
    float compact = saturate(c1.a);
    bool is_dark = (c2.a > 0.5);
    float tool_pulse = clamp(tool_p, 0.0, 1.5);
    float flow = clamp(crest_u, -1.0, 1.0);

    const float cell_w = 6.8;
    const float cell_h = 11.0;
    float px_x = uv.x * rect_size.x;
    float px_y_up = (1.0 - uv.y) * rect_size.y;
    // 纵向流式滑移时的流体流形波：上层与右尾柔性滞后并伴随丝绸剪切，消除刚性瞬移感
    if (abs(flow) > 0.002) {
        float nx_approx = max(px_x / cell_w, 0.0) / max(lerp(20.0, 34.0, energy), 12.0);
        float h_ratio = smoothstep(0.0, 2.2, px_y_up / cell_h);
        float wave_lag = flow * h_ratio * (0.42 + 0.58 * smoothstep(0.0, 1.0, nx_approx)) * (1.0 + 0.45 * sin(nx_approx * 5.4 - time * 3.8));
        px_y_up += wave_lag * 14.0;
        px_x += flow * h_ratio * sin(px_y_up * 0.075 - time * 4.2) * (1.6 + 2.8 * nx_approx);
    }
    float2 grid = float2(px_x / cell_w, px_y_up / cell_h);
    float2 cell = floor(grid);
    float2 c_uv = frac(grid);
    float2 glyph_uv = float2(c_uv.x, 1.0 - c_uv.y);
    float col = cell.x + 0.5;
    float row = cell.y + 0.5;

    float max_cols = max(rect_size.x * 0.72 / cell_w, 12.0);
    float base_cols = min(lerp(20.0, 34.0, energy) * lerp(1.0, 0.74, compact), max_cols);
    float nx = max(col, 0.0) / base_cols;

    // 两段式有机退场：先主峰塌回低平呼吸丝带（spire_collapse），再由右尾向左柔和收拢消隐（base_dissolve）
    float spire_collapse = smoothstep(0.18, 1.0, f);
    float base_dissolve = smoothstep(0.0, 0.52, f);
    float calm_breath = 0.16 * sin(time * 1.85);
    float horizon_base = lerp(1.45 + calm_breath, 2.10, energy) * (0.20 + 0.80 * base_dissolve);
    float spire_base = (lerp(0.65, 5.20, pow(max(energy, 0.0), 0.85)) + tool_pulse * 0.65) * spire_collapse;
    // 左对齐半峰阶梯轮廓：贴左起高、向右柔和低落，稳立左缘不左右摇摆
    float horizon_h = horizon_base * exp(-nx * nx * 1.15);
    float spire_h = spire_base * exp(-nx * nx * 3.60);
    float peak_rows = horizon_base + spire_base;
    float wing_outer = lerp(0.85, 1.55, base_dissolve);
    float wing_inner = lerp(0.32, 0.72, base_dissolve);
    float wing_fade = smoothstep(wing_outer, wing_inner, nx);
    float peak_stretch = 1.0 + 0.12 * abs(flow) * exp(-nx * nx * 2.2);
    // 山体上界（噪声幅和 0.44，取 1.5 留余量）：山体与剥离星屑都够不到的像素不算三支 Simplex 噪声，画面不变
    float hill_cap = (horizon_h + spire_h) * 1.5 * peak_stretch + compact * 0.22 * peak_rows;
    float spark_reach = 2.6 + energy * 2.0;
    bool live = (wing_fade > 0.005 && row < hill_cap + 0.5) || (nx < 0.82 && px_y_up / cell_h < hill_cap + spark_reach);
    float hill_h = -1000.0;
    if (live) {
        float n1 = fx_snoise(float2(col * 0.095, time * 0.42));
        float n2 = fx_snoise(float2(col * 0.21 + 4.3, time * 0.78 - 1.7));
        float n3 = fx_snoise(float2(col * 0.045 - time * 0.16, 2.9));
        float organic = 1.0 + (n1 * 0.24 + n2 * 0.12 + n3 * 0.08) * (0.52 + 0.48 * energy);
        float comp_wave = compact * 0.22 * sin(nx * 9.5 + time * 5.2) * exp(-nx * nx * 1.6);
        hill_h = max(0.0, (horizon_h + spire_h) * organic * peak_stretch + comp_wave * peak_rows);
    }

    float depth = hill_h - row;
    float in_mound = smoothstep(-0.42, 0.55, depth) * wing_fade;
    float out_a = 0.0;
    float3 out_rgb = c1.rgb;
    if (in_mound > 0.005 && cell.x >= 0.0 && cell.y >= 0.0) {
        float height_norm = saturate(row / max(peak_rows, 1.0));
        float core_bias = exp(-nx * nx * 2.55) * (1.0 - height_norm * 0.58);
        float edge_soft = saturate(depth / max(1.05 + energy * 1.4, 0.6));
        // 向上热对流 Simplex 波场：令底部密核字符持续向上翻涌
        float thermal = fx_snoise(float2(col * 0.085, row * 0.14 - time * 0.58)) * (0.14 + 0.12 * energy);
        float density = saturate((core_bias * 0.60 + edge_soft * 0.46 + thermal) * (0.58 + 0.42 * energy));
        float h0 = fx_hash(cell + float2(13.7, 29.3));
        float rate = lerp(1.6, 5.2, energy) * lerp(0.50, 1.28, density) + tool_pulse * 1.8 + compact * 1.4;
        float tick_f = time * rate + h0 * 23.1;
        float tick_i = floor(tick_f);
        float tick_ph = frac(tick_f);
        float jitter = (fx_hash(cell + float2(tick_i * 1.37, tick_i * 0.71)) - 0.5) * 6.0;
        int g_idx = clamp((int)floor(density * 22.5 + 1.8 + jitter), 1, 25);
        float2 tfw = float2(pt_step.x / (cell_w * 0.80) * 5.0, pt_step.y / (cell_h * 0.76) * 7.0);
        float cov = fx_sample_glyph(g_idx, glyph_uv, tfw, is_dark);
        // 山顶表层（depth < 1.15）字符间歇裂解为淡雅方像素块，无缝衔接上方淡色粒子流
        float crest_zone = (1.0 - smoothstep(0.15, 1.25, depth)) * smoothstep(1.2, 2.4, row);
        float pixel_roll = fx_hash(cell + float2(tick_i * 2.13, 37.9));
        bool crest_pixel = (crest_zone > 0.25) && (pixel_roll > lerp(0.84, 0.52, crest_zone * (0.45 + 0.55 * energy)));
        if (crest_pixel) {
            float2 pd = abs((c_uv - 0.5) * float2(cell_w, cell_h));
            float half_sq = lerp(1.35, 1.85, fx_hash(cell + float2(5.1, tick_i * 0.91)));
            cov = 1.0 - smoothstep(half_sq - 0.42, half_sq + 0.42, max(pd.x, pd.y));
        }
        // 字符翻新瞬间指数闪耀：跳变刻轻盈提亮后沉稳落定
        float born = exp(-tick_ph * 4.2);
        float base_a = is_dark ? lerp(0.24, 0.90, pow(max(density, 0.0), 0.78))
                               : lerp(0.32, 0.88, pow(max(density, 0.0), 0.72));
        // 山丘下半部分渐隐消融 + 本体明度减半，避免平底生硬堆叠（顶沿剥离星屑与飞翔粒子保留原明度）
        float row_y = max(px_y_up / cell_h, 0.0);
        float bottom_fade = smoothstep(0.0, max(hill_h * 0.52, 1.35), row_y);
        float cell_a = cov * in_mound * bottom_fade * 0.50 * saturate(base_a + (crest_pixel ? 0.10 : 0.0) + born * 0.14 * (0.45 + 0.55 * density));
        float ink_t = is_dark ? smoothstep(0.16, 0.74, density) : smoothstep(0.12, 0.60, density);
        float3 ink = lerp(c1.rgb, c0.rgb, crest_pixel ? 0.55 : ink_t);
        float comp_ring = compact * (0.50 + 0.50 * (0.5 + 0.5 * sin(nx * 10.0 + time * 5.5)));
        float warm_kiss = smoothstep(0.58, 1.0, density) * (0.10 + 0.10 * energy + 0.18 * tool_pulse) + born * 0.11 * density;
        float accent_w = saturate(lerp(warm_kiss, 0.68 * (0.65 + 0.35 * comp_ring), compact));
        out_rgb = lerp(ink, c2.rgb, accent_w * (is_dark ? 0.92 : 0.78));
        out_a = cell_a;
    }

    // 左峰顶沿柔和向上剥离的淡色方像素与微型符号，与上方飞翔粒子保持同一淡雅墨韵
    float above = (px_y_up / cell_h) - hill_h;
    float spark_cap = spark_reach;
    if (live && above > -0.65 && above < spark_cap && cell.x >= 0.0 && nx < 0.82) {
        const float sc_w = 6.6;
        const float sc_h = 8.4;
        float rise_speed = 18.0 + 30.0 * energy;
        float drift_x = sin(px_y_up * 0.06 - time * 1.8) * 2.5;
        float2 s_grid = float2((px_x + drift_x) / sc_w, (px_y_up - time * rise_speed) / sc_h);
        float2 s_cell = floor(s_grid);
        float2 s_uv = frac(s_grid);
        float sh = fx_hash(s_cell + float2(71.3, 19.1));
        float prob = smoothstep(-0.55, 0.25, above) * (1.0 - smoothstep(0.45, spark_cap, above)) * exp(-nx * nx * 3.8);
        if (sh > 1.0 - prob * (0.40 + 0.28 * energy)) {
            float kind_h = fx_hash(s_cell + float2(53.1, 17.7));
            float sa = 0.0;
            if (kind_h < 0.28) {
                int micro_idx = clamp(1 + (int)floor(fx_hash(s_cell + float2(9.7, 37.3)) * 5.0), 1, 5);
                float2 m_tfw = float2(pt_step.x / (sc_w * 0.80) * 5.0, pt_step.y / (sc_h * 0.76) * 7.0);
                float m_cov = fx_sample_glyph(micro_idx, float2(s_uv.x, 1.0 - s_uv.y), m_tfw, is_dark);
                sa = m_cov * prob * (is_dark ? 0.42 : 0.36);
            } else {
                float half_sq = lerp(1.25, 1.85, fx_hash(s_cell + float2(23.0, 41.0)));
                float max_jx = max(0.0, 0.5 - (half_sq + 0.55) / sc_w);
                float max_jy = max(0.0, 0.5 - (half_sq + 0.55) / sc_h);
                float2 off = (float2(fx_hash(s_cell + float2(3.1, 7.7)), fx_hash(s_cell + float2(11.3, 5.9))) - 0.5) * 2.0 * float2(max_jx, max_jy);
                float2 d_xy = abs((s_uv - 0.5 - off) * float2(sc_w, sc_h));
                float sq_v = 1.0 - smoothstep(half_sq - 0.40, half_sq + 0.42, max(d_xy.x, d_xy.y));
                float life_tw = 0.72 + 0.28 * sin(time * 5.5 + sh * 40.0);
                sa = sq_v * prob * life_tw * (is_dark ? 0.48 : 0.40);
            }
            float3 s_col = lerp(c1.rgb, c2.rgb, lerp(0.14, 0.55, compact));
            if (sa > out_a) {
                out_rgb = s_col;
                out_a = sa;
            }
        }
    }

    float glow_x = (px_x - base_cols * cell_w * 0.16) / max(base_cols * cell_w * 0.55, 1.0);
    float glow_y = (px_y_up - peak_rows * cell_h * 0.32) / max(peak_rows * cell_h * 0.55, 10.0);
    float glow_bottom = smoothstep(0.0, 0.35, max(px_y_up / cell_h, 0.0) / max(peak_rows, 1.0));
    float core_glow = exp(-(glow_x * glow_x * 1.4 + glow_y * glow_y * 1.8)) * (0.042 + 0.078 * energy) * 0.50 * glow_bottom * (is_dark ? 1.0 : 0.12);
    float3 glow_col = lerp(c0.rgb, c2.rgb, lerp(0.20, 0.68, compact));
    float guard = smoothstep(1.0, 0.96, uv.x) * smoothstep(0.0, 0.06, uv.y);
    float exit_alpha = smoothstep(0.0, 0.45, f);
    float comb_a = out_a + core_glow * (1.0 - out_a);
    float final_a = saturate(comb_a * exit_alpha * guard);
    float3 final_rgb = (out_rgb * out_a + glow_col * core_glow * (1.0 - out_a)) / max(comb_a, 1e-4);
    return float4(final_rgb * final_a, final_a);
}

// 子模式 2（phase <= -10）：模型小票思考强度 ASCII 乱码密度表（与时间线山丘同宗明暗标定 + 翻新闪耀 + 前沿微辉）
float4 fx_glyph_meter(float2 uv, float2 rect_size, float time, float fade, float phase, float fill_ratio, float4 c0, float4 c1, float4 c2, float2 pt_step) {
    float f = saturate(fade);
    if (f <= 0.001) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }
    bool is_dark = (phase > -12.5);
    float intensity = saturate(is_dark ? (-10.0 - phase) : (-14.0 - phase));
    float fill = saturate(fill_ratio);
    float seed_off = c0.a * 31.0;
    bool reduced = (c1.a > 0.5);

    const float cell_w = 5.4;
    const float cell_h = 8.6;
    float2 grid = float2(uv.x * rect_size.x / cell_w, (1.0 - uv.y) * rect_size.y / cell_h);
    float2 cell = floor(grid);
    float2 c_uv = frac(grid);
    float col_u = (cell.x + 0.5) * cell_w / max(rect_size.x, 1.0);
    float row_f = cell.y + 0.5;
    float max_rows = max(rect_size.y / cell_h, 1.0);
    float2 tfw = float2(pt_step.x / (cell_w * 0.80) * 5.0, pt_step.y / (cell_h * 0.76) * 7.0);
    float t_eff = reduced ? 0.0 : time;

    float active_zone = 1.0 - smoothstep(fill - 0.015, fill + 0.025, col_u);
    float along = saturate(col_u / max(fill, 0.05));
    float wave = 0.5 + 0.5 * fx_snoise(float2(cell.x * 0.16 - t_eff * (0.9 + intensity * 1.4) + seed_off, 1.7));
    float target_h = max_rows * lerp(0.44, 0.96, intensity) * lerp(0.55, 1.05, along) * (0.76 + 0.34 * wave);
    float depth = target_h - row_f;
    float in_active = smoothstep(-0.35, 0.45, depth) * active_zone;

    float out_a = 0.0;
    float3 out_rgb = c1.rgb;
    if (in_active > 0.01) {
        float density = saturate(lerp(0.22, 0.98, along * 0.55 + intensity * 0.45) * saturate(depth / max(target_h * 0.55, 0.5)));
        float h0 = fx_hash(cell + float2(seed_off + 7.3, 19.1));
        float rate = lerp(1.4, 6.2, intensity) * lerp(0.55, 1.30, along);
        float tick_f = t_eff * rate + h0 * 17.0;
        float tick_i = floor(tick_f);
        float tick_ph = frac(tick_f);
        float jitter = (fx_hash(cell + float2(tick_i * 1.31, tick_i * 0.83)) - 0.5) * 5.0;
        int g_idx = clamp((int)floor(density * 22.0 + 2.0 + jitter), 1, 25);
        float cov = fx_sample_glyph(g_idx, float2(c_uv.x, 1.0 - c_uv.y), tfw, is_dark);
        float born = reduced ? 0.0 : exp(-tick_ph * 4.2);
        float crest_d = (col_u - fill) * 12.0;
        float crest_boost = exp(-(crest_d * crest_d));
        float base_a = is_dark ? lerp(0.30, 0.92, density) : lerp(0.40, 0.94, density);
        out_a = cov * in_active * saturate(base_a + crest_boost * 0.16 + born * 0.12);
        float ink_t = is_dark ? smoothstep(0.15, 0.70, density) : smoothstep(0.10, 0.56, density);
        float3 ink = lerp(c1.rgb, c0.rgb, ink_t);
        float accent_mix = saturate(0.22 + 0.36 * intensity * along + crest_boost * 0.42 + born * 0.10);
        out_rgb = lerp(ink, c2.rgb, accent_mix * (is_dark ? 0.90 : 0.78));
    } else if (col_u > fill && row_f < max_rows * 0.46) {
        float h_dim = fx_hash(cell + float2(seed_off + 41.0, 5.7));
        int dim_idx = (h_dim > 0.62) ? 2 : 1;
        float cov = fx_sample_glyph(dim_idx, float2(c_uv.x, 1.0 - c_uv.y), tfw, is_dark);
        out_a = cov * (is_dark ? 0.22 : 0.28);
        out_rgb = c1.rgb;
    }

    // 挡位前沿柔和微辉（与山丘同宗克制氛围，亮色极低权重防发灰）
    float edge_d = (uv.x - fill) * 14.0;
    float edge_glow = exp(-(edge_d * edge_d)) * (0.04 + 0.06 * intensity) * (is_dark ? 1.0 : 0.16);
    float v_guard = smoothstep(0.0, 0.06, uv.y) * smoothstep(1.0, 0.94, uv.y);
    float comb_a = out_a + edge_glow * (1.0 - out_a);
    float final_a = saturate(comb_a * f * v_guard);
    float3 final_rgb = (out_rgb * out_a + c2.rgb * edge_glow * (1.0 - out_a)) / max(comb_a, 1e-4);
    return float4(final_rgb * final_a, final_a);
}

float4 fx_glyph_field(float2 uv, float2 rect_size, float time, float fade, float phase, float raw_seed, float4 c0, float4 c1, float4 c2, float2 pt_step) {
    if (phase >= 0.0) {
        return fx_glyph_mound(uv, rect_size, time, fade, phase, raw_seed, c0, c1, c2, pt_step);
    }
    if (phase <= -10.0) {
        return fx_glyph_meter(uv, rect_size, time, fade, phase, raw_seed, c0, c1, c2, pt_step);
    }
    return float4(0.0, 0.0, 0.0, 0.0);
}

// ─── 梦幻泡影（mode = 9，1:1 复刻 Laper StudioPipBubbleShader + CellCode 语义色盘）────

float fx_dream_soft(float x) {
    float s = saturate(x);
    return s * s * (3.0 - 2.0 * s);
}

float fx_dream_bell(float x) {
    return exp(-x * x);
}

float3 fx_dream_vivid(float3 col, float amt) {
    float luma = dot(col, float3(0.2126, 0.7152, 0.0722));
    return saturate(lerp(float3(luma, luma, luma), col, amt));
}

float3 fx_dream_palette(float k, float3 c_surface, float3 c_honey, float3 c_sky, bool is_dark) {
    float3 mist = lerp(c_surface, c_sky, is_dark ? 0.34 : 0.28);
    float3 honey = c_honey;
    float3 rose = lerp(is_dark ? float3(0.88, 0.56, 0.74) : float3(0.90, 0.58, 0.72), c_honey, 0.28);
    float3 mint = lerp(is_dark ? float3(0.30, 0.90, 0.74) : float3(0.28, 0.80, 0.68), c_sky, 0.28);
    float3 sky = c_sky;
    float3 base = lerp(mist, honey, 0.5 + 0.5 * sin(k * 6.2831853));
    float f = frac(k) * 3.0;
    float3 acc = (f < 1.0)
        ? lerp(rose, mint, fx_dream_soft(f))
        : ((f < 2.0) ? lerp(mint, sky, fx_dream_soft(f - 1.0)) : lerp(sky, rose, fx_dream_soft(f - 2.0)));
    float w = pow(max(0.5 + 0.5 * sin(k * 6.2831853 + 1.05), 1e-5), 1.9);
    return lerp(base, acc, w * 0.88);
}

float4 fx_dream_bubble(float2 uv, float2 rect_size, float time, float hover, float crt_amt, float amount, float4 c0, float4 c1, float4 c2) {
    if (amount <= 0.001) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }
    const float PI = 3.14159265359;
    // c0.a 符号编码明暗，(|c0.a| - 1.0) 编码文字撑开裂隙的瞬时张力 strain (0..1)
    bool is_dark = c0.a > 0.0;
    // crt_amt < -0.5 走幽灵牌灰色梦幻气泡分支（意见 #430），不影响所有 crt_amt >= 0 的彩色思考气泡
    bool is_ghost = crt_amt < -0.5;
    float strain = saturate(abs(c0.a) - 1.0);
    float2 sz = max(rect_size, float2(1.0, 1.0));
    float2 pos = uv * sz;
    float2 center = pos - sz * 0.5;

    // 幽灵牌分支紧贴 5:7 扑克牌圆角矩形轮廓并留出柔和外雾余量；思考气泡保持枕形大圆角流体轮廓
    float2 bleed = is_ghost
        ? clamp(sz * float2(0.112, 0.088), float2(4.0, 4.0), float2(22.0, 22.0))
        : clamp(sz * float2(0.14, 0.16), float2(2.0, 2.0), float2(26.0, 22.0));
    float2 half_box = max(sz * 0.5 - bleed, float2(2.0, 2.0));
    float max_r = min(half_box.x, half_box.y);
    float corner_r = is_ghost
        ? clamp(max_r * 0.24, 4.0, min(max_r, 18.0))
        : clamp(max_r * 0.88, 2.0, min(max_r, 54.0));
    float2 q = abs(center) - (half_box - float2(corner_r, corner_r));
    float rrect_sdf = length(max(q, float2(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - corner_r;
    float2 ep = center / max(half_box, float2(1.0, 1.0));
    float raw_len = length(ep);
    float norm_scale = max(max_r, 6.0);
    float ellipse_sdf = (raw_len - 1.0) * norm_scale;
    float raw_sdf = lerp(rrect_sdf, ellipse_sdf, is_ghost ? 0.05 : 0.36);
    float bleed_min = max(min(bleed.x, bleed.y), 2.0);

    float outer_extinct = 1.0 - smoothstep(bleed_min * (is_ghost ? 0.12 : 0.15), bleed_min - 1.2, raw_sdf);
    if (outer_extinct <= 0.001) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }

    float ex2 = min(ep.x * ep.x, 1.0);
    float ang = (raw_len > 1e-4) ? atan2(ep.y, ep.x) : 0.0;
    float arc = ang / (2.0 * PI);

    // 幽灵卡牌专用：纯银灰单色梦幻气泡（hover <= 0.5 画底层雾囊与外晕，hover > 0.5 画牌前薄膜丝绸扫光与霜灰菲涅尔边缘）
    if (is_ghost) {
        bool is_front = hover > 0.5;
        float breath_phase = sin(time * 1.35);
        float breath_glow = 0.5 + 0.5 * breath_phase;
        float breath_wave = 0.015 * breath_phase
            + 0.007 * sin(time * 2.05 + ang * 2.0)
            + 0.004 * cos(time * 0.85 - ang * 3.0);
        float dissolve_wave = 0.008 * (
            0.60 * sin(ang * 4.0 + time * 1.05)
            + 0.40 * cos(ang * 6.0 - time * 0.82 + 0.7));
        float radial = 1.0 + (raw_sdf / norm_scale) - breath_wave + dissolve_wave;
        float edge_zone = smoothstep(0.56, 1.02, radial);
        float body_mask = 1.0 - smoothstep(0.88, 1.05, radial);
        float2 local = ep * 0.5 + 0.5;

        float3 grey_base = is_dark ? float3(0.42, 0.44, 0.48) : float3(0.68, 0.70, 0.74);
        float3 grey_mist = is_dark ? float3(0.68, 0.70, 0.74) : float3(0.50, 0.52, 0.56);
        float3 grey_rim = is_dark ? float3(0.88, 0.90, 0.93) : float3(0.92, 0.93, 0.95);
        float3 grey_spec = float3(0.97, 0.98, 0.99);

        float comet1 = pow(max(0.5 + 0.5 * sin(ang - time * 1.45), 1e-5), 4.0);
        float comet2 = pow(max(0.5 + 0.5 * sin(ang - time * 1.45 + PI * 0.96), 1e-5), 3.6);
        float comet = clamp(comet1 * 0.85 + comet2 * 0.65, 0.0, 1.35);
        float breath_amp = 0.86 + 0.24 * breath_glow;

        float3 out_rgb = float3(0.0, 0.0, 0.0);
        float out_a = 0.0;

        if (!is_front) {
            if (body_mask > 0.001) {
                float vapor = 0.5 + 0.5 * sin(local.y * 4.2 - time * 0.85 + sin(local.x * 3.6 + time * 0.55) * 1.1);
                float3 media_col = lerp(grey_base, grey_mist, 0.30 + 0.35 * vapor + 0.25 * edge_zone);
                float body_a = body_mask * (is_dark ? 0.34 : 0.38) * (0.72 + 0.28 * edge_zone);
                out_rgb = media_col * body_a;
                out_a = body_a;
            }
            float outer_wisp = exp(-max(radial - 0.94, 0.0) / (0.16 + 0.06 * comet))
                * smoothstep(0.70, 1.02, radial)
                * (0.26 + 0.20 * comet)
                * breath_amp;
            float back_rim = fx_dream_bell((radial - 0.99) / 0.14) * (0.18 + 0.16 * comet) * breath_amp;
            float3 halo_tint = lerp(grey_mist, grey_rim, is_dark ? (0.45 + 0.35 * comet) : (0.25 + 0.30 * comet));
            float glow_a = clamp(outer_wisp + back_rim, 0.0, 0.62) * (is_dark ? 0.85 : 0.72);
            out_rgb += halo_tint * glow_a * (1.0 - out_a * 0.45);
            out_a = saturate(out_a + glow_a * (1.0 - out_a));
        } else {
            if (body_mask > 0.001) {
                float sweep_p = frac(time / 4.0);
                float sweep_pos = -0.24 + sweep_p * 1.48;
                float axis = local.y * 0.86 + local.x * 0.18;
                float wave_x = sin(local.x * 4.8 + time * 1.2) * 0.025;
                float sd = (axis - sweep_pos) - wave_x;
                float sweep_band = exp(-sd * sd * 24.0) * sin(sweep_p * PI);
                float fresnel = pow(max(saturate(radial), 1e-5), 2.8);

                float2 sp1 = (ep - float2(-0.38, -0.44)) * float2(1.25, 2.5);
                float spec_main = exp(-dot(sp1, sp1) * 9.5);
                float2 sp2 = (ep - float2(0.38, 0.42)) * float2(1.6, 1.9);
                float spec_rim = exp(-dot(sp2, sp2) * 14.0);
                float spec = (spec_main * 0.24 + spec_rim * 0.12) * (0.90 + 0.16 * breath_glow) * (1.0 - edge_zone * 0.40);

                float veil_a = body_mask * clamp(0.05 + fresnel * (is_dark ? 0.22 : 0.18) + sweep_band * (is_dark ? 0.18 : 0.15) + spec, 0.0, 0.42);
                float3 veil_col = lerp(grey_mist, grey_rim, clamp(fresnel * 0.55 + sweep_band * 0.65, 0.0, 1.0));
                veil_col = lerp(veil_col, grey_spec, saturate(spec * 2.2));
                out_rgb = veil_col * veil_a;
                out_a = veil_a;
            }
            float rim_mist = fx_dream_bell((radial - 0.99) / (0.095 + 0.035 * comet)) * (0.28 + 0.34 * comet) * breath_amp;
            float3 rim_tint = lerp(grey_rim, grey_spec, clamp(comet * 0.50, 0.0, 0.72));
            float rim_a = clamp(rim_mist, 0.0, 0.64) * (is_dark ? 0.86 : 0.70);
            out_rgb += rim_tint * rim_a * (1.0 - out_a * 0.35);
            out_a = saturate(out_a + rim_a * (1.0 - out_a));
        }

        float scale_a = outer_extinct * saturate(amount);
        out_rgb *= scale_a;
        out_a *= scale_a;
        return float4(min(out_rgb, float3(out_a, out_a, out_a)), out_a);
    }

    // 气泡本身的有机呼吸节律 + 文字撑开张力波 + 粒子射出轻柔联动微振
    float breath_phase = sin(time * 1.48);
    float breath_glow = 0.5 + 0.5 * breath_phase;
    float breath_wave = 0.024 * breath_phase
        + 0.010 * sin(time * 2.25 + ang * 2.0)
        + 0.005 * cos(time * 0.95 - ang * 3.0);
    float strain_wave = strain * 0.022 * sin(ep.x * 5.2 - time * 5.8) * (1.0 - ex2 * 0.5);

    float kick = saturate(c1.a);
    float kick_x = clamp(c2.a, -1.0, 1.0);
    float dx_k = ep.x - kick_x;
    float local_focus = exp(-(dx_k * dx_k) * 2.2) * (0.45 + 0.55 * saturate(ep.y * 0.5 + 0.5));
    float kick_ripple = kick * (0.011 + 0.014 * local_focus) * (
        0.55 * sin(ang * 3.0 + time * 6.2 - kick_x * 2.0)
        + 0.30 * sin(ang * 5.0 - time * 8.5 + 1.1)
        + 0.15 * sin(ang * 7.0 + time * 11.0));
    float dissolve_wave = 0.011 * (
        0.60 * sin(ang * 4.0 + time * 1.15)
        + 0.40 * cos(ang * 6.0 - time * 0.90 + 0.7));

    float radial = 1.0 + (raw_sdf / norm_scale) - breath_wave + strain_wave + kick_ripple + dissolve_wave;
    float r2 = clamp(dot(ep, ep), 0.0, 1.5);

    float edge_zone = smoothstep(0.54, 1.02, radial);
    float body_mask = 1.0 - smoothstep(0.86, 1.06, radial);

    float3 out_rgb = float3(0.0, 0.0, 0.0);
    float out_a = 0.0;

    if (body_mask > 0.001) {
        float2 local = ep * 0.5 + 0.5;
        float3 dream_bg = fx_dream_palette(arc * 0.5 + time * 0.10 + kick * 0.06, c0.rgb, c1.rgb, c2.rgb, is_dark);
        float3 media_col = lerp(c0.rgb, dream_bg, (is_dark ? 0.12 : 0.095) + 0.21 * edge_zone);

        // 老式 CRT 荧光玻璃扫描线与中心凸面穹顶亮斑（145% 强度 + 随呼吸轻缓起伏）
        float crt_k = saturate(crt_amt);
        if (crt_k > 0.01) {
            float scan = 0.5 + 0.5 * sin(pos.y * 2.25 + time * 4.2);
            float fine_scan = 0.5 + 0.5 * sin(pos.y * 4.5);
            float dome_glow = (1.0 - saturate(r2 * 0.75)) * (0.058 + 0.016 * breath_glow) * crt_k;
            float scan_mod = ((scan - 0.5) * 0.82 + (fine_scan - 0.5) * 0.18) * (is_dark ? 0.080 : 0.044) * crt_k * (1.0 - edge_zone * 0.48);
            media_col = saturate(media_col + float3(dome_glow, dome_glow, dome_glow) + c1.rgb * scan_mod);
        }

        float sweep_p = frac(time / 3.4);
        float sweep_pos = -0.24 + sweep_p * 1.48;
        float axis = local.y * 0.86 + local.x * 0.18;
        float wave_x = sin(local.x * 5.0 + time * 1.4) * (0.026 + 0.010 * kick);
        float sd = (axis - sweep_pos) - wave_x;
        float sweep_band = exp(-sd * sd * 28.0) * sin(sweep_p * PI);
        float3 irid = fx_dream_vivid(fx_dream_palette(arc - time * 0.20, c0.rgb, c1.rgb, c2.rgb, is_dark), is_dark ? 1.48 : 1.30);

        float fresnel = pow(max(saturate(radial), 1e-5), 2.5);
        float irid_mix = clamp(fresnel * (is_dark ? 0.31 : 0.24) + sweep_band * (is_dark ? 0.15 : 0.11) + (kick * 0.08 * local_focus) + strain * 0.10, 0.0, 0.50);
        media_col = lerp(media_col, irid, irid_mix);

        float2 spec_pos = ep - float2(-0.40, -0.42);
        float2 sp1 = spec_pos * float2(1.2, 2.4);
        float spec_main = exp(-dot(sp1, sp1) * 9.0);
        float2 spec_pos2 = ep - float2(0.40, 0.40);
        float2 sp2 = spec_pos2 * float2(1.6, 1.8);
        float spec_rim = exp(-dot(sp2, sp2) * 14.0);
        float spec_gain = (is_dark ? 0.92 : 0.78) * (0.90 + 0.18 * breath_glow);
        media_col += float3(1.0, 0.99, 0.97) * (spec_main * 0.28 + spec_rim * 0.14) * spec_gain * (1.0 - edge_zone * 0.45);

        float body_a = body_mask * (is_dark ? 0.86 : 0.88);
        out_rgb = media_col * body_a;
        out_a = body_a;
    }

    float3 raw_halo = fx_dream_vivid(fx_dream_palette(arc - time * 0.24, c0.rgb, c1.rgb, c2.rgb, is_dark), is_dark ? 1.55 : 1.34);
    float3 neutral_mist = is_dark ? float3(0.86, 0.87, 0.90) : float3(0.95, 0.95, 0.97);
    float3 halo_col = lerp(neutral_mist, raw_halo, 0.72);
    float comet1 = pow(max(0.5 + 0.5 * sin(ang - time * 1.8), 1e-5), 4.2);
    float comet2 = pow(max(0.5 + 0.5 * sin(ang - time * 1.8 + PI * 0.94), 1e-5), 3.8);
    float comet = clamp(comet1 * 0.9 + comet2 * 0.7 + hover * 0.30 + kick * 0.32 * local_focus + strain * 0.48, 0.0, 1.5);
    float3 rim_tint = lerp(halo_col, float3(1.0, 0.99, 0.96), clamp(comet * 0.42, 0.0, 0.72));

    float breath_amp = 0.86 + 0.28 * breath_glow;
    float rim_mist = fx_dream_bell((radial - 0.99) / (0.11 + 0.04 * comet)) * (0.27 + 0.34 * comet) * (0.85 + 0.24 * hover) * breath_amp;
    float outer_wisp = exp(-max(radial - 0.96, 0.0) / (0.14 + 0.09 * comet))
        * smoothstep(0.76, 1.02, radial)
        * (0.16 + 0.21 * comet)
        * breath_amp;

    float glow_a = clamp(rim_mist + outer_wisp, 0.0, 0.74) * (is_dark ? 0.88 : 0.67);
    out_rgb += rim_tint * glow_a * (1.0 - out_a * 0.45);
    out_a = saturate(out_a + glow_a * (1.0 - out_a));

    float scale_a = outer_extinct * saturate(amount);
    out_rgb *= scale_a;
    out_a *= scale_a;
    return float4(min(out_rgb, float3(out_a, out_a, out_a)), out_a);
}

float4 fx_fragment(FxVertexOutput input): SV_Target {
    // 局部圆角的 SDF 与它在屏幕上的梯度：导数先于任何丢弃求
    float2 half_size = fx_rect.zw * 0.5;
    float2 center_to_point = input.local - (fx_rect.xy + half_size);
    float radius = fx_style.x;
    float sdf = shaped_corner_sdf(abs(center_to_point) - half_size + radius, radius, corner_exponent(fx_style.y));
    float gradient = max(length(float2(ddx(sdf), ddy(sdf))), 1e-4);
    float2 pt_step = max(fwidth(input.local), float2(0.05, 0.05));
    int mode = int(fx_style.w + 0.5);
    float coverage = (mode == 5 || mode == 7 || mode == 8 || mode == 9) ? 1.0 : saturate(0.5 - sdf / gradient);

    float2 p = input.position.xy;
    if (p.x < fx_clip.x || p.y < fx_clip.y || p.x >= fx_clip.z || p.y >= fx_clip.w || coverage <= 0.0) {
        discard;
    }

    float2 uv = (input.local - fx_rect.xy) / max(fx_rect.zw, float2(1e-3, 1e-3));
    float aspect = fx_rect.z / max(fx_rect.w, 1e-3);
    float phase = fx_params.x;
    float time = fx_params.y;
    float seed = frac(fx_params.z);
    float amount = fx_params.w;
    // 仅多彩/负片/溶解读取帧拷贝，棱镜扫光、字符场与梦幻泡影零纹理读带宽
    float4 under = (mode == 2 || mode == 3 || mode == 4) ? t_sprite.Load(int3(int2(p), 0)) : float4(0.0, 0.0, 0.0, 0.0);
    float4 color = float4(0.0, 0.0, 0.0, 0.0);
    if (mode == 0) {
        color = fx_foil(uv, aspect, phase, seed, amount, fx_colors[0], fx_colors[1]);
    } else if (mode == 1) {
        color = fx_holo(uv, aspect, phase, seed, amount, fx_colors[0]);
    } else if (mode == 2) {
        color = fx_poly(uv, aspect, phase, seed, amount, under);
    } else if (mode == 3) {
        color = fx_negative(uv, aspect, phase, amount, under, fx_colors[0], fx_colors[1]);
    } else if (mode == 4) {
        color = fx_dissolve(input.local, fx_rect, uv, seed, amount, under, fx_colors[0], fx_colors[1]);
    } else if (mode == 5) {
        color = fx_flame(input.local, fx_rect, sdf, time, seed, amount, fx_colors[0], fx_colors[1], fx_colors[2]);
    } else if (mode == 7) {
        color = fx_prism_sweep(uv, phase, time, amount);
    } else if (mode == 8) {
        color = fx_glyph_field(uv, fx_rect.zw, time, amount, phase, fx_params.z, fx_colors[0], fx_colors[1], fx_colors[2], pt_step);
    } else if (mode == 9) {
        color = fx_dream_bubble(uv, fx_rect.zw, time, phase, fx_params.z, amount, fx_colors[0], fx_colors[1], fx_colors[2]);
    }
    return color * (coverage * fx_style.z * fx_mask_alpha(p));
}
