// [INPUT]: 依赖 alpha_correction.hlsl 的字形 gamma 校正；directx_renderer.rs 交来的 GlobalParams、BatchParams 与各图元的 StructuredBuffer
// [OUTPUT]: 提供 GPUI 基本图元（quad、shadow、path、underline、三种 sprite）的成对入口，与 [bees] 超椭圆角 corner_exponent、shaped_corner_sdf、shaped_quad_sdf，
//           [bees] 圆角内容遮罩 CornerMask 与 corner_mask_alpha（backdrop.hlsl 与 mesh.hlsl 经 #include 复用），
//           [cell] 图集取样的收边函数 tile_uv 与 sprite_uv（pixel_image.hlsl 复用 tile_uv）
// [POS]: gpui-pre-windows 的主着色器，与 gpui-pre-apple 的 shaders.metal 同位。各 struct 与 scene.rs 的 repr(C) 图元逐字段同布局（StructuredBuffer 紧排，4 字节对齐）。
//        [bees] Quad 末尾多 corner_shape，Shadow 与 PolychromeSprite 的 corner_shape 占原 pad 位：填充、描边、虚线、影与图片同一条超椭圆轮廓。backdrop.hlsl 以 #include 复用本文件
//        [bees] 各图元 struct 末尾多一个 CornerMask（9 个 float），与 scene.rs 的 corner_mask 同位；片元乘 corner_mask_alpha，四角全 0 即答 1。
//        单色与亚像素字共用 MonochromeSprite，顶点把 sprite_id（TEXCOORD0）交给片元取遮罩。
//        [bees] MonochromeSprite 的 blur 占原 pad 位：> 0 顶点外扩 2σ 走 glyph_blur_coverage，< 0 走 glyph_coalesce_coverage（3 次采样粒子凝聚成字，与 Metal 逐式同构），0 走原路
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

#include "alpha_correction.hlsl"

cbuffer GlobalParams: register(b0) {
    float4 gamma_ratios;
    float2 global_viewport_size;
    float grayscale_enhanced_contrast;
    float subpixel_enhanced_contrast;
    uint is_bgr;
    uint3 global_pad;
};

cbuffer BatchParams: register(b1) {
    uint batch_start_index;
    uint3 batch_pad;
};

Texture2D<float4> t_sprite: register(t0);
SamplerState s_sprite: register(s0);

struct SubpixelSpriteFragmentOutput {
    float4 foreground : SV_Target0;
    float4 alpha : SV_Target1;
};

struct Bounds {
    float2 origin;
    float2 size;
};

struct Corners {
    float top_left;
    float top_right;
    float bottom_right;
    float bottom_left;
};

// [bees] 圆角内容遮罩，与 gpui window.rs 的 CornerMask<ScaledPixels> 同布局：9 个 float，36 字节，
// 排在各图元 struct 的末尾（StructuredBuffer 紧排，Rust 侧同位）
struct CornerMask {
    Bounds bounds;
    Corners corner_radii;
    float corner_shape;
};

struct Edges {
    float top;
    float right;
    float bottom;
    float left;
};

struct Hsla {
    float h;
    float s;
    float l;
    float a;
};

struct LinearColorStop {
    Hsla color;
    float percentage;
};

struct Background {
    // 0u is Solid
    // 1u is LinearGradient
    // 2u is PatternSlash
    uint tag;
    // 0u is sRGB linear color
    // 1u is Oklab color
    uint color_space;
    Hsla solid;
    float gradient_angle_or_pattern_height;
    LinearColorStop colors[2];
    uint pad;
};

struct GradientColor {
  float4 solid;
  float4 color0;
  float4 color1;
};

struct AtlasTextureId {
    uint index;
    uint kind;
};

struct AtlasBounds {
    int2 origin;
    int2 size;
};

struct AtlasTile {
    AtlasTextureId texture_id;
    uint tile_id;
    uint padding;
    AtlasBounds bounds;
};

struct TransformationMatrix {
    float2x2 rotation_scale;
    float2 translation;
};

static const float M_PI_F = 3.141592653f;
static const float3 GRAYSCALE_FACTORS = float3(0.2126f, 0.7152f, 0.0722f);

float4 to_device_position_impl(float2 position) {
    float2 device_position = position / global_viewport_size * float2(2.0, -2.0) + float2(-1.0, 1.0);
    return float4(device_position, 0., 1.);
}

float4 to_device_position(float2 unit_vertex, Bounds bounds) {
    float2 position = unit_vertex * bounds.size + bounds.origin;
    return to_device_position_impl(position);
}

float4 distance_from_clip_rect_impl(float2 position, Bounds clip_bounds) {
    float2 tl = position - clip_bounds.origin;
    float2 br = clip_bounds.origin + clip_bounds.size - position;
    return float4(tl.x, br.x, tl.y, br.y);
}

float4 distance_from_clip_rect(float2 unit_vertex, Bounds bounds, Bounds clip_bounds) {
    float2 position = unit_vertex * bounds.size + bounds.origin;
    return distance_from_clip_rect_impl(position, clip_bounds);
}

float4 distance_from_clip_rect_transformed(float2 unit_vertex, Bounds bounds, Bounds clip_bounds, TransformationMatrix transformation) {
    float2 position = unit_vertex * bounds.size + bounds.origin;
    float2 transformed = mul(position, transformation.rotation_scale) + transformation.translation;
    return distance_from_clip_rect_impl(transformed, clip_bounds);
}

// Convert linear RGB to sRGB
float3 linear_to_srgb(float3 color) {
    return pow(color, float3(1.0 / 2.2, 1.0 / 2.2, 1.0 / 2.2));
}

// Convert sRGB to linear RGB
float3 srgb_to_linear(float3 color) {
    return pow(color, float3(2.2, 2.2, 2.2));
}

/// Hsla to linear RGBA conversion.
float4 hsla_to_rgba(Hsla hsla) {
    float h = hsla.h * 6.0; // Now, it's an angle but scaled in [0, 6) range
    float s = hsla.s;
    float l = hsla.l;
    float a = hsla.a;

    float c = (1.0 - abs(2.0 * l - 1.0)) * s;
    float x = c * (1.0 - abs(fmod(h, 2.0) - 1.0));
    float m = l - c / 2.0;

    float r = 0.0;
    float g = 0.0;
    float b = 0.0;

    if (h >= 0.0 && h < 1.0) {
        r = c;
        g = x;
        b = 0.0;
    } else if (h >= 1.0 && h < 2.0) {
        r = x;
        g = c;
        b = 0.0;
    } else if (h >= 2.0 && h < 3.0) {
        r = 0.0;
        g = c;
        b = x;
    } else if (h >= 3.0 && h < 4.0) {
        r = 0.0;
        g = x;
        b = c;
    } else if (h >= 4.0 && h < 5.0) {
        r = x;
        g = 0.0;
        b = c;
    } else {
        r = c;
        g = 0.0;
        b = x;
    }

    float4 rgba;
    rgba.x = (r + m);
    rgba.y = (g + m);
    rgba.z = (b + m);
    rgba.w = a;
    return rgba;
}

// Converts a sRGB color to the Oklab color space.
// Reference: https://bottosson.github.io/posts/oklab/#converting-from-linear-srgb-to-oklab
float4 srgb_to_oklab(float4 color) {
    // Convert non-linear sRGB to linear sRGB
    color = float4(srgb_to_linear(color.rgb), color.a);

    float l = 0.4122214708 * color.r + 0.5363325363 * color.g + 0.0514459929 * color.b;
    float m = 0.2119034982 * color.r + 0.6806995451 * color.g + 0.1073969566 * color.b;
    float s = 0.0883024619 * color.r + 0.2817188376 * color.g + 0.6299787005 * color.b;

    float l_ = pow(l, 1.0/3.0);
    float m_ = pow(m, 1.0/3.0);
    float s_ = pow(s, 1.0/3.0);

    return float4(
        0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_,
        1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_,
        0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_,
        color.a
    );
}

// Converts an Oklab color to the sRGB color space.
float4 oklab_to_srgb(float4 color) {
    float l_ = color.r + 0.3963377774 * color.g + 0.2158037573 * color.b;
    float m_ = color.r - 0.1055613458 * color.g - 0.0638541728 * color.b;
    float s_ = color.r - 0.0894841775 * color.g - 1.2914855480 * color.b;

    float l = l_ * l_ * l_;
    float m = m_ * m_ * m_;
    float s = s_ * s_ * s_;

    float3 linear_rgb = float3(
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s
    );

    // Convert linear sRGB to non-linear sRGB
    return float4(linear_to_srgb(linear_rgb), color.a);
}

// This approximates the error function, needed for the gaussian integral
float2 erf(float2 x) {
    float2 s = sign(x);
    float2 a = abs(x);
    x = 1. + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    x *= x;
    return s - s / (x * x);
}

float blur_along_x(float x, float y, float sigma, float corner, float2 half_size, float exponent) {
    float delta = min(half_size.y - corner - abs(y), 0.);
    // [bees] 角的横向轮廓：圆是 sqrt(r² − δ²)，超椭圆是 r·(1 − |δ/r|ⁿ)^(1/n)（同 shaders.metal）
    float bulge = exponent == 2. || corner <= 0.
        ? sqrt(max(0., corner * corner - delta * delta))
        : corner * pow(max(0., 1. - pow(min(abs(delta) / corner, 1.), exponent)), 1. / exponent);
    float curved = half_size.x - corner + bulge;
    float2 integral = 0.5 + 0.5 * erf((x + float2(-curved, curved)) * (sqrt(0.5) / sigma));
    return integral.y - integral.x;
}

// A standard gaussian function, used for weighting samples
float gaussian(float x, float sigma) {
    return exp(-(x * x) / (2. * sigma * sigma)) / (sqrt(2. * M_PI_F) * sigma);
}

float4 over(float4 below, float4 above) {
    float4 result;
    float alpha = above.a + below.a * (1.0 - above.a);
    result.rgb = (above.rgb * above.a + below.rgb * below.a * (1.0 - above.a)) / alpha;
    result.a = alpha;
    return result;
}

// [cell] 图集里图片紧挨着放：取样点收在本图最外一圈像素的中心以内，线性过滤读不到邻图。texel 是图集像素坐标，lo 与 hi 是图块的两角
float2 tile_uv(float2 texel, float2 lo, float2 hi, float2 atlas_size) {
    float2 first = lo + 0.5;
    return clamp(texel, first, max(hi - 0.5, first)) / atlas_size;
}

float2 sprite_uv(float2 tile_position, AtlasTile tile) {
    float2 atlas_size;
    t_sprite.GetDimensions(atlas_size.x, atlas_size.y);
    float2 lo = float2(tile.bounds.origin);
    return tile_uv(tile_position * atlas_size, lo, lo + float2(tile.bounds.size), atlas_size);
}

float2 to_tile_position(float2 unit_vertex, AtlasTile tile) {
    float2 atlas_size;
    t_sprite.GetDimensions(atlas_size.x, atlas_size.y);
    return (float2(tile.bounds.origin) + unit_vertex * float2(tile.bounds.size)) / atlas_size;
}

// Selects corner radius based on quadrant.
float pick_corner_radius(float2 center_to_point, Corners corner_radii) {
    if (center_to_point.x < 0.) {
        if (center_to_point.y < 0.) {
            return corner_radii.top_left;
        } else {
            return corner_radii.bottom_left;
        }
    } else {
        if (center_to_point.y < 0.) {
            return corner_radii.top_right;
        } else {
            return corner_radii.bottom_right;
        }
    }
}

float4 to_device_position_transformed(float2 unit_vertex, Bounds bounds,
                                      TransformationMatrix transformation) {
    float2 position = unit_vertex * bounds.size + bounds.origin;
    float2 transformed = mul(position, transformation.rotation_scale) + transformation.translation;
    float2 device_position = transformed / global_viewport_size * float2(2.0, -2.0) + float2(-1.0, 1.0);
    return float4(device_position, 0.0, 1.0);
}

// Implementation of quad signed distance field
float quad_sdf_impl(float2 corner_center_to_point, float corner_radius) {
    if (corner_radius == 0.0) {
        // Fast path for unrounded corners
        return max(corner_center_to_point.x, corner_center_to_point.y);
    } else {
        // Signed distance of the point from a quad that is inset by corner_radius
        // It is negative inside this quad, and positive outside
        float signed_distance_to_inset_quad =
            // 0 inside the inset quad, and positive outside
            length(max(float2(0.0, 0.0), corner_center_to_point)) +
            // 0 outside the inset quad, and negative inside
            min(0.0, max(corner_center_to_point.x, corner_center_to_point.y));

        return signed_distance_to_inset_quad - corner_radius;
    }
}

float quad_sdf(float2 pt, Bounds bounds, Corners corner_radii) {
    float2 half_size = bounds.size / 2.;
    float2 center = bounds.origin + half_size;
    float2 center_to_point = pt - center;
    float corner_radius = pick_corner_radius(center_to_point, corner_radii);
    float2 corner_to_point = abs(center_to_point) - half_size;
    float2 corner_center_to_point = corner_to_point + corner_radius;
    return quad_sdf_impl(corner_center_to_point, corner_radius);
}

// [bees] CSS `corner-shape: superellipse(K)`：角是 |x/r|ⁿ + |y/r|ⁿ = 1，n = 2^K；K ≤ 1 取圆（n = 2）。
// 与 shaders.metal 的 corner_exponent / shaped_corner_sdf / shaped_quad_sdf 逐式相同：填充、描边、影与图片同一条轮廓
float corner_exponent(float corner_shape) {
    return corner_shape > 1. ? exp2(corner_shape) : 2.;
}

// [bees] 超椭圆角的近似有符号距离：Lⁿ 范数减 r，再除以范数的梯度长（一阶距离），
// 1px 抗锯齿够用；n = 2 时退回原来的精确圆角
float shaped_corner_sdf(float2 corner_center_to_point, float corner_radius, float exponent) {
    if (exponent == 2. || corner_radius == 0.) {
        return quad_sdf_impl(corner_center_to_point, corner_radius);
    }
    float2 p = max(float2(0., 0.), corner_center_to_point);
    float inside = min(0., max(corner_center_to_point.x, corner_center_to_point.y));
    float m = max(p.x, p.y);
    if (m <= 0.) {
        return inside - corner_radius;
    }
    float2 u = p / m;
    float norm_unit = pow(pow(u.x, exponent) + pow(u.y, exponent), 1. / exponent);
    float2 gradient = pow(u, float2(exponent - 1., exponent - 1.)) / pow(norm_unit, exponent - 1.);
    return (m * norm_unit - corner_radius) / length(gradient) + inside;
}

float shaped_quad_sdf(float2 pt, Bounds bounds, Corners corner_radii, float corner_shape) {
    float2 half_size = bounds.size / 2.;
    float2 center = bounds.origin + half_size;
    float2 center_to_point = pt - center;
    float corner_radius = pick_corner_radius(center_to_point, corner_radii);
    float2 corner_center_to_point = abs(center_to_point) - half_size + corner_radius;
    return shaped_corner_sdf(corner_center_to_point, corner_radius, corner_exponent(corner_shape));
}

// [bees] 圆角内容遮罩的覆盖率，与 shaders.metal 的 corner_mask_alpha 逐式相同：
// 与面的外沿同一个 shaped_quad_sdf、同一道 0.5 设备像素的抗锯齿；四角全 0 即没有遮罩，直接答 1
float corner_mask_alpha(float2 pt, CornerMask mask) {
    if (mask.corner_radii.top_left <= 0. && mask.corner_radii.top_right <= 0. &&
        mask.corner_radii.bottom_right <= 0. && mask.corner_radii.bottom_left <= 0.) {
        return 1.;
    }
    return saturate(0.5 - shaped_quad_sdf(pt, mask.bounds, mask.corner_radii, mask.corner_shape));
}

GradientColor prepare_gradient_color(uint tag, uint color_space, Hsla solid, LinearColorStop colors[2]) {
    GradientColor output;
    if (tag == 0 || tag == 2 || tag == 3) {
        output.solid = hsla_to_rgba(solid);
    } else if (tag == 1) {
        output.color0 = hsla_to_rgba(colors[0].color);
        output.color1 = hsla_to_rgba(colors[1].color);

        // Prepare color space in vertex for avoid conversion
        // in fragment shader for performance reasons
        if (color_space == 1) {
            // Oklab
            output.color0 = srgb_to_oklab(output.color0);
            output.color1 = srgb_to_oklab(output.color1);
        }
    }

    return output;
}

float2x2 rotate2d(float angle) {
    float s = sin(angle);
    float c = cos(angle);
    return float2x2(c, -s, s, c);
}

float4 gradient_color(Background background,
                      float2 position,
                      Bounds bounds,
                      float4 solid_color, float4 color0, float4 color1) {
    float4 color;

    switch (background.tag) {
        case 0:
            color = solid_color;
            break;
        case 1: {
            // -90 degrees to match the CSS gradient angle.
            float gradient_angle = background.gradient_angle_or_pattern_height;
            float radians = (fmod(gradient_angle, 360.0) - 90.0) * (M_PI_F / 180.0);
            float2 direction = float2(cos(radians), sin(radians));

            // Expand the short side to be the same as the long side
            if (bounds.size.x > bounds.size.y) {
                direction.y *= bounds.size.y / bounds.size.x;
            } else {
                direction.x *=  bounds.size.x / bounds.size.y;
            }

            // Get the t value for the linear gradient with the color stop percentages.
            float2 half_size = bounds.size * 0.5;
            float2 center = bounds.origin + half_size;
            float2 center_to_point = position - center;
            float t = dot(center_to_point, direction) / length(direction);
            // Check the direct to determine the use x or y
            if (abs(direction.x) > abs(direction.y)) {
                t = (t + half_size.x) / bounds.size.x;
            } else {
                t = (t + half_size.y) / bounds.size.y;
            }

            // Adjust t based on the stop percentages
            t = (t - background.colors[0].percentage)
                / (background.colors[1].percentage
                - background.colors[0].percentage);
            t = clamp(t, 0.0, 1.0);

            switch (background.color_space) {
                case 0:
                    color = lerp(color0, color1, t);
                    break;
                case 1: {
                    float4 oklab_color = lerp(color0, color1, t);
                    color = oklab_to_srgb(oklab_color);
                    break;
                }
            }

            // Dither to reduce banding in gradients (especially dark/alpha).
            // Triangular-distributed noise breaks up 8-bit quantization steps.
            // ±2/255 for RGB (enough for dark-on-dark compositing),
            // ±3/255 for alpha (needs more because alpha × dark color = tiny steps).
            {
                float2 seed = position * 0.6180339887; // golden ratio spread
                float r1 = frac(sin(dot(seed, float2(12.9898, 78.233))) * 43758.5453);
                float r2 = frac(sin(dot(seed, float2(39.3460, 11.135))) * 24634.6345);
                float tri = r1 + r2 - 1.0; // triangular PDF, range [-1, +1]
                color.rgb += tri * 2.0 / 255.0;
                color.a   += tri * 3.0 / 255.0;
            }

            break;
        }
        case 2: {
            float gradient_angle_or_pattern_height = background.gradient_angle_or_pattern_height;
            float pattern_width = (gradient_angle_or_pattern_height / 65535.0f) / 255.0f;
            float pattern_interval = fmod(gradient_angle_or_pattern_height, 65535.0f) / 255.0f;
            float pattern_height = pattern_width + pattern_interval;
            float stripe_angle = M_PI_F / 4.0;
            float pattern_period = pattern_height * sin(stripe_angle);
            float2x2 rotation = rotate2d(stripe_angle);
            float2 relative_position = position - bounds.origin;
            float2 rotated_point = mul(relative_position, rotation);
            float pattern = fmod(rotated_point.x, pattern_period);
            float distance = min(pattern, pattern_period - pattern) - pattern_period * (pattern_width / pattern_height) /  2.0f;
            color = solid_color;
            color.a *= saturate(0.5 - distance);
            break;
        }
        case 3: {
            // checkerboard
            float size = background.gradient_angle_or_pattern_height;
            float2 relative_position = position - bounds.origin;

            float x_index = floor(relative_position.x / size);
            float y_index = floor(relative_position.y / size);
            float should_be_colored = (x_index + y_index) % 2.0;

            color = solid_color;
            color.a *= saturate(should_be_colored);
            break;
        }
    }

    return color;
}

// Returns the dash velocity of a corner given the dash velocity of the two
// sides, by returning the slower velocity (larger dashes).
//
// Since 0 is used for dash velocity when the border width is 0 (instead of
// +inf), this returns the other dash velocity in that case.
//
// An alternative to this might be to appropriately interpolate the dash
// velocity around the corner, but that seems overcomplicated.
float corner_dash_velocity(float dv1, float dv2) {
    if (dv1 == 0.0) {
        return dv2;
    } else if (dv2 == 0.0) {
        return dv1;
    } else {
        return min(dv1, dv2);
    }
}

// Returns alpha used to render antialiased dashes.
// `t` is within the dash when `fmod(t, period) < length`.
float dash_alpha(
    float t, float period, float length, float dash_velocity,
    float antialias_threshold
) {
    float half_period = period / 2.0;
    float half_length = length / 2.0;
    // Value in [-half_period, half_period]
    // The dash is in [-half_length, half_length]
    float centered = fmod(t + half_period - half_length, period) - half_period;
    // Signed distance for the dash, negative values are inside the dash
    float signed_distance = abs(centered) - half_length;
    // Antialiased alpha based on the signed distance
    return saturate(antialias_threshold - signed_distance / dash_velocity);
}

// This approximates distance to the nearest point to a quarter ellipse in a way
// that is sufficient for anti-aliasing when the ellipse is not very eccentric.
// The components of `point` are expected to be positive.
//
// Negative on the outside and positive on the inside.
float quarter_ellipse_sdf(float2 pt, float2 radii) {
    // Scale the space to treat the ellipse like a unit circle
    float2 circle_vec = pt / radii;
    float unit_circle_sdf = length(circle_vec) - 1.0;
    // Approximate up-scaling of the length by using the average of the radii.
    //
    // TODO: A better solution would be to use the gradient of the implicit
    // function for an ellipse to approximate a scaling factor.
    return unit_circle_sdf * (radii.x + radii.y) * -0.5;
}

/*
**
**              Quads
**
*/

struct Quad {
    uint order;
    uint border_style;
    Bounds bounds;
    Bounds content_mask;
    Background background;
    Hsla border_color;
    Corners corner_radii;
    Edges border_widths;
    // [bees] CSS corner-shape 的 K，与 scene.rs 的 Quad 末尾字段同位（Windows 上 Rust 侧也带它）
    float corner_shape;
    // [bees] 圆角内容遮罩，scene.rs 的 Quad 末尾字段
    CornerMask corner_mask;
};

struct QuadVertexOutput {
    nointerpolation uint quad_id: TEXCOORD0;
    float4 position: SV_Position;
    nointerpolation float4 border_color: COLOR0;
    nointerpolation float4 background_solid: COLOR1;
    nointerpolation float4 background_color0: COLOR2;
    nointerpolation float4 background_color1: COLOR3;
    float4 clip_distance: SV_ClipDistance;
};

struct QuadFragmentInput {
    nointerpolation uint quad_id: TEXCOORD0;
    float4 position: SV_Position;
    nointerpolation float4 border_color: COLOR0;
    nointerpolation float4 background_solid: COLOR1;
    nointerpolation float4 background_color0: COLOR2;
    nointerpolation float4 background_color1: COLOR3;
};

StructuredBuffer<Quad> quads: register(t1);

QuadVertexOutput quad_vertex(uint vertex_id: SV_VertexID, uint instance_id: SV_InstanceID) {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    uint quad_id = batch_start_index + instance_id;
    Quad quad = quads[quad_id];
    float4 device_position = to_device_position(unit_vertex, quad.bounds);

    GradientColor gradient = prepare_gradient_color(
        quad.background.tag,
        quad.background.color_space,
        quad.background.solid,
        quad.background.colors
    );
    float4 clip_distance = distance_from_clip_rect(unit_vertex, quad.bounds, quad.content_mask);
    float4 border_color = hsla_to_rgba(quad.border_color);

    QuadVertexOutput output;
    output.position = device_position;
    output.border_color = border_color;
    output.quad_id = quad_id;
    output.background_solid = gradient.solid;
    output.background_color0 = gradient.color0;
    output.background_color1 = gradient.color1;
    output.clip_distance = clip_distance;
    return output;
}

float4 quad_color(QuadFragmentInput input, Quad quad);

// [bees] 面的颜色再乘圆角内容遮罩：quad_color 有几处提前返回，遮罩统一乘在出口（同 shaders.metal）
float4 quad_fragment(QuadFragmentInput input): SV_Target {
    Quad quad = quads[input.quad_id];
    float4 color = quad_color(input, quad);
    color.a *= corner_mask_alpha(input.position.xy, quad.corner_mask);
    return color;
}

float4 quad_color(QuadFragmentInput input, Quad quad) {
    float4 background_color = gradient_color(quad.background, input.position.xy, quad.bounds,
    input.background_solid, input.background_color0, input.background_color1);

    bool unrounded = quad.corner_radii.top_left == 0.0 &&
        quad.corner_radii.top_right == 0.0 &&
        quad.corner_radii.bottom_left == 0.0 &&
        quad.corner_radii.bottom_right == 0.0;

    // Fast path when the quad is not rounded and doesn't have any border
    if (quad.border_widths.top == 0.0 &&
        quad.border_widths.left == 0.0 &&
        quad.border_widths.right == 0.0 &&
        quad.border_widths.bottom == 0.0 &&
        unrounded) {
        return background_color;
    }

    float2 size = quad.bounds.size;
    float2 half_size = size / 2.;
    float2 the_point = input.position.xy - quad.bounds.origin;
    float2 center_to_point = the_point - half_size;

    // Signed distance field threshold for inclusion of pixels. 0.5 is the
    // minimum distance between the center of the pixel and the edge.
    const float antialias_threshold = 0.5;

    // Radius of the nearest corner
    float corner_radius = pick_corner_radius(center_to_point, quad.corner_radii);

    float2 border = float2(
        center_to_point.x < 0.0 ? quad.border_widths.left : quad.border_widths.right,
        center_to_point.y < 0.0 ? quad.border_widths.top : quad.border_widths.bottom
    );

    // 0-width borders are reduced so that `inner_sdf >= antialias_threshold`.
    // The purpose of this is to not draw antialiasing pixels in this case.
    float2 reduced_border = float2(
        border.x == 0.0 ? -antialias_threshold : border.x,
        border.y == 0.0 ? -antialias_threshold : border.y
    );

    // Vector from the corner of the quad bounds to the point, after mirroring
    // the point into the bottom right quadrant. Both components are <= 0.
    float2 corner_to_point = abs(center_to_point) - half_size;

    // Vector from the point to the center of the rounded corner's circle, also
    // mirrored into bottom right quadrant.
    float2 corner_center_to_point = corner_to_point + corner_radius;

    // Whether the nearest point on the border is rounded
    bool is_near_rounded_corner =
        corner_center_to_point.x >= 0.0 &&
        corner_center_to_point.y >= 0.0;

    // Vector from straight border inner corner to point.
    //
    // 0-width borders are turned into width -1 so that inner_sdf is > 1.0 near
    // the border. Without this, antialiasing pixels would be drawn.
    float2 straight_border_inner_corner_to_point = corner_to_point + reduced_border;

    // Whether the point is beyond the inner edge of the straight border
    bool is_beyond_inner_straight_border =
        straight_border_inner_corner_to_point.x > 0.0 ||
        straight_border_inner_corner_to_point.y > 0.0;

    // Whether the point is far enough inside the quad, such that the pixels are
    // not affected by the straight border.
    bool is_within_inner_straight_border =
        straight_border_inner_corner_to_point.x < -antialias_threshold &&
        straight_border_inner_corner_to_point.y < -antialias_threshold;

    // Fast path for points that must be part of the background
    if (is_within_inner_straight_border && !is_near_rounded_corner) {
        return background_color;
    }

    // Signed distance of the point to the outside edge of the quad's border
    // [bees] 外轮廓走超椭圆；内沿（描边与填充的分界）由它减边宽得出，故底与边同一条角
    float outer_sdf = shaped_corner_sdf(corner_center_to_point, corner_radius,
                                        corner_exponent(quad.corner_shape));

    // Approximate signed distance of the point to the inside edge of the quad's
    // border. It is negative outside this edge (within the border), and
    // positive inside.
    //
    // This is not always an accurate signed distance:
    // * The rounded portions with varying border width use an approximation of
    //   nearest-point-on-ellipse.
    // * When it is quickly known to be outside the edge, -1.0 is used.
    float inner_sdf = 0.0;
    if (corner_center_to_point.x <= 0.0 || corner_center_to_point.y <= 0.0) {
        // Fast paths for straight borders
        inner_sdf = -max(straight_border_inner_corner_to_point.x,
                        straight_border_inner_corner_to_point.y);
    } else if (is_beyond_inner_straight_border) {
        // Fast path for points that must be outside the inner edge
        inner_sdf = -1.0;
    } else if (reduced_border.x == reduced_border.y) {
        // Fast path for circular inner edge.
        inner_sdf = -(outer_sdf + reduced_border.x);
    } else {
        float2 ellipse_radii = max(float2(0.0, 0.0), float2(corner_radius, corner_radius) - reduced_border);
        inner_sdf = quarter_ellipse_sdf(corner_center_to_point, ellipse_radii);
    }

    // Negative when inside the border
    float border_sdf = max(inner_sdf, outer_sdf);

    float4 color = background_color;
    if (border_sdf < antialias_threshold) {
        float4 border_color = input.border_color;
        // Dashed border logic when border_style == 1
        if (quad.border_style == 1) {
            // Position along the perimeter in "dash space", where each dash
            // period has length 1
            float t = 0.0;

            // Total number of dash periods, so that the dash spacing can be
            // adjusted to evenly divide it
            float max_t = 0.0;

            // Border width is proportional to dash size. This is the behavior
            // used by browsers, but also avoids dashes from different segments
            // overlapping when dash size is smaller than the border width.
            //
            // Dash pattern: (2 * border width) dash, (1 * border width) gap
            const float dash_length_per_width = 2.0;
            const float dash_gap_per_width = 1.0;
            const float dash_period_per_width = dash_length_per_width + dash_gap_per_width;

            // Since the dash size is determined by border width, the density of
            // dashes varies. Multiplying a pixel distance by this returns a
            // position in dash space - it has units (dash period / pixels). So
            // a dash velocity of (1 / 10) is 1 dash every 10 pixels.
            float dash_velocity = 0.0;

            // Dividing this by the border width gives the dash velocity
            const float dv_numerator = 1.0 / dash_period_per_width;

            if (unrounded) {
                // When corners aren't rounded, the dashes are separately laid
                // out on each straight line, rather than around the whole
                // perimeter. This way each line starts and ends with a dash.
                bool is_horizontal = corner_center_to_point.x < corner_center_to_point.y;
                // Choosing the right border width for dashed borders.
                // TODO: A better solution exists taking a look at the whole file.
                // this does not fix single dashed borders at the corners
                float2 dashed_border = float2(
                    max(quad.border_widths.bottom, quad.border_widths.top),
                    max(quad.border_widths.right, quad.border_widths.left)
                );
                float border_width = is_horizontal ? dashed_border.x : dashed_border.y;
                dash_velocity = dv_numerator / border_width;
                t = is_horizontal ? the_point.x : the_point.y;
                t *= dash_velocity;
                max_t = is_horizontal ? size.x : size.y;
                max_t *= dash_velocity;
            } else {
                // When corners are rounded, the dashes are laid out clockwise
                // around the whole perimeter.

                float r_tr = quad.corner_radii.top_right;
                float r_br = quad.corner_radii.bottom_right;
                float r_bl = quad.corner_radii.bottom_left;
                float r_tl = quad.corner_radii.top_left;

                float w_t = quad.border_widths.top;
                float w_r = quad.border_widths.right;
                float w_b = quad.border_widths.bottom;
                float w_l = quad.border_widths.left;

                // Straight side dash velocities
                float dv_t = w_t <= 0.0 ? 0.0 : dv_numerator / w_t;
                float dv_r = w_r <= 0.0 ? 0.0 : dv_numerator / w_r;
                float dv_b = w_b <= 0.0 ? 0.0 : dv_numerator / w_b;
                float dv_l = w_l <= 0.0 ? 0.0 : dv_numerator / w_l;

                // Straight side lengths in dash space
                float s_t = (size.x - r_tl - r_tr) * dv_t;
                float s_r = (size.y - r_tr - r_br) * dv_r;
                float s_b = (size.x - r_br - r_bl) * dv_b;
                float s_l = (size.y - r_bl - r_tl) * dv_l;

                float corner_dash_velocity_tr = corner_dash_velocity(dv_t, dv_r);
                float corner_dash_velocity_br = corner_dash_velocity(dv_b, dv_r);
                float corner_dash_velocity_bl = corner_dash_velocity(dv_b, dv_l);
                float corner_dash_velocity_tl = corner_dash_velocity(dv_t, dv_l);

                // Corner lengths in dash space
                float c_tr = r_tr * (M_PI_F / 2.0) * corner_dash_velocity_tr;
                float c_br = r_br * (M_PI_F / 2.0) * corner_dash_velocity_br;
                float c_bl = r_bl * (M_PI_F / 2.0) * corner_dash_velocity_bl;
                float c_tl = r_tl * (M_PI_F / 2.0) * corner_dash_velocity_tl;

                // Cumulative dash space upto each segment
                float upto_tr = s_t;
                float upto_r = upto_tr + c_tr;
                float upto_br = upto_r + s_r;
                float upto_b = upto_br + c_br;
                float upto_bl = upto_b + s_b;
                float upto_l = upto_bl + c_bl;
                float upto_tl = upto_l + s_l;
                max_t = upto_tl + c_tl;

                if (is_near_rounded_corner) {
                    float radians = atan2(corner_center_to_point.y, corner_center_to_point.x);
                    float corner_t = radians * corner_radius;

                    if (center_to_point.x >= 0.0) {
                        if (center_to_point.y < 0.0) {
                            dash_velocity = corner_dash_velocity_tr;
                            // Subtracted because radians is pi/2 to 0 when
                            // going clockwise around the top right corner,
                            // since the y axis has been flipped
                            t = upto_r - corner_t * dash_velocity;
                        } else {
                            dash_velocity = corner_dash_velocity_br;
                            // Added because radians is 0 to pi/2 when going
                            // clockwise around the bottom-right corner
                            t = upto_br + corner_t * dash_velocity;
                        }
                    } else {
                        if (center_to_point.y >= 0.0) {
                            dash_velocity = corner_dash_velocity_bl;
                            // Subtracted because radians is pi/1 to 0 when
                            // going clockwise around the bottom-left corner,
                            // since the x axis has been flipped
                            t = upto_l - corner_t * dash_velocity;
                        } else {
                            dash_velocity = corner_dash_velocity_tl;
                            // Added because radians is 0 to pi/2 when going
                            // clockwise around the top-left corner, since both
                            // axis were flipped
                            t = upto_tl + corner_t * dash_velocity;
                        }
                    }
                } else {
                    // Straight borders
                    bool is_horizontal = corner_center_to_point.x < corner_center_to_point.y;
                    if (is_horizontal) {
                        if (center_to_point.y < 0.0) {
                            dash_velocity = dv_t;
                            t = (the_point.x - r_tl) * dash_velocity;
                        } else {
                            dash_velocity = dv_b;
                            t = upto_bl - (the_point.x - r_bl) * dash_velocity;
                        }
                    } else {
                        if (center_to_point.x < 0.0) {
                            dash_velocity = dv_l;
                            t = upto_tl - (the_point.y - r_tl) * dash_velocity;
                        } else {
                            dash_velocity = dv_r;
                            t = upto_r + (the_point.y - r_tr) * dash_velocity;
                        }
                    }
                }
            }
            float dash_length = dash_length_per_width / dash_period_per_width;
            float desired_dash_gap = dash_gap_per_width / dash_period_per_width;

            // Straight borders should start and end with a dash, so max_t is
            // reduced to cause this.
            max_t -= unrounded ? dash_length : 0.0;
            if (max_t >= 1.0) {
                // Adjust dash gap to evenly divide max_t
                float dash_count = floor(max_t);
                float dash_period = max_t / dash_count;
                border_color.a *= dash_alpha(t, dash_period, dash_length, dash_velocity, antialias_threshold);
            } else if (unrounded) {
                // When there isn't enough space for the full gap between the
                // two start / end dashes of a straight border, reduce gap to
                // make them fit.
                float dash_gap = max_t - dash_length;
                if (dash_gap > 0.0) {
                    float dash_period = dash_length + dash_gap;
                    border_color.a *= dash_alpha(t, dash_period, dash_length, dash_velocity, antialias_threshold);
                }
            }
        }

        // Blend the border on top of the background and then linearly interpolate
        // between the two as we slide inside the background.
        float4 blended_border = over(background_color, border_color);
        color = lerp(background_color, blended_border,
                    saturate(antialias_threshold - inner_sdf));
    }

    return color * float4(1.0, 1.0, 1.0, saturate(antialias_threshold - outer_sdf));
}

/*
**
**              Shadows
**
*/

struct Shadow {
    uint order;
    float blur_radius;
    Bounds bounds;
    Corners corner_radii;
    Bounds content_mask;
    Hsla color;
    Bounds element_bounds;
    Corners element_corner_radii;
    uint inset;
    // [bees] 占原先的 pad 位：CSS corner-shape 的 K，与 scene.rs 的 Shadow 同位
    float corner_shape;
    // [bees] 圆角内容遮罩，scene.rs 的 Shadow 末尾字段
    CornerMask corner_mask;
};

struct ShadowVertexOutput {
    nointerpolation uint shadow_id: TEXCOORD0;
    float4 position: SV_Position;
    nointerpolation float4 color: COLOR;
    float4 clip_distance: SV_ClipDistance;
};

struct ShadowFragmentInput {
  nointerpolation uint shadow_id: TEXCOORD0;
  float4 position: SV_Position;
  nointerpolation float4 color: COLOR;
};

StructuredBuffer<Shadow> shadows: register(t1);

ShadowVertexOutput shadow_vertex(uint vertex_id: SV_VertexID, uint instance_id: SV_InstanceID) {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    uint shadow_id = batch_start_index + instance_id;
    Shadow shadow = shadows[shadow_id];

    Bounds bounds;
    if (shadow.inset == 1u) {
        bounds = shadow.element_bounds;
    } else {
        // Leave room for the gaussian tail outside the shadow rect.
        // [bees] 零模糊也有半设备像素的 SDF 抗锯齿，顶点范围不能切掉它（同 shaders.metal）
        float margin = max(0.5, 3.0 * shadow.blur_radius);
        bounds = shadow.bounds;
        bounds.origin -= margin;
        bounds.size += 2.0 * margin;
    }

    float4 device_position = to_device_position(unit_vertex, bounds);
    float4 clip_distance = distance_from_clip_rect(unit_vertex, bounds, shadow.content_mask);
    float4 color = hsla_to_rgba(shadow.color);

    ShadowVertexOutput output;
    output.position = device_position;
    output.color = color;
    output.shadow_id = shadow_id;
    output.clip_distance = clip_distance;

    return output;
}

float4 shadow_fragment(ShadowFragmentInput input): SV_TARGET {
    Shadow shadow = shadows[input.shadow_id];

    float2 half_size = shadow.bounds.size / 2.;
    float2 center = shadow.bounds.origin + half_size;
    float2 point0 = input.position.xy - center;
    float corner_radius = pick_corner_radius(point0, shadow.corner_radii);

    float alpha;
    if (shadow.blur_radius == 0.) {
        float distance = shaped_quad_sdf(input.position.xy, shadow.bounds, shadow.corner_radii,
                                         shadow.corner_shape);
        alpha = saturate(0.5 - distance);
    } else {
        // The signal is only non-zero in a limited range, so don't waste samples
        float low = point0.y - half_size.y;
        float high = point0.y + half_size.y;
        float start = clamp(-3. * shadow.blur_radius, low, high);
        float end = clamp(3. * shadow.blur_radius, low, high);

        // Accumulate samples (we can get away with surprisingly few samples)
        float step = (end - start) / 4.;
        float y = start + step * 0.5;
        alpha = 0.;
        for (int i = 0; i < 4; i++) {
            alpha += blur_along_x(point0.x, point0.y - y, shadow.blur_radius,
                                corner_radius, half_size,
                                corner_exponent(shadow.corner_shape)) *
                    gaussian(y, shadow.blur_radius) * step;
            y += step;
        }
    }

    if (shadow.inset == 1u) {
        // The inset shadow is the complement of the (blurred) hole rect, clipped to the element.
        // `saturate(0.5 - d)` gives a 1-pixel antialiased edge: d <= -0.5 -> 1, d >= 0.5 -> 0.
        alpha = 1.0 - alpha;
        float element_distance = shaped_quad_sdf(input.position.xy, shadow.element_bounds,
                                                 shadow.element_corner_radii, shadow.corner_shape);
        alpha *= saturate(0.5 - element_distance);
    } else if (shadow.inset == 2u) {
        // [cell] 镂空外影：对齐 CSS 外层 box-shadow，只在元素 SDF 外绘制，绝不透暗半透明液态玻璃
        float element_distance = shaped_quad_sdf(input.position.xy, shadow.element_bounds,
                                                 shadow.element_corner_radii, shadow.corner_shape);
        alpha *= saturate(0.5 + element_distance);
    }

    // [bees] 圆角内容遮罩
    alpha *= corner_mask_alpha(input.position.xy, shadow.corner_mask);
    return input.color * float4(1., 1., 1., alpha);
}

/*
**
**              Path Rasterization
**
*/

struct PathRasterizationSprite {
    float2 xy_position;
    float2 st_position;
    Background color;
    Bounds bounds;
    // [bees] 圆角内容遮罩，directx_renderer.rs 的 PathRasterizationSprite 末尾字段
    CornerMask corner_mask;
};

StructuredBuffer<PathRasterizationSprite> path_rasterization_sprites: register(t1);

struct PathVertexOutput {
    float4 position: SV_Position;
    float2 st_position: TEXCOORD0;
    nointerpolation uint vertex_id: TEXCOORD1;
    float4 clip_distance: SV_ClipDistance;
};

struct PathFragmentInput {
    float4 position: SV_Position;
    float2 st_position: TEXCOORD0;
    nointerpolation uint vertex_id: TEXCOORD1;
};

PathVertexOutput path_rasterization_vertex(uint vertex_id: SV_VertexID) {
    PathRasterizationSprite sprite = path_rasterization_sprites[vertex_id];

    PathVertexOutput output;
    output.position = to_device_position_impl(sprite.xy_position);
    output.st_position = sprite.st_position;
    output.vertex_id = vertex_id;
    output.clip_distance = distance_from_clip_rect_impl(sprite.xy_position, sprite.bounds);

    return output;
}

float4 path_rasterization_fragment(PathFragmentInput input): SV_Target {
    float2 dx = ddx(input.st_position);
    float2 dy = ddy(input.st_position);
    PathRasterizationSprite sprite = path_rasterization_sprites[input.vertex_id];

    Background background = sprite.color;
    Bounds bounds = sprite.bounds;

    float alpha;
    if (length(float2(dx.x, dy.x))) {
        alpha = 1.0;
    } else {
        float2 gradient = 2.0 * input.st_position.xx * float2(dx.x, dy.x) - float2(dx.y, dy.y);
        float f = input.st_position.x * input.st_position.x - input.st_position.y;
        float distance = f / length(gradient);
        alpha = saturate(0.5 - distance);
    }
    // [bees] 圆角内容遮罩：中间纹理与帧同坐标
    alpha *= corner_mask_alpha(input.position.xy, sprite.corner_mask);

    GradientColor gradient = prepare_gradient_color(
        background.tag, background.color_space, background.solid, background.colors);

    float4 color = gradient_color(background, input.position.xy, bounds,
        gradient.solid, gradient.color0, gradient.color1);
    return float4(color.rgb * color.a * alpha, alpha * color.a);
}

/*
**
**              Path Sprites
**
*/

struct PathSprite {
    Bounds bounds;
};

struct PathSpriteVertexOutput {
    float4 position: SV_Position;
    float2 texture_coords: TEXCOORD0;
};

StructuredBuffer<PathSprite> path_sprites: register(t1);

PathSpriteVertexOutput path_sprite_vertex(uint vertex_id: SV_VertexID, uint sprite_id: SV_InstanceID) {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    PathSprite sprite = path_sprites[sprite_id];

    // Don't apply content mask because it was already accounted for when rasterizing the path
    float4 device_position = to_device_position(unit_vertex, sprite.bounds);

    float2 screen_position = sprite.bounds.origin + unit_vertex * sprite.bounds.size;
    float2 texture_coords = screen_position / global_viewport_size;

    PathSpriteVertexOutput output;
    output.position = device_position;
    output.texture_coords = texture_coords;
    return output;
}

float4 path_sprite_fragment(PathSpriteVertexOutput input): SV_Target {
    return t_sprite.Sample(s_sprite, input.texture_coords);
}

/*
**
**              Underlines
**
*/

struct Underline {
    uint order;
    uint pad;
    Bounds bounds;
    Bounds content_mask;
    Hsla color;
    float thickness;
    uint wavy;
    // [bees] 圆角内容遮罩，scene.rs 的 Underline 末尾字段
    CornerMask corner_mask;
};

struct UnderlineVertexOutput {
  nointerpolation uint underline_id: TEXCOORD0;
  float4 position: SV_Position;
  nointerpolation float4 color: COLOR;
  float4 clip_distance: SV_ClipDistance;
};

struct UnderlineFragmentInput {
  nointerpolation uint underline_id: TEXCOORD0;
  float4 position: SV_Position;
  nointerpolation float4 color: COLOR;
};

StructuredBuffer<Underline> underlines: register(t1);

UnderlineVertexOutput underline_vertex(uint vertex_id: SV_VertexID, uint instance_id: SV_InstanceID) {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    uint underline_id = batch_start_index + instance_id;
    Underline underline = underlines[underline_id];
    float4 device_position = to_device_position(unit_vertex, underline.bounds);
    float4 clip_distance = distance_from_clip_rect(unit_vertex, underline.bounds,
                                                    underline.content_mask);
    float4 color = hsla_to_rgba(underline.color);

    UnderlineVertexOutput output;
    output.position = device_position;
    output.color = color;
    output.underline_id = underline_id;
    output.clip_distance = clip_distance;
    return output;
}

float4 underline_fragment(UnderlineFragmentInput input): SV_Target {
    const float WAVE_FREQUENCY = 2.0;
    const float WAVE_HEIGHT_RATIO = 0.8;

    Underline underline = underlines[input.underline_id];
    // [bees] 圆角内容遮罩
    float mask = corner_mask_alpha(input.position.xy, underline.corner_mask);
    if (underline.wavy) {
        float half_thickness = underline.thickness * 0.5;
        float2 origin = underline.bounds.origin;

        float2 st = ((input.position.xy - origin) / underline.bounds.size.y) - float2(0., 0.5);
        float frequency = (M_PI_F * WAVE_FREQUENCY * underline.thickness) / underline.bounds.size.y;
        float amplitude = (underline.thickness * WAVE_HEIGHT_RATIO) / underline.bounds.size.y;

        float sine = sin(st.x * frequency) * amplitude;
        float dSine = cos(st.x * frequency) * amplitude * frequency;
        float distance = (st.y - sine) / sqrt(1. + dSine * dSine);
        float distance_in_pixels = distance * underline.bounds.size.y;
        float distance_from_top_border = distance_in_pixels - half_thickness;
        float distance_from_bottom_border = distance_in_pixels + half_thickness;
        float alpha = saturate(
            0.5 - max(-distance_from_bottom_border, distance_from_top_border));
        return input.color * float4(1., 1., 1., alpha * mask);
    } else {
        return input.color * float4(1., 1., 1., mask);
    }
}

/*
**
**              Monochrome sprites
**
*/

struct MonochromeSprite {
    uint order;
    // [bees] 字形自身的高斯 σ（设备像素），占上游 pad 位；亚像素字在这一位交 0u，读作 0.0 即走原路
    float blur;
    Bounds bounds;
    Bounds content_mask;
    Hsla color;
    AtlasTile tile;
    TransformationMatrix transformation;
    // [bees] 圆角内容遮罩，scene.rs 的 MonochromeSprite 与 SubpixelSprite 末尾字段（两者同布局，共用此 struct）
    CornerMask corner_mask;
};

struct MonochromeSpriteVertexOutput {
    float4 position: SV_Position;
    float2 tile_position: POSITION;
    nointerpolation float4 color: COLOR;
    // [bees] 片元按它取圆角内容遮罩；输出与输入两侧同位
    nointerpolation uint sprite_id: TEXCOORD0;
    float4 clip_distance: SV_ClipDistance;
};

struct MonochromeSpriteFragmentInput {
    float4 position: SV_Position;
    float2 tile_position: POSITION;
    nointerpolation float4 color: COLOR;
    nointerpolation uint sprite_id: TEXCOORD0;
    float4 clip_distance: SV_ClipDistance;
};

StructuredBuffer<MonochromeSprite> mono_sprites: register(t1);

MonochromeSpriteVertexOutput monochrome_sprite_vertex(uint vertex_id: SV_VertexID, uint instance_id: SV_InstanceID) {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    uint sprite_id = batch_start_index + instance_id;
    MonochromeSprite sprite = mono_sprites[sprite_id];
    Bounds bounds = sprite.bounds;
    float2 tile_position;
    if (sprite.blur > 0.0) {
        // [bees] 字形自身模糊：四边各外扩 2σ，图集坐标随之外推到图块外；片元只在图块内取样
        float reach = 2.0 * sprite.blur;
        bounds.origin -= reach;
        bounds.size += 2.0 * reach;
        float2 atlas_size;
        t_sprite.GetDimensions(atlas_size.x, atlas_size.y);
        tile_position = (float2(sprite.tile.bounds.origin) - reach + unit_vertex * (float2(sprite.tile.bounds.size) + 2.0 * reach)) / atlas_size;
    } else if (sprite.blur < 0.0) {
        // [bees] 粒子凝聚成字：按剩余凝聚距离外扩顶点与图集坐标，承接微粒下落汇聚
        float v = -sprite.blur;
        float scale = floor(v) * 0.25;
        float rem = 1.0 - frac(v);
        float reach = ceil(rem * rem * 9.0 * scale + 2.5 * scale);
        bounds.origin -= reach;
        bounds.size += 2.0 * reach;
        float2 atlas_size;
        t_sprite.GetDimensions(atlas_size.x, atlas_size.y);
        tile_position = (float2(sprite.tile.bounds.origin) - reach + unit_vertex * (float2(sprite.tile.bounds.size) + 2.0 * reach)) / atlas_size;
    } else {
        tile_position = to_tile_position(unit_vertex, sprite.tile);
    }
    float4 device_position =
        to_device_position_transformed(unit_vertex, bounds, sprite.transformation);
    float4 clip_distance = distance_from_clip_rect_transformed(unit_vertex, bounds, sprite.content_mask, sprite.transformation);
    float4 color = hsla_to_rgba(sprite.color);

    MonochromeSpriteVertexOutput output;
    output.position = device_position;
    output.tile_position = tile_position;
    output.color = color;
    output.sprite_id = sprite_id;
    output.clip_distance = clip_distance;
    return output;
}

// [bees] 字形自身模糊的覆盖率，逐式照 shaders.metal 的 glyph_blur_coverage：以 σ 为标准差的高斯核，
// 32 个取样点按金角螺线（Vogel）等面积铺满半径 2σ 的圆盘，整盘按逐像素的交错梯度噪声转一个角；
// 图块外的点记 0，图块内的取样坐标夹进半个像素，邻字不渗进来。图集没有 mip，取 SampleLevel 0
float glyph_blur_coverage(float2 tile_position, AtlasTile tile, float sigma, float2 frag) {
    const uint TAPS = 32;
    const float GOLDEN = 2.39996323;
    float2 atlas_size;
    t_sprite.GetDimensions(atlas_size.x, atlas_size.y);
    float2 p = tile_position * atlas_size;
    float2 lo = float2(tile.bounds.origin);
    float2 hi = lo + float2(tile.bounds.size);
    float reach = 2.0 * sigma;
    float spin = frac(52.9829189 * frac(dot(frag, float2(0.06711056, 0.00583715)))) * 6.2831853;
    float sum = 0.0;
    float total = 0.0;
    [unroll]
    for (uint i = 0; i < TAPS; i++) {
        float r = reach * sqrt((float(i) + 0.5) / float(TAPS));
        float a = float(i) * GOLDEN + spin;
        float2 q = p + r * float2(cos(a), sin(a));
        float w = exp(-0.5 * r * r / (sigma * sigma));
        float inside = (all(q >= lo) && all(q <= hi)) ? 1.0 : 0.0;
        sum += w * inside * t_sprite.SampleLevel(s_sprite, tile_uv(q, lo, hi, atlas_size), 0).r;
        total += w;
    }
    return sum / total;
}

// [bees] Dave Hoskins 无 sin 哈希：4 ALU 指令，Metal 与 HLSL 精度零偏差
float glyph_hash(float2 p) {
    float3 q = frac(float3(p.x, p.y, p.x) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return frac((q.x + q.y) * q.z);
}

float glyph_tile_sample(float2 atlas_size, float2 lo, float2 hi, float2 q) {
    float inside = (all(q >= lo) && all(q <= hi)) ? 1.0 : 0.0;
    return t_sprite.SampleLevel(s_sprite, tile_uv(q, lo, hi, atlas_size), 0).r * inside;
}

// [bees] 粒子凝聚成字覆盖率（仅 3 次图集采样，与 shaders.metal 逐式同构，零高斯模糊；格距约 2.4pt、彼此分开的约 1pt 小方点由稀到密落在笔画上，进度 > 0.36 才融为实墨；抵达星屑只在开头一小段、稀疏）
float glyph_coalesce_coverage(float2 tile_position, AtlasTile tile, float scale, float progress) {
    float2 atlas_size;
    t_sprite.GetDimensions(atlas_size.x, atlas_size.y);
    float2 p_px = tile_position * atlas_size;
    float2 lo = float2(tile.bounds.origin);
    float2 hi = lo + float2(tile.bounds.size);
    float2 sz = max(hi - lo, float2(1.0, 1.0));
    float2 local = p_px - lo;
    float2 u = clamp(local / sz, float2(0.0, 0.0), float2(1.0, 1.0));
    float t = saturate(progress);
    float rem = 1.0 - t;
    float rem2 = rem * rem;
    float cell_px = max(2.4 * scale, 2.2);
    float aa = max(0.42 * scale, 0.42);
    float pull_y = rem2 * 2.0 * scale;
    float2 sample_local = local - float2(0.0, pull_y);
    float exact_cov = glyph_tile_sample(atlas_size, lo, hi, lo + sample_local);

    // Layer 1：主字形方格点阵星座（锐利方像素块从字骨中浮现并逐格点亮）
    float2 g1 = sample_local / cell_px;
    float2 ci1 = floor(g1);
    float2 cf1 = frac(g1);
    float2 seed1 = ci1 + floor(lo * 0.25) * 0.37;
    float h1a = glyph_hash(seed1 + float2(13.7, 29.3));
    float h1b = glyph_hash(seed1 + float2(47.1, 11.9));
    float h1c = glyph_hash(seed1 + float2(71.3, 61.7));
    float cell_ink = max(glyph_tile_sample(atlas_size, lo, hi, lo + (ci1 + 0.5) * cell_px), exact_cov * 0.85);
    float wave1 = h1c * 0.38 + u.x * 0.16 + (1.0 - u.y) * 0.10;
    float cell_t = saturate((t - wave1 * 0.62) / 0.36);
    float2 jitter1 = (float2(h1a, h1b) - 0.5) * (0.30 * rem + 0.03);
    float2 delta1 = abs((cf1 - 0.5 - jitter1) * cell_px);
    float d1 = max(delta1.x, delta1.y);
    float r1 = lerp(0.18, 0.27, cell_t) * cell_px;
    float dot1_shape = 1.0 - smoothstep(r1 - aa, r1 + aa, d1);
    float dot1_env = smoothstep(0.0, 0.14, cell_t) * (1.0 - smoothstep(0.74, 0.98, t));
    float dot1 = dot1_shape * smoothstep(0.07, 0.32, cell_ink) * dot1_env;

    // Layer 2：抵达方像素星屑（承接下方飞入的 GPU 方点粒子流，自下跃入字框）
    float dot2 = 0.0;
    // 星屑只活在开头一段：过了即连取样带哈希整层跳过
    if (t < 0.34) {
        float pull_y2 = rem2 * 4.0 * scale;
        float2 g2 = (local - float2(0.0, pull_y2)) / cell_px + float2(0.5, 0.5);
        float2 ci2 = floor(g2);
        float2 cf2 = frac(g2);
        float2 seed2 = ci2 + floor(lo * 0.25) * 0.53;
        float h2a = glyph_hash(seed2 + float2(19.1, 83.7));
        float h2b = glyph_hash(seed2 + float2(59.3, 23.9));
        float h2c = glyph_hash(seed2 + float2(97.1, 41.3));
        float cell2_ink = glyph_tile_sample(atlas_size, lo, hi, lo + ci2 * cell_px);
        float2 jitter2 = (float2(h2a, h2b) - 0.5) * (0.40 * rem);
        float2 delta2 = abs((cf2 - 0.5 - jitter2) * cell_px);
        float d2 = max(delta2.x, delta2.y);
        float r2 = lerp(0.16, 0.24, h2c) * cell_px;
        float dot2_shape = 1.0 - smoothstep(r2 - aa, r2 + aa, d2);
        float early_env = smoothstep(0.0, 0.06, t) * (1.0 - smoothstep(0.16, 0.34, t));
        dot2 = dot2_shape * smoothstep(0.08, 0.36, cell2_ink) * early_env * step(0.6, h2c);
    }

    // Layer 3：方格星座驻留约半程后平滑融为锐利实墨（保留肉眼清晰的像素播种窗口）
    float solid = 0.0;
    if (t > 0.36) {
        float lock_thresh = h1c * 0.30 + u.x * 0.14;
        float solid_gate = max(smoothstep(lock_thresh + 0.36, lock_thresh + 0.68, t), smoothstep(0.84, 0.98, t));
        solid = exact_cov * solid_gate;
    }

    return saturate(max(solid, max(dot1, dot2 * 0.92)));
}

float4 monochrome_sprite_fragment(MonochromeSpriteFragmentInput input): SV_Target {
    MonochromeSprite sprite = mono_sprites[input.sprite_id];
    // 原路的取样留在分支外：Sample 带隐式导数，fxc 不收它进非一致的分支
    float sample = t_sprite.Sample(s_sprite, sprite_uv(input.tile_position, sprite.tile)).r;
    if (sprite.blur > 0.0) {
        sample = glyph_blur_coverage(input.tile_position, sprite.tile, sprite.blur, input.position.xy);
    } else if (sprite.blur < 0.0) {
        float v = -sprite.blur;
        sample = glyph_coalesce_coverage(input.tile_position, sprite.tile, floor(v) * 0.25, frac(v));
    }
    float alpha_corrected = apply_contrast_and_gamma_correction(sample, input.color.rgb, grayscale_enhanced_contrast, gamma_ratios);
    // [bees] 圆角内容遮罩
    float mask = corner_mask_alpha(input.position.xy, sprite.corner_mask);
    return float4(input.color.rgb, input.color.a * alpha_corrected * mask);
}

MonochromeSpriteVertexOutput subpixel_sprite_vertex(uint vertex_id: SV_VertexID, uint instance_id: SV_InstanceID) {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    uint sprite_id = batch_start_index + instance_id;
    MonochromeSprite sprite = mono_sprites[sprite_id];
    // SubpixelSprite 的同位字段是 pad（非 blur），恒走无外扩图集坐标，避免 ClearType 采样越出字形块
    float2 tile_position = to_tile_position(unit_vertex, sprite.tile);
    float4 device_position =
        to_device_position_transformed(unit_vertex, sprite.bounds, sprite.transformation);
    float4 clip_distance = distance_from_clip_rect_transformed(unit_vertex, sprite.bounds, sprite.content_mask, sprite.transformation);
    float4 color = hsla_to_rgba(sprite.color);

    MonochromeSpriteVertexOutput output;
    output.position = device_position;
    output.tile_position = tile_position;
    output.color = color;
    output.sprite_id = sprite_id;
    output.clip_distance = clip_distance;
    return output;
}

SubpixelSpriteFragmentOutput subpixel_sprite_fragment(MonochromeSpriteFragmentInput input) {
    MonochromeSprite sprite = mono_sprites[input.sprite_id];
    float3 sample = t_sprite.Sample(s_sprite, sprite_uv(input.tile_position, sprite.tile)).rgb;
    if (is_bgr) {
        sample = sample.bgr;
    }
    float3 alpha_corrected = apply_contrast_and_gamma_correction3(sample, input.color.rgb, subpixel_enhanced_contrast, gamma_ratios);

    // [bees] 圆角内容遮罩：subpixel 与 mono 同一个 t1 槽、同布局
    float mask = corner_mask_alpha(input.position.xy, mono_sprites[input.sprite_id].corner_mask);

    SubpixelSpriteFragmentOutput output;
    output.foreground = float4(input.color.rgb, 1.0f);
    output.alpha = float4(input.color.a * alpha_corrected * mask, 1.0f);
    return output;
}

/*
**
**              Polychrome sprites
**
*/

struct PolychromeSprite {
    uint order;
    // [bees] 占原先的 pad 位：图片裁进同一种角，与 scene.rs 的 PolychromeSprite 同位
    float corner_shape;
    uint grayscale;
    float opacity;
    Bounds bounds;
    Bounds content_mask;
    Corners corner_radii;
    AtlasTile tile;
    // [bees] 圆角内容遮罩，scene.rs 的 PolychromeSprite 末尾字段
    CornerMask corner_mask;
};

struct PolychromeSpriteVertexOutput {
    nointerpolation uint sprite_id: TEXCOORD0;
    float4 position: SV_Position;
    float2 tile_position: POSITION;
    float4 clip_distance: SV_ClipDistance;
};

struct PolychromeSpriteFragmentInput {
    nointerpolation uint sprite_id: TEXCOORD0;
    float4 position: SV_Position;
    float2 tile_position: POSITION;
};

StructuredBuffer<PolychromeSprite> poly_sprites: register(t1);

PolychromeSpriteVertexOutput polychrome_sprite_vertex(uint vertex_id: SV_VertexID, uint instance_id: SV_InstanceID) {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    uint sprite_id = batch_start_index + instance_id;
    PolychromeSprite sprite = poly_sprites[sprite_id];
    float4 device_position = to_device_position(unit_vertex, sprite.bounds);
    float4 clip_distance = distance_from_clip_rect(unit_vertex, sprite.bounds,
                                                    sprite.content_mask);
    float2 tile_position = to_tile_position(unit_vertex, sprite.tile);

    PolychromeSpriteVertexOutput output;
    output.position = device_position;
    output.tile_position = tile_position;
    output.sprite_id = sprite_id;
    output.clip_distance = clip_distance;
    return output;
}

float4 polychrome_sprite_fragment(PolychromeSpriteFragmentInput input): SV_Target {
    PolychromeSprite sprite = poly_sprites[input.sprite_id];
    float4 sample = t_sprite.Sample(s_sprite, sprite_uv(input.tile_position, sprite.tile));
    float distance = shaped_quad_sdf(input.position.xy, sprite.bounds, sprite.corner_radii,
                                     sprite.corner_shape);

    float4 color = sample;
    if (sprite.grayscale != 0u) {
        float3 grayscale = dot(color.rgb, GRAYSCALE_FACTORS);
        color = float4(grayscale, sample.a);
    }
    // [bees] 圆角内容遮罩
    color.a *= sprite.opacity * saturate(0.5 - distance) * corner_mask_alpha(input.position.xy, sprite.corner_mask);
    return color;
}

/*
**
**              Surface Underlay (GPU Portal Punch-Through)
**
*/

struct SurfaceUnderlay {
    Bounds bounds;
    Bounds content_mask;
    Corners corner_radii;
    float corner_shape;
    float opacity;
    CornerMask corner_mask;
};

struct SurfaceUnderlayVertexOutput {
    nointerpolation uint surface_id: TEXCOORD0;
    float4 position: SV_Position;
    float4 clip_distance: SV_ClipDistance;
};

struct SurfaceUnderlayFragmentInput {
    nointerpolation uint surface_id: TEXCOORD0;
    float4 position: SV_Position;
};

StructuredBuffer<SurfaceUnderlay> surface_underlays: register(t1);

SurfaceUnderlayVertexOutput surface_underlay_vertex(uint vertex_id: SV_VertexID, uint instance_id: SV_InstanceID) {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    uint surface_id = batch_start_index + instance_id;
    SurfaceUnderlay surface = surface_underlays[surface_id];
    float4 device_position = to_device_position(unit_vertex, surface.bounds);
    float4 clip_distance = distance_from_clip_rect(unit_vertex, surface.bounds, surface.content_mask);

    SurfaceUnderlayVertexOutput output;
    output.surface_id = surface_id;
    output.position = device_position;
    output.clip_distance = clip_distance;
    return output;
}

float4 surface_underlay_fragment(SurfaceUnderlayFragmentInput input): SV_Target {
    SurfaceUnderlay surface = surface_underlays[input.surface_id];
    float distance = shaped_quad_sdf(input.position.xy, surface.bounds, surface.corner_radii, surface.corner_shape);
    float coverage = saturate(0.5 - distance);
    return float4(0.0, 0.0, 0.0, coverage * surface.opacity * corner_mask_alpha(input.position.xy, surface.corner_mask));
}
