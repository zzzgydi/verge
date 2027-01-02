// [bees] 等高线地形飞越（PaintTerrain）的 DirectX 11 着色器，shaders.metal 的同名一节逐式移植。
// 格点哈希噪声、域扭曲三倍频地貌、近处压平、逐像素高度的等高线（每五条一粗）、透视线宽、景深散焦、太阳明暗与远处淡出。
// 网格：实例是行，从最远一行画起；三角带的顶点号定列与上下沿。地面不透明，近行盖住远行，不要深度缓冲。
// 与 Metal 的差异只在写法：view_proj 以四列 float4 读（列主序，与 Rust 同布局，免去 HLSL 矩阵的行列约定）；
// 裁剪 z 同为 0..w，片元坐标同为像素中心，所以逐像素与 Metal 同值。
// 结构与 directx_renderer/terrain.rs 的 TerrainFrame、gpui scene.rs 的 Terrain 逐字段同布局。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

struct TerrainUniform {
    float4 view_proj[4]; // 四列，GL 约定的裁剪 z
    float4 eye;          // 相机 xyz · 参考深度
    float4 forward;      // 前向 xyz · 地貌高度倍数
    float4 near_fade;    // 压平起点深度 · 终点深度 · 起点倍数 · 噪声频率
    float4 morph;        // 形变 xy · 细节 · 每单位高度的线数
    int4 origin;         // 网格原点格 k0 · m0 · 相机格 x · z
    int4 grid;           // 列数 · 行数 · 步长 · 留空
    float4 cell;         // 格内小数位移 x · z · 格边长 · 线宽（设备像素）
    float4 style;        // 主线 · 线的透明度 · 亮色外观 · 留空
    float4 fade;         // 淡出起点 · 终点 · 亮度 · 显影
    float4 focus;        // 对焦深度 · 散焦强度 · 散焦上限 · 留空
    float4 sun;          // 太阳方向 xyz · 留空
    float4 ink;          // 线色 rgb
    float4 ground;       // 地面底色 rgb
    float4 view;         // 地形视口（设备像素）x · y · 宽 · 高
    float4 clip_rect;    // 裁剪框 x0 · y0 · x1 · y1
    float4 frame;        // 帧宽 · 帧高 · 透明度 · 留空
};

cbuffer TerrainBuffer: register(b2) {
    TerrainUniform u;
};

struct TerrainVertexOutput {
    float4 position: SV_Position;
    float2 terrain: TEXCOORD0;
    float depth: TEXCOORD1;
    float3 normal: TEXCOORD2;
};

uint terrain_lattice(int2 p) {
    uint2 q = uint2(p + 1073741824);
    uint h = q.x * 2654435761u + q.y * 2246822519u;
    h = (h ^ (h >> 15u)) * 739982445u;
    h = (h ^ (h >> 12u)) * 695872825u;
    return h ^ (h >> 15u);
}

float terrain_corner(int2 c, float2 f) {
    uint h = terrain_lattice(c);
    float2 g = float2(float(h & 65535u), float(h >> 16u)) / 32767.5 - 1.0;
    return dot(g, f);
}

float terrain_noise(float2 p) {
    float2 i = floor(p);
    float2 f = p - i;
    int2 c = int2(i);
    float2 w = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    float a = terrain_corner(c, f);
    float b = terrain_corner(c + int2(1, 0), f - float2(1.0, 0.0));
    float d = terrain_corner(c + int2(0, 1), f - float2(0.0, 1.0));
    float e = terrain_corner(c + int2(1, 1), f - float2(1.0, 1.0));
    return lerp(lerp(a, b, w.x), lerp(d, e, w.x), w.y);
}

float2 terrain_octave(float2 p, float2 shift) {
    return float2(1.6 * p.x - 1.2 * p.y, 1.2 * p.x + 1.6 * p.y) + shift;
}

float terrain_relief(float2 t) {
    float2 morph = u.morph.xy;
    float2 p = t * u.near_fade.w;
    float2 w = float2(terrain_noise(p * 0.42 + morph), terrain_noise(p * 0.42 - morph.yx + float2(5.2, 1.3)));
    p += w * 0.8;
    float n = terrain_noise(p) * 0.55;
    p = terrain_octave(p, float2(7.1, 3.7));
    n += terrain_noise(p) * 0.15;
    p = terrain_octave(p, float2(1.9, 8.3));
    n += terrain_noise(p) * 0.04;
    float s = log(1.0 + exp(7.0 * (3.0 * n + 0.05))) / 7.0;
    return s * s * 1.4 + 0.1 * n;
}

float terrain_smoother(float x) {
    x = clamp(x, 0.0, 1.0);
    return x * x * x * (x * (x * 6.0 - 15.0) + 10.0);
}

float terrain_settle(float2 world) {
    float depth = dot(float3(world.x, 0.0, world.y) - u.eye.xyz, u.forward.xyz);
    float x = clamp((depth - u.near_fade.x) / max(u.near_fade.y - u.near_fade.x, 1e-3), 0.0, 1.0);
    return lerp(u.near_fade.z, 1.0, x * x * x * (x * (x * 6.0 - 15.0) + 10.0));
}

float terrain_stroke(float dist, float width, float soft, float density, float crowd) {
    float cover = max(0.0, min(min(width, soft), 0.5 * (width + soft) - dist)) / soft;
    return lerp(cover, min(width * density, 1.0) * 0.6, crowd);
}

TerrainVertexOutput terrain_vertex(uint vertex_id: SV_VertexID, uint instance_id: SV_InstanceID) {
    int stride = max(u.grid.z, 1);
    int rows = (u.grid.y + stride - 1) / stride;
    // 远行先画：实例 0 是最远的一行
    int row = rows - 1 - int(instance_id);
    int2 lattice = int2(int(vertex_id >> 1), row + int(vertex_id & 1u)) * stride;
    int2 local = u.origin.xy + lattice;
    float cell = u.cell.z;
    float2 terrain = float2(local + u.origin.zw) * cell;
    float2 world = float2(local) * cell - u.cell.xy;
    float k = terrain_settle(world);
    float height = u.forward.w;
    float h = terrain_relief(terrain) * k;
    float hx = terrain_relief(terrain + float2(0.04, 0.0)) * k;
    float hz = terrain_relief(terrain + float2(0.0, 0.04)) * k;
    float4 clip = u.view_proj[0] * world.x + u.view_proj[1] * (h * height) + u.view_proj[2] * world.y + u.view_proj[3];
    // 地形自己的 NDC 线性地映到帧上的 bounds：在裁剪空间里做，透视插值不变
    float2 a = u.view.zw / u.frame.xy;
    float bx = (2.0 * u.view.x + u.view.z) / u.frame.x - 1.0;
    float by = 1.0 - (2.0 * u.view.y + u.view.w) / u.frame.y;
    TerrainVertexOutput output;
    output.position = float4(a.x * clip.x + bx * clip.w, a.y * clip.y + by * clip.w, 0.5 * (clip.z + clip.w), clip.w);
    output.terrain = terrain;
    output.depth = clip.w;
    output.normal = float3((h - hx) * height / 0.04, 1.0, (h - hz) * height / 0.04);
    return output;
}

float4 terrain_fragment(TerrainVertexOutput input): SV_Target {
    float2 pixel = input.position.xy;
    float2 spot = input.terrain;
    float2 dp = spot * u.near_fade.w * 5.0 + float2(13.1, 4.7);
    float h = terrain_relief(spot) + u.morph.z * 0.1 * (terrain_noise(dp) * 0.6 + terrain_noise(terrain_octave(dp, float2(2.3, 6.1))) * 0.3);
    float lines = u.morph.w;
    float gx = ddx(h) * lines;
    float gy = ddy(h) * lines;

    float lc = h * lines + 0.5;
    float density = max(sqrt(gx * gx + gy * gy), 1e-5);
    float dist = abs(frac(lc + 0.5) - 0.5) / density;
    // GLSL 的 mod 恒非负：负高度上的线照样每五条一粗
    float band = floor(lc + 0.5);
    float major = u.style.x * (1.0 - step(0.5, band - 5.0 * floor(band / 5.0)));

    float depth = max(input.depth, 0.01);
    float persp = clamp(sqrt(u.eye.w / depth), 0.6, 1.6);
    float width = u.cell.w * persp * (1.0 + 0.6 * major);
    float soft = 1.0 + min(u.focus.y * abs(1.0 - u.focus.x / depth), u.focus.z);
    float crowd = smoothstep(0.3, 0.75, density * max(width, soft));
    float cover = terrain_stroke(dist, width, soft, density, crowd);

    float3 normal = normalize(input.normal);
    float sun = clamp(dot(normal, u.sun.xyz), 0.0, 1.0);
    float level = lerp(0.45, 1.05, smoothstep(0.0, 1.1, h)) * lerp(0.35, 1.25, sun * sun) * (1.0 + 0.6 * major);
    float fade = 1.0 - terrain_smoother((depth - u.fade.x) / max(u.fade.y - u.fade.x, 1e-3));
    float light = cover * level * fade * u.fade.z * u.fade.w;

    float3 ground = u.ground.rgb;
    float3 rgb;
    if (u.style.z > 0.5) {
        // 亮色：墨水叠色
        float ink = (1.0 - exp(-light * 1.8)) * 0.92 * u.style.y;
        rgb = lerp(ground, u.ink.rgb, ink);
    } else {
        // 暗色：发光叠色，抖一点防色带
        float3 color = 1.0 - exp(-u.ink.rgb * light * 1.8);
        float top = max(max(color.r, color.g), color.b);
        float dither = frac(sin(dot(pixel, float2(12.9898, 78.233))) * 43758.5453) - 0.5;
        color = max(color + dither / 255.0 * step(0.002, top), 0.0);
        top = max(max(color.r, color.g), color.b);
        rgb = color * u.style.y + ground * (1.0 - top * u.style.y);
    }
    // 裁剪放在最后：先丢弃会让相邻像素的 ddx 取到未定义的值
    if (pixel.x < u.clip_rect.x || pixel.y < u.clip_rect.y || pixel.x >= u.clip_rect.z || pixel.y >= u.clip_rect.w) {
        discard;
    }
    return float4(rgb, 1.0) * u.frame.z;
}
