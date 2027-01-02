// [cell] 浮卡贴边流光（PaintEdgeAura）的 DirectX 11 着色器，shaders.metal 的同名一节逐式移植。
// iOS CCAura 的 tone、accent、vivid 三个色核照搬；圆角矩形距离场两侧一道跑马灯光带，波前扫过之后才亮；一到两圈波前从 origin 扩出。
// 一枚一个四顶点的三角带，盖住卡框外扩 outset 的一圈；光在外沿前淡尽。片元坐标同为像素中心，所以逐像素与 Metal 同值。
// 结构与 directx_renderer/edge_aura.rs 的 EdgeAuraFrame、gpui scene.rs 的 EdgeAura 逐字段同布局。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

struct EdgeAuraUniform {
    float4 card;      // 卡宽 · 高（点）· 卡角半径（点）· 每点的设备像素
    float4 rim;       // 外扩 · 光带宽（点）· 贴边光强度 · 提饱和倍数
    float4 wave;      // 波前圆心 xy（卡的点）· 首圈半径 · 波前带宽（点）
    float4 beat;      // 圈数 · 两圈半径之差（点）· 波前强度 · 流光相位（弧度）
    float4 tones[5];  // mist · sky · pink · mint · gold
    float4 view;      // 图元视口（设备像素）x · y · 宽 · 高
    float4 clip_rect; // 裁剪框 x0 · y0 · x1 · y1
    float4 frame;     // 帧宽 · 帧高 · 透明度 · 留空
};

cbuffer EdgeAuraBuffer: register(b2) {
    EdgeAuraUniform u;
};

static const float EDGE_AURA_PI = 3.14159265;
static const float3 EDGE_AURA_LUMA = float3(0.2126, 0.7152, 0.0722);

struct EdgeAuraVertexOutput {
    float4 position: SV_Position;
};

float edge_aura_soft(float x) {
    float s = saturate(x);
    return s * s * (3.0 - 2.0 * s);
}

/// 三色点缀轮转：粉 → 绿 → 黄（CCAura accent）
float3 edge_aura_accent(float k, float3 pink, float3 mint, float3 gold) {
    k = frac(k) * 3.0;
    return k < 1.0 ? lerp(pink, mint, edge_aura_soft(k))
                   : (k < 2.0 ? lerp(mint, gold, edge_aura_soft(k - 1.0)) : lerp(gold, pink, edge_aura_soft(k - 2.0)));
}

/// 提饱和（CCAura vivid）
float3 edge_aura_vivid(float3 c, float amount) {
    return saturate(lerp(dot(c, EDGE_AURA_LUMA).xxx, c, amount));
}

/// 一圈色：灰与天青来回过渡，一小段弧掠过粉、绿、黄（CCAura tone）
float3 edge_aura_tone(float angle, float time) {
    float3 base = lerp(u.tones[0].rgb, u.tones[1].rgb, 0.5 + 0.5 * sin(angle));
    float w = pow(max(sin(angle * 0.5 + time * 0.37), 0.0), 18.0);
    return lerp(base, edge_aura_accent(time * 0.05 + angle / (2.0 * EDGE_AURA_PI), u.tones[2].rgb, u.tones[3].rgb, u.tones[4].rgb), w * 0.8);
}

/// 圆角矩形的有符号距离：里负外正
float edge_aura_rrect(float2 p, float2 half_size, float radius) {
    float r = min(radius, min(half_size.x, half_size.y));
    float2 q = abs(p) - half_size + r;
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
}

EdgeAuraVertexOutput edge_aura_vertex(uint vid: SV_VertexID) {
    float2 corner = float2(float(vid & 1u), float(vid >> 1));
    float2 pixel = u.view.xy + corner * u.view.zw;
    EdgeAuraVertexOutput o;
    o.position = float4(pixel.x / u.frame.x * 2.0 - 1.0, 1.0 - pixel.y / u.frame.y * 2.0, 0.0, 1.0);
    return o;
}

float4 edge_aura_fragment(EdgeAuraVertexOutput input): SV_Target {
    float2 pixel = input.position.xy;
    if (pixel.x < u.clip_rect.x || pixel.y < u.clip_rect.y || pixel.x >= u.clip_rect.z || pixel.y >= u.clip_rect.w) {
        discard;
    }
    float scale = max(u.card.w, 1e-3);
    float outset = max(u.rim.x, 1e-3);
    float2 local = (pixel - u.view.xy) / scale - outset;
    float2 half_size = u.card.xy * 0.5;
    float2 c = local - half_size;
    float sd = edge_aura_rrect(c, half_size, u.card.z);
    // 外扩带的外沿前淡尽
    float spill = 1.0 - smoothstep(outset * 0.45, outset, sd);
    if (spill <= 0.0) {
        discard;
    }

    float time = u.beat.w;
    float vivid = u.rim.w;
    int rings = int(u.beat.x + 0.5);
    float2 away = local - u.wave.xy;
    float dist = length(away);
    float width = max(u.wave.w, 1e-3);

    // 一、贴边光：波前扫过之后留一圈，色沿边轮转、随相位流动
    float swept = rings > 0 ? smoothstep(u.wave.z + width, u.wave.z - width, dist) : 1.0;
    float band = max(u.rim.y, 1e-3);
    float glow = sd < 0.0 ? exp(sd / band) : exp(-sd / (band * 0.5));
    float edge_line = exp(-sd * sd / 1.2);
    float along = atan2(c.y, c.x);
    float3 rim_tint = edge_aura_vivid(edge_aura_tone(along * 2.0 + time, time), vivid);
    float rim_alpha = saturate(glow * 0.85 + edge_line * 0.35) * u.rim.z * swept * spill;
    float3 rim_color = lerp(rim_tint, float3(1.0, 1.0, 1.0), edge_line * 0.4);
    float4 color = float4(rim_color * rim_alpha, rim_alpha);

    // 二、波前：前沿一线淡白，身后拖一段提了饱和的色；第二圈弱一些
    float strength = u.beat.z * spill;
    if (rings > 0 && strength > 0.0) {
        float2 dir = dist > 0.001 ? away / dist : float2(0.0, 0.0);
        float3 wave_tint = edge_aura_vivid(edge_aura_tone(atan2(dir.y, dir.x) * 2.0 + time, time), vivid * 0.75);
        float trail = 0.0;
        float lead = 0.0;
        [unroll] for (int i = 0; i < 2; i++) {
            float front = u.wave.z - float(i) * u.beat.y;
            if (i < rings && front > 0.0) {
                float k = i == 0 ? 1.0 : 0.6;
                float x = (dist - front) / width;
                float body = (x > -1.0 && x < 0.0) ? sin((x + 1.0) * EDGE_AURA_PI) : 0.0;
                float tail = (x > -1.6 && x < 0.0) ? exp(x * 2.4) : 0.0;
                trail += (tail * 0.32 + body * 0.18) * k;
                lead += exp(-abs(x) * 30.0) * 0.28 * k;
            }
        }
        float wa = saturate(trail * strength);
        color = float4(wave_tint * wa, wa) + color * (1.0 - wa);
        float la = saturate(lead * strength);
        color = float4(la, la, la, la) + color * (1.0 - la);
    }

    return color * saturate(u.frame.z);
}
