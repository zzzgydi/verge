// [cell] 粉尘溶解（PaintDust）的 DirectX 11 着色器，shaders.metal 的 dust_quad 一节逐式移植。
// 与 iOS CCDust.metal 同构：无状态解析式实例四边形（4 顶点 × cols*rows），零可变粒子 VBO；
// 片元按整数纹素坐标 Load 挂在 t0 的紧凑截帧纹理，输出预乘色。
// 结构与 gpui scene.rs 的 DustUniform 逐字段同布局（8 个 float4 = 128 字节）。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

Texture2D<float4> t_dust: register(t0);

cbuffer DustBuffer: register(b2) {
    float4 dust_rect;         // 截取区原点 x · y · 宽 · 高（逻辑像素）
    float4 dust_clip;         // 裁剪框 x0 · y0 · x1 · y1（设备像素）
    float4 dust_view;         // 视口宽 · 高（设备像素）· scale_factor · opacity
    uint4 dust_grid;          // cols · rows · seed · pad
    float4 dust_timing;       // phase · sweep · sweep_window · time_scale
    float4 dust_motion;       // speed_min · speed_max · speed_scale · gravity（删除向上为正）
    float4 dust_life;         // life_min · life_max · fade · pad
    float4 dust_corner_radii; // tl · tr · br · bl（逻辑像素）
};

struct DustQuadOut {
    float4 position: SV_Position;
    float2 uv: TEXCOORD0;
    float alpha: TEXCOORD1;
};

uint dust_pcg(uint v) {
    uint state = v * 747796405u + 2891336453u;
    uint word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

float dust_tau(float phase, float x, float sweep, float win, float ts) {
    float inv1w = 1.0 / (1.0 + win);
    float t_start = sweep * x * inv1w;
    if (phase <= t_start) {
        return 0.0;
    }
    float t_ramp = sweep * win * inv1w;
    float t_end = t_start + t_ramp;
    if (phase < t_end) {
        float du = phase - t_start;
        return ts * (0.5 * du * du / max(t_ramp, 1e-5));
    }
    return ts * (0.5 * t_ramp + (phase - t_end));
}

DustQuadOut dust_quad_vertex(uint vid: SV_VertexID, uint iid: SV_InstanceID) {
    DustQuadOut o;
    uint cols = max(dust_grid.x, 1u);
    uint rows = max(dust_grid.y, 1u);
    uint col = iid % cols;
    uint row = iid / cols;

    float2 rect_size = dust_rect.zw;
    float2 cell_sz = rect_size / float2(float(cols), float(rows));
    float2 p_local = (float2(float(col), float(row)) + 0.5) * cell_sz;

    // 圆角外背景粒在顶点阶段剔除，避免气泡/卡片四角带出聊天底色
    float2 half_sz = rect_size * 0.5;
    float4 cr = dust_corner_radii;
    float r = p_local.x < half_sz.x ? (p_local.y < half_sz.y ? cr.x : cr.w)
                                    : (p_local.y < half_sz.y ? cr.y : cr.z);
    r = min(r, min(half_sz.x, half_sz.y));
    if (r > 0.0) {
        float2 q = abs(p_local - half_sz) - (half_sz - r);
        float sdf = length(max(q, float2(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
        if (sdf > 0.25) {
            o.position = float4(-2.0, -2.0, 0.0, 1.0);
            o.uv = float2(0.0, 0.0);
            o.alpha = 0.0;
            return o;
        }
    }

    uint h0 = dust_pcg(iid ^ dust_grid.z);
    uint h1 = dust_pcg(h0 ^ 0x9E3779B9u);
    uint h2 = dust_pcg(h1 ^ 0x85EBCA6Bu);
    float angle = float(h0) * (6.28318530718 / 4294967296.0);
    float spd = lerp(dust_motion.x, dust_motion.y, float(h1) * (1.0 / 4294967296.0)) * dust_motion.z;
    float life0 = lerp(dust_life.x, dust_life.y, float(h2) * (1.0 / 4294967296.0));

    float x = (float(col) + 0.5) / float(cols);
    float tau = dust_tau(dust_timing.x, x, dust_timing.y, dust_timing.z, dust_timing.w);
    float life = life0 - tau;
    if (life <= 0.0) {
        o.position = float4(-2.0, -2.0, 0.0, 1.0);
        o.uv = float2(0.0, 0.0);
        o.alpha = 0.0;
        return o;
    }

    float2 offset = float2(
        cos(angle) * spd * tau,
        sin(angle) * spd * tau - 0.5 * dust_motion.w * tau * tau
    );
    float2 corner = float2(float(vid & 1u), float((vid >> 1u) & 1u));
    float2 pos_logical = dust_rect.xy + (float2(float(col), float(row)) + corner) * cell_sz + offset;
    float2 pos_dev = pos_logical * dust_view.z;
    o.position = float4(
        (pos_dev.x / max(dust_view.x, 1.0)) * 2.0 - 1.0,
        1.0 - (pos_dev.y / max(dust_view.y, 1.0)) * 2.0,
        0.0,
        1.0
    );
    o.uv = (float2(float(col), float(row)) + corner) / float2(float(cols), float(rows));
    o.alpha = clamp(life / max(dust_life.z, 1e-4), 0.0, 1.0) * dust_view.w;
    return o;
}

float4 dust_quad_fragment(DustQuadOut input): SV_Target {
    float2 p = input.position.xy;
    if (p.x < dust_clip.x || p.y < dust_clip.y || p.x > dust_clip.z || p.y > dust_clip.w) {
        discard;
    }
    uint tw = 0u;
    uint th = 0u;
    t_dust.GetDimensions(tw, th);
    if (tw == 0u || th == 0u) {
        discard;
    }
    int2 tc = int2(clamp(input.uv * float2(float(tw), float(th)), float2(0.0, 0.0), float2(float(tw - 1u), float(th - 1u))));
    float4 color = t_dust.Load(int3(tc, 0)) * input.alpha;
    if (color.a < 0.004) {
        discard;
    }
    return color;
}
