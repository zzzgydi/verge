// [bees] GPU 粒子（PaintParticles）的 DirectX 11 着色器，shaders.metal 的同名一节逐式移植。
// 一粒一个实例，6 个单位顶点铺一条沿运动方向的细长四边形。位置不在缓冲里：按 爆内时刻 − 生时 现算。
// 头 = 起点 + 初速 × travel(t) + 恒力 × fall(t)，尾取 t − 拖尾时长 的同一式：拖尾是真运动模糊，减速时收短，受力时弯成抛物。
// fall 是 x'' = g − k·x' 的解析解：(t − travel) / k，k 近 0 时 t²/2。线宽随寿命从 线宽 收到 线宽 × 尾端线宽比。
// 片元：横向是软边的芯加一圈淡晕，纵向从尾到头由淡到亮，头上再叠一团高斯辉光。输出预乘色。裁剪走 SV_ClipDistance。
// 形态 9 是播种方像素（Agent 正文播种成字）：顶点把拖尾封顶在 SEED_TRAIL_SIDES 个边长，片元画实心方块加几枚递淡递小的残影方块；形态 10 是思考反向方像素。
// 结构与 directx_renderer/particles.rs 的 ParticleUniform、gpui scene.rs 的 Particle 逐字段同布局。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

struct Particle {
    float4 motion; // 起点 x · y · 初速 x · y
    float4 timing; // 生时 · 寿命 · 拖尾时长 · 线宽
    float4 color;  // 预乘 RGBA
    float4 shape;  // 阻尼 · 辉光半径 · 辉光强度 · 淡出起点
    float4 force;  // 恒力加速度 x · y · 形态编号（0 光痕，1 方像素，2..8 ASCII，9 播种方像素，10 思考反向方像素）· 尾端线宽比（0 即 1）
};

cbuffer ParticleUniform: register(b2) {
    float4 particle_rotation_scale; // 行主序 2×2：m00 · m01 · m10 · m11
    float4 particle_translation;    // 平移 x · y · 爆内时刻 · 透明度
    float4 particle_clip;           // 裁剪框（设备像素）x · y · 宽 · 高
    float4 particle_viewport;       // 帧宽 · 帧高 · 留空 · 留空
};

StructuredBuffer<Particle> particles: register(t1);

// 与 Metal 的 unit_vertices 同序：两个三角形铺满单位方
static const float2 PARTICLE_UNIT_VERTICES[6] = {
    float2(0.0, 0.0), float2(1.0, 0.0), float2(0.0, 1.0),
    float2(0.0, 1.0), float2(1.0, 0.0), float2(1.0, 1.0),
};

struct ParticleVertexOutput {
    float4 position: SV_Position;
    nointerpolation float4 color: COLOR;
    float2 local: TEXCOORD0;                // 沿轴距尾端 · 横向（设备像素）
    float2 head_px: TEXCOORD2;              // 相对粒子头部的屏幕轴对齐偏移（设备像素，供方像素与正立 ASCII 微字形使用）
    nointerpolation float4 dims: TEXCOORD1; // 光痕长 · 半线宽（<0 启用 ASCII 孢子/方像素态）· 辉光半径 · 辉光强度
    nointerpolation float2 meta: TEXCOORD3; // 寿命分数 life · 形态编号 mode（0 光痕，1 方像素，2..8 5×5 ASCII 微字形变方种，9 播种，10 思考）
    float4 clip_distance: SV_ClipDistance;
};

struct ParticleFragmentInput {
    float4 position: SV_Position;
    nointerpolation float4 color: COLOR;
    float2 local: TEXCOORD0;
    float2 head_px: TEXCOORD2;
    nointerpolation float4 dims: TEXCOORD1;
    nointerpolation float2 meta: TEXCOORD3;
};

// 7 枚 5×5 正立 ASCII 播种微字形（bit = y*5+x：+ · x · * · # · : · o · /），与 shaders.metal 逐位同构
static const uint kParticleAscii[7] = {
    0x0427C84u, // +
    0x1151151u, // x
    0x1577DD5u, // *
    0x0AFABEAu, // #
    0x04701C4u, // :
    0x0E8C62Eu, // o
    0x0119998u, // /
};

float particle_ascii_cov(int idx, float2 head_px, float hw) {
    float side = max(hw * 2.0, 1.0);
    float2 u = head_px / side + 0.5;
    if (u.x < 0.0 || u.x > 1.0 || u.y < 0.0 || u.y > 1.0) {
        return 0.0;
    }
    float2 g = u * 5.0;
    int gx = clamp((int)floor(g.x), 0, 4);
    int gy = clamp((int)floor(g.y), 0, 4);
    uint mask = kParticleAscii[clamp(idx, 0, 6)];
    float bit = (float)((mask >> (uint)(gy * 5 + gx)) & 1u);
    if (bit < 0.5) {
        return 0.0;
    }
    float2 f = abs(frac(g) - 0.5);
    float edge = 1.0 - smoothstep(0.42, 0.52, max(f.x, f.y));
    return edge;
}

// 播种方像素（mode 9）的拖尾上限：自身边长的倍数。与 shaders.metal、scene.rs 的 Particle::SEED_TRAIL_SIDES 同值
static const float SEED_TRAIL_SIDES = 4.0;

float particle_travel(float t, float drag) {
    return drag > 0.0 ? (1.0 - exp(-drag * t)) / drag : t;
}

// 与 scene.rs 的 fall 同式，阈值同 FALL_DRAG_FLOOR
float particle_fall(float t, float drag) {
    return drag > 1e-3 ? (t - particle_travel(t, drag)) / drag : 0.5 * t * t;
}

float2 particle_at(Particle p, float t) {
    return p.motion.xy + p.motion.zw * particle_travel(t, p.shape.x) + p.force.xy * particle_fall(t, p.shape.x);
}

float2 particle_transform(float2 p) {
    return float2(dot(particle_rotation_scale.xy, p), dot(particle_rotation_scale.zw, p)) + particle_translation.xy;
}

ParticleVertexOutput particle_vertex(uint unit_vertex_id: SV_VertexID, uint instance_id: SV_InstanceID) {
    Particle p = particles[instance_id];
    ParticleVertexOutput output;
    float t = particle_translation.z - p.timing.x;
    if (t < 0.0 || t > p.timing.y) {
        // 不在寿命里：六个顶点落在同一点，零面积
        output.position = float4(-2.0, -2.0, 0.0, 1.0);
        output.color = (float4)0;
        output.local = (float2)0;
        output.head_px = (float2)0;
        output.dims = (float4)0;
        output.meta = (float2)0;
        output.clip_distance = float4(-1.0, -1.0, -1.0, -1.0);
        return output;
    }
    float2 head = particle_transform(particle_at(p, t));
    float2 tail = particle_transform(particle_at(p, max(t - p.timing.z, 0.0)));
    float scale = sqrt(abs(particle_rotation_scale.x * particle_rotation_scale.w - particle_rotation_scale.y * particle_rotation_scale.z));
    float life = t / max(p.timing.y, 0.001);
    float size_end = p.force.w > 0.0 ? p.force.w : 1.0;
    float half_width = max(0.5 * p.timing.w * lerp(1.0, size_end, life) * scale, 0.35);
    float glow = p.shape.y * scale;
    float mode = p.force.z > 0.0 ? floor(p.force.z + 0.5) : 0.0;

    float2 axis = head - tail;
    float len = length(axis);
    // 播种方像素（mode 9/10）：拖尾至多 SEED_TRAIL_SIDES 个自身边长，快粒子也只拖短短一截残影，不画长线
    float seed_cap = SEED_TRAIL_SIDES * 2.0 * half_width;
    if (mode > 8.5 && len > seed_cap) {
        tail = head - axis * (seed_cap / len);
        axis = head - tail;
        len = seed_cap;
    }
    float2 velocity = float2(dot(particle_rotation_scale.xy, p.motion.zw), dot(particle_rotation_scale.zw, p.motion.zw));
    float2 dir = len > 0.001 ? axis / len : (length(velocity) > 0.001 ? normalize(velocity) : float2(1.0, 0.0));
    float2 normal = float2(-dir.y, dir.x);
    // 四边形外扩：软边与晕要 3 倍半线宽，头上要辉光半径
    // 播种方像素只有实心方块与贴身的晕：外扩收到方块半对角与晕的可见半径，填充约省六成
    float pad = (mode > 8.5 ? max(half_width * 1.42, glow * 1.8) : max(half_width * 3.0, glow)) + 1.0;
    float2 uv = PARTICLE_UNIT_VERTICES[unit_vertex_id];
    float along = lerp(-pad, len + pad, uv.x);
    float across = lerp(-pad, pad, uv.y);
    float2 xy = tail + dir * along + normal * across;

    // shape.w 是淡出的起点（寿命的分数），0 即缺省 0.55
    float fade_from = p.shape.w > 0.0 ? p.shape.w : 0.55;
    float fade = smoothstep(0.0, 0.06, life) * (1.0 - smoothstep(fade_from, 1.0, life));
    float signed_hw = mode > 0.5 ? -half_width : half_width;
    output.position = float4(xy / particle_viewport.xy * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    output.color = p.color * fade * particle_translation.w;
    output.local = float2(along, across);
    output.head_px = xy - head;
    output.dims = float4(len, signed_hw, glow, p.shape.z);
    output.meta = float2(life, mode);
    output.clip_distance = float4(
        xy.x - particle_clip.x,
        particle_clip.x + particle_clip.z - xy.x,
        xy.y - particle_clip.y,
        particle_clip.y + particle_clip.w - xy.y);
    return output;
}

float4 particle_fragment(ParticleFragmentInput input): SV_Target {
    float len = input.dims.x;
    float raw_hw = input.dims.y;
    float glow = input.dims.z;
    float s = input.local.x;
    float d = abs(input.local.y);
    if (raw_hw < 0.0) {
        // ASCII 播种粒子态（force.z > 0）：mode==1 为正立锐利方像素，mode>=2 为 5×5 正立 ASCII 字符起飞并在中后段凝聚为方像素种，与 shaders.metal 逐式同构
        float hw = -raw_hw;
        float life = input.meta.x;
        int mode = (int)(input.meta.y + 0.5);
        float2 hp = input.head_px;
        float box_d = max(abs(hp.x), abs(hp.y));
        if (mode == 9 || mode == 10) {
            // 播种方像素：正立实心方块与残影方块；mode 10 随寿命从气泡彩色平滑退饱和为 ASCII 灰
            float core9 = 1.0 - smoothstep(hw - 0.5, hw + 0.5, box_d);
            float side = 2.0 * hw;
            float back = len - s;
            float slot = floor(back / side + 0.5);
            float ghost_k = saturate(1.0 - slot / (SEED_TRAIL_SIDES + 1.0));
            float gw = hw * lerp(0.45, 0.9, ghost_k);
            float cell = max(abs(back - slot * side), d);
            float ghost = (1.0 - smoothstep(gw - 0.5, gw + 0.5, cell)) * ghost_k * ghost_k * 0.55 * step(0.5, slot) * step(back, len + 0.5);
            float halo = glow > 0.0 ? exp(-dot(hp, hp) / max(glow * glow, 1.0) * 2.0) * input.dims.w : 0.0;
            float4 col = input.color;
            if (mode == 10) {
                float a = max(col.a, 1e-5);
                float3 rgb = col.rgb / a;
                float luma = dot(rgb, float3(0.299, 0.587, 0.114));
                float ash_v = lerp(luma, 0.50, 0.42);
                float3 blended = lerp(rgb, float3(ash_v, ash_v, ash_v), smoothstep(0.16, 0.86, life));
                col = float4(blended * col.a, col.a);
            }
            return col * saturate(max(core9, ghost) + halo * (1.0 - core9));
        }
        float core;
        if (mode >= 2) {
            float morph = smoothstep(0.42, 0.78, life);
            float glyph_cov = particle_ascii_cov(mode - 2, hp, hw);
            float seed_hw = max(hw * 0.58, 0.9);
            float seed_cov = 1.0 - smoothstep(seed_hw - 0.5, seed_hw + 0.5, box_d);
            core = lerp(glyph_cov, seed_cov, morph);
        } else {
            core = 1.0 - smoothstep(hw - 0.5, hw + 0.5, box_d);
        }
        float ds = s < 0.0 ? -s : (s > len ? s - len : 0.0);
        float wake_d = length(float2(ds, d));
        float k = len > 0.001 ? saturate(s / len) : 0.0;
        float wake_w = mode >= 2 ? hw * 0.55 : hw * 0.95;
        float wake = (1.0 - smoothstep(wake_w * 0.4, wake_w * 1.15, wake_d)) * (k * k * k) * 0.46;
        float land_flash = smoothstep(0.76, 0.90, life) * (1.0 - smoothstep(0.90, 1.0, life));
        float head = glow > 0.0 ? exp(-dot(hp, hp) / max(glow * glow, 1.0) * 2.0) * input.dims.w * (1.0 + 0.55 * land_flash) : 0.0;
        float a = saturate(max(core, wake) + head * (1.0 - core * 0.55));
        return input.color * a;
    }
    float half_width = raw_hw;
    // 到光痕中轴线段的距离：两端是圆头
    float ds = s < 0.0 ? -s : (s > len ? s - len : 0.0);
    float dist = length(float2(ds, d));
    float core = 1.0 - smoothstep(half_width - 0.5, half_width + 0.5, dist);
    float halo = exp(-dist * dist / max(half_width * half_width * 4.0, 0.25)) * 0.45;
    // 纵向：尾淡头亮，二次曲线
    float k = len > 0.001 ? saturate(s / len) : 1.0;
    float body = (core + halo) * (0.08 + 0.92 * k * k);
    float2 to_head = float2(s - len, d);
    float head = glow > 0.0 ? exp(-dot(to_head, to_head) / (glow * glow) * 2.5) * input.dims.w : 0.0;
    float a = saturate(body + head);
    return input.color * a;
}
