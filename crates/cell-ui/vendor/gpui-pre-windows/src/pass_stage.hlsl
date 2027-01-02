// [bees] 通行证舞台（PaintPassStage）的 DirectX 11 着色器，shaders.metal 的同名一节逐式移植。
// 颜色核（梯度噪声的两层域扭曲、OKLab 色带、缎面折光、胶片颗粒、从中央浸染）、粒子的身世与画法、卡身的流体、墨与玻璃逐式照搬。
// 颜色约定与 Metal 相同：帧是 B8G8R8A8_UNORM（非 sRGB 视图），场在着色器里自己做 OKLab → 线性 → sRGB 编码（pass_encode），
// 输出预乘的 sRGB 编码值，管线是预乘 over。不经 alpha_correction（那只给字形）。
// 写法差异：Metal 的 thread uint& 随机态换成 inout；一处两次取随机的构造拆成先 x 后 y 两句，次序与 Metal 的求值一致。
// 坐标：舞台的点，左上原点，y 朝下。结构与 directx_renderer/pass_stage.rs 的 PassStageFrame、gpui scene.rs 的 PassStage 逐字段同布局。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

struct PassStageUniform {
    float4 view;        // 舞台宽 · 高（点）· 每点的设备像素 · 颗粒帧号
    float4 card;        // 卡框 x · y · 宽 · 高（点）
    float4 shake;       // 颤抖位移 xy · 转角 · 卡角半径
    float4 beat;        // 卡的出现 · 缩放 · 流体铺满 · 起吸后的秒
    float4 flight;      // sweep · scatter · skew · flight
    float4 field;       // land · reach · 场的时间 · 浸染进度
    float4 shape;       // 走向 · flow · waves · silk
    float4 seed;        // 种子 xy · 颗粒浓度 · 流体时间
    float4 chip;        // 芯片框（卡的左上原点，点）
    float4 face;        // 芯片不透明度 · 芯片角 · 粒子格边长 · 留空
    uint4 grid;         // 列 · 行 · 种子 · 留空
    float4 ramp[5];     // OKLab 色带
    float4 paper;       // OKLab 页底
    float4 colors[10];  // 流体深 · 中 · 亮 · 亮边 · 卡纸 · 芯片亮 · 浅 · 暗 · 刻线 · 深字
    float4 glitch;      // 老电视：撕裂距离 · RGB 分离 · 拍号 · 留空
    float4 stage;       // 舞台视口（设备像素）x · y · 宽 · 高
    float4 clip_rect;   // 裁剪框 x0 · y0 · x1 · y1
    float4 frame;       // 帧宽 · 帧高 · 透明度 · 留空
};

cbuffer PassStageBuffer: register(b2) {
    PassStageUniform u;
};

static const float PASS_PI = 3.14159265;

/// 舞台的点 → 裁剪空间
float4 pass_to_clip(float2 at) {
    float2 pixel = u.stage.xy + at * u.view.z;
    return float4(pixel.x / u.frame.x * 2.0 - 1.0, 1.0 - pixel.y / u.frame.y * 2.0, 0.0, 1.0);
}

bool pass_clipped(float2 pixel) {
    return pixel.x < u.clip_rect.x || pixel.y < u.clip_rect.y || pixel.x >= u.clip_rect.z || pixel.y >= u.clip_rect.w;
}

// ━━ 颜色核：CCGrainient 的 ccgField ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

float2 pass_hash2(float2 p) {
    float3 q = frac(float3(p.x, p.y, p.x) * float3(0.1031, 0.103, 0.0973));
    q += dot(q, q.yzx + 33.33);
    return frac((q.xx + q.yz) * q.zy) * 2.0 - 1.0;
}

float pass_gradient_noise(float2 p) {
    float2 i = floor(p);
    float2 f = frac(p);
    float2 w = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    float a = dot(pass_hash2(i), f);
    float b = dot(pass_hash2(i + float2(1.0, 0.0)), f - float2(1.0, 0.0));
    float c = dot(pass_hash2(i + float2(0.0, 1.0)), f - float2(0.0, 1.0));
    float d = dot(pass_hash2(i + float2(1.0, 1.0)), f - float2(1.0, 1.0));
    return 0.5 + 0.5 * lerp(lerp(a, b, w.x), lerp(c, d, w.x), w.y);
}

float2 pass_drift(float2 p, float t) {
    float2 w1 = float2(pass_gradient_noise(p * 0.85 + float2(t * 0.11, t * 0.07)),
                       pass_gradient_noise(p * 0.85 + float2(4.1, 1.7) - float2(t * 0.08, t * 0.12)));
    float2 w2 = float2(pass_gradient_noise(p * 1.55 + w1 * 1.8 + float2(1.3, 7.1) + t * 0.05),
                       pass_gradient_noise(p * 1.55 + w1 * 1.8 + float2(6.4, 2.2) - t * 0.06));
    return (w1 - 0.5) * 1.1 + (w2 - 0.5) * 0.55;
}

float pass_coord(float2 p, float2 dir, float extent, float time, float flow, float scale, float2 seed) {
    float2 q = p / scale + float2(-dir.y, dir.x) * time * 0.45;
    float2 w = p + pass_drift(q + seed, time) * flow * scale;
    return dot(w, dir) / extent + 0.5;
}

float3 pass_lab_to_rgb(float3 lab) {
    float l = lab.x + 0.3963377774 * lab.y + 0.2158037573 * lab.z;
    float m = lab.x - 0.1055613458 * lab.y - 0.0638541728 * lab.z;
    float s = lab.x - 0.0894841775 * lab.y - 1.2914855480 * lab.z;
    l = l * l * l;
    m = m * m * m;
    s = s * s * s;
    return float3(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
                  -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
                  -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s);
}

float3 pass_encode(float3 c) {
    c = clamp(c, 0.0, 1.0);
    return lerp(c * 12.92, 1.055 * pow(c, (float3)(1.0 / 2.4)) - 0.055, step(0.0031308, c));
}

/// uv 的 y 朝上（底 0 顶 1），同 iOS 的场纹理。silky 为假时省掉缎面的两次取样
float3 pass_field(float2 uv, bool silky) {
    float aspect = u.view.x / max(u.view.y, 1.0);
    float time = u.field.z;
    float reveal = u.field.w;
    float2 p = (uv - 0.5) * float2(aspect, 1.0);
    float2 dir = float2(sin(u.shape.x), cos(u.shape.x));
    float extent = aspect * abs(dir.x) + abs(dir.y);
    float settle = reveal * reveal * (3.0 - 2.0 * reveal);
    float flow = u.shape.y * settle;
    float scale = u.shape.z;
    float silk = u.shape.w;
    float2 seed = u.seed.xy;

    float raw = pass_coord(p, dir, extent, time, flow, scale, seed);
    float scaled = clamp(raw, 0.0, 1.0) * 4.0;
    int index = min(int(floor(scaled)), 3);
    float3 lab = lerp(u.ramp[index].xyz, u.ramp[index + 1].xyz, smoothstep(0.0, 1.0, scaled - float(index)));

    if (silky) {
        // 缎面：色带位置的梯度当法线，只提亮或压暗褶皱，不改色相走向
        float2 grad = float2(pass_coord(p + float2(0.004, 0.0), dir, extent, time, flow, scale, seed) - raw,
                             pass_coord(p + float2(0.0, 0.004), dir, extent, time, flow, scale, seed) - raw) / 0.004;
        float2 slope = grad * sin(PASS_PI * clamp(raw, 0.0, 1.0)) * silk * 4.0;
        float3 normal = normalize(float3(-slope, 1.0));
        float3 light = normalize(float3(-dir.y, dir.x, 1.2));
        float diffuse = dot(normal, light) - light.z;
        lab = u.ramp[0].xyz + (lab - u.ramp[0].xyz) * (1.0 + (diffuse * 0.35 + max(diffuse, 0.0) * diffuse * 0.6) * silk);
    }

    // 浸染：离中心近的先染上
    lab = lerp(u.paper.xyz, lab, smoothstep(0.0, 1.0, reveal * 1.5 - length(uv - 0.5) * 0.6));
    return pass_encode(pass_lab_to_rgb(lab));
}

// ━━ 一粒的身世：CCPass 的 ccpHome / ccpHeld / ccpLaunch / ccpTarget ━━━━━━━━━━━━━━━━━━━

uint pass_hash(uint v) {
    uint state = v * 747796405u + 2891336453u;
    uint word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

float pass_unit(inout uint state) {
    state = pass_hash(state);
    return float(state) * (1.0 / 4294967296.0);
}

float2 pass_cell() {
    return u.view.xy / float2(float(u.grid.x), float(u.grid.y));
}

float2 pass_home(uint gid) {
    return (float2(float(gid % u.grid.x), float(gid / u.grid.x)) + 0.5) * pass_cell();
}

/// 压在卡下的格子不起飞：留 5 点，颤抖时卡边露不出白
bool pass_held(float2 home) {
    float2 extent = u.card.zw * 0.5;
    float2 q = abs(home - (u.card.xy + extent)) - (extent - 5.0);
    return max(q.x, q.y) < 0.0;
}

/// 起飞时刻：离卡近的先走，吸力像波一样向外传；再顺对角线错开，卡里的晕点才分先后
float pass_launch(uint gid, float2 home) {
    if (pass_held(home)) { return 1e6; }
    uint state = pass_hash(gid ^ u.grid.z);
    float2 extent = u.card.zw * 0.5;
    float2 away = home - (u.card.xy + extent);
    float2 q = abs(away) - extent;
    float reach = u.field.y;
    float distance = length(max(q, 0.0)) / reach;
    float lean = clamp(dot(away, float2(0.6, 0.8)) / reach * 0.5 + 0.5, 0.0, 1.0);
    return u.flight.x * pow(distance, 0.85) + pass_unit(state) * u.flight.y + u.flight.z * lean;
}

/// 晕点：卡面坐标。墨从这几处先晕开，再连成一片
static const float2 PASS_BLOOMS[6] = {
    float2(0.20, 0.28), float2(0.50, 0.20), float2(0.82, 0.30),
    float2(0.26, 0.74), float2(0.56, 0.62), float2(0.84, 0.76),
};

/// 落点：从哪边来就落向哪个晕点。早到的贴着晕点，晚到的撒得开
float2 pass_target(uint gid, float2 home) {
    uint state = pass_hash(gid ^ u.grid.z ^ 0x9e3779b9u);
    float2 entry = clamp((home - u.card.xy) / u.card.zw, 0.0, 1.0);
    float jitter_x = pass_unit(state);
    float jitter_y = pass_unit(state);
    entry += (float2(jitter_x, jitter_y) - 0.5) * 0.7;
    float2 bloom = PASS_BLOOMS[0];
    float best = 1e6;
    for (int i = 0; i < 6; i++) {
        float2 to = PASS_BLOOMS[i] - entry;
        float gap = dot(to, to);
        if (gap < best) {
            best = gap;
            bloom = PASS_BLOOMS[i];
        }
    }
    float order = clamp(pass_launch(gid, home) / (u.flight.x + u.flight.y + u.flight.z), 0.0, 1.0);
    float spread = lerp(0.04, 0.42, order * order);
    float angle = pass_unit(state) * (2.0 * PASS_PI);
    float radius = sqrt(-2.0 * log(max(pass_unit(state), 0.0001)));
    float2 scatter = radius * float2(cos(angle), sin(angle)) * spread;
    return u.card.xy + u.card.zw * clamp(bloom + scatter * float2(0.63, 1.0), 0.03, 0.97);
}

/// 起飞 age 秒后、落地前的位置：粉尘的散开被力场由弱到强地拖向落点，切向带一道收尽的旋涡
float2 pass_path(uint gid, float2 home, float2 target, float age) {
    uint state = pass_hash(gid ^ u.grid.z ^ 0x51ed270bu);
    float direction = pass_unit(state) * (2.0 * PASS_PI);
    float speed = lerp(40.0, 120.0, pass_unit(state));
    float2 loose = home + float2(cos(direction), sin(direction)) * speed * (1.0 - exp(-1.2 * age)) / 1.2;
    float t = clamp(age / u.flight.w, 0.0, 1.0);
    float pull = t * t * (2.0 - t);
    float2 to = target - home;
    float swirl = 0.22 * sin(PASS_PI * pull) * (1.0 - 0.5 * t);
    return lerp(loose, target, pull) + float2(-to.y, to.x) * swirl;
}

// ━━ 背景：场加颗粒。起飞了的格子直接露白，它已经变成一粒 ━━━━━━━━━━━━━━━━━━━━━━━━━━━

struct PassBackdropOut {
    float4 position: SV_Position;
    float2 at: TEXCOORD0;
};

PassBackdropOut pass_backdrop_vertex(uint vid: SV_VertexID) {
    float2 corner = float2(float(vid & 1u), float(vid >> 1));
    PassBackdropOut o;
    o.at = corner * u.view.xy;
    o.position = pass_to_clip(o.at);
    return o;
}

float pass_hash21(float2 p) {
    float3 q = frac(float3(p.x, p.y, p.x) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return frac((q.x + q.y) * q.z);
}

/// 宿主老电视的撕裂：按拍号挑几条细带与一条宽带，整带横向错开；不撕即原样
float2 pass_tear(float2 at) {
    float tear = u.glitch.x;
    if (tear <= 0.0) { return at; }
    uint beat = uint(u.glitch.z);
    uint thin = pass_hash(uint(max(at.y, 0.0) / 9.0) * 2654435761u ^ (beat * 40503u + 0x68e31da4u));
    uint wide = pass_hash(uint(max(at.y, 0.0) / 64.0) * 2246822519u ^ (beat * 3266489917u + 0x1b873593u));
    float shift = 0.0;
    if (float(thin) * (1.0 / 4294967296.0) < 0.22) { shift += float(pass_hash(thin)) * (1.0 / 4294967296.0) * 2.0 - 1.0; }
    if (float(wide) * (1.0 / 4294967296.0) < 0.12) { shift += (float(pass_hash(wide)) * (1.0 / 4294967296.0) * 2.0 - 1.0) * 0.5; }
    return float2(at.x + shift * tear, at.y);
}

float4 pass_backdrop_fragment(PassBackdropOut input): SV_Target {
    if (pass_clipped(input.position.xy)) { discard; }
    float2 at = pass_tear(input.at);
    if (u.beat.w >= 0.0) {
        uint2 cell = uint2(clamp(at / pass_cell(), float2(0.0, 0.0), float2(float(u.grid.x - 1u), float(u.grid.y - 1u))));
        uint gid = cell.y * u.grid.x + cell.x;
        if (u.beat.w > pass_launch(gid, pass_home(gid))) { discard; }
    }
    float2 uv = float2(at.x / u.view.x, 1.0 - at.y / u.view.y);
    float3 rgb = pass_field(uv, true);
    // RGB 分离：红取右、蓝取左，绿留原位
    float split = u.glitch.y / u.view.x;
    if (split > 0.0) {
        rgb.r = pass_field(uv + float2(split, 0.0), true).r;
        rgb.b = pass_field(uv - float2(split, 0.0), true).b;
    }
    float2 grain_at = floor(at * u.view.z) + fmod(u.view.w, 97.0) * float2(17.0, 59.0);
    float grain = pass_hash21(grain_at) + pass_hash21(grain_at + 7.13) - 1.0;
    float luma = dot(rgb, float3(0.2126, 0.7152, 0.0722));
    float colored = clamp((1.0 - luma) * 2.0, 0.0, 1.0);
    rgb += grain * u.seed.z * colored * (0.45 + 2.2 * luma * (1.0 - luma));
    return float4(clamp(rgb, 0.0, 1.0), 1.0) * u.frame.z;
}

// ━━ 粒子：飞行时顺速度拉长，落地后胀大变软，边模糊边淡出 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━

struct PassParticleOut {
    float4 position: SV_Position;
    float3 color: COLOR;
    float2 at: TEXCOORD0;
    float alpha: TEXCOORD1;
    float soft: TEXCOORD2;
};

PassParticleOut pass_particle_vertex(uint vid: SV_VertexID, uint iid: SV_InstanceID) {
    PassParticleOut o;
    float2 home = pass_home(iid);
    float age = u.beat.w - pass_launch(iid, home);
    float flight = u.flight.w;
    float land = clamp((age - flight) / max(u.field.x, 0.001), 0.0, 1.0);
    if (age <= 0.0 || land >= 1.0) {
        o.position = float4(-2.0, -2.0, 0.0, 1.0);
        o.color = (float3)0;
        o.at = (float2)0;
        o.alpha = 0.0;
        o.soft = 0.0;
        return o;
    }
    float2 target = pass_target(iid, home);
    float dt = 1.0 / 60.0;
    float2 position;
    float2 velocity;
    if (age < flight) {
        position = pass_path(iid, home, target, age);
        velocity = (position - pass_path(iid, home, target, max(age - dt, 0.0))) / dt;
    } else {
        // 化开：不再受力，余速按 e^(−7τ) 很快耗尽
        float2 arrive = (target - pass_path(iid, home, target, flight - dt)) / dt;
        float tau = age - flight;
        position = target + arrive * (1.0 - exp(-7.0 * tau)) / 7.0;
        velocity = arrive * exp(-7.0 * tau);
    }

    float2 corner = float2(float(vid & 1u), float(vid >> 1)) * 2.0 - 1.0;
    float2 cell = pass_cell();
    float speed = length(velocity);
    float2 axis = speed > 1.0 ? velocity / speed : float2(1.0, 0.0);
    float2 box = abs(position - (u.card.xy + u.card.zw * 0.5)) - u.card.zw * 0.5;
    float inside = 1.0 - smoothstep(-12.0, 2.0, max(box.x, box.y));
    float grow = 1.0 + max(land * 7.0, inside * 2.5);
    float2 extent = cell * 0.5 * grow;
    float2 local = float2(corner.x * extent.x * (1.0 + (1.0 - land) * min(speed / 420.0, 3.0)), corner.y * extent.y);
    float2 at = position + axis * local.x + float2(-axis.y, axis.x) * local.y;
    o.position = pass_to_clip(at);
    o.color = pass_field(float2(home.x / u.view.x, 1.0 - home.y / u.view.y), false);
    o.at = corner;
    o.alpha = (1.0 - land) * lerp(1.0, 0.45, inside);
    o.soft = max(land, inside);
    return o;
}

float4 pass_particle_fragment(PassParticleOut input): SV_Target {
    if (pass_clipped(input.position.xy)) { discard; }
    float edge = lerp(1.0, exp(-2.2 * dot(input.at, input.at)), smoothstep(0.0, 0.25, input.soft));
    float alpha = input.alpha * edge * u.frame.z;
    return float4(input.color * alpha, alpha);
}

// ━━ 卡：一块有厚度的玻璃。卡身在粒子下面，玻璃在粒子上面 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

struct PassCardOut {
    float4 position: SV_Position;
    float2 local: TEXCOORD0;
};

/// 投影留出的外扩
static const float PASS_CARD_MARGIN = 56.0;
/// 斜面宽
static const float PASS_BEVEL = 13.0;
/// 苹果连续圆角：曲线沿边走出半径的 1.528665 倍，超椭圆的幂取 3.3
static const float PASS_CORNER_REACH = 1.528665;
static const float PASS_CORNER_POWER = 3.3;

PassCardOut pass_card_vertex(uint vid: SV_VertexID) {
    float2 corner = float2(float(vid & 1u), float(vid >> 1)) * 2.0 - 1.0;
    float2 extent = u.card.zw * 0.5;
    float2 local = corner * (extent + PASS_CARD_MARGIN);
    float tilt = u.shake.z;
    float2 turned = float2(local.x * cos(tilt) - local.y * sin(tilt), local.x * sin(tilt) + local.y * cos(tilt));
    float2 at = u.card.xy + extent + u.shake.xy + turned * u.beat.y;
    PassCardOut o;
    o.position = pass_to_clip(at);
    o.local = local;
    return o;
}

/// 连续圆角的有向距离。超椭圆的值除以梯度长，线宽沿整条边一致
float pass_slab(float2 p, float2 extent, float radius) {
    float reach = radius * PASS_CORNER_REACH;
    float2 q = abs(p) - extent + reach;
    if (q.x <= 0.0 || q.y <= 0.0) { return max(q.x, q.y) - reach; }
    float2 r = q / reach;
    float2 w = pow(r, (float2)PASS_CORNER_POWER);
    float sum = max(w.x + w.y, 0.0001);
    float2 gradient = pow(r, (float2)(PASS_CORNER_POWER - 1.0)) * pow(sum, 1.0 / PASS_CORNER_POWER - 1.0);
    return (pow(sum, 1.0 / PASS_CORNER_POWER) - 1.0) * reach / max(length(gradient), 0.5);
}

float pass_bell(float x) {
    return exp(-x * x);
}

float2 pass_slab_normal(float2 p, float2 extent, float radius) {
    float e = 0.75;
    float2 g = float2(pass_slab(p + float2(e, 0.0), extent, radius) - pass_slab(p - float2(e, 0.0), extent, radius),
                      pass_slab(p + float2(0.0, e), extent, radius) - pass_slab(p - float2(0.0, e), extent, radius));
    float l = length(g);
    return l > 0.0001 ? g / l : float2(0.0, 0.0);
}

/// 值噪声：墨迹的前沿与卡面流体共用
float pass_value_noise(float2 p) {
    float2 i = floor(p);
    float2 f = frac(p);
    float2 w = f * f * (3.0 - 2.0 * f);
    return lerp(lerp(pass_hash21(i), pass_hash21(i + float2(1.0, 0.0)), w.x),
                lerp(pass_hash21(i + float2(0.0, 1.0)), pass_hash21(i + float2(1.0, 1.0)), w.x), w.y);
}

/// 卡面流体：中央深，四角与边上浅，慢慢漂
float3 pass_fluid(float2 uv, float time) {
    float2 q = (uv - 0.5) * float2(u.card.z / max(u.card.w, 1.0), 1.0);
    float2 warp = float2(pass_value_noise(q * 1.7 + time * 0.13), pass_value_noise(q * 1.7 + 4.1 - time * 0.11)) - 0.5;
    float2 w = q + warp * 0.55;
    float body = smoothstep(0.1, 0.95, length(w * float2(0.8, 1.15)));
    float3 color = lerp(u.colors[0].rgb, u.colors[1].rgb, smoothstep(0.0, 0.55, body));
    return lerp(color, u.colors[2].rgb, smoothstep(0.5, 1.0, body));
}

/// 卡里的墨：六个晕点各自的落地量乘一枚高斯
float pass_ink(float2 uv) {
    float phase = u.beat.w;
    if (phase < 0.0) { return 0.0; }
    float sweep = u.flight.x;
    float scatter = u.flight.y;
    float skew = u.flight.z;
    float flight = u.flight.w;
    float land = u.field.x;
    float2 size = u.card.zw;
    float sum = 0.0;
    for (int i = 0; i < 6; i++) {
        float2 bloom = PASS_BLOOMS[i];
        float2 dir = normalize((bloom - 0.5) * size);
        float lean = 0.5 + 0.25 * dot(dir, float2(0.6, 0.8));
        float start = skew * lean + flight;
        float mass = smoothstep(start, start + sweep + scatter + land, phase);
        float sigma = lerp(0.05, 0.42, mass * mass);
        float2 d = (uv - bloom) * float2(size.x / max(size.y, 1.0), 1.0);
        sum += sqrt(mass) * exp(-dot(d, d) / (2.0 * sigma * sigma));
    }
    return sum;
}

/// 这一点的底色与浸透度。墨先把白纸浸成浅蓝，再沉成流体
float4 pass_stain(float2 local, float sd, float2 normal) {
    float depth = clamp(-sd / PASS_BEVEL, 0.0, 1.0);
    float bend = (1.0 - depth) * (1.0 - depth);
    float2 uv = (local - normal * bend * 12.0) / u.card.zw + 0.5;
    float time = u.seed.w;
    float2 wobble = float2(pass_value_noise(uv * 8.0 + time * 0.3), pass_value_noise(uv * 8.0 + 5.2 - time * 0.3)) - 0.5;
    float density = pass_ink(uv + wobble * 0.04);
    float fill = u.beat.z;
    float wet = max(smoothstep(0.02, 0.28, density), fill);
    float soaked = max(smoothstep(0.16, 0.72, density), fill);
    float3 color = lerp(u.colors[4].rgb, u.colors[2].rgb, wet);
    color = lerp(color, pass_fluid(uv, time), soaked);
    float fall = clamp(local.y / (u.card.w * 0.5) * 0.5 + 0.5, 0.0, 1.0);
    return float4(lerp(color, float3(1.0, 1.0, 1.0), (1.0 - fall) * 0.14 * soaked), soaked);
}

/// 直角盒的有向距离
float pass_box(float2 p, float2 half_size) {
    float2 d = abs(p) - half_size;
    return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0);
}

/// 直角片的有向距离：左上 o、宽高 s
float pass_rect(float2 q, float2 o, float2 s) {
    return pass_box(q - o - s * 0.5, s * 0.5);
}

/// 下面那片大触点：直角片切去上沿两角
float pass_cut(float2 q, float2 o, float2 s, float cut) {
    float d = pass_rect(q, o, s);
    d = max(d, (cut - ((q.x - o.x) + (q.y - o.y))) * 0.7071);
    return max(d, (cut - ((o.x + s.x - q.x) + (q.y - o.y))) * 0.7071);
}

/// 一片触点的受光与蚀刻：片内左上亮、右下收；刻线（宽 0.75）下压一道亮边（右下移半点、宽 0.5）
float3 pass_pad(float3 base, float2 q, float sd, float shifted, float2 o, float2 s, float aa) {
    float t = clamp(dot(q - o, s) / max(dot(s, s), 0.0001), 0.0, 1.0);
    float4 lit = lerp(float4(u.colors[5].rgb, 0.55), float4(u.colors[7].rgb, 0.28), t);
    float inside = 1.0 - smoothstep(-aa, aa, sd);
    float3 color = lerp(base, lit.rgb, lit.a * inside);
    color = lerp(color, u.colors[5].rgb, 0.8 * (1.0 - smoothstep(0.25 - aa, 0.25 + aa, abs(shifted))));
    return lerp(color, u.colors[8].rgb, 1.0 - smoothstep(0.375 - aa, 0.375 + aa, abs(sd)));
}

/// 芯片：一块拉丝金属，八片触点各自受光，刻线下压一道亮边。q 是芯片的左上原点。出预乘色
float4 pass_chip(float2 q, float aa) {
    float alpha = u.face.x;
    if (alpha <= 0.0) { return (float4)0; }
    float2 size = u.chip.zw;
    float radius = u.face.y;
    float2 half_size = size * 0.5;
    float2 c = q - half_size;
    float sd = pass_box(c, half_size - radius) - radius;
    // 投影：深字 28%、半径 2、下移 1
    float drop = pass_box(c - float2(0.0, 1.0), half_size - radius) - radius;
    float shadow = 0.28 * (1.0 - smoothstep(-2.0, 2.0, drop));
    float cover = 1.0 - smoothstep(-aa, aa, sd);
    if (cover <= 0.0 && shadow <= 0.0) { return (float4)0; }

    // 金属：左上到右下五停点
    float t = clamp(dot(q, size) / dot(size, size), 0.0, 1.0);
    float3 shine = u.colors[5].rgb;
    float3 light = u.colors[6].rgb;
    float3 dark = u.colors[7].rgb;
    float3 steel;
    if (t < 0.24) {
        steel = lerp(light, shine, t / 0.24);
    } else if (t < 0.56) {
        steel = lerp(shine, dark, (t - 0.24) / 0.32);
    } else if (t < 0.78) {
        steel = lerp(dark, light, (t - 0.56) / 0.22);
    } else {
        steel = lerp(light, dark, (t - 0.78) / 0.22);
    }

    // 触点：ISO 7816 的八触点版式，三列三行
    float xs[4] = { 0.0, 0.34, 0.66, 1.0 };
    float ys[4] = { 0.0, 0.3, 0.68, 1.0 };
    float2 nudge = float2(0.5, 0.5);
    for (int row = 0; row < 3; row++) {
        for (int col = 0; col < 3; col += 2) {
            float2 o = float2(xs[col], ys[row]) * size;
            float2 s = float2(xs[col + 1] - xs[col], ys[row + 1] - ys[row]) * size;
            steel = pass_pad(steel, q, pass_rect(q, o, s), pass_rect(q - nudge, o, s), o, s, aa);
        }
    }
    float left = xs[1] * size.x;
    float right = xs[2] * size.x;
    float top = 0.24 * size.y;
    float cut = 0.09 * size.x;
    float2 to = float2(left, 0.0);
    float2 ts = float2(right - left, top);
    steel = pass_pad(steel, q, pass_rect(q, to, ts), pass_rect(q - nudge, to, ts), to, ts, aa);
    float2 bo = float2(left, top);
    float2 bs = float2(right - left, size.y - top);
    steel = pass_pad(steel, q, pass_cut(q, bo, bs, cut), pass_cut(q - nudge, bo, bs, cut), bo, bs, aa);

    // 倒角：上沿亮、下沿暗的 1 点描边
    float ring = 1.0 - smoothstep(1.0 - aa, 1.0 + aa, -sd);
    steel = lerp(steel, lerp(shine, u.colors[8].rgb, clamp(q.y / size.y, 0.0, 1.0)), ring * cover);

    float a = cover * alpha;
    float under = shadow * (1.0 - cover) * alpha;
    return float4(steel * a + u.colors[9].rgb * under, a + under);
}

float4 pass_card_fragment(PassCardOut input): SV_Target {
    if (pass_clipped(input.position.xy)) { discard; }
    float2 extent = u.card.zw * 0.5;
    float radius = u.shake.w;
    float sd = pass_slab(input.local, extent, radius);
    float aa = 1.0 / u.view.z;
    float appear = u.beat.x * u.frame.z;

    // 外：大投影托起，贴边一线压实。颜色随卡面偏蓝
    if (sd > 0.0) {
        float drop = pass_slab(input.local - float2(0.0, 9.0), extent, radius);
        float shadow = (exp(-max(drop, 0.0) / 18.0) * 0.13 + exp(-sd / 1.4) * 0.14) * appear;
        float3 tint = lerp(float3(0.05, 0.1, 0.25), u.colors[0].rgb, 0.6);
        return float4(tint * shadow, shadow);
    }

    float2 normal = pass_slab_normal(input.local, extent, radius);
    float3 color = pass_stain(input.local, sd, normal).rgb;
    float4 chip = pass_chip(input.local + extent - u.chip.xy, aa);
    color = color * (1.0 - chip.a) + chip.rgb;
    float alpha = (1.0 - smoothstep(-aa, 0.0, sd)) * appear;
    return float4(color * alpha, alpha);
}

float4 pass_glass_fragment(PassCardOut input): SV_Target {
    if (pass_clipped(input.position.xy)) { discard; }
    float2 extent = u.card.zw * 0.5;
    float radius = u.shake.w;
    float sd = pass_slab(input.local, extent, radius);
    float d = -sd;
    if (d <= 0.0 || d > PASS_BEVEL + 2.0) { discard; }
    float aa = 1.0 / u.view.z;
    float2 normal = pass_slab_normal(input.local, extent, radius);
    float4 stain = pass_stain(input.local, sd, normal);
    float3 base = stain.rgb;
    float soaked = stain.a;
    float3 white = float3(1.0, 1.0, 1.0);

    // 光从左上来：toward 1 是朝光的边，0 是背光的边
    float toward = dot(normal, normalize(float2(-0.5, -0.87))) * 0.5 + 0.5;
    float slope = clamp(1.0 - d / PASS_BEVEL, 0.0, 1.0);
    slope *= slope;

    float3 color = lerp(base, lerp(base, white, 0.42), slope * smoothstep(0.35, 1.0, toward));
    color = lerp(color, base * 0.84, slope * smoothstep(0.65, 0.0, toward));
    // 透光：厚玻璃把光折到背光侧的内缘，一条柔亮带
    float glow = pass_bell((d - 6.5) / 3.5) * smoothstep(0.55, 0.05, toward) * soaked;
    color = lerp(color, lerp(base, white, 0.4), glow * 0.75);
    // 内高光：1 点，紧贴描边
    float highlight = pass_bell((d - 2.1) / 0.8);
    color = lerp(color, lerp(base, white, lerp(0.3, 0.75, toward)), highlight);
    // 描边：比底深一线。白卡时是冷灰，满蓝时收到天青
    float ring = 1.0 - smoothstep(1.1, 1.1 + aa * 1.5, d);
    color = lerp(color, lerp(base * 0.84, u.colors[3].rgb, soaked * 0.65), ring);

    float cover = clamp(max(max(slope * 0.9, highlight), max(ring, glow)), 0.0, 1.0);
    float alpha = cover * (1.0 - smoothstep(-aa, 0.0, sd)) * u.beat.x * u.frame.z;
    return float4(color * alpha, alpha);
}
