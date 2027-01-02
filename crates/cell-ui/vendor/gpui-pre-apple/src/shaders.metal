// [INPUT]: 依赖 [cell] [INPUT]: 依赖 Scene 的设备坐标图元、裁剪与纹理。
// [OUTPUT]: 提供 Metal 图元着色，阴影顶点保留高斯尾与零模糊的半像素 AA；视频透孔只出覆盖率供 destination-out 擦薄；backdrop 合成输出预乘值，可提饱和，[bees] 可取 Quad 同一个超椭圆角；磨砂玻璃高光输出预乘白供加法叠加；三角网按每帧的仿射出预乘逐顶点色，画进路径的 MSAA 中间纹理；[bees] 粒子按爆内时刻在顶点里现算光痕的头与运动模糊的尾（含方像素、ASCII 微字形、SEED_PIXEL 与 THINK_PIXEL），片元出软边预乘色；[bees] 等高线地形按逐像素高度画线；[bees] 通行证舞台（CCGrainient 与 CCPass 的移植）逐像素现算颗粒渐变，粒子路径与卡里的墨解析地现算，卡身、芯片与玻璃出预乘色；[bees] 像素化图片按仿射画图集里的图，片元吸到格心、四点取均值、可量化色阶，局部圆角按屏幕梯度抗锯齿；[bees] 牌的特效（fx 一节）按模式现算闪箔、全息、多彩、负片、溶解、读窗火焰、全窗棱镜扫光、GPU 硬件字符场（GlyphField）与梦幻泡影（DreamBubble），读帧拷贝或快照按像素坐标 read，出预乘色；[cell] 浮卡的贴边流光（edge_aura 一节，CCAura 波前与贴边光的移植）逐像素现算圆角距离场两侧的跑马灯光带与一到两圈波前，出预乘色。
// [POS]: GPU 绘制内核。[bees] 单色字的 blur > 0 走字形自身模糊（glyph_blur_coverage：顶点外扩 2σ，片元在本图块内按金角螺线取 32 点高斯），blur < 0 走粒子凝聚成字（glyph_coalesce_coverage：3 次图集采样，零模糊），blur 为 0 走原路。图集的一切取样经 tile_uv 收在本图块内。corner-shape、模糊与覆盖率共用几何，裁剪不替代形状距离。
//        [bees] 圆角内容遮罩 corner_mask_alpha：quad、影、下划线、单色字、彩图、路径光栅、Surface 与透孔、backdrop 合成、玻璃高光与三角网的片元都乘它，
//        与 quad 外沿同一个 shaped_quad_sdf、同一道 0.5 像素抗锯齿；四角全 0 即答 1。粒子、地形、通行证舞台与 [cell] 贴边流光不收（只按矩形裁）；[bees] 像素化图片以 pixel_image_mask_alpha 逐式同算。backdrop 合成与玻璃高光另认 Figma 平滑角（改写自 gpui-ce 精确档，Apache-2.0；figma-squircle，MIT）。玻璃高光逐式移植 cell-ui iOS 的 ccLinearGlassLight。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md
#include <metal_stdlib>
#include <simd/simd.h>

using namespace metal;

float4 hsla_to_rgba(Hsla hsla);
float3 srgb_to_linear(float3 color);
float3 linear_to_srgb(float3 color);
float4 srgb_to_oklab(float4 color);
float4 oklab_to_srgb(float4 color);
float4 to_device_position(float2 unit_vertex, Bounds_ScaledPixels bounds,
                          constant Size_DevicePixels *viewport_size);
float4 to_device_position_transformed(float2 unit_vertex, Bounds_ScaledPixels bounds,
                          TransformationMatrix transformation,
                          constant Size_DevicePixels *input_viewport_size);

float2 to_tile_position(float2 unit_vertex, AtlasTile tile,
                        constant Size_DevicePixels *atlas_size);
float2 tile_uv(float2 texel, float2 lo, float2 hi, float2 atlas_size);
float2 tile_uv(texture2d<float> atlas, float2 tile_position, AtlasTile tile);
float4 distance_from_clip_rect(float2 unit_vertex, Bounds_ScaledPixels bounds,
                               Bounds_ScaledPixels clip_bounds);
float4 distance_from_clip_rect_transformed(float2 unit_vertex, Bounds_ScaledPixels bounds,
                               Bounds_ScaledPixels clip_bounds, TransformationMatrix transformation);
float corner_dash_velocity(float dv1, float dv2);
float dash_alpha(float t, float period, float length, float dash_velocity,
                 float antialias_threshold);
float quarter_ellipse_sdf(float2 point, float2 radii);
float pick_corner_radius(float2 center_to_point, Corners_ScaledPixels corner_radii);
float quad_sdf(float2 point, Bounds_ScaledPixels bounds,
               Corners_ScaledPixels corner_radii);
float quad_sdf_impl(float2 center_to_point, float corner_radius);
float corner_exponent(float corner_shape);
float shaped_corner_sdf(float2 corner_center_to_point, float corner_radius, float exponent);
float shaped_quad_sdf(float2 point, Bounds_ScaledPixels bounds,
                      Corners_ScaledPixels corner_radii, float corner_shape);
float corner_mask_alpha(float2 point, CornerMask_ScaledPixels mask);
float glyph_blur_coverage(texture2d<float> atlas, float2 tile_position, AtlasTile tile,
                          float sigma, float2 frag);
float glyph_coalesce_coverage(texture2d<float> atlas, float2 tile_position, AtlasTile tile,
                              float scale, float progress);
float gaussian(float x, float sigma);
float2 erf(float2 x);
float blur_along_x(float x, float y, float sigma, float corner,
                   float2 half_size, float exponent);
float4 over(float4 below, float4 above);
float radians(float degrees);
float4 fill_color(Background background, float2 position, Bounds_ScaledPixels bounds,
  float4 solid_color, float4 color0, float4 color1);

struct GradientColor {
  float4 solid;
  float4 color0;
  float4 color1;
};
GradientColor prepare_fill_color(uint tag, uint color_space, Hsla solid, Hsla color0, Hsla color1);

struct QuadVertexOutput {
  uint quad_id [[flat]];
  float4 position [[position]];
  float4 border_color [[flat]];
  float4 background_solid [[flat]];
  float4 background_color0 [[flat]];
  float4 background_color1 [[flat]];
  float clip_distance [[clip_distance]][4];
};

struct QuadFragmentInput {
  uint quad_id [[flat]];
  float4 position [[position]];
  float4 border_color [[flat]];
  float4 background_solid [[flat]];
  float4 background_color0 [[flat]];
  float4 background_color1 [[flat]];
};

vertex QuadVertexOutput quad_vertex(uint unit_vertex_id [[vertex_id]],
                                    uint quad_id [[instance_id]],
                                    constant float2 *unit_vertices
                                    [[buffer(QuadInputIndex_Vertices)]],
                                    constant Quad *quads
                                    [[buffer(QuadInputIndex_Quads)]],
                                    constant Size_DevicePixels *viewport_size
                                    [[buffer(QuadInputIndex_ViewportSize)]]) {
  float2 unit_vertex = unit_vertices[unit_vertex_id];
  Quad quad = quads[quad_id];
  float4 device_position =
      to_device_position(unit_vertex, quad.bounds, viewport_size);
  float4 clip_distance = distance_from_clip_rect(unit_vertex, quad.bounds,
                                                 quad.content_mask.bounds);
  float4 border_color = hsla_to_rgba(quad.border_color);

  GradientColor gradient = prepare_fill_color(
    quad.background.tag,
    quad.background.color_space,
    quad.background.solid,
    quad.background.colors[0].color,
    quad.background.colors[1].color
  );

  return QuadVertexOutput{
      quad_id,
      device_position,
      border_color,
      gradient.solid,
      gradient.color0,
      gradient.color1,
      {clip_distance.x, clip_distance.y, clip_distance.z, clip_distance.w}};
}

float4 quad_color(QuadFragmentInput input, Quad quad);

// [bees] 面的颜色再乘圆角内容遮罩：quad_color 有几处提前返回，遮罩统一乘在出口
fragment float4 quad_fragment(QuadFragmentInput input [[stage_in]],
                              constant Quad *quads
                              [[buffer(QuadInputIndex_Quads)]]) {
  Quad quad = quads[input.quad_id];
  float4 color = quad_color(input, quad);
  color.a *= corner_mask_alpha(input.position.xy, quad.corner_mask);
  return color;
}

float4 quad_color(QuadFragmentInput input, Quad quad) {
  float4 background_color = fill_color(quad.background, input.position.xy, quad.bounds,
    input.background_solid, input.background_color0, input.background_color1);

  bool unrounded = quad.corner_radii.top_left == 0.0 &&
    quad.corner_radii.bottom_left == 0.0 &&
    quad.corner_radii.top_right == 0.0 &&
    quad.corner_radii.bottom_right == 0.0;

  // Fast path when the quad is not rounded and doesn't have any border
  if (quad.border_widths.top == 0.0 &&
      quad.border_widths.left == 0.0 &&
      quad.border_widths.right == 0.0 &&
      quad.border_widths.bottom == 0.0 &&
      unrounded) {
    return background_color;
  }

  float2 size = float2(quad.bounds.size.width, quad.bounds.size.height);
  float2 half_size = size / 2.0;
  float2 point = input.position.xy - float2(quad.bounds.origin.x, quad.bounds.origin.y);
  float2 center_to_point = point - half_size;

  // Signed distance field threshold for inclusion of pixels. 0.5 is the
  // minimum distance between the center of the pixel and the edge.
  const float antialias_threshold = 0.5;

  // Radius of the nearest corner
  float corner_radius = pick_corner_radius(center_to_point, quad.corner_radii);

  // Width of the nearest borders
  float2 border = float2(
    center_to_point.x < 0.0 ? quad.border_widths.left : quad.border_widths.right,
    center_to_point.y < 0.0 ? quad.border_widths.top : quad.border_widths.bottom
  );

  // 0-width borders are reduced so that `inner_sdf >= antialias_threshold`.
  // The purpose of this is to not draw antialiasing pixels in this case.
  float2 reduced_border = float2(
    border.x == 0.0 ? -antialias_threshold : border.x,
    border.y == 0.0 ? -antialias_threshold : border.y);

  // Vector from the corner of the quad bounds to the point, after mirroring
  // the point into the bottom right quadrant. Both components are <= 0.
  float2 corner_to_point = fabs(center_to_point) - half_size;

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
    float2 ellipse_radii = max(float2(0.0), float2(corner_radius) - reduced_border);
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
        fmax(quad.border_widths.bottom, quad.border_widths.top),
        fmax(quad.border_widths.right, quad.border_widths.left));

        float border_width = is_horizontal ? dashed_border.x : dashed_border.y;
        dash_velocity = dv_numerator / border_width;
        t = is_horizontal ? point.x : point.y;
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
              t = (point.x - r_tl) * dash_velocity;
            } else {
              dash_velocity = dv_b;
              t = upto_bl - (point.x - r_bl) * dash_velocity;
            }
          } else {
            if (center_to_point.x < 0.0) {
              dash_velocity = dv_l;
              t = upto_tl - (point.y - r_tl) * dash_velocity;
            } else {
              dash_velocity = dv_r;
              t = upto_r + (point.y - r_tr) * dash_velocity;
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
        border_color.a *= dash_alpha(t, dash_period, dash_length, dash_velocity,
                                     antialias_threshold);
      } else if (unrounded) {
        // When there isn't enough space for the full gap between the
        // two start / end dashes of a straight border, reduce gap to
        // make them fit.
        float dash_gap = max_t - dash_length;
        if (dash_gap > 0.0) {
          float dash_period = dash_length + dash_gap;
          border_color.a *= dash_alpha(t, dash_period, dash_length, dash_velocity,
                                       antialias_threshold);
        }
      }
    }

    // Blend the border on top of the background and then linearly interpolate
    // between the two as we slide inside the background.
    float4 blended_border = over(background_color, border_color);
    color = mix(background_color, blended_border,
                saturate(antialias_threshold - inner_sdf));
  }

  return color * float4(1.0, 1.0, 1.0, saturate(antialias_threshold - outer_sdf));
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
    float antialias_threshold) {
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
float quarter_ellipse_sdf(float2 point, float2 radii) {
  // Scale the space to treat the ellipse like a unit circle
  float2 circle_vec = point / radii;
  float unit_circle_sdf = length(circle_vec) - 1.0;
  // Approximate up-scaling of the length by using the average of the radii.
  //
  // TODO: A better solution would be to use the gradient of the implicit
  // function for an ellipse to approximate a scaling factor.
  return unit_circle_sdf * (radii.x + radii.y) * -0.5;
}

struct ShadowVertexOutput {
  float4 position [[position]];
  float4 color [[flat]];
  uint shadow_id [[flat]];
  float clip_distance [[clip_distance]][4];
};

struct ShadowFragmentInput {
  float4 position [[position]];
  float4 color [[flat]];
  uint shadow_id [[flat]];
};

vertex ShadowVertexOutput shadow_vertex(
    uint unit_vertex_id [[vertex_id]], uint shadow_id [[instance_id]],
    constant float2 *unit_vertices [[buffer(ShadowInputIndex_Vertices)]],
    constant Shadow *shadows [[buffer(ShadowInputIndex_Shadows)]],
    constant Size_DevicePixels *viewport_size
    [[buffer(ShadowInputIndex_ViewportSize)]]) {
  float2 unit_vertex = unit_vertices[unit_vertex_id];
  Shadow shadow = shadows[shadow_id];

  Bounds_ScaledPixels bounds;
  if (shadow.inset == 1u) {
    bounds = shadow.element_bounds;
  } else {
    // [cell] 零模糊也有半设备像素的 SDF 抗锯齿，顶点范围不能切掉它。
    float margin = max(0.5, 3. * shadow.blur_radius);
    bounds = shadow.bounds;
    bounds.origin.x -= margin;
    bounds.origin.y -= margin;
    bounds.size.width += 2. * margin;
    bounds.size.height += 2. * margin;
  }

  float4 device_position =
      to_device_position(unit_vertex, bounds, viewport_size);
  float4 clip_distance =
      distance_from_clip_rect(unit_vertex, bounds, shadow.content_mask.bounds);
  float4 color = hsla_to_rgba(shadow.color);

  return ShadowVertexOutput{
      device_position,
      color,
      shadow_id,
      {clip_distance.x, clip_distance.y, clip_distance.z, clip_distance.w}};
}

fragment float4 shadow_fragment(ShadowFragmentInput input [[stage_in]],
                                constant Shadow *shadows
                                [[buffer(ShadowInputIndex_Shadows)]]) {
  Shadow shadow = shadows[input.shadow_id];

  float2 origin = float2(shadow.bounds.origin.x, shadow.bounds.origin.y);
  float2 size = float2(shadow.bounds.size.width, shadow.bounds.size.height);
  float2 half_size = size / 2.;
  float2 center = origin + half_size;
  float2 point = input.position.xy - center;
  float corner_radius;
  if (point.x < 0.) {
    if (point.y < 0.) {
      corner_radius = shadow.corner_radii.top_left;
    } else {
      corner_radius = shadow.corner_radii.bottom_left;
    }
  } else {
    if (point.y < 0.) {
      corner_radius = shadow.corner_radii.top_right;
    } else {
      corner_radius = shadow.corner_radii.bottom_right;
    }
  }

  float alpha;
  if (shadow.blur_radius == 0.) {
    float distance = shaped_quad_sdf(input.position.xy, shadow.bounds, shadow.corner_radii,
                                     shadow.corner_shape);
    alpha = saturate(0.5 - distance);
  } else {
    // The signal is only non-zero in a limited range, so don't waste samples
    float low = point.y - half_size.y;
    float high = point.y + half_size.y;
    float start = clamp(-3. * shadow.blur_radius, low, high);
    float end = clamp(3. * shadow.blur_radius, low, high);

    // Accumulate samples (we can get away with surprisingly few samples)
    float step = (end - start) / 4.;
    float y = start + step * 0.5;
    alpha = 0.;
    for (int i = 0; i < 4; i++) {
      alpha += blur_along_x(point.x, point.y - y, shadow.blur_radius,
                            corner_radius, half_size,
                            corner_exponent(shadow.corner_shape)) *
               gaussian(y, shadow.blur_radius) * step;
      y += step;
    }
  }

  if (shadow.inset == 1u) {
    // The inset shadow is the complement of the (blurred) hole rect, clipped to the element.
    // `saturate(0.5 - d)` gives a 1-pixel antialiased edge: d <= -0.5 -> 1, d >= 0.5 -> 0.
    alpha = 1. - alpha;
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

struct UnderlineVertexOutput {
  float4 position [[position]];
  float4 color [[flat]];
  uint underline_id [[flat]];
  float clip_distance [[clip_distance]][4];
};

struct UnderlineFragmentInput {
  float4 position [[position]];
  float4 color [[flat]];
  uint underline_id [[flat]];
};

vertex UnderlineVertexOutput underline_vertex(
    uint unit_vertex_id [[vertex_id]], uint underline_id [[instance_id]],
    constant float2 *unit_vertices [[buffer(UnderlineInputIndex_Vertices)]],
    constant Underline *underlines [[buffer(UnderlineInputIndex_Underlines)]],
    constant Size_DevicePixels *viewport_size
    [[buffer(ShadowInputIndex_ViewportSize)]]) {
  float2 unit_vertex = unit_vertices[unit_vertex_id];
  Underline underline = underlines[underline_id];
  float4 device_position =
      to_device_position(unit_vertex, underline.bounds, viewport_size);
  float4 clip_distance = distance_from_clip_rect(unit_vertex, underline.bounds,
                                                 underline.content_mask.bounds);
  float4 color = hsla_to_rgba(underline.color);
  return UnderlineVertexOutput{
      device_position,
      color,
      underline_id,
      {clip_distance.x, clip_distance.y, clip_distance.z, clip_distance.w}};
}

fragment float4 underline_fragment(UnderlineFragmentInput input [[stage_in]],
                                   constant Underline *underlines
                                   [[buffer(UnderlineInputIndex_Underlines)]]) {
  const float WAVE_FREQUENCY = 2.0;
  const float WAVE_HEIGHT_RATIO = 0.8;

  Underline underline = underlines[input.underline_id];
  // [bees] 圆角内容遮罩
  float mask = corner_mask_alpha(input.position.xy, underline.corner_mask);
  if (underline.wavy) {
    float half_thickness = underline.thickness * 0.5;
    float2 origin =
        float2(underline.bounds.origin.x, underline.bounds.origin.y);

    float2 st = ((input.position.xy - origin) / underline.bounds.size.height) -
                float2(0., 0.5);
    float frequency = (M_PI_F * WAVE_FREQUENCY * underline.thickness) / underline.bounds.size.height;
    float amplitude = (underline.thickness * WAVE_HEIGHT_RATIO) / underline.bounds.size.height;

    float sine = sin(st.x * frequency) * amplitude;
    float dSine = cos(st.x * frequency) * amplitude * frequency;
    float distance = (st.y - sine) / sqrt(1. + dSine * dSine);
    float distance_in_pixels = distance * underline.bounds.size.height;
    float distance_from_top_border = distance_in_pixels - half_thickness;
    float distance_from_bottom_border = distance_in_pixels + half_thickness;
    float alpha = saturate(
        0.5 - max(-distance_from_bottom_border, distance_from_top_border));
    return input.color * float4(1., 1., 1., alpha * mask);
  } else {
    return input.color * float4(1., 1., 1., mask);
  }
}

struct MonochromeSpriteVertexOutput {
  float4 position [[position]];
  float2 tile_position;
  float4 color [[flat]];
  float4 clip_distance;
  uint sprite_id [[flat]]; // [bees] 片元按它取圆角内容遮罩
};

struct MonochromeSpriteFragmentInput {
  float4 position [[position]];
  float2 tile_position;
  float4 color [[flat]];
  float4 clip_distance;
  uint sprite_id [[flat]];
};

vertex MonochromeSpriteVertexOutput monochrome_sprite_vertex(
    uint unit_vertex_id [[vertex_id]], uint sprite_id [[instance_id]],
    constant float2 *unit_vertices [[buffer(SpriteInputIndex_Vertices)]],
    constant MonochromeSprite *sprites [[buffer(SpriteInputIndex_Sprites)]],
    constant Size_DevicePixels *viewport_size
    [[buffer(SpriteInputIndex_ViewportSize)]],
    constant Size_DevicePixels *atlas_size
    [[buffer(SpriteInputIndex_AtlasTextureSize)]]) {
  float2 unit_vertex = unit_vertices[unit_vertex_id];
  MonochromeSprite sprite = sprites[sprite_id];
  Bounds_ScaledPixels bounds = sprite.bounds;
  float2 tile_position;
  if (sprite.blur > 0.) {
    // [bees] 字形自身模糊：四边各外扩 2σ，图集坐标随之外推到图块外；片元只在图块内取样
    float reach = 2. * sprite.blur;
    bounds.origin.x -= reach;
    bounds.origin.y -= reach;
    bounds.size.width += 2. * reach;
    bounds.size.height += 2. * reach;
    float2 tile_origin = float2(sprite.tile.bounds.origin.x, sprite.tile.bounds.origin.y);
    float2 tile_size = float2(sprite.tile.bounds.size.width, sprite.tile.bounds.size.height);
    tile_position = (tile_origin - reach + unit_vertex * (tile_size + 2. * reach)) /
                    float2((float)atlas_size->width, (float)atlas_size->height);
  } else if (sprite.blur < 0.) {
    // [bees] 粒子凝聚成字：按剩余凝聚距离外扩顶点与图集坐标，承接微粒下落汇聚
    float v = -sprite.blur;
    float scale = floor(v) * 0.25;
    float rem = 1.0 - fract(v);
    float reach = ceil(rem * rem * 9.0 * scale + 2.5 * scale);
    bounds.origin.x -= reach;
    bounds.origin.y -= reach;
    bounds.size.width += 2.0 * reach;
    bounds.size.height += 2.0 * reach;
    float2 tile_origin = float2(sprite.tile.bounds.origin.x, sprite.tile.bounds.origin.y);
    float2 tile_size = float2(sprite.tile.bounds.size.width, sprite.tile.bounds.size.height);
    tile_position = (tile_origin - reach + unit_vertex * (tile_size + 2.0 * reach)) /
                    float2((float)atlas_size->width, (float)atlas_size->height);
  } else {
    tile_position = to_tile_position(unit_vertex, sprite.tile, atlas_size);
  }
  float4 device_position =
      to_device_position_transformed(unit_vertex, bounds, sprite.transformation, viewport_size);
  float4 clip_distance = distance_from_clip_rect_transformed(unit_vertex, bounds,
                                                 sprite.content_mask.bounds, sprite.transformation);
  float4 color = hsla_to_rgba(sprite.color);
  return MonochromeSpriteVertexOutput{
      device_position,
      tile_position,
      color,
      {clip_distance.x, clip_distance.y, clip_distance.z, clip_distance.w},
      sprite_id};
}

fragment float4 monochrome_sprite_fragment(
    MonochromeSpriteFragmentInput input [[stage_in]],
    constant MonochromeSprite *sprites [[buffer(SpriteInputIndex_Sprites)]],
    texture2d<float> atlas_texture [[texture(SpriteInputIndex_AtlasTexture)]]) {
  if (any(input.clip_distance < float4(0.0))) {
    return float4(0.0);
  }

  MonochromeSprite sprite = sprites[input.sprite_id];
  float coverage;
  if (sprite.blur > 0.) {
    // [bees] 字形自身模糊
    coverage = glyph_blur_coverage(atlas_texture, input.tile_position, sprite.tile,
                                   sprite.blur, input.position.xy);
  } else if (sprite.blur < 0.) {
    // [bees] 粒子凝聚成字
    float v = -sprite.blur;
    coverage = glyph_coalesce_coverage(atlas_texture, input.tile_position, sprite.tile,
                                       floor(v) * 0.25, fract(v));
  } else {
    constexpr sampler atlas_texture_sampler(mag_filter::linear,
                                            min_filter::linear);
    coverage = atlas_texture.sample(atlas_texture_sampler,
                                    tile_uv(atlas_texture, input.tile_position, sprite.tile)).a;
  }
  float4 color = input.color;
  // [bees] 圆角内容遮罩
  color.a *= coverage * corner_mask_alpha(input.position.xy, sprite.corner_mask);
  return color;
}

// [bees] 字形自身模糊的覆盖率：以 σ 为标准差的高斯核，32 个取样点按金角螺线（Vogel）等面积铺满半径 2σ 的圆盘，
// 每点按高斯权重，整盘按逐像素的交错梯度噪声转一个角，把环状重影化成细颗粒。
// 只认这枚字形自己的图块：落在图块外的点覆盖率记 0（字形栅格外本就透明），落在里面的取样坐标夹进半个像素，
// 线性过滤不会读到图集里紧挨着的邻字。图集没有 mip，取 level(0)。
float glyph_blur_coverage(texture2d<float> atlas, float2 tile_position, AtlasTile tile,
                          float sigma, float2 frag) {
  const uint TAPS = 32;
  const float GOLDEN = 2.39996323;
  constexpr sampler s(mag_filter::linear, min_filter::linear);
  float2 atlas_size = float2(atlas.get_width(), atlas.get_height());
  float2 p = tile_position * atlas_size;
  float2 lo = float2(tile.bounds.origin.x, tile.bounds.origin.y);
  float2 hi = lo + float2(tile.bounds.size.width, tile.bounds.size.height);
  float reach = 2. * sigma;
  float spin = fract(52.9829189 * fract(dot(frag, float2(0.06711056, 0.00583715)))) * 6.2831853;
  float sum = 0.;
  float total = 0.;
  for (uint i = 0; i < TAPS; i++) {
    float r = reach * sqrt((float(i) + 0.5) / float(TAPS));
    float a = float(i) * GOLDEN + spin;
    float2 q = p + r * float2(cos(a), sin(a));
    float w = exp(-0.5 * r * r / (sigma * sigma));
    float inside = float(all(q >= lo) && all(q <= hi));
    sum += w * inside * atlas.sample(s, tile_uv(q, lo, hi, atlas_size), level(0)).a;
    total += w;
  }
  return sum / total;
}

// [bees] Dave Hoskins 无 sin 哈希：4 ALU 指令，Metal 与 HLSL 精度零偏差
float glyph_hash(float2 p) {
  float3 q = fract(float3(p.x, p.y, p.x) * 0.1031);
  q += dot(q, q.yzx + 33.33);
  return fract((q.x + q.y) * q.z);
}

float glyph_tile_sample(texture2d<float> atlas, float2 atlas_size,
                        float2 lo, float2 hi, float2 q) {
  constexpr sampler s(mag_filter::linear, min_filter::linear);
  float inside = float(all(q >= lo) && all(q <= hi));
  return atlas.sample(s, tile_uv(q, lo, hi, atlas_size), level(0)).a * inside;
}

// [bees] 粒子凝聚成字覆盖率（仅 3 次图集采样，与 shaders.hlsl 逐式同构，零高斯模糊；格距约 2.4pt、彼此分开的约 1pt 小方点由稀到密落在笔画上，进度 > 0.36 才融为实墨；抵达星屑只在开头一小段、稀疏）
float glyph_coalesce_coverage(texture2d<float> atlas, float2 tile_position, AtlasTile tile,
                              float scale, float progress) {
  float2 atlas_size = float2(atlas.get_width(), atlas.get_height());
  float2 p_px = tile_position * atlas_size;
  float2 lo = float2(tile.bounds.origin.x, tile.bounds.origin.y);
  float2 hi = lo + float2(tile.bounds.size.width, tile.bounds.size.height);
  float2 sz = max(hi - lo, float2(1.0));
  float2 local = p_px - lo;
  float2 u = clamp(local / sz, float2(0.0), float2(1.0));
  float t = saturate(progress);
  float rem = 1.0 - t;
  float rem2 = rem * rem;
  float cell_px = max(2.4 * scale, 2.2);
  float aa = max(0.42 * scale, 0.42);
  float pull_y = rem2 * 2.0 * scale;
  float2 sample_local = local - float2(0.0, pull_y);
  float exact_cov = glyph_tile_sample(atlas, atlas_size, lo, hi, lo + sample_local);

  // Layer 1：主字形方格点阵星座（锐利方像素块从字骨中浮现并逐格点亮）
  float2 g1 = sample_local / cell_px;
  float2 ci1 = floor(g1);
  float2 cf1 = fract(g1);
  float2 seed1 = ci1 + floor(lo * 0.25) * 0.37;
  float h1a = glyph_hash(seed1 + float2(13.7, 29.3));
  float h1b = glyph_hash(seed1 + float2(47.1, 11.9));
  float h1c = glyph_hash(seed1 + float2(71.3, 61.7));
  float cell_ink = max(glyph_tile_sample(atlas, atlas_size, lo, hi, lo + (ci1 + 0.5) * cell_px), exact_cov * 0.85);
  float wave1 = h1c * 0.38 + u.x * 0.16 + (1.0 - u.y) * 0.10;
  float cell_t = saturate((t - wave1 * 0.62) / 0.36);
  float2 jitter1 = (float2(h1a, h1b) - 0.5) * (0.30 * rem + 0.03);
  float2 delta1 = fabs((cf1 - 0.5 - jitter1) * cell_px);
  float d1 = max(delta1.x, delta1.y);
  float r1 = mix(0.18, 0.27, cell_t) * cell_px;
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
    float2 cf2 = fract(g2);
    float2 seed2 = ci2 + floor(lo * 0.25) * 0.53;
    float h2a = glyph_hash(seed2 + float2(19.1, 83.7));
    float h2b = glyph_hash(seed2 + float2(59.3, 23.9));
    float h2c = glyph_hash(seed2 + float2(97.1, 41.3));
    float cell2_ink = glyph_tile_sample(atlas, atlas_size, lo, hi, lo + ci2 * cell_px);
    float2 jitter2 = (float2(h2a, h2b) - 0.5) * (0.40 * rem);
    float2 delta2 = fabs((cf2 - 0.5 - jitter2) * cell_px);
    float d2 = max(delta2.x, delta2.y);
    float r2 = mix(0.16, 0.24, h2c) * cell_px;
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

struct PolychromeSpriteVertexOutput {
  float4 position [[position]];
  float2 tile_position;
  uint sprite_id [[flat]];
  float clip_distance [[clip_distance]][4];
};

struct PolychromeSpriteFragmentInput {
  float4 position [[position]];
  float2 tile_position;
  uint sprite_id [[flat]];
};

vertex PolychromeSpriteVertexOutput polychrome_sprite_vertex(
    uint unit_vertex_id [[vertex_id]], uint sprite_id [[instance_id]],
    constant float2 *unit_vertices [[buffer(SpriteInputIndex_Vertices)]],
    constant PolychromeSprite *sprites [[buffer(SpriteInputIndex_Sprites)]],
    constant Size_DevicePixels *viewport_size
    [[buffer(SpriteInputIndex_ViewportSize)]],
    constant Size_DevicePixels *atlas_size
    [[buffer(SpriteInputIndex_AtlasTextureSize)]]) {

  float2 unit_vertex = unit_vertices[unit_vertex_id];
  PolychromeSprite sprite = sprites[sprite_id];
  float4 device_position =
      to_device_position(unit_vertex, sprite.bounds, viewport_size);
  float4 clip_distance = distance_from_clip_rect(unit_vertex, sprite.bounds,
                                                 sprite.content_mask.bounds);
  float2 tile_position = to_tile_position(unit_vertex, sprite.tile, atlas_size);
  return PolychromeSpriteVertexOutput{
      device_position,
      tile_position,
      sprite_id,
      {clip_distance.x, clip_distance.y, clip_distance.z, clip_distance.w}};
}

fragment float4 polychrome_sprite_fragment(
    PolychromeSpriteFragmentInput input [[stage_in]],
    constant PolychromeSprite *sprites [[buffer(SpriteInputIndex_Sprites)]],
    texture2d<float> atlas_texture [[texture(SpriteInputIndex_AtlasTexture)]]) {
  PolychromeSprite sprite = sprites[input.sprite_id];
  constexpr sampler atlas_texture_sampler(mag_filter::linear,
                                          min_filter::linear);
  float4 sample = atlas_texture.sample(
      atlas_texture_sampler, tile_uv(atlas_texture, input.tile_position, sprite.tile));
  float distance = shaped_quad_sdf(input.position.xy, sprite.bounds,
                                   sprite.corner_radii, sprite.corner_shape);

  float4 color = sample;
  if (sprite.grayscale) {
    float grayscale = 0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b;
    color.r = grayscale;
    color.g = grayscale;
    color.b = grayscale;
  }
  // [bees] 圆角内容遮罩
  color.a *= sprite.opacity * saturate(0.5 - distance) * corner_mask_alpha(input.position.xy, sprite.corner_mask);
  return color;
}

struct PathRasterizationVertexOutput {
  float4 position [[position]];
  float2 st_position;
  uint vertex_id [[flat]];
  float clip_rect_distance [[clip_distance]][4];
};

struct PathRasterizationFragmentInput {
  float4 position [[position]];
  float2 st_position;
  uint vertex_id [[flat]];
};

vertex PathRasterizationVertexOutput path_rasterization_vertex(
  uint vertex_id [[vertex_id]],
  constant PathRasterizationVertex *vertices [[buffer(PathRasterizationInputIndex_Vertices)]],
  constant Size_DevicePixels *atlas_size [[buffer(PathRasterizationInputIndex_ViewportSize)]]
) {
  PathRasterizationVertex v = vertices[vertex_id];
  float2 vertex_position = float2(v.xy_position.x, v.xy_position.y);
  float4 position = float4(
    vertex_position * float2(2. / atlas_size->width, -2. / atlas_size->height) + float2(-1., 1.),
    0.,
    1.
  );
  return PathRasterizationVertexOutput{
      position,
      float2(v.st_position.x, v.st_position.y),
      vertex_id,
      {
        v.xy_position.x - v.bounds.origin.x,
        v.bounds.origin.x + v.bounds.size.width - v.xy_position.x,
        v.xy_position.y - v.bounds.origin.y,
        v.bounds.origin.y + v.bounds.size.height - v.xy_position.y
      }
  };
}

fragment float4 path_rasterization_fragment(
  PathRasterizationFragmentInput input [[stage_in]],
  constant PathRasterizationVertex *vertices [[buffer(PathRasterizationInputIndex_Vertices)]]
) {
  float2 dx = dfdx(input.st_position);
  float2 dy = dfdy(input.st_position);

  PathRasterizationVertex v = vertices[input.vertex_id];
  Background background = v.color;
  Bounds_ScaledPixels path_bounds = v.bounds;
  float alpha;
  if (length(float2(dx.x, dy.x)) < 0.001) {
    alpha = 1.0;
  } else {
    float2 gradient = float2(
      (2. * input.st_position.x) * dx.x - dx.y,
      (2. * input.st_position.x) * dy.x - dy.y
    );
    float f = (input.st_position.x * input.st_position.x) - input.st_position.y;
    float distance = f / length(gradient);
    alpha = saturate(0.5 - distance);
  }
  // [bees] 圆角内容遮罩：中间纹理与帧同坐标
  alpha *= corner_mask_alpha(input.position.xy, v.corner_mask);

  GradientColor gradient_color = prepare_fill_color(
    background.tag,
    background.color_space,
    background.solid,
    background.colors[0].color,
    background.colors[1].color
  );

  float4 color = fill_color(
    background,
    input.position.xy,
    path_bounds,
    gradient_color.solid,
    gradient_color.color0,
    gradient_color.color1
  );
  return float4(color.rgb * color.a * alpha, alpha * color.a);
}

struct PathSpriteVertexOutput {
  float4 position [[position]];
  float2 texture_coords;
};

vertex PathSpriteVertexOutput path_sprite_vertex(
  uint unit_vertex_id [[vertex_id]],
  uint sprite_id [[instance_id]],
  constant float2 *unit_vertices [[buffer(SpriteInputIndex_Vertices)]],
  constant PathSprite *sprites [[buffer(SpriteInputIndex_Sprites)]],
  constant Size_DevicePixels *viewport_size [[buffer(SpriteInputIndex_ViewportSize)]]
) {
  float2 unit_vertex = unit_vertices[unit_vertex_id];
  PathSprite sprite = sprites[sprite_id];
  // Don't apply content mask because it was already accounted for when
  // rasterizing the path.
  float4 device_position =
      to_device_position(unit_vertex, sprite.bounds, viewport_size);

  float2 screen_position = float2(sprite.bounds.origin.x, sprite.bounds.origin.y) + unit_vertex * float2(sprite.bounds.size.width, sprite.bounds.size.height);
  float2 texture_coords = screen_position / float2(viewport_size->width, viewport_size->height);

  return PathSpriteVertexOutput{
    device_position,
    texture_coords
  };
}

// [bees] 预排图集的复制回帧（metal_renderer/path_atlas.rs）：Path 批与 Mesh 批先在帧外光栅化进视口大小的页，
// 一枚精灵是帧上的框与它在页上的左上角，按页坐标取样。结构与 path_atlas.rs 的 AtlasSprite 逐字段同布局（24 字节）
struct AtlasSprite {
  Bounds_ScaledPixels bounds;
  packed_float2 atlas_origin;
};

vertex PathSpriteVertexOutput atlas_sprite_vertex(
  uint unit_vertex_id [[vertex_id]],
  uint sprite_id [[instance_id]],
  constant float2 *unit_vertices [[buffer(0)]],
  constant AtlasSprite *sprites [[buffer(1)]],
  constant Size_DevicePixels *viewport_size [[buffer(2)]],
  constant float2 *texture_size [[buffer(5)]]
) {
  float2 unit_vertex = unit_vertices[unit_vertex_id];
  AtlasSprite sprite = sprites[sprite_id];
  float4 device_position = to_device_position(unit_vertex, sprite.bounds, viewport_size);
  float2 local = float2(sprite.atlas_origin) + unit_vertex * float2(sprite.bounds.size.width, sprite.bounds.size.height);
  return PathSpriteVertexOutput{device_position, local / *texture_size};
}

fragment float4 path_sprite_fragment(
  PathSpriteVertexOutput input [[stage_in]],
  texture2d<float> intermediate_texture [[texture(SpriteInputIndex_AtlasTexture)]]
) {
  constexpr sampler intermediate_texture_sampler(mag_filter::linear, min_filter::linear);
  return intermediate_texture.sample(intermediate_texture_sampler, input.texture_coords);
}

// [cell] 每帧带圆角、预乘透明度、方向/cover UV和真实YUV矩阵。
struct SurfaceVertexOutput {
  float4 position [[position]];
  float2 texture_position;
  uint surface_id [[flat]];
  float clip_distance [[clip_distance]][4];
};

struct SurfaceFragmentInput {
  float4 position [[position]];
  float2 texture_position;
  uint surface_id [[flat]];
};

vertex SurfaceVertexOutput surface_vertex(
    uint unit_vertex_id [[vertex_id]], uint surface_id [[instance_id]],
    constant float2 *unit_vertices [[buffer(SurfaceInputIndex_Vertices)]],
    constant SurfaceBounds *surfaces [[buffer(SurfaceInputIndex_Surfaces)]],
    constant Size_DevicePixels *viewport_size [[buffer(SurfaceInputIndex_ViewportSize)]],
    constant Size_DevicePixels *texture_size [[buffer(SurfaceInputIndex_TextureSize)]]) {
  float2 unit_vertex = unit_vertices[unit_vertex_id];
  SurfaceBounds surface = surfaces[surface_id];
  float4 device_position = to_device_position(unit_vertex, surface.bounds, viewport_size);
  float4 clip_distance = distance_from_clip_rect(unit_vertex, surface.bounds, surface.content_mask.bounds);
  float2 uv = float2(surface.uv_transform[0] * unit_vertex.x + surface.uv_transform[2] * unit_vertex.y + surface.uv_transform[4],
                     surface.uv_transform[1] * unit_vertex.x + surface.uv_transform[3] * unit_vertex.y + surface.uv_transform[5]);
  return SurfaceVertexOutput{device_position, uv, surface_id,
      {clip_distance.x, clip_distance.y, clip_distance.z, clip_distance.w}};
}

fragment float4 surface_fragment(SurfaceFragmentInput input [[stage_in]],
                                 constant SurfaceBounds *surfaces [[buffer(SurfaceInputIndex_Surfaces)]],
                                 texture2d<float> y_texture [[texture(SurfaceInputIndex_YTexture)]],
                                 texture2d<float> cb_cr_texture [[texture(SurfaceInputIndex_CbCrTexture)]]) {
  constexpr sampler texture_sampler(mag_filter::linear, min_filter::linear, address::clamp_to_edge);
  SurfaceBounds surface = surfaces[input.surface_id];
  float coverage = saturate(0.5 - quad_sdf(input.position.xy, surface.bounds, surface.corner_radii));
  // [bees] 圆角内容遮罩
  float alpha = coverage * surface.opacity * corner_mask_alpha(input.position.xy, surface.corner_mask);
  float4 yuv = float4(y_texture.sample(texture_sampler, input.texture_position).r,
                     cb_cr_texture.sample(texture_sampler, input.texture_position).rg, 1.0);
  float3 rgb = float3(dot(float4(surface.yuv_r[0], surface.yuv_r[1], surface.yuv_r[2], surface.yuv_r[3]), yuv),
                      dot(float4(surface.yuv_g[0], surface.yuv_g[1], surface.yuv_g[2], surface.yuv_g[3]), yuv),
                      dot(float4(surface.yuv_b[0], surface.yuv_b[1], surface.yuv_b[2], surface.yuv_b[3]), yuv));
  return float4(saturate(rgb) * alpha, alpha);
}

// [cell] 原生视频/网页底层的透孔：只输出超椭圆覆盖率 × 透明度 × 祖先圆角遮罩，混合因子把已画内容按它擦薄（destination-out）。
fragment float4 surface_underlay_fragment(SurfaceFragmentInput input [[stage_in]],
                                          constant SurfaceBounds *surfaces [[buffer(SurfaceInputIndex_Surfaces)]]) {
  SurfaceBounds surface = surfaces[input.surface_id];
  float coverage = saturate(0.5 - shaped_quad_sdf(input.position.xy, surface.bounds, surface.corner_radii, surface.corner_shape));
  return float4(0.0, 0.0, 0.0, coverage * surface.opacity * corner_mask_alpha(input.position.xy, surface.corner_mask));
}

float4 hsla_to_rgba(Hsla hsla) {
  float h = hsla.h * 6.0; // Now, it's an angle but scaled in [0, 6) range
  float s = hsla.s;
  float l = hsla.l;
  float a = hsla.a;

  float c = (1.0 - fabs(2.0 * l - 1.0)) * s;
  float x = c * (1.0 - fabs(fmod(h, 2.0) - 1.0));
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

float3 srgb_to_linear(float3 color) {
  return pow(color, float3(2.2));
}

float3 linear_to_srgb(float3 color) {
  return pow(color, float3(1.0 / 2.2));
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

float4 to_device_position(float2 unit_vertex, Bounds_ScaledPixels bounds,
                          constant Size_DevicePixels *input_viewport_size) {
  float2 position =
      unit_vertex * float2(bounds.size.width, bounds.size.height) +
      float2(bounds.origin.x, bounds.origin.y);
  float2 viewport_size = float2((float)input_viewport_size->width,
                                (float)input_viewport_size->height);
  float2 device_position =
      position / viewport_size * float2(2., -2.) + float2(-1., 1.);
  return float4(device_position, 0., 1.);
}

float4 to_device_position_transformed(float2 unit_vertex, Bounds_ScaledPixels bounds,
                          TransformationMatrix transformation,
                          constant Size_DevicePixels *input_viewport_size) {
  float2 position =
      unit_vertex * float2(bounds.size.width, bounds.size.height) +
      float2(bounds.origin.x, bounds.origin.y);

  // Apply the transformation matrix to the position via matrix multiplication.
  float2 transformed_position = float2(0, 0);
  transformed_position[0] = position[0] * transformation.rotation_scale[0][0] + position[1] * transformation.rotation_scale[0][1];
  transformed_position[1] = position[0] * transformation.rotation_scale[1][0] + position[1] * transformation.rotation_scale[1][1];

  // Add in the translation component of the transformation matrix.
  transformed_position[0] += transformation.translation[0];
  transformed_position[1] += transformation.translation[1];

  float2 viewport_size = float2((float)input_viewport_size->width,
                                (float)input_viewport_size->height);
  float2 device_position =
      transformed_position / viewport_size * float2(2., -2.) + float2(-1., 1.);
  return float4(device_position, 0., 1.);
}


// [cell] 图集里图片紧挨着放：取样点收在本图最外一圈像素的中心以内，线性过滤读不到邻图。texel 是图集像素坐标，lo 与 hi 是图块的两角
float2 tile_uv(float2 texel, float2 lo, float2 hi, float2 atlas_size) {
  float2 first = lo + 0.5;
  return clamp(texel, first, max(hi - 0.5, first)) / atlas_size;
}

float2 tile_uv(texture2d<float> atlas, float2 tile_position, AtlasTile tile) {
  float2 atlas_size = float2(atlas.get_width(), atlas.get_height());
  float2 lo = float2(tile.bounds.origin.x, tile.bounds.origin.y);
  float2 hi = lo + float2(tile.bounds.size.width, tile.bounds.size.height);
  return tile_uv(tile_position * atlas_size, lo, hi, atlas_size);
}

float2 to_tile_position(float2 unit_vertex, AtlasTile tile,
                        constant Size_DevicePixels *atlas_size) {
  float2 tile_origin = float2(tile.bounds.origin.x, tile.bounds.origin.y);
  float2 tile_size = float2(tile.bounds.size.width, tile.bounds.size.height);
  return (tile_origin + unit_vertex * tile_size) /
         float2((float)atlas_size->width, (float)atlas_size->height);
}

// Selects corner radius based on quadrant.
float pick_corner_radius(float2 center_to_point, Corners_ScaledPixels corner_radii) {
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

// Signed distance of the point to the quad's border - positive outside the
// border, and negative inside.
float quad_sdf(float2 point, Bounds_ScaledPixels bounds,
               Corners_ScaledPixels corner_radii) {
    float2 half_size = float2(bounds.size.width, bounds.size.height) / 2.0;
    float2 center = float2(bounds.origin.x, bounds.origin.y) + half_size;
    float2 center_to_point = point - center;
    float corner_radius = pick_corner_radius(center_to_point, corner_radii);
    float2 corner_to_point = fabs(center_to_point) - half_size;
    float2 corner_center_to_point = corner_to_point + corner_radius;
    return quad_sdf_impl(corner_center_to_point, corner_radius);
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
            length(max(float2(0.0), corner_center_to_point)) +
            // 0 outside the inset quad, and negative inside
            min(0.0, max(corner_center_to_point.x, corner_center_to_point.y));

        return signed_distance_to_inset_quad - corner_radius;
    }
}

// [cell] CSS `corner-shape: superellipse(K)`：角是 |x/r|ⁿ + |y/r|ⁿ = 1，n = 2^K；K ≤ 1 取圆（n = 2）
float corner_exponent(float corner_shape) {
  return corner_shape > 1. ? exp2(corner_shape) : 2.;
}

// [cell] 超椭圆角的近似有符号距离：Lⁿ 范数减 r，再除以范数的梯度长（一阶距离），
// 1px 抗锯齿够用；n = 2 时退回原来的精确圆角
float shaped_corner_sdf(float2 corner_center_to_point, float corner_radius, float exponent) {
  if (exponent == 2. || corner_radius == 0.) {
    return quad_sdf_impl(corner_center_to_point, corner_radius);
  }
  float2 p = max(float2(0.), corner_center_to_point);
  float inside = min(0., max(corner_center_to_point.x, corner_center_to_point.y));
  float m = max(p.x, p.y);
  if (m <= 0.) {
    return inside - corner_radius;
  }
  float2 u = p / m;
  float norm_unit = pow(pow(u.x, exponent) + pow(u.y, exponent), 1. / exponent);
  float2 gradient = pow(u, float2(exponent - 1.)) / pow(norm_unit, exponent - 1.);
  return (m * norm_unit - corner_radius) / length(gradient) + inside;
}

float shaped_quad_sdf(float2 point, Bounds_ScaledPixels bounds,
                      Corners_ScaledPixels corner_radii, float corner_shape) {
  float2 half_size = float2(bounds.size.width, bounds.size.height) / 2.0;
  float2 center = float2(bounds.origin.x, bounds.origin.y) + half_size;
  float2 center_to_point = point - center;
  float corner_radius = pick_corner_radius(center_to_point, corner_radii);
  float2 corner_center_to_point = fabs(center_to_point) - half_size + corner_radius;
  return shaped_corner_sdf(corner_center_to_point, corner_radius, corner_exponent(corner_shape));
}

// [bees] 圆角内容遮罩的覆盖率（gpui window.rs 的 CornerMask）：与 quad_fragment 的外沿同一个
// shaped_quad_sdf、同一道 0.5 设备像素的抗锯齿，所以裁边与面的轮廓逐像素重合。
// 四角全 0 即没有遮罩，直接答 1：常见路径只多四次比较，不碰 SDF
float corner_mask_alpha(float2 point, CornerMask_ScaledPixels mask) {
  if (mask.corner_radii.top_left <= 0. && mask.corner_radii.top_right <= 0. &&
      mask.corner_radii.bottom_right <= 0. && mask.corner_radii.bottom_left <= 0.) {
    return 1.;
  }
  return saturate(0.5 - shaped_quad_sdf(point, mask.bounds, mask.corner_radii, mask.corner_shape));
}

// A standard gaussian function, used for weighting samples
float gaussian(float x, float sigma) {
  return exp(-(x * x) / (2. * sigma * sigma)) / (sqrt(2. * M_PI_F) * sigma);
}

// This approximates the error function, needed for the gaussian integral
float2 erf(float2 x) {
  float2 s = sign(x);
  float2 a = abs(x);
  float2 r1 = 1. + (0.278393 + (0.230389 + (0.000972 + 0.078108 * a) * a) * a) * a;
  float2 r2 = r1 * r1;
  return s - s / (r2 * r2);
}

float blur_along_x(float x, float y, float sigma, float corner,
                   float2 half_size, float exponent) {
  float delta = min(half_size.y - corner - abs(y), 0.);
  // [cell] 角的横向轮廓：圆是 sqrt(r² − δ²)，超椭圆是 r·(1 − |δ/r|ⁿ)^(1/n)
  float bulge = exponent == 2. || corner <= 0.
      ? sqrt(max(0., corner * corner - delta * delta))
      : corner * pow(max(0., 1. - pow(min(abs(delta) / corner, 1.), exponent)), 1. / exponent);
  float curved = half_size.x - corner + bulge;
  float2 integral =
      0.5 + 0.5 * erf((x + float2(-curved, curved)) * (sqrt(0.5) / sigma));
  return integral.y - integral.x;
}

float4 distance_from_clip_rect(float2 unit_vertex, Bounds_ScaledPixels bounds,
                               Bounds_ScaledPixels clip_bounds) {
  float2 position =
      unit_vertex * float2(bounds.size.width, bounds.size.height) +
      float2(bounds.origin.x, bounds.origin.y);
  return float4(position.x - clip_bounds.origin.x,
                clip_bounds.origin.x + clip_bounds.size.width - position.x,
                position.y - clip_bounds.origin.y,
                clip_bounds.origin.y + clip_bounds.size.height - position.y);
}

float4 distance_from_clip_rect_transformed(float2 unit_vertex, Bounds_ScaledPixels bounds,
                               Bounds_ScaledPixels clip_bounds, TransformationMatrix transformation) {
  float2 position =
      unit_vertex * float2(bounds.size.width, bounds.size.height) +
      float2(bounds.origin.x, bounds.origin.y);
  float2 transformed_position = float2(0, 0);
  transformed_position[0] = position[0] * transformation.rotation_scale[0][0] + position[1] * transformation.rotation_scale[0][1];
  transformed_position[1] = position[0] * transformation.rotation_scale[1][0] + position[1] * transformation.rotation_scale[1][1];
  transformed_position[0] += transformation.translation[0];
  transformed_position[1] += transformation.translation[1];

  return float4(transformed_position.x - clip_bounds.origin.x,
                clip_bounds.origin.x + clip_bounds.size.width - transformed_position.x,
                transformed_position.y - clip_bounds.origin.y,
                clip_bounds.origin.y + clip_bounds.size.height - transformed_position.y);
}

float4 over(float4 below, float4 above) {
  float4 result;
  float alpha = above.a + below.a * (1.0 - above.a);
  result.rgb =
      (above.rgb * above.a + below.rgb * below.a * (1.0 - above.a)) / alpha;
  result.a = alpha;
  return result;
}

GradientColor prepare_fill_color(uint tag, uint color_space, Hsla solid,
                                     Hsla color0, Hsla color1) {
  GradientColor out;
  if (tag == 0 || tag == 2 || tag == 3) {
    out.solid = hsla_to_rgba(solid);
  } else if (tag == 1) {
    out.color0 = hsla_to_rgba(color0);
    out.color1 = hsla_to_rgba(color1);

    // Prepare color space in vertex for avoid conversion
    // in fragment shader for performance reasons
    if (color_space == 1) {
      // Oklab
      out.color0 = srgb_to_oklab(out.color0);
      out.color1 = srgb_to_oklab(out.color1);
    }
  }

  return out;
}

float2x2 rotate2d(float angle) {
    float s = sin(angle);
    float c = cos(angle);
    return float2x2(c, -s, s, c);
}

float4 fill_color(Background background,
                      float2 position,
                      Bounds_ScaledPixels bounds,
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
      if (bounds.size.width > bounds.size.height) {
          direction.y *= bounds.size.height / bounds.size.width;
      } else {
          direction.x *=  bounds.size.width / bounds.size.height;
      }

      // Get the t value for the linear gradient with the color stop percentages.
      float2 half_size = float2(bounds.size.width, bounds.size.height) / 2.;
      float2 center = float2(bounds.origin.x, bounds.origin.y) + half_size;
      float2 center_to_point = position - center;
      float t = dot(center_to_point, direction) / length(direction);
      // Check the direction to determine whether to use x or y
      if (abs(direction.x) > abs(direction.y)) {
          t = (t + half_size.x) / bounds.size.width;
      } else {
          t = (t + half_size.y) / bounds.size.height;
      }

      // Adjust t based on the stop percentages
      t = (t - background.colors[0].percentage)
        / (background.colors[1].percentage
        - background.colors[0].percentage);
      t = clamp(t, 0.0, 1.0);

      switch (background.color_space) {
        case 0:
          color = mix(color0, color1, t);
          break;
        case 1: {
          float4 oklab_color = mix(color0, color1, t);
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
        float r1 = fract(sin(dot(seed, float2(12.9898, 78.233))) * 43758.5453);
        float r2 = fract(sin(dot(seed, float2(39.3460, 11.135))) * 24634.6345);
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
        float2 relative_position = position - float2(bounds.origin.x, bounds.origin.y);
        float2 rotated_point = rotation * relative_position;
        float pattern = fmod(rotated_point.x, pattern_period);
        float distance = min(pattern, pattern_period - pattern) - pattern_period * (pattern_width / pattern_height) /  2.0f;
        color = solid_color;
        color.a *= saturate(0.5 - distance);
        break;
    }
    case 3: {
        // checkerboard
        float size = background.gradient_angle_or_pattern_height;
        float2 relative_position = position - float2(bounds.origin.x, bounds.origin.y);

        float x_index = floor(relative_position.x / size);
        float y_index = floor(relative_position.y / size);
        float should_be_colored = fmod(x_index + y_index, 2.0);

        color = solid_color;
        color.a *= saturate(should_be_colored);
        break;
    }
  }

  return color;
}


// ---- [cell] backdrop 模糊（BackdropBlur）------------------------------------
// 三趟离屏 + 一趟合成：降采样（从帧上取 d×d 块的均值）→ 横向高斯 → 纵向高斯 →
// 回到帧上按圆角矩形 SDF × 竖向淡出遮罩盖上去。两个结构与 metal_renderer.rs 的
// BackdropBlurPass / BackdropBlurComposite 逐字段同布局。圆角是圆弧（corner_smoothing = 0）
// 或 Figma 平滑角（> 0，与 cell-ui 的 geometry::corner::smooth_rect 同形）。
// [bees] corner_shape > 1 时是 CSS 超椭圆，与 Quad 的 corner-shape 同一个 SDF。

struct BackdropBlurPass {
  float2 src_origin; // 源上有效区左上（源纹理像素）
  float2 src_size;   // 源纹理尺寸（归一化取样用）
  float2 step;       // 降采样：一个目标像素在源上的跨度 (d, d)；高斯：方向 (1,0) / (0,1)
  float2 limit;      // 源上有效区右下（绝对像素），取样夹在 [src_origin, limit] 内
  float sigma;       // 高斯 σ（本趟纹理的像素）
  float taps;        // 降采样每轴的双线性取样数（d / 2，d = 1 时为 1）
};

struct BackdropBlurComposite {
  Bounds_ScaledPixels bounds;
  Bounds_ScaledPixels clip;
  Corners_ScaledPixels corner_radii;
  float2 region_origin; // 降采样区在帧上的左上
  float2 region_scale;  // 1 / (d × 模糊纹理尺寸)
  float fade_from;
  float fade_to;
  float opacity;          // [cell] 元素透明度，乘进覆盖率
  float corner_smoothing; // [cell] Figma corner smoothing：0 是圆弧，(0, 1] 走平滑角 SDF
  float saturation;       // [cell] 亮度保持的饱和度倍数：1 不变
  float corner_shape;     // [bees] CSS corner-shape 的 K：> 1 走 Quad 同一个超椭圆，压过 corner_smoothing。占原 pad 位
  CornerMask_ScaledPixels corner_mask; // [bees] 圆角内容遮罩（36 字节）
  float _pad0;            // 补齐到 128 字节，保证后续 float4 精确落在 16 字节边界
  float4 uv_clamp;        // [cell] 有效模糊区 UV 夹界 (u_min, v_min, u_max, v_max)
  float4 glass_optics;    // [cell] enabled · bend · bevel · angle
  float4 glass_light;     // [cell] spot_x · spot_y · light_pos · hairline
  float4 glass_high;      // [cell] --glass-high (sRGB RGBA)
  float4 glass_tint;      // [cell] --glass-tint (sRGB RGBA)
  float4 glass_edge;      // [cell] --glass-edge (sRGB RGBA)
  float4 glass_ray;       // [cell] --glass-ray (sRGB RGBA)
  float4 glass_reflection;// [cell] --glass-reflection (--azure)
  float4 glass_extra;     // [cell] scale_factor · 0 · 0 · 0
};

struct BackdropBlurPassOutput {
  float4 position [[position]];
};

vertex BackdropBlurPassOutput backdrop_blur_pass_vertex(
    uint unit_vertex_id [[vertex_id]],
    constant float2 *unit_vertices [[buffer(0)]]) {
  float2 u = unit_vertices[unit_vertex_id];
  return BackdropBlurPassOutput{float4(u.x * 2. - 1., 1. - u.y * 2., 0., 1.)};
}

float2 backdrop_clamp(float2 p, constant BackdropBlurPass *pass) {
  return clamp(p, pass->src_origin + 0.5, pass->limit - 0.5);
}

fragment float4 backdrop_downsample_fragment(
    BackdropBlurPassOutput input [[stage_in]],
    constant BackdropBlurPass *pass [[buffer(0)]],
    texture2d<float> source [[texture(0)]]) {
  constexpr sampler s(mag_filter::linear, min_filter::linear, address::clamp_to_edge);
  // 目标像素 (i, j) 覆盖源上 [origin + (i, j)·d, origin + (i+1, j+1)·d)
  float2 base = pass->src_origin + floor(input.position.xy) * pass->step;
  int n = int(pass->taps);
  if (n <= 1 && pass->step.x <= 1.) {
    return source.sample(s, backdrop_clamp(base + 0.5, pass) / pass->src_size);
  }
  // 每个双线性取样落在两像素的交界，恰好平均 2×2；n×n 个取样铺满 d×d 块
  float4 sum = float4(0.);
  for (int y = 0; y < n; y++) {
    for (int x = 0; x < n; x++) {
      float2 p = base + float2(2 * x + 1, 2 * y + 1);
      sum += source.sample(s, backdrop_clamp(p, pass) / pass->src_size);
    }
  }
  return sum / float(n * n);
}

fragment float4 backdrop_gaussian_fragment(
    BackdropBlurPassOutput input [[stage_in]],
    constant BackdropBlurPass *pass [[buffer(0)]],
    texture2d<float> source [[texture(0)]]) {
  constexpr sampler s(mag_filter::linear, min_filter::linear, address::clamp_to_edge);
  float2 center = input.position.xy;
  int radius = min(int(ceil(pass->sigma * 3.)), 32);
  float4 sum = float4(0.);
  float total = 0.;
  for (int i = -radius; i <= radius; i++) {
    float w = gaussian(float(i), pass->sigma);
    float2 p = backdrop_clamp(center + pass->step * float(i), pass);
    sum += source.sample(s, p / pass->src_size) * w;
    total += w;
  }
  return sum / total;
}

// ---- [cell] Figma 平滑角的精确 SDF ------------------------------------------
// 改写自 gpui-ce 的 crates/gpui_render/src/shaders/corner_smoothing.rs 精确档
// （Apache-2.0，https://github.com/gpui-ce/gpui-ce）：段内最近点 = 圆弧投影 + 三次曲线牛顿迭代。
// 角的构造源自 figma-squircle（MIT License，Copyright (c) 2021 Tien Pham，
// https://github.com/phamfoo/figma-squircle）。只取精确档：超椭圆快捷档与 smooth_rect 不同形。
// 改写处：参数按 cell-ui geometry::corner::corner 逐式取（预算 = 短边一半，超预算时保平滑度、压贝塞尔），
// 四角两轴同预算，故一角沿对角线对称，先对折到横边一侧，只求一段三次与半段圆弧。

// 一角：圆弧半径 r（已夹到预算）、沿边延伸 p、三次的 a / b / c / d、圆弧张角 sweep（弧度）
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
  return SmoothCorner{r, p, a, b, c, d, sweep};
}

// 爬升段（横边坐标：x 自曲线起点沿边指向角点，y 指向面内）：(0,0) → (a,0) → (a+b,0) → (a+b+c, d)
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
    return max(q.x, q.y); // 曲线起点之外是直边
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
    return arc_distance; // 平滑度 0：只有圆弧
  }

  // 爬升段：两个初值取近者，四步牛顿，再与两端比
  float2 chord = smooth_cubic(k, 1.);
  float y_seed = h.y > 0. ? pow(saturate(h.y / k.d), 1. / 3.) : 0.; // 快速数学下 pow(0, y) 不可靠
  float chord_seed = saturate(dot(h, chord) / max(dot(chord, chord), 1e-6));
  float2 chord_gap = smooth_cubic(k, chord_seed) - h;
  float2 y_gap = smooth_cubic(k, y_seed) - h;
  float t = dot(chord_gap, chord_gap) < dot(y_gap, y_gap) ? chord_seed : y_seed;
  for (int i = 0; i < 4; i++) {
    float2 delta = smooth_cubic(k, t) - h;
    float2 tangent = smooth_cubic_tangent(k, t);
    float denominator = dot(tangent, tangent) + dot(delta, smooth_cubic_curvature(k, t));
    if (fabs(denominator) > 1e-6) {
      t = saturate(t - dot(delta, tangent) / denominator);
    }
  }
  float2 closest = smooth_cubic(k, t);
  float closest_distance = length(h - closest);
  if (length(h) < closest_distance) {
    t = 0.;
    closest = float2(0.);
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
  return fabs(cubic_distance) <= fabs(arc_distance) ? cubic_distance : arc_distance;
}

// 平滑角矩形的有符号距离：按象限取角，预算是短边一半（同 geometry::corner::corner）
float smooth_quad_sdf(float2 point, Bounds_ScaledPixels bounds,
                      Corners_ScaledPixels corner_radii, float smoothing) {
  float2 half_size = float2(bounds.size.width, bounds.size.height) / 2.;
  float2 center = float2(bounds.origin.x, bounds.origin.y) + half_size;
  float2 center_to_point = point - center;
  float radius = pick_corner_radius(center_to_point, corner_radii);
  SmoothCorner k = smooth_corner(radius, smoothing, min(half_size.x, half_size.y));
  return smooth_corner_sdf(fabs(center_to_point) - half_size, k);
}

struct BackdropBlurCompositeOutput {
  float4 position [[position]];
};

vertex BackdropBlurCompositeOutput backdrop_composite_vertex(
    uint unit_vertex_id [[vertex_id]],
    constant float2 *unit_vertices [[buffer(0)]],
    constant BackdropBlurComposite *blur [[buffer(1)]],
    constant Size_DevicePixels *viewport_size [[buffer(2)]]) {
  float2 u = unit_vertices[unit_vertex_id];
  return BackdropBlurCompositeOutput{to_device_position(u, blur->clip, viewport_size)};
}

// [cell] Web 液态玻璃辅助函数（与 cell-ui/web glass-optics.ts + glass.css 逐公式同构）
static inline float4 liquid_premul(float4 c) {
  return float4(c.rgb * c.a, c.a);
}

static inline float4 liquid_over_premul(float4 dst, float4 src_premul) {
  return src_premul + dst * (1.0 - src_premul.a);
}

static inline float4 liquid_mix_stop(float4 c0, float4 c1, float t) {
  return mix(liquid_premul(c0), liquid_premul(c1), saturate(t));
}

static inline float liquid_radial_weight(float2 local, float2 size, float2 center_norm, float stop) {
  float2 c = center_norm * size;
  float dx_far = max(fabs(c.x), fabs(size.x - c.x));
  float dy_far = max(fabs(c.y), fabs(size.y - c.y));
  float rx = max(dx_far * M_SQRT2_F, 1e-4);
  float ry = max(dy_far * M_SQRT2_F, 1e-4);
  float u = length(float2((local.x - c.x) / rx, (local.y - c.y) / ry));
  return 1.0 - saturate(u / max(stop, 1e-4));
}

static inline float liquid_linear_t(float2 local, float2 size, float2 dir) {
  float L = fabs(size.x * dir.x) + fabs(size.y * dir.y);
  return 0.5 + dot(local - 0.5 * size, dir) / max(L, 1e-4);
}

static inline float4 liquid_before_conic(float a, float4 ray, float4 edge) {
  float4 clear = float4(0.0);
  if (a < 0.12) return liquid_mix_stop(ray, edge, a / 0.12);
  if (a < 0.21) return liquid_mix_stop(edge, clear, (a - 0.12) / 0.09);
  if (a < 0.32) return liquid_mix_stop(clear, ray, (a - 0.21) / 0.11);
  if (a < 0.52) return liquid_mix_stop(ray, edge, (a - 0.32) / 0.20);
  if (a < 0.63) return liquid_mix_stop(edge, ray, (a - 0.52) / 0.11);
  if (a < 0.78) return liquid_mix_stop(ray, clear, (a - 0.63) / 0.15);
  return liquid_mix_stop(clear, ray, (a - 0.78) / 0.22);
}

static inline float4 liquid_after_conic(float a, float4 ray, float4 edge, float4 refl18) {
  float4 clear = float4(0.0);
  if (a < 0.11) return liquid_mix_stop(clear, edge, a / 0.11);
  if (a < 0.22) return liquid_mix_stop(edge, ray, (a - 0.11) / 0.11);
  if (a < 0.39) return liquid_mix_stop(ray, clear, (a - 0.22) / 0.17);
  if (a < 0.51) return liquid_mix_stop(clear, refl18, (a - 0.39) / 0.12);
  if (a < 0.61) return liquid_mix_stop(refl18, clear, (a - 0.51) / 0.10);
  if (a < 0.71) return liquid_mix_stop(clear, ray, (a - 0.61) / 0.10);
  if (a < 0.91) return liquid_mix_stop(ray, clear, (a - 0.71) / 0.20);
  return clear;
}

fragment float4 backdrop_composite_fragment(
    BackdropBlurCompositeOutput input [[stage_in]],
    constant BackdropBlurComposite *blur [[buffer(1)]],
    texture2d<float> blurred [[texture(0)]]) {
  constexpr sampler s(mag_filter::linear, min_filter::linear, address::clamp_to_edge);
  float2 p = input.position.xy;
  // [bees] K > 1：与 quad_fragment 的 outer_sdf 同一个距离，模糊与 squircle 面逐像素同覆盖率
  float sdf = blur->corner_shape > 1.
      ? shaped_quad_sdf(p, blur->bounds, blur->corner_radii, blur->corner_shape)
      : blur->corner_smoothing > 0.
      ? smooth_quad_sdf(p, blur->bounds, blur->corner_radii, blur->corner_smoothing)
      : quad_sdf(p, blur->bounds, blur->corner_radii);
  float alpha = saturate(0.5 - sdf) * blur->opacity * corner_mask_alpha(p, blur->corner_mask);
  if (blur->fade_from != blur->fade_to) {
    bool horiz = blur->fade_from >= 1.5 || blur->fade_to >= 1.5;
    float ff = horiz ? blur->fade_from - 2.0 : blur->fade_from;
    float ft = horiz ? blur->fade_to - 2.0 : blur->fade_to;
    float t = horiz
        ? (p.x - blur->bounds.origin.x) / blur->bounds.size.width
        : (p.y - blur->bounds.origin.y) / blur->bounds.size.height;
    float k = saturate((t - ff) / (ft - ff));
    alpha *= 1. - k * k * (3. - 2. * k);
  }
  bool liquid = blur->glass_optics.x > 0.5;
  float2 sample_uv = (p - blur->region_origin) * blur->region_scale;
  float rim_mask = 0.0;
  float2 size_l = float2(1.0);
  float2 local_l = float2(0.0);
  float sf = max(blur->glass_extra.x, 1.0);

  if (liquid) {
    // 1. 精确还原 glass-optics.ts：超椭圆 L4 / 圆弧倒角法线、深度、半球余弦与径向折射位移
    size_l = float2(blur->bounds.size.width, blur->bounds.size.height) / sf;
    local_l = (p - float2(blur->bounds.origin.x, blur->bounds.origin.y)) / sf;
    float min_dim = min(size_l.x, size_l.y);
    float r_raw = max(max(blur->corner_radii.top_left, blur->corner_radii.top_right),
                      max(blur->corner_radii.bottom_left, blur->corner_radii.bottom_right)) / sf;
    float r = min(r_raw, min_dim * 0.5);
    bool smooth_c = blur->corner_shape > 1.0 || blur->corner_smoothing > 0.0;
    float eff_bevel = max(4.0, min(blur->glass_optics.z, min_dim * 0.36));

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

    // 折射位移（feDisplacementMap scale = 2 * bend）
    float2 disp_dev = (float2(nx, ny) / mag) * (one_minus_cos * blur->glass_optics.y * sf);
    sample_uv = clamp((p + disp_dev - blur->region_origin) * blur->region_scale,
                      blur->uv_clamp.xy, blur->uv_clamp.zw);

    // 倒角高光与焦散双峰蒙版（glass-optics.ts:79）
    float g_term = (depth - 0.28) / 0.17;
    rim_mask = saturate(one_minus_cos * one_minus_cos + 0.54 * exp(-(g_term * g_term)));
  }

  // [cell] 糊开的是预乘值，整份乘覆盖率输出（管线 One / OneMinusSourceAlpha）：
  // 不透明处与旧式 (rgb, alpha) 同值，透孔里 (0,0,0,0) 原样留空
  float4 color = blurred.sample(s, sample_uv);
  // [cell] 提饱和：亮度保持的线性矩阵（Rec.709 权重），与高斯可交换，故施于糊开的结果。
  // 矩阵对预乘值同样成立（亮度随 alpha 同比缩放）；s > 1 会外推出界，夹回 [0, a] 保持合法预乘
  if (blur->saturation != 1.) {
    float luma = dot(color.rgb, float3(0.2126, 0.7152, 0.0722));
    color.rgb = clamp(mix(float3(luma), color.rgb, blur->saturation), 0., color.a);
  }

  if (liquid) {
    float4 high = blur->glass_high;
    float4 tint = blur->glass_tint;
    float4 edge = blur->glass_edge;
    float4 ray = blur->glass_ray;
    float4 refl = blur->glass_reflection;

    // 2. 三层体色（glass.css:18-21，自底向上依次 alpha-over）
    // 2a. linear-gradient(144deg, --glass-high, --glass-tint)
    float t_body = liquid_linear_t(local_l, size_l, float2(0.58778525, 0.80901699));
    color = liquid_over_premul(color, liquid_mix_stop(high, tint, t_body));

    // 2b. radial-gradient(ellipse at 50% 118%, --glass-edge, transparent 56%)
    float w_edge = liquid_radial_weight(local_l, size_l, float2(0.50, 1.18), 0.56);
    color = liquid_over_premul(color, liquid_premul(float4(edge.rgb, edge.a * w_edge)));

    // 2c. radial-gradient(ellipse at 76% -20%, color-mix(--glass-reflection 14%, transparent), transparent 54%)
    float w_refl = liquid_radial_weight(local_l, size_l, float2(0.76, -0.20), 0.54);
    color = liquid_over_premul(color, liquid_premul(float4(refl.rgb, 0.14 * w_refl)));

    // 3. ::before 倒角斜面高光 + 指针追光 + 115deg 扫光带（按 rim_mask 遮罩）
    float2 rel = local_l - 0.5 * size_l;
    float theta = length(rel) > 1e-6 ? atan2(rel.x, -rel.y) : 0.0;
    float angle = blur->glass_optics.w;
    float a_before = fract((theta - angle) / (2.0 * M_PI_F));
    float4 before_col = liquid_before_conic(a_before, ray, edge);

    float w_spot = liquid_radial_weight(local_l, size_l, blur->glass_light.xy, 0.64);
    before_col = liquid_over_premul(before_col, liquid_premul(float4(ray.rgb, ray.a * w_spot)));

    float t_sheen = liquid_linear_t(local_l, size_l, float2(0.90630779, 0.42261826));
    float sheen_w = 1.0 - saturate(fabs(t_sheen - blur->glass_light.z) / 0.22);
    before_col = liquid_over_premul(before_col, liquid_premul(float4(ray.rgb, ray.a * sheen_w)));

    color = liquid_over_premul(color, before_col * rim_mask);

    // 4. ::after 1px 玻璃切面环绕反光边（from angle + 18deg）
    float hairline_dev = max(blur->glass_light.w * sf, 1.0);
    float ring = 1.0 - saturate(0.5 - (sdf + hairline_dev));
    if (ring > 0.0) {
      float a_after = fract((theta - (angle + 0.31415927)) / (2.0 * M_PI_F));
      float4 refl18 = float4(refl.rgb, 0.18);
      float4 after_col = liquid_after_conic(a_after, ray, edge, refl18);
      color = liquid_over_premul(color, after_col * ring);
    }
  }

  return color * alpha;
}

// ---- [cell] 磨砂玻璃高光（PaintGlassLight）-----------------------------------
// 逐式移植 cell-ui iOS 的 ccLinearGlassLight（ios/Sources/CellUI/Shaders/CCLinearGlass.metal）：
// 平板加窄倒角，带外法线恒为 (0,0,1)，亮度只落在倒角带里。全部长度是设备像素（渲染器已乘 scale_factor）。
// 与 iOS 的两处不同：形的覆盖用 backdrop 合成同一个 SDF（圆弧或 Figma 平滑角）抗锯齿，不再硬裁；
// 到轮廓的距离 d 也取这个 SDF，平滑角时发丝与倒角贴着真实轮廓走。法线仍按 iOS 的圆弧圆角矩形梯度求。
// 输出预乘白（rgb = a），管线 one / one 加法（Plus Lighter），只加光、不压暗。
// 结构与 metal_renderer/glass_light.rs 的 GlassLightUniform 逐字段同布局。

struct GlassLightUniform {
  Bounds_ScaledPixels bounds; // 形的框
  Bounds_ScaledPixels clip;   // 框 ∩ 裁剪：顶点只铺这块
  float4 bevel;  // 倒角带宽 · 最大倾角 · 求法线的圆角倍数 · 圆角
  float4 light;  // 光源 x · y · 高 · corner smoothing
  float4 shade;  // 镜面峰值 · 衰减指数 · 背光亮边比 · 发丝浓度
  float4 touch;  // 光斑中心 x · y · 半径 · 强度
  float4 extra;  // 整面加亮 · 发丝宽 · 元素透明度 · 留空
  CornerMask_ScaledPixels corner_mask; // [bees] 圆角内容遮罩；其后补齐到 16 的倍数
};

struct GlassLightOutput {
  float4 position [[position]];
};

// 同形 SDF 的外向单位梯度：角区沿圆心放射，直边区取近的那条边的法向（iOS ccpgGradRoundRect）
float2 glass_round_rect_gradient(float2 p, float2 b, float r) {
  float2 s = float2(p.x < 0. ? -1. : 1., p.y < 0. ? -1. : 1.);
  float2 q = fabs(p) - b + r;
  float2 g = (q.x > 0. && q.y > 0.) ? normalize(q) : (q.x > q.y ? float2(1., 0.) : float2(0., 1.));
  return g * s;
}

// pow(x, e) 只在 x > 0 时求：快速数学下 pow(0, e) 不可靠
float glass_falloff(float x, float e) {
  return x > 0. ? pow(x, e) : 0.;
}

vertex GlassLightOutput glass_light_vertex(
    uint unit_vertex_id [[vertex_id]],
    constant float2 *unit_vertices [[buffer(0)]],
    constant GlassLightUniform *glass [[buffer(1)]],
    constant Size_DevicePixels *viewport_size [[buffer(2)]]) {
  float2 u = unit_vertices[unit_vertex_id];
  return GlassLightOutput{to_device_position(u, glass->clip, viewport_size)};
}

fragment float4 glass_light_fragment(
    GlassLightOutput input [[stage_in]],
    constant GlassLightUniform *glass [[buffer(1)]]) {
  float2 position = input.position.xy;
  Bounds_ScaledPixels bounds = glass->bounds;
  float2 half_size = float2(bounds.size.width, bounds.size.height) * 0.5;
  float2 center = float2(bounds.origin.x, bounds.origin.y) + half_size;
  float2 p = position - center;
  float short_half = min(half_size.x, half_size.y);
  float r = clamp(glass->bevel.w, 0., short_half);
  float smoothing = glass->light.w;

  // ━━ 形：覆盖率与到轮廓的距离同出一个 SDF（圆弧即 iOS ccpgSdRoundRect）━━
  float sdf;
  if (smoothing > 0.) {
    Corners_ScaledPixels radii;
    radii.top_left = r;
    radii.top_right = r;
    radii.bottom_right = r;
    radii.bottom_left = r;
    sdf = smooth_quad_sdf(position, bounds, radii, smoothing);
  } else {
    sdf = quad_sdf_impl(fabs(p) - half_size + r, r);
  }
  float coverage = saturate(0.5 - sdf) * corner_mask_alpha(position, glass->corner_mask);
  if (coverage <= 0.) {
    return float4(0.);
  }
  float d = max(-sdf, 0.);

  // ━━ 倒角：轮廓处 t = 1、带内沿 t = 0；圆弧剖面 1 − √(1 − t²)，倾角集中在最外一圈 ━━
  float tilt = clamp(glass->bevel.y, 0., 0.95);
  float t = glass->bevel.x > 0. ? saturate(1. - d / glass->bevel.x) : 0.;
  float k = tilt * (1. - sqrt(1. - t * t));
  // 法线取圆角放大 normal_scale 倍的同形：直边与圆角的交界不起折痕
  float2 g = glass_round_rect_gradient(p, half_size, clamp(r * glass->bevel.z, 0., short_half));
  float3 n = float3(g * k, sqrt(1. - k * k));

  // ━━ 点光源：只算比平面多出的那份 (n·L − L.z) / (1 − L.z)，带外法线 (0,0,1) 恰为 0；
  //    迎光一侧取法线本身，背光一侧取镜像法线的弱亮边 ━━
  float3 L = normalize(float3(glass->light.xy - position, max(glass->light.z, 0.001)));
  float lift = max(1. - L.z, 0.001);
  float front = glass_falloff((dot(n, L) - L.z) / lift, glass->shade.y);
  float back = glass_falloff((dot(float3(-n.xy, n.z), L) - L.z) / lift, glass->shade.y);
  // 迎光与否看外法线与「形心 → 光源」的夹角；光源压在形心时两侧各半
  float2 to_light = glass->light.xy - center;
  float facing = dot(g, to_light / max(length(to_light), 1.));
  float side = smoothstep(-0.25, 0.25, facing);
  float spec = glass->shade.x * mix(glass->shade.z * back, front, side);

  // ━━ 整圈发丝：轮廓内 hairline 宽 ━━
  float rim = glass->shade.w * (1. - smoothstep(0., max(glass->extra.y, 0.001), d));

  // ━━ 手指光斑：半径内半段满强、外半段淡尽 ━━
  float glow = (glass->touch.w > 0. && glass->touch.z > 0.)
      ? glass->touch.w * (1. - smoothstep(glass->touch.z * 0.5, glass->touch.z, distance(position, glass->touch.xy)))
      : 0.;

  // ━━ 预乘白：再乘覆盖率与元素透明度 ━━
  float a = saturate(spec + rim + glow + glass->extra.x) * coverage * glass->extra.z;
  return float4(a);
}

// ---- [cell] 留在 GPU 上的三角网（PaintMesh）-----------------------------------
// 顶点是网内单位，按 MeshUniform 的仿射换到设备像素（渲染器已乘 scale_factor）。颜色是预乘 RGBA，再乘透明度。
// 画在 Path 同一张 MSAA 中间纹理上，管线同 paths_rasterization（预乘 over），之后由 path_sprites 复制回帧。
// 裁剪走 clip_distance，与 path_rasterization_vertex 同法：MSAA 下裁边同样按样本抗锯齿。
// 结构与 metal_renderer/mesh.rs 的 MeshVertex、MeshUniform 逐字段同布局。

struct MeshVertex {
  packed_float2 position; // 网内单位
  packed_float4 color;    // 预乘 RGBA
};

struct MeshUniform {
  float4 rotation_scale;    // 行主序 2×2：m00 · m01 · m10 · m11
  float4 translation;       // 平移 x · y · 透明度 · 留空
  Bounds_ScaledPixels clip; // 裁剪框（设备像素）
  CornerMask_ScaledPixels corner_mask; // [bees] 圆角内容遮罩（与 clip 同挪到图集页的坐标）；其后补齐到 16 的倍数
};

struct MeshVertexOutput {
  float4 position [[position]];
  float4 color;
  float clip_rect_distance [[clip_distance]][4];
};

struct MeshFragmentInput {
  float4 position [[position]];
  float4 color;
};

vertex MeshVertexOutput mesh_vertex(
    uint vertex_id [[vertex_id]],
    const device MeshVertex *vertices [[buffer(0)]],
    constant MeshUniform *mesh [[buffer(1)]],
    constant Size_DevicePixels *viewport_size [[buffer(2)]]) {
  MeshVertex v = vertices[vertex_id];
  float2 p = float2(v.position);
  float2 xy = float2(dot(mesh->rotation_scale.xy, p), dot(mesh->rotation_scale.zw, p)) + mesh->translation.xy;
  float2 viewport = float2((float)viewport_size->width, (float)viewport_size->height);
  float4 position = float4(xy / viewport * float2(2., -2.) + float2(-1., 1.), 0., 1.);
  Bounds_ScaledPixels clip = mesh->clip;
  return MeshVertexOutput{
      position,
      float4(v.color) * mesh->translation.z,
      {
        xy.x - clip.origin.x,
        clip.origin.x + clip.size.width - xy.x,
        xy.y - clip.origin.y,
        clip.origin.y + clip.size.height - xy.y
      }
  };
}

// [bees] 片元也收 MeshUniform（buffer 1），按圆角内容遮罩乘预乘色
fragment float4 mesh_fragment(MeshFragmentInput input [[stage_in]],
                              constant MeshUniform *mesh [[buffer(1)]]) {
  return input.color * corner_mask_alpha(input.position.xy, mesh->corner_mask);
}

// ---- [bees] GPU 粒子（PaintParticles）-------------------------------------------
// 一粒一个实例，6 个单位顶点铺一条沿运动方向的细长四边形。位置不在缓冲里：按 爆内时刻 − 生时 现算。
// 头 = 起点 + 初速 × travel(t) + 恒力 × fall(t)，尾取 t − 拖尾时长 的同一式：拖尾是真运动模糊，减速时收短，受力时弯成抛物。
// fall 是 x'' = g − k·x' 的解析解：(t − travel) / k，k 近 0 时 t²/2。线宽随寿命从 线宽 收到 线宽 × 尾端线宽比。
// 片元：横向是软边的芯加一圈淡晕，纵向从尾到头由淡到亮，头上再叠一团高斯辉光。输出预乘色。
// 寿命两端淡入淡出，与 window.rs 的 CPU 近似同一条曲线。裁剪走 clip_distance。
// 形态 9 是播种方像素（Agent 正文播种成字）：顶点把拖尾封顶在 kSeedTrailSides 个边长，片元画实心方块加几枚递淡递小的残影方块；形态 10 是思考反向方像素。
// 结构与 metal_renderer/particles.rs 的 ParticleUniform、gpui scene.rs 的 Particle 逐字段同布局。

struct Particle {
  float4 motion; // 起点 x · y · 初速 x · y
  float4 timing; // 生时 · 寿命 · 拖尾时长 · 线宽
  float4 color;  // 预乘 RGBA
  float4 shape;  // 阻尼 · 辉光半径 · 辉光强度 · 淡出起点
  float4 force;  // 恒力加速度 x · y · 形态编号（0 光痕，1 方像素，2..8 ASCII，9 播种方像素，10 思考反向方像素）· 尾端线宽比（0 即 1）
};

struct ParticleUniform {
  float4 rotation_scale;    // 行主序 2×2：m00 · m01 · m10 · m11
  float4 translation;       // 平移 x · y · 爆内时刻 · 透明度
  Bounds_ScaledPixels clip; // 裁剪框（设备像素）
};

struct ParticleVertexOutput {
  float4 position [[position]];
  float4 color [[flat]];
  float2 local;           // 沿轴距尾端 · 横向（设备像素）
  float2 head_px;         // 相对粒子头部的屏幕轴对齐偏移（设备像素，供方像素与正立 ASCII 微字形使用）
  float4 dims [[flat]];   // 光痕长 · 半线宽（<0 启用 ASCII 孢子/方像素态）· 辉光半径 · 辉光强度
  float2 meta [[flat]];   // 寿命分数 life · 形态编号 mode（0 光痕，1 方像素，2..8 5×5 ASCII 微字形变方种，9 播种，10 思考）
  float clip_rect_distance [[clip_distance]][4];
};

struct ParticleFragmentInput {
  float4 position [[position]];
  float4 color [[flat]];
  float2 local;
  float2 head_px;
  float4 dims [[flat]];
  float2 meta [[flat]];
};

// 7 枚 5×5 正立 ASCII 播种微字形（bit = y*5+x：+ · x · * · # · : · o · /），起飞呈字符，中后段凝聚为高亮方像素种
constant uint kParticleAscii[7] = {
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
  int gx = clamp(int(floor(g.x)), 0, 4);
  int gy = clamp(int(floor(g.y)), 0, 4);
  uint mask = kParticleAscii[clamp(idx, 0, 6)];
  float bit = float((mask >> uint(gy * 5 + gx)) & 1u);
  if (bit < 0.5) {
    return 0.0;
  }
  float2 f = fabs(fract(g) - 0.5);
  float edge = 1.0 - smoothstep(0.42, 0.52, max(f.x, f.y));
  return edge;
}

// 播种方像素（mode 9）的拖尾上限：自身边长的倍数。与 particles.hlsl、scene.rs 的 Particle::SEED_TRAIL_SIDES 同值
constant float kSeedTrailSides = 4.0;

float particle_travel(float t, float drag) {
  return drag > 0. ? (1. - exp(-drag * t)) / drag : t;
}

// 与 scene.rs 的 fall 同式，阈值同 FALL_DRAG_FLOOR
float particle_fall(float t, float drag) {
  return drag > 1e-3 ? (t - particle_travel(t, drag)) / drag : 0.5 * t * t;
}

float2 particle_at(Particle p, float t) {
  return p.motion.xy + p.motion.zw * particle_travel(t, p.shape.x) + p.force.xy * particle_fall(t, p.shape.x);
}

float2 particle_transform(constant ParticleUniform *u, float2 p) {
  return float2(dot(u->rotation_scale.xy, p), dot(u->rotation_scale.zw, p)) + u->translation.xy;
}

vertex ParticleVertexOutput particle_vertex(
    uint unit_vertex_id [[vertex_id]],
    uint instance_id [[instance_id]],
    constant float2 *unit_vertices [[buffer(0)]],
    const device Particle *particles [[buffer(1)]],
    constant ParticleUniform *u [[buffer(2)]],
    constant Size_DevicePixels *viewport_size [[buffer(3)]]) {
  Particle p = particles[instance_id];
  float t = u->translation.z - p.timing.x;
  if (t < 0. || t > p.timing.y) {
    // 不在寿命里：六个顶点落在同一点，零面积
    return ParticleVertexOutput{float4(-2., -2., 0., 1.), float4(0.), float2(0.), float2(0.), float4(0.), float2(0.), {-1., -1., -1., -1.}};
  }
  float2 head = particle_transform(u, particle_at(p, t));
  float2 tail = particle_transform(u, particle_at(p, max(t - p.timing.z, 0.)));
  float scale = sqrt(fabs(u->rotation_scale.x * u->rotation_scale.w - u->rotation_scale.y * u->rotation_scale.z));
  float life = t / max(p.timing.y, 0.001);
  float size_end = p.force.w > 0. ? p.force.w : 1.;
  float half_width = max(0.5 * p.timing.w * mix(1., size_end, life) * scale, 0.35);
  float glow = p.shape.y * scale;
  float mode = p.force.z > 0. ? floor(p.force.z + 0.5) : 0.;

  float2 axis = head - tail;
  float len = length(axis);
  // 播种方像素（mode 9/10）：拖尾至多 kSeedTrailSides 个自身边长，快粒子也只拖短短一截残影，不画长线
  float seed_cap = kSeedTrailSides * 2. * half_width;
  if (mode > 8.5 && len > seed_cap) {
    tail = head - axis * (seed_cap / len);
    axis = head - tail;
    len = seed_cap;
  }
  float2 velocity = float2(dot(u->rotation_scale.xy, p.motion.zw), dot(u->rotation_scale.zw, p.motion.zw));
  float2 dir = len > 0.001 ? axis / len : (length(velocity) > 0.001 ? normalize(velocity) : float2(1., 0.));
  float2 normal = float2(-dir.y, dir.x);
  // 四边形外扩：软边与晕要 3 倍半线宽，头上要辉光半径
  // 播种方像素只有实心方块与贴身的晕：外扩收到方块半对角与晕的可见半径，填充约省六成
  float pad = (mode > 8.5 ? max(half_width * 1.42, glow * 1.8) : max(half_width * 3., glow)) + 1.;
  float2 uv = unit_vertices[unit_vertex_id];
  float along = mix(-pad, len + pad, uv.x);
  float across = mix(-pad, pad, uv.y);
  float2 xy = tail + dir * along + normal * across;

  // shape.w 是淡出的起点（寿命的分数），0 即缺省 0.55；撞板的光痕给 0.97，迎面截断而非半程变暗
  float fade_from = p.shape.w > 0. ? p.shape.w : 0.55;
  float fade = smoothstep(0., 0.06, life) * (1. - smoothstep(fade_from, 1., life));
  float2 viewport = float2((float)viewport_size->width, (float)viewport_size->height);
  Bounds_ScaledPixels clip = u->clip;
  float signed_hw = mode > 0.5 ? -half_width : half_width;
  return ParticleVertexOutput{
      float4(xy / viewport * float2(2., -2.) + float2(-1., 1.), 0., 1.),
      p.color * fade * u->translation.w,
      float2(along, across),
      xy - head,
      float4(len, signed_hw, glow, p.shape.z),
      float2(life, mode),
      {
        xy.x - clip.origin.x,
        clip.origin.x + clip.size.width - xy.x,
        xy.y - clip.origin.y,
        clip.origin.y + clip.size.height - xy.y
      }
  };
}

fragment float4 particle_fragment(ParticleFragmentInput input [[stage_in]]) {
  float len = input.dims.x;
  float raw_hw = input.dims.y;
  float glow = input.dims.z;
  float s = input.local.x;
  float d = fabs(input.local.y);
  if (raw_hw < 0.) {
    // ASCII 播种粒子态（force.z > 0）：mode==1 为正立锐利方像素，mode>=2 为 5×5 正立 ASCII 字符起飞并在中后段凝聚为方像素种
    float hw = -raw_hw;
    float life = input.meta.x;
    int mode = int(input.meta.y + 0.5);
    float2 hp = input.head_px;
    float box_d = max(fabs(hp.x), fabs(hp.y));
    if (mode == 9 || mode == 10) {
      // 播种方像素：正立实心方块，身后至多 kSeedTrailSides 枚递淡递小的残影方块；mode 10 随寿命从气泡彩色渐变为 ASCII 灰
      float core9 = 1. - smoothstep(hw - 0.5, hw + 0.5, box_d);
      float side = 2. * hw;
      float back = len - s;
      float slot = floor(back / side + 0.5);
      float ghost_k = saturate(1. - slot / (kSeedTrailSides + 1.));
      float gw = hw * mix(0.45, 0.9, ghost_k);
      float cell = max(fabs(back - slot * side), d);
      float ghost = (1. - smoothstep(gw - 0.5, gw + 0.5, cell)) * ghost_k * ghost_k * 0.55 * step(0.5, slot) * step(back, len + 0.5);
      float halo = glow > 0. ? exp(-dot(hp, hp) / max(glow * glow, 1.) * 2.0) * input.dims.w : 0.;
      float4 col = input.color;
      if (mode == 10) {
        float a = max(col.a, 1e-5);
        float3 rgb = col.rgb / a;
        float luma = dot(rgb, float3(0.299, 0.587, 0.114));
        float3 ash = float3(mix(luma, 0.50, 0.42));
        float3 blended = mix(rgb, ash, smoothstep(0.16, 0.86, life));
        col = float4(blended * col.a, col.a);
      }
      return col * saturate(max(core9, ghost) + halo * (1. - core9));
    }
    float core;
    if (mode >= 2) {
      float morph = smoothstep(0.42, 0.78, life);
      float glyph_cov = particle_ascii_cov(mode - 2, hp, hw);
      float seed_hw = max(hw * 0.58, 0.9);
      float seed_cov = 1. - smoothstep(seed_hw - 0.5, seed_hw + 0.5, box_d);
      core = mix(glyph_cov, seed_cov, morph);
    } else {
      core = 1. - smoothstep(hw - 0.5, hw + 0.5, box_d);
    }
    float ds = s < 0. ? -s : (s > len ? s - len : 0.);
    float wake_d = length(float2(ds, d));
    float k = len > 0.001 ? saturate(s / len) : 0.;
    float wake_w = mode >= 2 ? hw * 0.55 : hw * 0.95;
    float wake = (1. - smoothstep(wake_w * 0.4, wake_w * 1.15, wake_d)) * (k * k * k) * 0.46;
    float land_flash = smoothstep(0.76, 0.90, life) * (1. - smoothstep(0.90, 1.0, life));
    float head = glow > 0. ? exp(-dot(hp, hp) / max(glow * glow, 1.) * 2.0) * input.dims.w * (1.0 + 0.55 * land_flash) : 0.;
    float a = saturate(max(core, wake) + head * (1. - core * 0.55));
    return input.color * a;
  }
  float half_width = raw_hw;
  // 到光痕中轴线段的距离：两端是圆头
  float ds = s < 0. ? -s : (s > len ? s - len : 0.);
  float dist = length(float2(ds, d));
  float core = 1. - smoothstep(half_width - 0.5, half_width + 0.5, dist);
  float halo = exp(-dist * dist / max(half_width * half_width * 4., 0.25)) * 0.45;
  // 纵向：尾淡头亮，二次曲线
  float k = len > 0.001 ? saturate(s / len) : 1.;
  float body = (core + halo) * (0.08 + 0.92 * k * k);
  float2 to_head = float2(s - len, d);
  float head = glow > 0. ? exp(-dot(to_head, to_head) / (glow * glow) * 2.5) * input.dims.w : 0.;
  float a = saturate(body + head);
  return input.color * a;
}

// ---- [bees] 等高线地形飞越（PaintTerrain）-----------------------------------------
// VibeLoft Topography 的 GLSL 逐式移植（不烘焙高度场的那条路）：格点哈希噪声、域扭曲三倍频地貌、
// 近处压平、逐像素高度的等高线（每五条一粗）、透视线宽、景深散焦、太阳明暗与远处淡出。
// 脉冲、雕刻、热区、灯与故障在 VibeLoft 首页恒为 0，这里不移植。光晕链不移植。
// 网格：实例是行，从最远一行画起；三角带的顶点号定列与上下沿。地面不透明，近行盖住远行。
// 结构与 metal_renderer/terrain.rs 的 TerrainFrame、gpui scene.rs 的 Terrain 逐字段同布局。

struct TerrainUniform {
  float4x4 view_proj; // 列主序，GL 约定的裁剪 z
  float4 eye;         // 相机 xyz · 参考深度
  float4 forward;     // 前向 xyz · 地貌高度倍数
  float4 near;        // 压平起点深度 · 终点深度 · 起点倍数 · 噪声频率
  float4 morph;       // 形变 xy · 细节 · 每单位高度的线数
  int4 origin;        // 网格原点格 k0 · m0 · 相机格 x · z
  int4 grid;          // 列数 · 行数 · 步长 · 留空
  float4 cell;        // 格内小数位移 x · z · 格边长 · 线宽（设备像素）
  float4 style;       // 主线 · 线的透明度 · 亮色外观 · 留空
  float4 fade;        // 淡出起点 · 终点 · 亮度 · 显影
  float4 focus;       // 对焦深度 · 散焦强度 · 散焦上限 · 留空
  float4 sun;         // 太阳方向 xyz · 留空
  float4 ink;         // 线色 rgb
  float4 ground;      // 地面底色 rgb
  float4 view;        // 地形视口（设备像素）x · y · 宽 · 高
  float4 clip;        // 裁剪框 x0 · y0 · x1 · y1
  float4 frame;       // 帧宽 · 帧高 · 透明度 · 留空
};

struct TerrainVertexOutput {
  float4 position [[position]];
  float2 terrain;
  float depth;
  float3 normal;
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
  float2 u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
  float a = terrain_corner(c, f);
  float b = terrain_corner(c + int2(1, 0), f - float2(1.0, 0.0));
  float d = terrain_corner(c + int2(0, 1), f - float2(0.0, 1.0));
  float e = terrain_corner(c + int2(1, 1), f - float2(1.0, 1.0));
  return mix(mix(a, b, u.x), mix(d, e, u.x), u.y);
}

float2 terrain_octave(float2 p, float2 shift) {
  return float2(1.6 * p.x - 1.2 * p.y, 1.2 * p.x + 1.6 * p.y) + shift;
}

float terrain_relief(float2 t, constant TerrainUniform *u) {
  float2 morph = u->morph.xy;
  float2 p = t * u->near.w;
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

float terrain_settle(float2 world, constant TerrainUniform *u) {
  float depth = dot(float3(world.x, 0.0, world.y) - u->eye.xyz, u->forward.xyz);
  float x = clamp((depth - u->near.x) / max(u->near.y - u->near.x, 1e-3), 0.0, 1.0);
  return mix(u->near.z, 1.0, x * x * x * (x * (x * 6.0 - 15.0) + 10.0));
}

float terrain_stroke(float dist, float width, float soft, float density, float crowd) {
  float cover = max(0.0, min(min(width, soft), 0.5 * (width + soft) - dist)) / soft;
  return mix(cover, min(width * density, 1.0) * 0.6, crowd);
}

vertex TerrainVertexOutput terrain_vertex(
    uint vertex_id [[vertex_id]],
    uint instance_id [[instance_id]],
    constant TerrainUniform *u [[buffer(0)]]) {
  int stride = max(u->grid.z, 1);
  int rows = (u->grid.y + stride - 1) / stride;
  // 远行先画：实例 0 是最远的一行
  int row = rows - 1 - int(instance_id);
  int2 step = int2(int(vertex_id >> 1), row + int(vertex_id & 1)) * stride;
  int2 local = u->origin.xy + step;
  float cell = u->cell.z;
  float2 terrain = float2(local + u->origin.zw) * cell;
  float2 world = float2(local) * cell - u->cell.xy;
  float k = terrain_settle(world, u);
  float height = u->forward.w;
  float h = terrain_relief(terrain, u) * k;
  float hx = terrain_relief(terrain + float2(0.04, 0.0), u) * k;
  float hz = terrain_relief(terrain + float2(0.0, 0.04), u) * k;
  float4 clip = u->view_proj * float4(world.x, h * height, world.y, 1.0);
  // 地形自己的 NDC 线性地映到帧上的 bounds：在裁剪空间里做，透视插值不变
  float2 a = u->view.zw / u->frame.xy;
  float bx = (2.0 * u->view.x + u->view.z) / u->frame.x - 1.0;
  float by = 1.0 - (2.0 * u->view.y + u->view.w) / u->frame.y;
  TerrainVertexOutput out;
  out.position = float4(a.x * clip.x + bx * clip.w, a.y * clip.y + by * clip.w, 0.5 * (clip.z + clip.w), clip.w);
  out.terrain = terrain;
  out.depth = clip.w;
  out.normal = float3((h - hx) * height / 0.04, 1.0, (h - hz) * height / 0.04);
  return out;
}

fragment float4 terrain_fragment(TerrainVertexOutput input [[stage_in]], constant TerrainUniform *u [[buffer(0)]]) {
  float2 pixel = input.position.xy;
  float2 spot = input.terrain;
  float2 dp = spot * u->near.w * 5.0 + float2(13.1, 4.7);
  float h = terrain_relief(spot, u) + u->morph.z * 0.1 * (terrain_noise(dp) * 0.6 + terrain_noise(terrain_octave(dp, float2(2.3, 6.1))) * 0.3);
  float lines = u->morph.w;
  float gx = dfdx(h) * lines;
  float gy = dfdy(h) * lines;

  float lc = h * lines + 0.5;
  float density = max(sqrt(gx * gx + gy * gy), 1e-5);
  float dist = fabs(fract(lc + 0.5) - 0.5) / density;
  // GLSL 的 mod 恒非负：负高度上的线照样每五条一粗
  float band = floor(lc + 0.5);
  float major = u->style.x * (1.0 - step(0.5, band - 5.0 * floor(band / 5.0)));

  float depth = max(input.depth, 0.01);
  float persp = clamp(sqrt(u->eye.w / depth), 0.6, 1.6);
  float width = u->cell.w * persp * (1.0 + 0.6 * major);
  float soft = 1.0 + min(u->focus.y * fabs(1.0 - u->focus.x / depth), u->focus.z);
  float crowd = smoothstep(0.3, 0.75, density * max(width, soft));
  float cover = terrain_stroke(dist, width, soft, density, crowd);

  float3 normal = normalize(input.normal);
  float sun = clamp(dot(normal, u->sun.xyz), 0.0, 1.0);
  float level = mix(0.45, 1.05, smoothstep(0.0, 1.1, h)) * mix(0.35, 1.25, sun * sun) * (1.0 + 0.6 * major);
  float fade = 1.0 - terrain_smoother((depth - u->fade.x) / max(u->fade.y - u->fade.x, 1e-3));
  float light = cover * level * fade * u->fade.z * u->fade.w;

  float3 ground = u->ground.rgb;
  float3 rgb;
  if (u->style.z > 0.5) {
    // 亮色：墨水叠色
    float ink = (1.0 - exp(-light * 1.8)) * 0.92 * u->style.y;
    rgb = mix(ground, u->ink.rgb, ink);
  } else {
    // 暗色：发光叠色，抖一点防色带
    float3 color = 1.0 - exp(-u->ink.rgb * light * 1.8);
    float top = max(max(color.r, color.g), color.b);
    float dither = fract(sin(dot(pixel, float2(12.9898, 78.233))) * 43758.5453) - 0.5;
    color = max(color + dither / 255.0 * step(0.002, top), 0.0);
    top = max(max(color.r, color.g), color.b);
    rgb = color * u->style.y + ground * (1.0 - top * u->style.y);
  }
  // 裁剪放在最后：先丢弃会让相邻像素的 dfdx 取到未定义的值
  if (pixel.x < u->clip.x || pixel.y < u->clip.y || pixel.x >= u->clip.z || pixel.y >= u->clip.w) {
    discard_fragment();
  }
  return float4(rgb, 1.0) * u->frame.z;
}


// ---- [bees] 通行证舞台（PaintPassStage）---------------------------------------
// Cell 单仓 cell-ui 的 CCGrainient.metal 与 CCPass.metal 的移植。颜色核（梯度噪声的两层域扭曲、OKLab 色带、缎面折光、
// 胶片颗粒、从中央浸染）、粒子的身世（格子、起飞时刻、晕点与落点）、粒子的画法、卡身的流体与玻璃逐式照搬。
// iOS 的粒子与墨迹是逐帧积分的状态；这里每帧无状态，所以改成解析式：
//   一粒的路径 = 起飞后的粉尘散开（整圆随机初速，阻尼 1.2）与落点之间按 t²(2 − t) 由弱到强地拖过去，切向叠一道随拖拽收尽的旋涡；
//   到 flight 秒落地，此后按 e^(−7τ) 耗尽余速、胀大变软、淡出。
//   墨的浓度 = 六个晕点各自的落地量（顺对角线先后、由近到远）乘一枚随落地量散开的高斯，早到的贴着晕点，晚到的连成一片。
// 粒子的颜色在顶点里现算场（省掉缎面一项：粒子只有几点大）。坐标：舞台的点，左上原点，y 朝下。
// 结构与 metal_renderer/pass_stage.rs 的 PassStageFrame、gpui scene.rs 的 PassStage 逐字段同布局。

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
  float4 glitch;      // 老电视：撕裂带横向错开的最大距离（点）· RGB 分离（点）· 拍号 · 留空
  float4 stage;       // 舞台视口（设备像素）x · y · 宽 · 高
  float4 clip;        // 裁剪框 x0 · y0 · x1 · y1
  float4 frame;       // 帧宽 · 帧高 · 透明度 · 留空
};

/// 舞台的点 → 裁剪空间
float4 pass_to_clip(float2 at, constant PassStageUniform *u) {
  float2 pixel = u->stage.xy + at * u->view.z;
  return float4(pixel.x / u->frame.x * 2.0 - 1.0, 1.0 - pixel.y / u->frame.y * 2.0, 0.0, 1.0);
}

bool pass_clipped(float2 pixel, constant PassStageUniform *u) {
  return pixel.x < u->clip.x || pixel.y < u->clip.y || pixel.x >= u->clip.z || pixel.y >= u->clip.w;
}

// ━━ 颜色核：CCGrainient 的 ccgField ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

float2 pass_hash2(float2 p) {
  float3 q = fract(float3(p.x, p.y, p.x) * float3(0.1031, 0.103, 0.0973));
  q += dot(q, q.yzx + 33.33);
  return fract((q.xx + q.yz) * q.zy) * 2.0 - 1.0;
}

float pass_gradient_noise(float2 p) {
  float2 i = floor(p);
  float2 f = fract(p);
  float2 w = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
  float a = dot(pass_hash2(i), f);
  float b = dot(pass_hash2(i + float2(1.0, 0.0)), f - float2(1.0, 0.0));
  float c = dot(pass_hash2(i + float2(0.0, 1.0)), f - float2(0.0, 1.0));
  float d = dot(pass_hash2(i + float2(1.0, 1.0)), f - float2(1.0, 1.0));
  return 0.5 + 0.5 * mix(mix(a, b, w.x), mix(c, d, w.x), w.y);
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
  return mix(c * 12.92, 1.055 * pow(c, float3(1.0 / 2.4)) - 0.055, step(0.0031308, c));
}

/// uv 的 y 朝上（底 0 顶 1），同 iOS 的场纹理。silk 为假时省掉缎面的两次取样
float3 pass_field(float2 uv, constant PassStageUniform *u, bool silky) {
  float aspect = u->view.x / max(u->view.y, 1.0);
  float time = u->field.z;
  float reveal = u->field.w;
  float2 p = (uv - 0.5) * float2(aspect, 1.0);
  float2 dir = float2(sin(u->shape.x), cos(u->shape.x));
  float extent = aspect * fabs(dir.x) + fabs(dir.y);
  float settle = reveal * reveal * (3.0 - 2.0 * reveal);
  float flow = u->shape.y * settle, scale = u->shape.z, silk = u->shape.w;
  float2 seed = u->seed.xy;

  float raw = pass_coord(p, dir, extent, time, flow, scale, seed);
  float scaled = clamp(raw, 0.0, 1.0) * 4.0;
  int index = min(int(floor(scaled)), 3);
  float3 lab = mix(u->ramp[index].xyz, u->ramp[index + 1].xyz, smoothstep(0.0, 1.0, scaled - float(index)));

  if (silky) {
    // 缎面：色带位置的梯度当法线，只提亮或压暗褶皱，不改色相走向
    float2 grad = float2(pass_coord(p + float2(0.004, 0.0), dir, extent, time, flow, scale, seed) - raw,
                         pass_coord(p + float2(0.0, 0.004), dir, extent, time, flow, scale, seed) - raw) / 0.004;
    float2 slope = grad * sin(3.14159265 * clamp(raw, 0.0, 1.0)) * silk * 4.0;
    float3 normal = normalize(float3(-slope, 1.0));
    float3 light = normalize(float3(-dir.y, dir.x, 1.2));
    float diffuse = dot(normal, light) - light.z;
    lab = u->ramp[0].xyz + (lab - u->ramp[0].xyz) * (1.0 + (diffuse * 0.35 + max(diffuse, 0.0) * diffuse * 0.6) * silk);
  }

  // 浸染：离中心近的先染上
  lab = mix(u->paper.xyz, lab, smoothstep(0.0, 1.0, reveal * 1.5 - length(uv - 0.5) * 0.6));
  return pass_encode(pass_lab_to_rgb(lab));
}

// ━━ 一粒的身世：CCPass 的 ccpHome / ccpHeld / ccpLaunch / ccpTarget ━━━━━━━━━━━━━━━━━━━

uint pass_hash(uint v) {
  uint state = v * 747796405u + 2891336453u;
  uint word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
  return (word >> 22u) ^ word;
}

float pass_unit(thread uint &state) {
  state = pass_hash(state);
  return float(state) * (1.0 / 4294967296.0);
}

float2 pass_cell(constant PassStageUniform *u) {
  return u->view.xy / float2(float(u->grid.x), float(u->grid.y));
}

float2 pass_home(uint gid, constant PassStageUniform *u) {
  return (float2(float(gid % u->grid.x), float(gid / u->grid.x)) + 0.5) * pass_cell(u);
}

/// 压在卡下的格子不起飞：留 5 点，颤抖时卡边露不出白
bool pass_held(float2 home, constant PassStageUniform *u) {
  float2 extent = u->card.zw * 0.5;
  float2 q = abs(home - (u->card.xy + extent)) - (extent - 5.0);
  return max(q.x, q.y) < 0.0;
}

/// 起飞时刻：离卡近的先走，吸力像波一样向外传；再顺对角线错开，卡里的晕点才分先后
float pass_launch(uint gid, float2 home, constant PassStageUniform *u) {
  if (pass_held(home, u)) { return 1e6; }
  uint state = pass_hash(gid ^ u->grid.z);
  float2 extent = u->card.zw * 0.5;
  float2 away = home - (u->card.xy + extent);
  float2 q = abs(away) - extent;
  float reach = u->field.y;
  float distance = length(max(q, 0.0)) / reach;
  float lean = clamp(dot(away, float2(0.6, 0.8)) / reach * 0.5 + 0.5, 0.0, 1.0);
  return u->flight.x * pow(distance, 0.85) + pass_unit(state) * u->flight.y + u->flight.z * lean;
}

/// 晕点：卡面坐标。墨从这几处先晕开，再连成一片
constant float2 kPassBlooms[6] = {
  float2(0.20, 0.28), float2(0.50, 0.20), float2(0.82, 0.30),
  float2(0.26, 0.74), float2(0.56, 0.62), float2(0.84, 0.76),
};

/// 落点：从哪边来就落向哪个晕点。早到的贴着晕点，晚到的撒得开
float2 pass_target(uint gid, float2 home, constant PassStageUniform *u) {
  uint state = pass_hash(gid ^ u->grid.z ^ 0x9e3779b9u);
  float2 entry = clamp((home - u->card.xy) / u->card.zw, 0.0, 1.0);
  entry += (float2(pass_unit(state), pass_unit(state)) - 0.5) * 0.7;
  float2 bloom = kPassBlooms[0];
  float best = 1e6;
  for (int i = 0; i < 6; i++) {
    float2 to = kPassBlooms[i] - entry;
    float gap = dot(to, to);
    if (gap < best) {
      best = gap;
      bloom = kPassBlooms[i];
    }
  }
  float order = clamp(pass_launch(gid, home, u) / (u->flight.x + u->flight.y + u->flight.z), 0.0, 1.0);
  float spread = mix(0.04, 0.42, order * order);
  float angle = pass_unit(state) * (2.0 * M_PI_F);
  float2 scatter = sqrt(-2.0 * log(max(pass_unit(state), 0.0001))) * float2(cos(angle), sin(angle)) * spread;
  return u->card.xy + u->card.zw * clamp(bloom + scatter * float2(0.63, 1.0), 0.03, 0.97);
}

/// 起飞 age 秒后、落地前的位置：粉尘的散开被力场由弱到强地拖向落点，切向带一道收尽的旋涡（解析式，代替 iOS 的逐帧积分）
float2 pass_path(uint gid, float2 home, float2 target, float age, constant PassStageUniform *u) {
  uint state = pass_hash(gid ^ u->grid.z ^ 0x51ed270bu);
  float direction = pass_unit(state) * (2.0 * M_PI_F);
  float speed = mix(40.0, 120.0, pass_unit(state));
  float2 loose = home + float2(cos(direction), sin(direction)) * speed * (1.0 - exp(-1.2 * age)) / 1.2;
  float t = clamp(age / u->flight.w, 0.0, 1.0);
  float pull = t * t * (2.0 - t);
  float2 to = target - home;
  float swirl = 0.22 * sin(M_PI_F * pull) * (1.0 - 0.5 * t);
  return mix(loose, target, pull) + float2(-to.y, to.x) * swirl;
}

// ━━ 背景：场加颗粒。起飞了的格子直接露白，它已经变成一粒 ━━━━━━━━━━━━━━━━━━━━━━━━━━━

struct PassBackdropOut {
  float4 position [[position]];
  float2 at;
};

vertex PassBackdropOut pass_backdrop_vertex(uint vid [[vertex_id]], constant PassStageUniform *u [[buffer(0)]]) {
  float2 corner = float2(float(vid & 1u), float(vid >> 1));
  PassBackdropOut out;
  out.at = corner * u->view.xy;
  out.position = pass_to_clip(out.at, u);
  return out;
}

float pass_hash21(float2 p) {
  float3 q = fract(float3(p.x, p.y, p.x) * 0.1031);
  q += dot(q, q.yzx + 33.33);
  return fract((q.x + q.y) * q.z);
}

/// [bees] 宿主老电视的撕裂：按拍号挑几条细带与一条宽带，整带横向错开；不撕即原样
float2 pass_tear(float2 at, constant PassStageUniform *u) {
  float tear = u->glitch.x;
  if (tear <= 0.0) { return at; }
  uint beat = uint(u->glitch.z);
  uint thin = pass_hash(uint(max(at.y, 0.0) / 9.0) * 2654435761u ^ (beat * 40503u + 0x68e31da4u));
  uint wide = pass_hash(uint(max(at.y, 0.0) / 64.0) * 2246822519u ^ (beat * 3266489917u + 0x1b873593u));
  float shift = 0.0;
  if (float(thin) * (1.0 / 4294967296.0) < 0.22) { shift += float(pass_hash(thin)) * (1.0 / 4294967296.0) * 2.0 - 1.0; }
  if (float(wide) * (1.0 / 4294967296.0) < 0.12) { shift += (float(pass_hash(wide)) * (1.0 / 4294967296.0) * 2.0 - 1.0) * 0.5; }
  return float2(at.x + shift * tear, at.y);
}

fragment float4 pass_backdrop_fragment(PassBackdropOut in [[stage_in]], constant PassStageUniform *u [[buffer(0)]]) {
  if (pass_clipped(in.position.xy, u)) { discard_fragment(); }
  float2 at = pass_tear(in.at, u);
  if (u->beat.w >= 0.0) {
    uint2 cell = uint2(clamp(at / pass_cell(u), float2(0.0), float2(float(u->grid.x - 1), float(u->grid.y - 1))));
    uint gid = cell.y * u->grid.x + cell.x;
    if (u->beat.w > pass_launch(gid, pass_home(gid, u), u)) { discard_fragment(); }
  }
  float2 uv = float2(at.x / u->view.x, 1.0 - at.y / u->view.y);
  float3 rgb = pass_field(uv, u, true);
  // [bees] RGB 分离：红取右、蓝取左，绿留原位
  float split = u->glitch.y / u->view.x;
  if (split > 0.0) {
    rgb.r = pass_field(uv + float2(split, 0.0), u, true).r;
    rgb.b = pass_field(uv - float2(split, 0.0), u, true).b;
  }
  float2 grainAt = floor(at * u->view.z) + fmod(u->view.w, 97.0) * float2(17.0, 59.0);
  float grain = pass_hash21(grainAt) + pass_hash21(grainAt + 7.13) - 1.0;
  float luma = dot(rgb, float3(0.2126, 0.7152, 0.0722));
  float colored = clamp((1.0 - luma) * 2.0, 0.0, 1.0);
  rgb += grain * u->seed.z * colored * (0.45 + 2.2 * luma * (1.0 - luma));
  return float4(clamp(rgb, 0.0, 1.0), 1.0) * u->frame.z;
}

// ━━ 粒子：飞行时顺速度拉长，落地后胀大变软，边模糊边淡出 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━

struct PassParticleOut {
  float4 position [[position]];
  float3 color;
  float2 at;
  float alpha;
  float soft;
};

vertex PassParticleOut pass_particle_vertex(uint vid [[vertex_id]], uint iid [[instance_id]], constant PassStageUniform *u [[buffer(0)]]) {
  PassParticleOut out;
  float2 home = pass_home(iid, u);
  float age = u->beat.w - pass_launch(iid, home, u);
  float flight = u->flight.w;
  float land = clamp((age - flight) / max(u->field.x, 0.001), 0.0, 1.0);
  if (age <= 0.0 || land >= 1.0) {
    out.position = float4(-2.0, -2.0, 0.0, 1.0);
    out.color = float3(0.0);
    out.at = float2(0.0);
    out.alpha = 0.0;
    out.soft = 0.0;
    return out;
  }
  float2 target = pass_target(iid, home, u);
  float dt = 1.0 / 60.0;
  float2 position;
  float2 velocity;
  if (age < flight) {
    position = pass_path(iid, home, target, age, u);
    velocity = (position - pass_path(iid, home, target, max(age - dt, 0.0), u)) / dt;
  } else {
    // 化开：不再受力，余速按 e^(−7τ) 很快耗尽
    float2 arrive = (target - pass_path(iid, home, target, flight - dt, u)) / dt;
    float tau = age - flight;
    position = target + arrive * (1.0 - exp(-7.0 * tau)) / 7.0;
    velocity = arrive * exp(-7.0 * tau);
  }

  float2 corner = float2(float(vid & 1u), float(vid >> 1)) * 2.0 - 1.0;
  float2 cell = pass_cell(u);
  float speed = length(velocity);
  float2 axis = speed > 1.0 ? velocity / speed : float2(1.0, 0.0);
  float2 box = abs(position - (u->card.xy + u->card.zw * 0.5)) - u->card.zw * 0.5;
  float inside = 1.0 - smoothstep(-12.0, 2.0, max(box.x, box.y));
  float grow = 1.0 + max(land * 7.0, inside * 2.5);
  float2 extent = cell * 0.5 * grow;
  float2 local = float2(corner.x * extent.x * (1.0 + (1.0 - land) * min(speed / 420.0, 3.0)), corner.y * extent.y);
  float2 at = position + axis * local.x + float2(-axis.y, axis.x) * local.y;
  out.position = pass_to_clip(at, u);
  out.color = pass_field(float2(home.x / u->view.x, 1.0 - home.y / u->view.y), u, false);
  out.at = corner;
  out.alpha = (1.0 - land) * mix(1.0, 0.45, inside);
  out.soft = max(land, inside);
  return out;
}

fragment float4 pass_particle_fragment(PassParticleOut in [[stage_in]], constant PassStageUniform *u [[buffer(0)]]) {
  if (pass_clipped(in.position.xy, u)) { discard_fragment(); }
  float edge = mix(1.0, exp(-2.2 * dot(in.at, in.at)), smoothstep(0.0, 0.25, in.soft));
  float alpha = in.alpha * edge * u->frame.z;
  return float4(in.color * alpha, alpha);
}

// ━━ 卡：一块有厚度的玻璃。卡身在粒子下面，玻璃在粒子上面 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

struct PassCardOut {
  float4 position [[position]];
  float2 local;
};

/// 投影留出的外扩
constant float kPassCardMargin = 56.0;
/// 斜面宽
constant float kPassBevel = 13.0;
/// 苹果连续圆角：曲线沿边走出半径的 1.528665 倍，超椭圆的幂取 3.3
constant float kPassCornerReach = 1.528665;
constant float kPassCornerPower = 3.3;

vertex PassCardOut pass_card_vertex(uint vid [[vertex_id]], constant PassStageUniform *u [[buffer(0)]]) {
  float2 corner = float2(float(vid & 1u), float(vid >> 1)) * 2.0 - 1.0;
  float2 extent = u->card.zw * 0.5;
  float2 local = corner * (extent + kPassCardMargin);
  float tilt = u->shake.z;
  float2 turned = float2(local.x * cos(tilt) - local.y * sin(tilt), local.x * sin(tilt) + local.y * cos(tilt));
  float2 at = u->card.xy + extent + u->shake.xy + turned * u->beat.y;
  PassCardOut out;
  out.position = pass_to_clip(at, u);
  out.local = local;
  return out;
}

/// 连续圆角的有向距离。超椭圆的值除以梯度长，线宽沿整条边一致
float pass_slab(float2 p, float2 extent, float radius) {
  float reach = radius * kPassCornerReach;
  float2 q = abs(p) - extent + reach;
  if (q.x <= 0.0 || q.y <= 0.0) { return max(q.x, q.y) - reach; }
  float2 r = q / reach;
  float2 w = pow(r, float2(kPassCornerPower));
  float sum = max(w.x + w.y, 0.0001);
  float2 gradient = pow(r, float2(kPassCornerPower - 1.0)) * pow(sum, 1.0 / kPassCornerPower - 1.0);
  return (pow(sum, 1.0 / kPassCornerPower) - 1.0) * reach / max(length(gradient), 0.5);
}

float pass_bell(float x) {
  return exp(-x * x);
}

float2 pass_slab_normal(float2 p, float2 extent, float radius) {
  float e = 0.75;
  float2 g = float2(pass_slab(p + float2(e, 0.0), extent, radius) - pass_slab(p - float2(e, 0.0), extent, radius),
                    pass_slab(p + float2(0.0, e), extent, radius) - pass_slab(p - float2(0.0, e), extent, radius));
  float l = length(g);
  return l > 0.0001 ? g / l : float2(0.0);
}

/// 值噪声：墨迹的前沿与卡面流体共用
float pass_value_noise(float2 p) {
  float2 i = floor(p);
  float2 f = fract(p);
  float2 w = f * f * (3.0 - 2.0 * f);
  return mix(mix(pass_hash21(i), pass_hash21(i + float2(1.0, 0.0)), w.x),
             mix(pass_hash21(i + float2(0.0, 1.0)), pass_hash21(i + float2(1.0, 1.0)), w.x), w.y);
}

/// 卡面流体：中央深，四角与边上浅，慢慢漂
float3 pass_fluid(float2 uv, float time, constant PassStageUniform *u) {
  float2 q = (uv - 0.5) * float2(u->card.z / max(u->card.w, 1.0), 1.0);
  float2 warp = float2(pass_value_noise(q * 1.7 + time * 0.13), pass_value_noise(q * 1.7 + 4.1 - time * 0.11)) - 0.5;
  float2 w = q + warp * 0.55;
  float body = smoothstep(0.1, 0.95, length(w * float2(0.8, 1.15)));
  float3 color = mix(u->colors[0].rgb, u->colors[1].rgb, smoothstep(0.0, 0.55, body));
  return mix(color, u->colors[2].rgb, smoothstep(0.5, 1.0, body));
}

/// 卡里的墨：六个晕点各自的落地量乘一枚高斯。落地量顺对角线先后、由近到远地涨；涨得越满撒得越开，点连成片（解析式，代替 iOS 的墨迹纹理）
float pass_ink(float2 uv, constant PassStageUniform *u) {
  float phase = u->beat.w;
  if (phase < 0.0) { return 0.0; }
  float sweep = u->flight.x, scatter = u->flight.y, skew = u->flight.z, flight = u->flight.w, land = u->field.x;
  float2 size = u->card.zw;
  float sum = 0.0;
  for (int i = 0; i < 6; i++) {
    float2 bloom = kPassBlooms[i];
    float2 dir = normalize((bloom - 0.5) * size);
    float lean = 0.5 + 0.25 * dot(dir, float2(0.6, 0.8));
    float start = skew * lean + flight;
    float mass = smoothstep(start, start + sweep + scatter + land, phase);
    float sigma = mix(0.05, 0.42, mass * mass);
    float2 d = (uv - bloom) * float2(size.x / max(size.y, 1.0), 1.0);
    sum += sqrt(mass) * exp(-dot(d, d) / (2.0 * sigma * sigma));
  }
  return sum;
}

/// 这一点的底色与浸透度。墨先把白纸浸成浅蓝，再沉成流体
float4 pass_stain(float2 local, float sd, float2 normal, constant PassStageUniform *u) {
  float depth = clamp(-sd / kPassBevel, 0.0, 1.0);
  float bend = (1.0 - depth) * (1.0 - depth);
  float2 uv = (local - normal * bend * 12.0) / u->card.zw + 0.5;
  float time = u->seed.w;
  float2 wobble = float2(pass_value_noise(uv * 8.0 + time * 0.3), pass_value_noise(uv * 8.0 + 5.2 - time * 0.3)) - 0.5;
  float density = pass_ink(uv + wobble * 0.04, u);
  float fill = u->beat.z;
  float wet = max(smoothstep(0.02, 0.28, density), fill);
  float soaked = max(smoothstep(0.16, 0.72, density), fill);
  float3 color = mix(u->colors[4].rgb, u->colors[2].rgb, wet);
  color = mix(color, pass_fluid(uv, time, u), soaked);
  float fall = clamp(local.y / (u->card.w * 0.5) * 0.5 + 0.5, 0.0, 1.0);
  return float4(mix(color, float3(1.0), (1.0 - fall) * 0.14 * soaked), soaked);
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

/// 一片触点的受光与蚀刻（AuthPassView 的 PassChip）：片内左上亮、右下收；刻线（宽 0.75）下压一道亮边（右下移半点、宽 0.5）。
/// sd 是轮廓本身的距离，shifted 是右下移半点后的距离
float3 pass_pad(float3 base, float2 q, float sd, float shifted, float2 o, float2 s, float aa, constant PassStageUniform *u) {
  float t = clamp(dot(q - o, s) / max(dot(s, s), 0.0001), 0.0, 1.0);
  float4 lit = mix(float4(u->colors[5].rgb, 0.55), float4(u->colors[7].rgb, 0.28), t);
  float inside = 1.0 - smoothstep(-aa, aa, sd);
  float3 color = mix(base, lit.rgb, lit.a * inside);
  color = mix(color, u->colors[5].rgb, 0.8 * (1.0 - smoothstep(0.25 - aa, 0.25 + aa, fabs(shifted))));
  return mix(color, u->colors[8].rgb, 1.0 - smoothstep(0.375 - aa, 0.375 + aa, fabs(sd)));
}

/// 芯片：一块拉丝金属，八片触点各自受光，刻线下压一道亮边。q 是芯片的左上原点。出预乘色
float4 pass_chip(float2 q, float aa, constant PassStageUniform *u) {
  float alpha = u->face.x;
  if (alpha <= 0.0) { return float4(0.0); }
  float2 size = u->chip.zw;
  float radius = u->face.y;
  float2 half_size = size * 0.5;
  float2 c = q - half_size;
  float sd = pass_box(c, half_size - radius) - radius;
  // 投影：深字 28%、半径 2、下移 1
  float drop = pass_box(c - float2(0.0, 1.0), half_size - radius) - radius;
  float shadow = 0.28 * (1.0 - smoothstep(-2.0, 2.0, drop));
  float cover = 1.0 - smoothstep(-aa, aa, sd);
  if (cover <= 0.0 && shadow <= 0.0) { return float4(0.0); }

  // 金属：左上到右下五停点
  float t = clamp(dot(q, size) / dot(size, size), 0.0, 1.0);
  float3 shine = u->colors[5].rgb, light = u->colors[6].rgb, dark = u->colors[7].rgb;
  float3 steel = t < 0.24 ? mix(light, shine, t / 0.24)
               : t < 0.56 ? mix(shine, dark, (t - 0.24) / 0.32)
               : t < 0.78 ? mix(dark, light, (t - 0.56) / 0.22)
               : mix(light, dark, (t - 0.78) / 0.22);

  // 触点：ISO 7816 的八触点版式，三列三行
  float xs[4] = { 0.0, 0.34, 0.66, 1.0 };
  float ys[4] = { 0.0, 0.3, 0.68, 1.0 };
  float2 nudge = float2(0.5);
  for (int row = 0; row < 3; row++) {
    for (int col = 0; col < 3; col += 2) {
      float2 o = float2(xs[col], ys[row]) * size;
      float2 s = float2(xs[col + 1] - xs[col], ys[row + 1] - ys[row]) * size;
      steel = pass_pad(steel, q, pass_rect(q, o, s), pass_rect(q - nudge, o, s), o, s, aa, u);
    }
  }
  float left = xs[1] * size.x, right = xs[2] * size.x, top = 0.24 * size.y, cut = 0.09 * size.x;
  float2 to = float2(left, 0.0), ts = float2(right - left, top);
  steel = pass_pad(steel, q, pass_rect(q, to, ts), pass_rect(q - nudge, to, ts), to, ts, aa, u);
  float2 bo = float2(left, top), bs = float2(right - left, size.y - top);
  steel = pass_pad(steel, q, pass_cut(q, bo, bs, cut), pass_cut(q - nudge, bo, bs, cut), bo, bs, aa, u);

  // 倒角：上沿亮、下沿暗的 1 点描边
  float ring = 1.0 - smoothstep(1.0 - aa, 1.0 + aa, -sd);
  steel = mix(steel, mix(shine, u->colors[8].rgb, clamp(q.y / size.y, 0.0, 1.0)), ring * cover);

  float a = cover * alpha;
  float under = shadow * (1.0 - cover) * alpha;
  return float4(steel * a + u->colors[9].rgb * under, a + under);
}

fragment float4 pass_card_fragment(PassCardOut in [[stage_in]], constant PassStageUniform *u [[buffer(0)]]) {
  if (pass_clipped(in.position.xy, u)) { discard_fragment(); }
  float2 extent = u->card.zw * 0.5;
  float radius = u->shake.w;
  float sd = pass_slab(in.local, extent, radius);
  float aa = 1.0 / u->view.z;
  float appear = u->beat.x * u->frame.z;

  // 外：大投影托起，贴边一线压实。颜色随卡面偏蓝
  if (sd > 0.0) {
    float drop = pass_slab(in.local - float2(0.0, 9.0), extent, radius);
    float shadow = (exp(-max(drop, 0.0) / 18.0) * 0.13 + exp(-sd / 1.4) * 0.14) * appear;
    float3 tint = mix(float3(0.05, 0.1, 0.25), u->colors[0].rgb, 0.6);
    return float4(tint * shadow, shadow);
  }

  float2 normal = pass_slab_normal(in.local, extent, radius);
  float3 color = pass_stain(in.local, sd, normal, u).rgb;
  float4 chip = pass_chip(in.local + extent - u->chip.xy, aa, u);
  color = color * (1.0 - chip.a) + chip.rgb;
  float alpha = (1.0 - smoothstep(-aa, 0.0, sd)) * appear;
  return float4(color * alpha, alpha);
}

fragment float4 pass_glass_fragment(PassCardOut in [[stage_in]], constant PassStageUniform *u [[buffer(0)]]) {
  if (pass_clipped(in.position.xy, u)) { discard_fragment(); }
  float2 extent = u->card.zw * 0.5;
  float radius = u->shake.w;
  float sd = pass_slab(in.local, extent, radius);
  float d = -sd;
  if (d <= 0.0 || d > kPassBevel + 2.0) { discard_fragment(); }
  float aa = 1.0 / u->view.z;
  float2 normal = pass_slab_normal(in.local, extent, radius);
  float4 stain = pass_stain(in.local, sd, normal, u);
  float3 base = stain.rgb;
  float soaked = stain.a;

  // 光从左上来：toward 1 是朝光的边，0 是背光的边
  float toward = dot(normal, normalize(float2(-0.5, -0.87))) * 0.5 + 0.5;
  float slope = clamp(1.0 - d / kPassBevel, 0.0, 1.0);
  slope *= slope;

  float3 color = mix(base, mix(base, float3(1.0), 0.42), slope * smoothstep(0.35, 1.0, toward));
  color = mix(color, base * 0.84, slope * smoothstep(0.65, 0.0, toward));
  // 透光：厚玻璃把光折到背光侧的内缘，一条柔亮带
  float glow = pass_bell((d - 6.5) / 3.5) * smoothstep(0.55, 0.05, toward) * soaked;
  color = mix(color, mix(base, float3(1.0), 0.4), glow * 0.75);
  // 内高光：1 点，紧贴描边
  float line = pass_bell((d - 2.1) / 0.8);
  color = mix(color, mix(base, float3(1.0), mix(0.3, 0.75, toward)), line);
  // 描边：比底深一线。白卡时是冷灰，满蓝时收到天青
  float ring = 1.0 - smoothstep(1.1, 1.1 + aa * 1.5, d);
  color = mix(color, mix(base * 0.84, u->colors[3].rgb, soaked * 0.65), ring);

  float cover = clamp(max(max(slope * 0.9, line), max(ring, glow)), 0.0, 1.0);
  float alpha = cover * (1.0 - smoothstep(-aa, 0.0, sd)) * u->beat.x * u->frame.z;
  return float4(color * alpha, alpha);
}

// ---- [bees] 像素化图片（PaintPixelImage）-----------------------------------------
// 图集里的一张图按仿射画进局部矩形。格钉在图的纹素空间里（格宽由 CPU 的 pixel_cell_texels 求好），
// 所以卡平移、旋转、翻面时像素随卡刚性地走。片元把纹素坐标吸到所在格的格心（末格被图边截短，同 scene.rs 的 pixel_cell_span），
// 在格心 ± 格宽 / 4 取四个线性样本求均值（格宽为 0 是平滑档：直取一个线性样本），可转灰度、可按色阶量化，再乘局部圆角的覆盖率、透明度与圆角内容遮罩。
// 局部圆角的 SDF 在局部单位里算，按它在屏幕上的梯度换成设备像素再做 0.5 像素抗锯齿：旋转与翻面途中边照样平滑。
// 输出与 polychrome_sprite_fragment 同义（直通色，alpha 乘覆盖率），管线取同一组混合因子。
// 结构与 metal_renderer/pixel_image.rs 的 PixelImageUniform 逐字段同布局。

struct PixelImageUniform {
  float4 rect;           // 局部矩形 x · y · 宽 · 高（局部单位）
  float4 rotation_scale; // 行主序 m00 · m01 · m10 · m11
  float4 translation;    // 平移 x · y（设备像素）· 帧宽 · 帧高
  float4 tile;           // 图在图集里的块 x · y · 宽 · 高（纹素）
  float4 atlas;          // 图集宽 · 高 · 格宽 · 格高（纹素）
  float4 style;          // 色阶 · 角半径（局部单位）· 角形 K · 透明度
  float4 clip_rect;      // 裁剪框 x0 · y0 · x1 · y1（设备像素）
  float4 mask_bounds;    // 圆角内容遮罩的框 x · y · 宽 · 高
  float4 mask_radii;     // 左上 · 右上 · 右下 · 左下
  float4 mask_style;     // 遮罩 K · 灰度 · 留空 · 留空
};

struct PixelImageVertexOutput {
  float4 position [[position]];
  float2 local; // 局部单位
  float2 texel; // 图内纹素坐标（0..图的宽高，不含图集原点）
};

vertex PixelImageVertexOutput pixel_image_vertex(uint vertex_id [[vertex_id]],
                                                 constant PixelImageUniform *u [[buffer(0)]]) {
  // 三角带：0 (0,0) · 1 (1,0) · 2 (0,1) · 3 (1,1)
  float2 unit = float2(float(vertex_id & 1u), float((vertex_id >> 1) & 1u));
  float2 local = u->rect.xy + unit * u->rect.zw;
  float2 screen_px = float2(u->rotation_scale.x * local.x + u->rotation_scale.y * local.y,
                         u->rotation_scale.z * local.x + u->rotation_scale.w * local.y) +
                  u->translation.xy;
  PixelImageVertexOutput out;
  out.position = float4(screen_px / u->translation.zw * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
  out.local = local;
  out.texel = unit * u->tile.zw;
  return out;
}

// 圆角内容遮罩，与 corner_mask_alpha 逐式相同，只是参数从 float4 读
float pixel_image_mask_alpha(float2 p, constant PixelImageUniform *u) {
  float4 r = u->mask_radii;
  if (all(r <= float4(0.0))) {
    return 1.0;
  }
  float2 half_size = u->mask_bounds.zw * 0.5;
  float2 center_to_point = p - (u->mask_bounds.xy + half_size);
  float radius = center_to_point.x < 0.0 ? (center_to_point.y < 0.0 ? r.x : r.w)
                                          : (center_to_point.y < 0.0 ? r.y : r.z);
  float2 corner_center_to_point = fabs(center_to_point) - half_size + radius;
  return saturate(0.5 - shaped_corner_sdf(corner_center_to_point, radius, corner_exponent(u->mask_style.x)));
}

fragment float4 pixel_image_fragment(PixelImageVertexOutput in [[stage_in]],
                                     constant PixelImageUniform *u [[buffer(0)]],
                                     texture2d<float> atlas_texture [[texture(0)]]) {
  // 局部圆角的 SDF 与它在屏幕上的梯度：导数先于任何丢弃求
  float2 half_size = u->rect.zw * 0.5;
  float2 center_to_point = in.local - (u->rect.xy + half_size);
  float radius = u->style.y;
  float sdf = shaped_corner_sdf(fabs(center_to_point) - half_size + radius, radius, corner_exponent(u->style.z));
  float gradient = max(length(float2(dfdx(sdf), dfdy(sdf))), 1e-4);
  float coverage = saturate(0.5 - sdf / gradient);

  float2 p = in.position.xy;
  if (p.x < u->clip_rect.x || p.y < u->clip_rect.y || p.x >= u->clip_rect.z || p.y >= u->clip_rect.w ||
      coverage <= 0.0) {
    discard_fragment();
  }

  // 吸到格心：格从图的左上角起算，末格被图边截短
  float2 extent = u->tile.zw;
  float2 cell = max(u->atlas.zw, float2(1.0));
  float2 t = clamp(in.texel, float2(0.0), max(extent - 1e-3, float2(0.0)));
  float2 low = floor(t / cell) * cell;
  float2 high = min(low + cell, extent);
  float2 center = (low + high) * 0.5;
  float2 quarter = (high - low) * 0.25;
  float2 origin = u->tile.xy;
  float2 end = origin + extent;
  constexpr sampler pixel_sampler(mag_filter::linear, min_filter::linear, address::clamp_to_edge);
  float4 color = float4(0.0);
  if (u->atlas.z <= 0.0) {
    // 平滑档：不吸格，按纹素坐标直取一个线性样本
    color = atlas_texture.sample(pixel_sampler, tile_uv(origin + in.texel, origin, end, u->atlas.xy), level(0.0));
  } else {
    color += atlas_texture.sample(pixel_sampler, tile_uv(origin + center + float2(-quarter.x, -quarter.y), origin, end, u->atlas.xy), level(0.0));
    color += atlas_texture.sample(pixel_sampler, tile_uv(origin + center + float2(quarter.x, -quarter.y), origin, end, u->atlas.xy), level(0.0));
    color += atlas_texture.sample(pixel_sampler, tile_uv(origin + center + float2(-quarter.x, quarter.y), origin, end, u->atlas.xy), level(0.0));
    color += atlas_texture.sample(pixel_sampler, tile_uv(origin + center + float2(quarter.x, quarter.y), origin, end, u->atlas.xy), level(0.0));
    color *= 0.25;
  }

  if (u->mask_style.y > 0.5) {
    float gray = 0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b;
    color.rgb = float3(gray);
  }
  float levels = u->style.x;
  if (levels > 0.0) {
    color.rgb = floor(color.rgb * levels + 0.5) / levels;
  }
  color.a *= u->style.w * coverage * pixel_image_mask_alpha(p, u);
  return color;
}

// ---- [bees] 牌的特效（PaintFx）---------------------------------------------------
// 一块按仿射摆放的牌框（顶点同 pixel_image：局部单位经 2×2 与平移落到设备像素），片元按模式现算，出预乘色、预乘 over 混合。
// 模式号与 scene.rs 的 FxMode 同序：0 闪箔 · 1 全息 · 2 多彩 · 3 负片 · 4 溶解 · 5 火焰（6 快照只拷不画，到不了这里）· 7 全窗棱镜扫光 · 8 GPU 硬件字符场（FxMode::GlyphField）· 9 梦幻泡影（FxMode::DreamBubble）。
// 闪箔：一层冷色罩把牌面压向蓝紫，叠以牌心偏左为圆心的十四圈细环（亮度随圈呈波）与一道扫光，环随相位向外流。
// 全息：一层淡粉白罩，叠三向（60° 相隔）的三角晶格细线，线上是噪声场推的彩虹色相。
// 多彩：读牌面颜色，绕灰轴做大幅色相旋转（旋转量随位置与低频场渐变），提饱和，白底带一点彩晕；替换颜色。
// 负片：读牌面颜色取反（白边变深、深字变浅），压向偏色的深灰蓝，再叠一道斜向流动的彩虹丝光；替换颜色。
// 溶解：牌高 48 格的像素块噪声，四边先烂；阈值随 amount 走，洞里画回快照纹理（牌下的背景），阈值上方两带燃烧色；amount 1 → 0 即显形。
// 火焰：rect 是读窗，片元只在窗外（圆角 SDF > 0）、窗的上半截画：沿边的火舌高约窗高的 0.55 × 强度，舌尖左右摆、上下抽动，两色平涂，舌尖上方偶有火星。
// 噪声、三中心波场与色相环是这一节自己的小函数（fx_ 前缀），不借别的节。结构 FxParams 与 scene.rs 的 FxUniform 逐字段同布局（另起名，免与 cbindgen 的导出撞名）。

struct FxParams {
  float4 rect;           // 局部矩形 x · y · 宽 · 高（局部单位）
  float4 quad;           // 实际画的四边形 x · y · 宽 · 高（局部单位）
  float4 rotation_scale; // 行主序 m00 · m01 · m10 · m11
  float4 translation;    // 平移 x · y（设备像素）· 帧宽 · 帧高
  float4 style;          // 角半径（局部单位）· 角形 K · 透明度 · 模式
  float4 params;         // 相位 · 秒 · 种子 · 量
  float4 colors[3];      // 三种颜色（sRGB 直通）
  float4 clip_rect;      // 裁剪框 x0 · y0 · x1 · y1（设备像素）
  float4 mask_bounds;    // 圆角内容遮罩的框
  float4 mask_radii;     // 左上 · 右上 · 右下 · 左下
  float4 mask_style;     // 遮罩 K · 留空 · 留空 · 留空
};

struct FxVertexOutput {
  float4 position [[position]];
  float2 local; // 局部单位
};

vertex FxVertexOutput fx_vertex(uint vertex_id [[vertex_id]], constant FxParams *u [[buffer(0)]]) {
  // 三角带：0 (0,0) · 1 (1,0) · 2 (0,1) · 3 (1,1)
  float2 unit = float2(float(vertex_id & 1u), float((vertex_id >> 1) & 1u));
  float2 local = u->quad.xy + unit * u->quad.zw;
  float2 screen_px = float2(u->rotation_scale.x * local.x + u->rotation_scale.y * local.y,
                            u->rotation_scale.z * local.x + u->rotation_scale.w * local.y) +
                     u->translation.xy;
  FxVertexOutput out;
  out.position = float4(screen_px / u->translation.zw * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
  out.local = local;
  return out;
}

// 圆角内容遮罩，与 corner_mask_alpha 逐式相同，只是参数从 float4 读
float fx_mask_alpha(float2 p, constant FxParams *u) {
  float4 r = u->mask_radii;
  if (all(r <= float4(0.0))) {
    return 1.0;
  }
  float2 half_size = u->mask_bounds.zw * 0.5;
  float2 center_to_point = p - (u->mask_bounds.xy + half_size);
  float radius = center_to_point.x < 0.0 ? (center_to_point.y < 0.0 ? r.x : r.w)
                                          : (center_to_point.y < 0.0 ? r.y : r.z);
  float2 corner_center_to_point = fabs(center_to_point) - half_size + radius;
  return saturate(0.5 - shaped_corner_sdf(corner_center_to_point, radius, corner_exponent(u->mask_style.x)));
}

float fx_hash(float2 p) {
  p = fract(p * float2(123.34, 456.21));
  p += dot(p, p + 45.32);
  return fract(p.x * p.y);
}

// 值噪声，0..1
float fx_noise(float2 p) {
  float2 i = floor(p);
  float2 f = fract(p);
  f = f * f * (3.0 - 2.0 * f);
  float a = fx_hash(i);
  float b = fx_hash(i + float2(1.0, 0.0));
  float c = fx_hash(i + float2(0.0, 1.0));
  float d = fx_hash(i + float2(1.0, 1.0));
  return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// 四个八度的分形噪声，0..1
float fx_fbm(float2 p) {
  float sum = 0.0;
  float amp = 0.5;
  for (int i = 0; i < 4; i++) {
    sum += amp * fx_noise(p);
    p = p * 2.03 + float2(17.1, 9.7);
    amp *= 0.5;
  }
  return sum / 0.9375;
}

// 三中心波场：三个中心各按自己的周期绕圈漂，取到各中心距离的余弦相乘相加，约 0..1。很便宜的低频场
float fx_field(float2 q, float t) {
  float2 c1 = float2(0.5 + 0.4 * sin(t * 0.71), 0.4 + 0.3 * cos(t * 0.53));
  float2 c2 = float2(0.3 + 0.3 * cos(t * 0.37 + 1.3), 0.8 + 0.3 * sin(t * 0.61 + 0.4));
  float2 c3 = float2(1.0 + 0.4 * sin(t * 0.29 + 2.1), 0.2 + 0.4 * cos(t * 0.47 + 3.0));
  float v = cos(length(q - c1) * 6.0) + cos(length(q - c2) * 4.5) * sin(length(q - c3) * 5.5);
  return saturate(0.5 + 0.25 * v);
}

// 色相环：h 一圈 0..1 → 饱和的 RGB
float3 fx_hue(float h) {
  return saturate(fabs(fract(h + float3(0.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0) - 1.0);
}

// 绕灰轴转色相（Rodrigues 旋转），turns 是圈数
float3 fx_rotate_hue(float3 c, float turns) {
  float a = turns * 6.2831853;
  float3 k = float3(0.57735027);
  float ca = cos(a);
  float sa = sin(a);
  return c * ca + cross(k, c) * sa + k * dot(k, c) * (1.0 - ca);
}

// 两层预乘叠：先罩（色 tint，浓度 ta），再线（色 line，浓度 la，rgb 乘 gain 作微弱的加光）
float4 fx_layers(float3 tint, float ta, float3 line, float la, float gain) {
  float a = ta + la - ta * la;
  return float4(tint * ta * (1.0 - la) + line * la * gain, a);
}

float4 fx_foil(float2 uv, float aspect, float phase, float seed, float amount, float4 c0, float4 c1) {
  float2 q = float2((uv.x - 0.4) * aspect, uv.y - 0.5);
  float r = length(q);
  // 十四圈细环：环随相位向外流，亮度随圈呈一道慢波
  float ring = smoothstep(0.8, 0.97, sin(r * 135.0 - 3.0 * phase));
  float wave = 0.5 + 0.5 * sin(r * 9.0 - 2.0 * phase + seed * 6.2831853);
  float sweep = smoothstep(0.6, 1.0, sin(4.0 * phase + 5.0 * uv.x - 3.0 * uv.y));
  float line = ring * (0.3 + 0.7 * wave) + sweep * 0.25;
  return fx_layers(c1.rgb, 0.3 * amount, c0.rgb, saturate(line * 0.6 * amount), 1.25);
}

float4 fx_holo(float2 uv, float aspect, float phase, float seed, float amount, float4 c0) {
  // 三角晶格：三组平行线（0°、60°、120°），各自随相位慢慢平移
  float2 g = float2(uv.x * aspect, uv.y) * 26.0;
  float3 rows = float3(g.y, dot(g, float2(0.866, 0.5)), dot(g, float2(0.866, -0.5)));
  float3 dist = fabs(fract(rows + phase * float3(0.11, 0.07, -0.09)) - 0.5);
  float3 lines = smoothstep(float3(0.41), float3(0.5), dist);
  float lattice = max(lines.x, max(lines.y, lines.z));
  float f = fx_field(float2(uv.x * aspect, uv.y) * 2.2 + seed * 2.0, phase + seed * 10.0);
  float3 rainbow = mix(fx_hue(fract(f * 1.2 + uv.x * 0.6 + uv.y * 0.4 + phase * 0.35)), float3(1.0), 0.25);
  return fx_layers(c0.rgb, 0.24 * amount, rainbow, saturate(lattice * (0.45 + 0.35 * f) * amount), 1.1);
}

float4 fx_poly(float2 uv, float aspect, float phase, float seed, float amount, float4 below) {
  float3 c = below.a > 0.0 ? below.rgb / below.a : float3(0.0);
  float f = fx_field(float2(uv.x * aspect, uv.y) * 1.6 + seed * 2.0, phase + seed * 10.0);
  float turns = 0.22 + 0.35 * f + 0.25 * uv.x - 0.15 * uv.y + phase * 0.15;
  float3 r = fx_rotate_hue(c, turns);
  float gray = dot(r, float3(0.299, 0.587, 0.114));
  r = saturate(gray + (r - gray) * 1.8);
  // 白底带一点彩晕
  float white = smoothstep(0.75, 1.0, min(c.r, min(c.g, c.b)));
  r = mix(r, r * mix(float3(1.0), fx_hue(fract(turns + 0.5 * f)), 0.3), white);
  float3 out_c = mix(c, r, saturate(amount));
  return float4(out_c * below.a, below.a);
}

float4 fx_negative(float2 uv, float aspect, float phase, float amount, float4 below, float4 c0, float4 c1) {
  float3 c = below.a > 0.0 ? below.rgb / below.a : float3(0.0);
  // 取反：白边变深、深字变浅；再压向偏色的深灰蓝
  float3 inv = (1.0 - c) * mix(float3(1.0), c0.rgb, 0.45) * 0.85 + c0.rgb * 0.12;
  // 斜向流动的彩虹丝光
  float d = (uv.x * aspect + uv.y) * 2.2 - phase * 0.8;
  float band = pow(0.5 + 0.5 * sin(d * 6.2831853), 3.0);
  float3 shine = fx_hue(fract(d * 0.5 + 0.15)) * mix(float3(1.0), c1.rgb, 0.4);
  inv = saturate(inv + shine * band * 0.28);
  float3 out_c = mix(c, inv, saturate(amount));
  return float4(out_c * below.a, below.a);
}

float4 fx_dissolve(float2 local, float4 rect, float2 uv, float seed, float amount, float4 snapshot, float4 c0, float4 c1) {
  float d = saturate(amount);
  float threshold = d * 1.2 - 0.1;
  // [bees] 连续的噪声（不再 floor 成 48 格的像素块）：牌面已去掉像素化，烧线也是一条顺滑的纸边。四边先烂、中心后烂
  float2 p = (local - rect.xy) / max(rect.w / 48.0, 1e-3);
  float n = fx_fbm(p * 0.11 + seed * 37.0);
  float2 e2 = fabs(uv - 0.5) * 2.0;
  float res = n * 0.8 + (1.0 - max(e2.x, e2.y)) * 0.35 - 0.1;
  // [bees] 燃烧边在进度过半时最宽、两端收窄；进度 0 时没有边（整张牌原样，不在开烧前冒出零星的火点）
  float band = (0.05 + 0.15 * (0.5 - fabs(threshold - 0.5))) * saturate(d * 12.0);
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
    hot = mix(float3(1.0, 1.0, 1.0), c0.rgb, k / 0.2);
  } else if (k < 0.55) {
    hot = mix(c0.rgb, c1.rgb, (k - 0.2) / 0.35);
  } else {
    hot = mix(c1.rgb, ember, (k - 0.55) / 0.45);
  }
  float a = (1.0 - smoothstep(0.7, 1.0, k)) * saturate(d * 12.0);
  return snapshot * burnt + float4(hot * a, a) * (1.0 - burnt);
}

float4 fx_flame(float2 local, float4 rect, float sdf, float t, float seed, float amount, float4 c0, float4 c1, float4 c2) {
  float h_unit = max(rect.w, 1e-3);
  float h = sdf / h_unit;
  float intensity = max(amount, 0.0);
  // 只在窗的上半截烧：窗心以下的两侧不烧
  float up = smoothstep(0.15, 0.45, (rect.y + rect.w * 0.5 - local.y) / h_unit);
  // [bees] 火只从上沿往上窜：窗的左右两侧之外很快收住，不向旁边横烧（原作的火舌只长在读窗顶上）
  float side = max(max(rect.x - local.x, local.x - (rect.x + rect.z)), 0.0) / h_unit;
  up *= 1.0 - smoothstep(0.02, 0.1, side);
  float reach = 0.55 * saturate(intensity) + 0.12 * saturate(intensity - 1.0);
  float s = local.x / h_unit;
  // 舌尖左右摆：越高摆得越大
  s += 0.12 * h * sin(t * 3.1 + s * 2.3 + seed * 6.2831853);
  float density = 3.2 + 1.6 * saturate(intensity);
  float n1 = fx_noise(float2(s * density, h * 1.5 - t * 2.6) + seed * 19.0);
  float n2 = fx_noise(float2(s * density * 2.1 + 7.3, h * 3.0 - t * 4.1));
  float tongue = pow(0.5 + 0.5 * sin(s * density * 6.2831853 + n1 * 3.0 + t * 1.3), 1.5);
  // 上下抽动
  float height = reach * (0.35 + 0.65 * tongue) * (0.75 + 0.5 * n2) * (0.9 + 0.1 * sin(t * 7.3 + s * 11.0));
  float body = h / max(height, 1e-3);
  float flame = (1.0 - smoothstep(0.88, 1.0, body)) * smoothstep(0.0, 0.015, h) * up;
  // 火星：舌尖上方一格格的随机亮点，随时间上升
  float2 grid = float2(s * density * 2.0, h * 7.0 - t * 3.4);
  float2 cell = floor(grid);
  float2 offset = float2(fx_hash(cell + 3.1), fx_hash(cell + 5.7)) - 0.5;
  float dot_ = 1.0 - smoothstep(0.12, 0.2, length(fract(grid) - 0.5 - offset * 0.5));
  float spark = step(0.9, fx_hash(cell + seed * 13.0)) * dot_ * up * saturate(intensity) *
                smoothstep(reach * 0.4, reach * 0.8, h) * (1.0 - smoothstep(reach * 1.1, reach * 1.6, h));
  // 两色平涂：根部到半高是更亮的内焰，其上是读窗色；火星另一色
  float3 rgb = flame >= spark ? mix(c0.rgb, c1.rgb, 1.0 - smoothstep(0.38, 0.48, body)) : c2.rgb;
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
    return float4(0.0);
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
  float entry_fade = mix(0.2, 1.0, 4.0 * progress * (1.0 - progress));
  float body_a = intensity * vfade * alpha * entry_fade;
  float3 body_pm = col * body_a;
  float high_mask = band * vfade * alpha * entry_fade;
  float3 high_emit = (col * fresnel * 0.55 + float3(spec) * 1.1) * high_mask;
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
    float3(0.0)
  );
  m = m * m;
  m = m * m;

  float3 x = 2.0 * fract(p * C.www) - 1.0;
  float3 h = fabs(x) - 0.5;
  float3 ox = floor(x + 0.5);
  float3 a0 = x - ox;
  m *= 1.79284291400159 - 0.85373472095314 * (a0 * a0 + h * h);

  float3 g;
  g.x = a0.x * x0.x + h.x * x0.y;
  g.yz = a0.yz * x12.xz + h.yz * x12.yw;
  return 130.0 * dot(m, g);
}

// 26 枚 5×7 等宽 ASCII 点阵（lo 存第 0..4 行 25bit，hi 存第 5..6 行 10bit；按视觉墨密度从 ' ' 到 '@' 严格单调递增，仅 208 字节常驻寄存器）
constant uint2 kFxGlyphs[26] = {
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
  uint shift = (y < 5) ? (uint(y) * 5u + uint(x)) : (uint(y - 5) * 5u + uint(x));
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
  float2 hw = clamp(texel_fw * 0.55, float2(0.08, 0.08), float2(0.50, 0.50));
  float2 w = smoothstep(0.5 - hw, 0.5 + hw, f);
  int x0 = int(i0.x);
  int y0 = int(i0.y);
  float s00 = fx_glyph_bit(idx, x0, y0);
  float s10 = fx_glyph_bit(idx, x0 + 1, y0);
  float s01 = fx_glyph_bit(idx, x0, y0 + 1);
  float s11 = fx_glyph_bit(idx, x0 + 1, y0 + 1);
  float cov = mix(mix(s00, s10, w.x), mix(s01, s11, w.x), w.y);
  float shaped = smoothstep(0.14, 0.84, cov);
  return is_dark ? shaped : pow(max(shaped, 0.0), 0.85);
}

// 子模式 0（phase >= 0）：底部左对齐半峰乱码字符山丘（贴左起峰、向右渐落的阶梯波浪，纵向阻尼滑移流体形变 + 半衰本体明度与下半部渐隐 + 向上热对流 + 压缩态内聚蓝波）
float4 fx_glyph_mound(float2 uv, float2 rect_size, float time, float fade, float tool_p, float crest_u, float4 c0, float4 c1, float4 c2, float2 pt_step) {
  float f = saturate(fade);
  if (f <= 0.001) {
    return float4(0.0);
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
  if (fabs(flow) > 0.002) {
    float nx_approx = max(px_x / cell_w, 0.0) / max(mix(20.0, 34.0, energy), 12.0);
    float h_ratio = smoothstep(0.0, 2.2, px_y_up / cell_h);
    float wave_lag = flow * h_ratio * (0.42 + 0.58 * smoothstep(0.0, 1.0, nx_approx)) * (1.0 + 0.45 * sin(nx_approx * 5.4 - time * 3.8));
    px_y_up += wave_lag * 14.0;
    px_x += flow * h_ratio * sin(px_y_up * 0.075 - time * 4.2) * (1.6 + 2.8 * nx_approx);
  }
  float2 grid = float2(px_x / cell_w, px_y_up / cell_h);
  float2 cell = floor(grid);
  float2 c_uv = fract(grid);
  float2 glyph_uv = float2(c_uv.x, 1.0 - c_uv.y);
  float col = cell.x + 0.5;
  float row = cell.y + 0.5;

  float max_cols = max(rect_size.x * 0.72 / cell_w, 12.0);
  float base_cols = min(mix(20.0, 34.0, energy) * mix(1.0, 0.74, compact), max_cols);
  float nx = max(col, 0.0) / base_cols;

  // 两段式有机退场：先主峰塌回低平呼吸丝带（spire_collapse），再由右尾向左柔和收拢消隐（base_dissolve）
  float spire_collapse = smoothstep(0.18, 1.0, f);
  float base_dissolve = smoothstep(0.0, 0.52, f);
  float calm_breath = 0.16 * sin(time * 1.85);
  float horizon_base = mix(1.45 + calm_breath, 2.10, energy) * (0.20 + 0.80 * base_dissolve);
  float spire_base = (mix(0.65, 5.20, pow(max(energy, 0.0), 0.85)) + tool_pulse * 0.65) * spire_collapse;
  // 左对齐半峰阶梯轮廓：贴左起高、向右柔和低落，稳立左缘不左右摇摆
  float horizon_h = horizon_base * exp(-nx * nx * 1.15);
  float spire_h = spire_base * exp(-nx * nx * 3.60);
  float peak_rows = horizon_base + spire_base;
  float wing_outer = mix(0.85, 1.55, base_dissolve);
  float wing_inner = mix(0.32, 0.72, base_dissolve);
  float wing_fade = smoothstep(wing_outer, wing_inner, nx);
  float peak_stretch = 1.0 + 0.12 * fabs(flow) * exp(-nx * nx * 2.2);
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
    float rate = mix(1.6, 5.2, energy) * mix(0.50, 1.28, density) + tool_pulse * 1.8 + compact * 1.4;
    float tick_f = time * rate + h0 * 23.1;
    float tick_i = floor(tick_f);
    float tick_ph = fract(tick_f);
    float jitter = (fx_hash(cell + float2(tick_i * 1.37, tick_i * 0.71)) - 0.5) * 6.0;
    int g_idx = clamp(int(floor(density * 22.5 + 1.8 + jitter)), 1, 25);
    float2 tfw = float2(pt_step.x / (cell_w * 0.80) * 5.0, pt_step.y / (cell_h * 0.76) * 7.0);
    float cov = fx_sample_glyph(g_idx, glyph_uv, tfw, is_dark);
    // 山顶表层（depth < 1.15）字符间歇裂解为淡雅方像素块，无缝衔接上方淡色粒子流
    float crest_zone = (1.0 - smoothstep(0.15, 1.25, depth)) * smoothstep(1.2, 2.4, row);
    float pixel_roll = fx_hash(cell + float2(tick_i * 2.13, 37.9));
    bool crest_pixel = (crest_zone > 0.25) && (pixel_roll > mix(0.84, 0.52, crest_zone * (0.45 + 0.55 * energy)));
    if (crest_pixel) {
      float2 pd = fabs((c_uv - 0.5) * float2(cell_w, cell_h));
      float half_sq = mix(1.35, 1.85, fx_hash(cell + float2(5.1, tick_i * 0.91)));
      cov = 1.0 - smoothstep(half_sq - 0.42, half_sq + 0.42, max(pd.x, pd.y));
    }
    // 字符翻新瞬间指数闪耀：跳变刻轻盈提亮后沉稳落定
    float born = exp(-tick_ph * 4.2);
    float base_a = is_dark ? mix(0.24, 0.90, pow(max(density, 0.0), 0.78))
                           : mix(0.32, 0.88, pow(max(density, 0.0), 0.72));
    // 山丘下半部分渐隐消融 + 本体明度减半，避免平底生硬堆叠（顶沿剥离星屑与飞翔粒子保留原明度）
    float row_y = max(px_y_up / cell_h, 0.0);
    float bottom_fade = smoothstep(0.0, max(hill_h * 0.52, 1.35), row_y);
    float cell_a = cov * in_mound * bottom_fade * 0.50 * saturate(base_a + (crest_pixel ? 0.10 : 0.0) + born * 0.14 * (0.45 + 0.55 * density));
    float ink_t = is_dark ? smoothstep(0.16, 0.74, density) : smoothstep(0.12, 0.60, density);
    float3 ink = mix(c1.rgb, c0.rgb, crest_pixel ? 0.55 : ink_t);
    float comp_ring = compact * (0.50 + 0.50 * (0.5 + 0.5 * sin(nx * 10.0 + time * 5.5)));
    float warm_kiss = smoothstep(0.58, 1.0, density) * (0.10 + 0.10 * energy + 0.18 * tool_pulse) + born * 0.11 * density;
    float accent_w = saturate(mix(warm_kiss, 0.68 * (0.65 + 0.35 * comp_ring), compact));
    out_rgb = mix(ink, c2.rgb, accent_w * (is_dark ? 0.92 : 0.78));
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
    float2 s_uv = fract(s_grid);
    float sh = fx_hash(s_cell + float2(71.3, 19.1));
    float prob = smoothstep(-0.55, 0.25, above) * (1.0 - smoothstep(0.45, spark_cap, above)) * exp(-nx * nx * 3.8);
    if (sh > 1.0 - prob * (0.40 + 0.28 * energy)) {
      float kind_h = fx_hash(s_cell + float2(53.1, 17.7));
      float sa = 0.0;
      if (kind_h < 0.28) {
        int micro_idx = clamp(1 + int(floor(fx_hash(s_cell + float2(9.7, 37.3)) * 5.0)), 1, 5);
        float2 m_tfw = float2(pt_step.x / (sc_w * 0.80) * 5.0, pt_step.y / (sc_h * 0.76) * 7.0);
        float m_cov = fx_sample_glyph(micro_idx, float2(s_uv.x, 1.0 - s_uv.y), m_tfw, is_dark);
        sa = m_cov * prob * (is_dark ? 0.42 : 0.36);
      } else {
        float half_sq = mix(1.25, 1.85, fx_hash(s_cell + float2(23.0, 41.0)));
        float max_jx = max(0.0, 0.5 - (half_sq + 0.55) / sc_w);
        float max_jy = max(0.0, 0.5 - (half_sq + 0.55) / sc_h);
        float2 off = (float2(fx_hash(s_cell + float2(3.1, 7.7)), fx_hash(s_cell + float2(11.3, 5.9))) - 0.5) * 2.0 * float2(max_jx, max_jy);
        float2 d_xy = fabs((s_uv - 0.5 - off) * float2(sc_w, sc_h));
        float sq_v = 1.0 - smoothstep(half_sq - 0.40, half_sq + 0.42, max(d_xy.x, d_xy.y));
        float life_tw = 0.72 + 0.28 * sin(time * 5.5 + sh * 40.0);
        sa = sq_v * prob * life_tw * (is_dark ? 0.48 : 0.40);
      }
      float3 s_col = mix(c1.rgb, c2.rgb, mix(0.14, 0.55, compact));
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
  float3 glow_col = mix(c0.rgb, c2.rgb, mix(0.20, 0.68, compact));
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
    return float4(0.0);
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
  float2 c_uv = fract(grid);
  float col_u = (cell.x + 0.5) * cell_w / max(rect_size.x, 1.0);
  float row_f = cell.y + 0.5;
  float max_rows = max(rect_size.y / cell_h, 1.0);
  float2 tfw = float2(pt_step.x / (cell_w * 0.80) * 5.0, pt_step.y / (cell_h * 0.76) * 7.0);
  float t_eff = reduced ? 0.0 : time;

  float active_zone = 1.0 - smoothstep(fill - 0.015, fill + 0.025, col_u);
  float along = saturate(col_u / max(fill, 0.05));
  float wave = 0.5 + 0.5 * fx_snoise(float2(cell.x * 0.16 - t_eff * (0.9 + intensity * 1.4) + seed_off, 1.7));
  float target_h = max_rows * mix(0.44, 0.96, intensity) * mix(0.55, 1.05, along) * (0.76 + 0.34 * wave);
  float depth = target_h - row_f;
  float in_active = smoothstep(-0.35, 0.45, depth) * active_zone;

  float out_a = 0.0;
  float3 out_rgb = c1.rgb;
  if (in_active > 0.01) {
    float density = saturate(mix(0.22, 0.98, along * 0.55 + intensity * 0.45) * saturate(depth / max(target_h * 0.55, 0.5)));
    float h0 = fx_hash(cell + float2(seed_off + 7.3, 19.1));
    float rate = mix(1.4, 6.2, intensity) * mix(0.55, 1.30, along);
    float tick_f = t_eff * rate + h0 * 17.0;
    float tick_i = floor(tick_f);
    float tick_ph = fract(tick_f);
    float jitter = (fx_hash(cell + float2(tick_i * 1.31, tick_i * 0.83)) - 0.5) * 5.0;
    int g_idx = clamp(int(floor(density * 22.0 + 2.0 + jitter)), 1, 25);
    float cov = fx_sample_glyph(g_idx, float2(c_uv.x, 1.0 - c_uv.y), tfw, is_dark);
    float born = reduced ? 0.0 : exp(-tick_ph * 4.2);
    float crest_d = (col_u - fill) * 12.0;
    float crest_boost = exp(-(crest_d * crest_d));
    float base_a = is_dark ? mix(0.30, 0.92, density) : mix(0.40, 0.94, density);
    out_a = cov * in_active * saturate(base_a + crest_boost * 0.16 + born * 0.12);
    float ink_t = is_dark ? smoothstep(0.15, 0.70, density) : smoothstep(0.10, 0.56, density);
    float3 ink = mix(c1.rgb, c0.rgb, ink_t);
    float accent_mix = saturate(0.22 + 0.36 * intensity * along + crest_boost * 0.42 + born * 0.10);
    out_rgb = mix(ink, c2.rgb, accent_mix * (is_dark ? 0.90 : 0.78));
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
  return float4(0.0);
}

// ─── 梦幻泡影（mode = 9，1:1 复刻 Laper StudioPipBubbleShader + CellCode 语义色盘）────

static inline float fx_dream_soft(float x) {
  float s = saturate(x);
  return s * s * (3.0 - 2.0 * s);
}

static inline float fx_dream_bell(float x) {
  return exp(-x * x);
}

static inline float3 fx_dream_vivid(float3 col, float amt) {
  float luma = dot(col, float3(0.2126, 0.7152, 0.0722));
  return saturate(mix(float3(luma), col, amt));
}

static inline float3 fx_dream_palette(float k, float3 c_surface, float3 c_honey, float3 c_sky, bool is_dark) {
  float3 mist = mix(c_surface, c_sky, is_dark ? 0.34 : 0.28);
  float3 honey = c_honey;
  float3 rose = mix(is_dark ? float3(0.88, 0.56, 0.74) : float3(0.90, 0.58, 0.72), c_honey, 0.28);
  float3 mint = mix(is_dark ? float3(0.30, 0.90, 0.74) : float3(0.28, 0.80, 0.68), c_sky, 0.28);
  float3 sky = c_sky;
  float3 base = mix(mist, honey, 0.5 + 0.5 * sin(k * 6.2831853));
  float f = fract(k) * 3.0;
  float3 acc = (f < 1.0)
      ? mix(rose, mint, fx_dream_soft(f))
      : ((f < 2.0) ? mix(mint, sky, fx_dream_soft(f - 1.0)) : mix(sky, rose, fx_dream_soft(f - 2.0)));
  float w = pow(max(0.5 + 0.5 * sin(k * 6.2831853 + 1.05), 1e-5), 1.9);
  return mix(base, acc, w * 0.88);
}

float4 fx_dream_bubble(float2 uv, float2 rect_size, float time, float hover, float crt_amt, float amount, float4 c0, float4 c1, float4 c2) {
  if (amount <= 0.001) {
    return float4(0.0);
  }
  const float PI = 3.14159265359;
  // c0.a 符号编码明暗，(|c0.a| - 1.0) 编码文字撑开裂隙的瞬时张力 strain (0..1)
  bool is_dark = c0.a > 0.0;
  // crt_amt < -0.5 走幽灵牌灰色梦幻气泡分支（意见 #430），不影响所有 crt_amt >= 0 的彩色思考气泡
  bool is_ghost = crt_amt < -0.5;
  float strain = saturate(fabs(c0.a) - 1.0);
  float2 sz = max(rect_size, float2(1.0));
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
  float2 q = fabs(center) - (half_box - float2(corner_r));
  float rrect_sdf = length(max(q, float2(0.0))) + min(max(q.x, q.y), 0.0) - corner_r;
  float2 ep = center / max(half_box, float2(1.0));
  float raw_len = length(ep);
  float norm_scale = max(max_r, 6.0);
  float ellipse_sdf = (raw_len - 1.0) * norm_scale;
  float raw_sdf = mix(rrect_sdf, ellipse_sdf, is_ghost ? 0.05 : 0.36);
  float bleed_min = max(min(bleed.x, bleed.y), 2.0);

  // 严格外圈消光闸：在距画布边 1.2pt 前 100% 归零透明
  float outer_extinct = 1.0 - smoothstep(bleed_min * (is_ghost ? 0.12 : 0.15), bleed_min - 1.2, raw_sdf);
  if (outer_extinct <= 0.001) {
    return float4(0.0);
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

    float3 out_rgb = float3(0.0);
    float out_a = 0.0;

    if (!is_front) {
      if (body_mask > 0.001) {
        float vapor = 0.5 + 0.5 * sin(local.y * 4.2 - time * 0.85 + sin(local.x * 3.6 + time * 0.55) * 1.1);
        float3 media_col = mix(grey_base, grey_mist, 0.30 + 0.35 * vapor + 0.25 * edge_zone);
        float body_a = body_mask * (is_dark ? 0.34 : 0.38) * (0.72 + 0.28 * edge_zone);
        out_rgb = media_col * body_a;
        out_a = body_a;
      }
      float outer_wisp = exp(-max(radial - 0.94, 0.0) / (0.16 + 0.06 * comet))
          * smoothstep(0.70, 1.02, radial)
          * (0.26 + 0.20 * comet)
          * breath_amp;
      float back_rim = fx_dream_bell((radial - 0.99) / 0.14) * (0.18 + 0.16 * comet) * breath_amp;
      float3 halo_tint = mix(grey_mist, grey_rim, is_dark ? (0.45 + 0.35 * comet) : (0.25 + 0.30 * comet));
      float glow_a = clamp(outer_wisp + back_rim, 0.0, 0.62) * (is_dark ? 0.85 : 0.72);
      out_rgb += halo_tint * glow_a * (1.0 - out_a * 0.45);
      out_a = saturate(out_a + glow_a * (1.0 - out_a));
    } else {
      if (body_mask > 0.001) {
        float sweep_p = fract(time / 4.0);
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
        float3 veil_col = mix(grey_mist, grey_rim, clamp(fresnel * 0.55 + sweep_band * 0.65, 0.0, 1.0));
        veil_col = mix(veil_col, grey_spec, saturate(spec * 2.2));
        out_rgb = veil_col * veil_a;
        out_a = veil_a;
      }
      float rim_mist = fx_dream_bell((radial - 0.99) / (0.095 + 0.035 * comet)) * (0.28 + 0.34 * comet) * breath_amp;
      float3 rim_tint = mix(grey_rim, grey_spec, clamp(comet * 0.50, 0.0, 0.72));
      float rim_a = clamp(rim_mist, 0.0, 0.64) * (is_dark ? 0.86 : 0.70);
      out_rgb += rim_tint * rim_a * (1.0 - out_a * 0.35);
      out_a = saturate(out_a + rim_a * (1.0 - out_a));
    }

    float scale_a = outer_extinct * saturate(amount);
    out_rgb *= scale_a;
    out_a *= scale_a;
    return float4(min(out_rgb, float3(out_a)), out_a);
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
  float local_focus = exp(-pow(ep.x - kick_x, 2.0) * 2.2) * (0.45 + 0.55 * saturate(ep.y * 0.5 + 0.5));
  float kick_ripple = kick * (0.011 + 0.014 * local_focus) * (
      0.55 * sin(ang * 3.0 + time * 6.2 - kick_x * 2.0)
      + 0.30 * sin(ang * 5.0 - time * 8.5 + 1.1)
      + 0.15 * sin(ang * 7.0 + time * 11.0));
  float dissolve_wave = 0.011 * (
      0.60 * sin(ang * 4.0 + time * 1.15)
      + 0.40 * cos(ang * 6.0 - time * 0.90 + 0.7));

  float radial = 1.0 + (raw_sdf / norm_scale) - breath_wave + strain_wave + kick_ripple + dissolve_wave;
  float r2 = clamp(dot(ep, ep), 0.0, 1.5);

  // 向文字方向柔和溶解的内缘雾区
  float edge_zone = smoothstep(0.54, 1.02, radial);
  float body_mask = 1.0 - smoothstep(0.86, 1.06, radial);

  float3 out_rgb = float3(0.0);
  float out_a = 0.0;

  if (body_mask > 0.001) {
    float2 local = ep * 0.5 + 0.5;
    float3 dream_bg = fx_dream_palette(arc * 0.5 + time * 0.10 + kick * 0.06, c0.rgb, c1.rgb, c2.rgb, is_dark);
    float3 media_col = mix(c0.rgb, dream_bg, (is_dark ? 0.12 : 0.095) + 0.21 * edge_zone);

    // 老式 CRT 荧光玻璃扫描线与中心凸面穹顶亮斑（145% 强度 + 随呼吸轻缓起伏）
    float crt_k = saturate(crt_amt);
    if (crt_k > 0.01) {
      float scan = 0.5 + 0.5 * sin(pos.y * 2.25 + time * 4.2);
      float fine_scan = 0.5 + 0.5 * sin(pos.y * 4.5);
      float dome_glow = (1.0 - clamp(r2 * 0.75, 0.0, 1.0)) * (0.058 + 0.016 * breath_glow) * crt_k;
      float scan_mod = ((scan - 0.5) * 0.82 + (fine_scan - 0.5) * 0.18) * (is_dark ? 0.080 : 0.044) * crt_k * (1.0 - edge_zone * 0.48);
      media_col = saturate(media_col + float3(dome_glow) + c1.rgb * scan_mod);
    }

    // 斜向液态丝绸扫光 + 肥皂泡薄膜菲涅尔 + 双镜面高光
    float sweep_p = fract(time / 3.4);
    float sweep_pos = -0.24 + sweep_p * 1.48;
    float axis = local.y * 0.86 + local.x * 0.18;
    float wave_x = sin(local.x * 5.0 + time * 1.4) * (0.026 + 0.010 * kick);
    float sd = (axis - sweep_pos) - wave_x;
    float sweep_band = exp(-sd * sd * 28.0) * sin(sweep_p * PI);
    float3 irid = fx_dream_vivid(fx_dream_palette(arc - time * 0.20, c0.rgb, c1.rgb, c2.rgb, is_dark), is_dark ? 1.48 : 1.30);

    float fresnel = pow(max(saturate(radial), 1e-5), 2.5);
    float irid_mix = clamp(fresnel * (is_dark ? 0.31 : 0.24) + sweep_band * (is_dark ? 0.15 : 0.11) + (kick * 0.08 * local_focus) + strain * 0.10, 0.0, 0.50);
    media_col = mix(media_col, irid, irid_mix);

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

  // 时空裂隙外缘飘渺虹彩柔雾光环：随呼吸起伏，挣扎撑开时裂隙缝微亮
  float3 raw_halo = fx_dream_vivid(fx_dream_palette(arc - time * 0.24, c0.rgb, c1.rgb, c2.rgb, is_dark), is_dark ? 1.55 : 1.34);
  float3 neutral_mist = is_dark ? float3(0.86, 0.87, 0.90) : float3(0.95, 0.95, 0.97);
  float3 halo_col = mix(neutral_mist, raw_halo, 0.72);
  float comet1 = pow(max(0.5 + 0.5 * sin(ang - time * 1.8), 1e-5), 4.2);
  float comet2 = pow(max(0.5 + 0.5 * sin(ang - time * 1.8 + PI * 0.94), 1e-5), 3.8);
  float comet = clamp(comet1 * 0.9 + comet2 * 0.7 + hover * 0.30 + kick * 0.32 * local_focus + strain * 0.48, 0.0, 1.5);
  float3 rim_tint = mix(halo_col, float3(1.0, 0.99, 0.96), clamp(comet * 0.42, 0.0, 0.72));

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
  return float4(min(out_rgb, float3(out_a)), out_a);
}

fragment float4 fx_fragment(FxVertexOutput in [[stage_in]],
                            constant FxParams *u [[buffer(0)]],
                            texture2d<float> below [[texture(0)]]) {
  // 局部圆角的 SDF 与它在屏幕上的梯度：导数先于任何丢弃求
  float2 half_size = u->rect.zw * 0.5;
  float2 center_to_point = in.local - (u->rect.xy + half_size);
  float radius = u->style.x;
  float sdf = shaped_corner_sdf(fabs(center_to_point) - half_size + radius, radius, corner_exponent(u->style.y));
  float gradient = max(length(float2(dfdx(sdf), dfdy(sdf))), 1e-4);
  float2 pt_step = max(fwidth(in.local), float2(0.05));
  int mode = int(u->style.w + 0.5);
  // 火焰、全窗棱镜扫光、字符场与梦幻泡影不做圆角羽化；其余裁进牌的圆角
  float coverage = (mode == 5 || mode == 7 || mode == 8 || mode == 9) ? 1.0 : saturate(0.5 - sdf / gradient);

  float2 p = in.position.xy;
  if (p.x < u->clip_rect.x || p.y < u->clip_rect.y || p.x >= u->clip_rect.z || p.y >= u->clip_rect.w ||
      coverage <= 0.0) {
    discard_fragment();
  }

  float2 uv = (in.local - u->rect.xy) / max(u->rect.zw, float2(1e-3));
  float aspect = u->rect.z / max(u->rect.w, 1e-3);
  float phase = u->params.x;
  float time = u->params.y;
  float seed = fract(u->params.z);
  float amount = u->params.w;
  // 仅多彩/负片/溶解读取帧拷贝，棱镜扫光、字符场与梦幻泡影零纹理读带宽
  float4 under = (mode == 2 || mode == 3 || mode == 4) ? below.read(uint2(p)) : float4(0.0);
  float4 color = float4(0.0);
  if (mode == 0) {
    color = fx_foil(uv, aspect, phase, seed, amount, u->colors[0], u->colors[1]);
  } else if (mode == 1) {
    color = fx_holo(uv, aspect, phase, seed, amount, u->colors[0]);
  } else if (mode == 2) {
    color = fx_poly(uv, aspect, phase, seed, amount, under);
  } else if (mode == 3) {
    color = fx_negative(uv, aspect, phase, amount, under, u->colors[0], u->colors[1]);
  } else if (mode == 4) {
    color = fx_dissolve(in.local, u->rect, uv, seed, amount, under, u->colors[0], u->colors[1]);
  } else if (mode == 5) {
    color = fx_flame(in.local, u->rect, sdf, time, seed, amount, u->colors[0], u->colors[1], u->colors[2]);
  } else if (mode == 7) {
    color = fx_prism_sweep(uv, phase, time, amount);
  } else if (mode == 8) {
    color = fx_glyph_field(uv, u->rect.zw, time, amount, phase, u->params.z, u->colors[0], u->colors[1], u->colors[2], pt_step);
  } else if (mode == 9) {
    color = fx_dream_bubble(uv, u->rect.zw, time, phase, u->params.z, amount, u->colors[0], u->colors[1], u->colors[2]);
  }
  return color * (coverage * u->style.z * fx_mask_alpha(p, u));
}

// ---- [cell] 浮卡的贴边流光（PaintEdgeAura）-----------------------------------
// iOS CCAura.metal 的波前与贴边光的桌面移植：tone、accent、vivid 三个色核逐式照搬，卡的距离场换成圆角矩形。
// 一枚一个四顶点的三角带，盖住卡框外扩 outset 的一圈。片元在卡的点坐标里现算两层，预乘 over 落帧：
//   贴边光：圆角距离场两侧一道光带，里侧按 band 化开，外侧化得更快；色沿周长按 tone 轮转，相位随时间走（跑马灯）。
//           有波前时只在波前扫过之后亮（swept），圈数为 0 即整圈同时亮（减弱动效）。
//   波前：一到两圈从 origin 扩出，前沿一线淡白，身后拖一段提了饱和的色。
// 光在外扩带的外沿前淡尽，不硬切。坐标：卡的点，卡框左上原点，y 朝下。
// 结构与 metal_renderer/edge_aura.rs 的 EdgeAuraFrame、gpui scene.rs 的 EdgeAura 逐字段同布局。

struct EdgeAuraUniform {
  float4 card;      // 卡宽 · 高（点）· 卡角半径（点）· 每点的设备像素
  float4 rim;       // 外扩 · 光带宽（点）· 贴边光强度 · 提饱和倍数
  float4 wave;      // 波前圆心 xy（卡的点）· 首圈半径 · 波前带宽（点）
  float4 beat;      // 圈数 · 两圈半径之差（点）· 波前强度 · 流光相位（弧度）
  float4 tones[5];  // mist · sky · pink · mint · gold
  float4 view;      // 图元视口（设备像素）x · y · 宽 · 高
  float4 clip;      // 裁剪框 x0 · y0 · x1 · y1
  float4 frame;     // 帧宽 · 帧高 · 透明度 · 留空
};

struct EdgeAuraVertexOutput {
  float4 position [[position]];
};

constant float EDGE_AURA_PI = 3.14159265;
constant float3 EDGE_AURA_LUMA = float3(0.2126, 0.7152, 0.0722);

float edge_aura_soft(float x) {
  float s = clamp(x, 0.0, 1.0);
  return s * s * (3.0 - 2.0 * s);
}

/// 三色点缀轮转：粉 → 绿 → 黄（CCAura accent）
float3 edge_aura_accent(float k, float3 pink, float3 mint, float3 gold) {
  k = fract(k) * 3.0;
  return k < 1.0 ? mix(pink, mint, edge_aura_soft(k))
                 : (k < 2.0 ? mix(mint, gold, edge_aura_soft(k - 1.0)) : mix(gold, pink, edge_aura_soft(k - 2.0)));
}

/// 提饱和（CCAura vivid）
float3 edge_aura_vivid(float3 c, float amount) {
  return clamp(mix(float3(dot(c, EDGE_AURA_LUMA)), c, amount), 0.0, 1.0);
}

/// 一圈色：灰与天青来回过渡，一小段弧掠过粉、绿、黄（CCAura tone）
float3 edge_aura_tone(float angle, float time, constant EdgeAuraUniform *u) {
  float3 mist = u->tones[0].rgb, sky = u->tones[1].rgb;
  float3 base = mix(mist, sky, 0.5 + 0.5 * sin(angle));
  float w = pow(max(sin(angle * 0.5 + time * 0.37), 0.0), 18.0);
  return mix(base, edge_aura_accent(time * 0.05 + angle / (2.0 * EDGE_AURA_PI), u->tones[2].rgb, u->tones[3].rgb, u->tones[4].rgb), w * 0.8);
}

/// 圆角矩形的有符号距离：里负外正
float edge_aura_rrect(float2 p, float2 half_size, float radius) {
  float r = min(radius, min(half_size.x, half_size.y));
  float2 q = abs(p) - half_size + r;
  return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
}

vertex EdgeAuraVertexOutput edge_aura_vertex(uint vid [[vertex_id]], constant EdgeAuraUniform *u [[buffer(0)]]) {
  float2 corner = float2(float(vid & 1u), float(vid >> 1));
  float2 pixel = u->view.xy + corner * u->view.zw;
  EdgeAuraVertexOutput out;
  out.position = float4(pixel.x / u->frame.x * 2.0 - 1.0, 1.0 - pixel.y / u->frame.y * 2.0, 0.0, 1.0);
  return out;
}

fragment float4 edge_aura_fragment(EdgeAuraVertexOutput input [[stage_in]], constant EdgeAuraUniform *u [[buffer(0)]]) {
  float2 pixel = input.position.xy;
  if (pixel.x < u->clip.x || pixel.y < u->clip.y || pixel.x >= u->clip.z || pixel.y >= u->clip.w) {
    discard_fragment();
  }
  float scale = max(u->card.w, 1e-3);
  float outset = max(u->rim.x, 1e-3);
  float2 local = (pixel - u->view.xy) / scale - outset;
  float2 half_size = u->card.xy * 0.5;
  float2 c = local - half_size;
  float sd = edge_aura_rrect(c, half_size, u->card.z);
  // 外扩带的外沿前淡尽
  float spill = 1.0 - smoothstep(outset * 0.45, outset, sd);
  if (spill <= 0.0) {
    discard_fragment();
  }

  float time = u->beat.w;
  float vivid = u->rim.w;
  int rings = int(u->beat.x + 0.5);
  float2 away = local - u->wave.xy;
  float distance = length(away);
  float width = max(u->wave.w, 1e-3);

  // 一、贴边光：波前扫过之后留一圈，色沿边轮转、随相位流动
  float swept = rings > 0 ? smoothstep(u->wave.z + width, u->wave.z - width, distance) : 1.0;
  float band = max(u->rim.y, 1e-3);
  float glow = sd < 0.0 ? exp(sd / band) : exp(-sd / (band * 0.5));
  float line = exp(-sd * sd / 1.2);
  float along = atan2(c.y, c.x);
  float3 rim_tint = edge_aura_vivid(edge_aura_tone(along * 2.0 + time, time, u), vivid);
  float rim_alpha = clamp(glow * 0.85 + line * 0.35, 0.0, 1.0) * u->rim.z * swept * spill;
  float3 rim_color = mix(rim_tint, float3(1.0), line * 0.4);
  float4 color = float4(rim_color * rim_alpha, rim_alpha);

  // 二、波前：前沿一线淡白，身后拖一段提了饱和的色；第二圈弱一些
  float strength = u->beat.z * spill;
  if (rings > 0 && strength > 0.0) {
    float2 dir = distance > 0.001 ? away / distance : float2(0.0);
    float3 wave_tint = edge_aura_vivid(edge_aura_tone(atan2(dir.y, dir.x) * 2.0 + time, time, u), vivid * 0.75);
    float trail = 0.0;
    float lead = 0.0;
    for (int i = 0; i < 2; i++) {
      if (i >= rings) {
        break;
      }
      float front = u->wave.z - float(i) * u->beat.y;
      if (front <= 0.0) {
        continue;
      }
      float k = i == 0 ? 1.0 : 0.6;
      float x = (distance - front) / width;
      float body = (x > -1.0 && x < 0.0) ? sin((x + 1.0) * EDGE_AURA_PI) : 0.0;
      float tail = (x > -1.6 && x < 0.0) ? exp(x * 2.4) : 0.0;
      trail += (tail * 0.32 + body * 0.18) * k;
      lead += exp(-abs(x) * 30.0) * 0.28 * k;
    }
    float wa = clamp(trail * strength, 0.0, 1.0);
    color = float4(wave_tint * wa, wa) + color * (1.0 - wa);
    float la = clamp(lead * strength, 0.0, 1.0);
    color = float4(float3(la), la) + color * (1.0 - la);
  }

  return color * clamp(u->frame.z, 0.0, 1.0);
}

// ---- [cell] 粉尘溶解（PaintDust：无状态解析式实例四边形）------------------------
// 与 iOS CCDust.metal 同构：每粒（instance_id）按网格号与 PCG 哈希在顶点着色器内现算解析
// 扫过时间 τ(phase, x)、弹道位移与寿命包络；圆角外与死粒直接退化到 (-2, -2) 剔除；
// 片元按整数纹素坐标直取 GPU blit 截取的紧凑纹理并输出预乘色。
// 结构与 gpui scene.rs 的 DustUniform 逐字段同布局（8 个 16 字节 = 128 字节）。

struct DustUniform {
  float4 rect;         // 截取区原点 x · y · 宽 · 高（逻辑像素）
  float4 clip;         // 裁剪框 x0 · y0 · x1 · y1（设备像素）
  float4 view;         // 视口宽 · 高（设备像素）· scale_factor · opacity
  uint4 grid;          // cols · rows · seed · pad
  float4 timing;       // phase · sweep · sweep_window · time_scale
  float4 motion;       // speed_min · speed_max · speed_scale · gravity（删除向上为正）
  float4 life;         // life_min · life_max · fade · pad
  float4 corner_radii; // tl · tr · br · bl（逻辑像素）
};

struct DustQuadOut {
  float4 position [[position]];
  float2 uv;
  float alpha;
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

vertex DustQuadOut dust_quad_vertex(
    uint vid [[vertex_id]],
    uint iid [[instance_id]],
    constant DustUniform *u [[buffer(0)]]) {
  DustQuadOut out;
  uint cols = max(u->grid.x, 1u);
  uint rows = max(u->grid.y, 1u);
  uint col = iid % cols;
  uint row = iid / cols;

  float2 rect_size = u->rect.zw;
  float2 cell_sz = rect_size / float2(float(cols), float(rows));
  float2 p_local = (float2(float(col), float(row)) + 0.5) * cell_sz;

  // 圆角外背景粒在顶点阶段剔除，避免气泡/卡片四角带出聊天底色
  float2 half_sz = rect_size * 0.5;
  float4 cr = u->corner_radii;
  float r = p_local.x < half_sz.x ? (p_local.y < half_sz.y ? cr.x : cr.w)
                                  : (p_local.y < half_sz.y ? cr.y : cr.z);
  r = min(r, min(half_sz.x, half_sz.y));
  if (r > 0.0) {
    float2 q = abs(p_local - half_sz) - (half_sz - r);
    float sdf = length(max(q, float2(0.0))) + min(max(q.x, q.y), 0.0) - r;
    if (sdf > 0.25) {
      out.position = float4(-2.0, -2.0, 0.0, 1.0);
      out.uv = float2(0.0);
      out.alpha = 0.0;
      return out;
    }
  }

  uint h0 = dust_pcg(iid ^ u->grid.z);
  uint h1 = dust_pcg(h0 ^ 0x9E3779B9u);
  uint h2 = dust_pcg(h1 ^ 0x85EBCA6Bu);
  float angle = float(h0) * (6.28318530718 / 4294967296.0);
  float spd = mix(u->motion.x, u->motion.y, float(h1) * (1.0 / 4294967296.0)) * u->motion.z;
  float life0 = mix(u->life.x, u->life.y, float(h2) * (1.0 / 4294967296.0));

  float x = (float(col) + 0.5) / float(cols);
  float tau = dust_tau(u->timing.x, x, u->timing.y, u->timing.z, u->timing.w);
  float life = life0 - tau;
  if (life <= 0.0) {
    out.position = float4(-2.0, -2.0, 0.0, 1.0);
    out.uv = float2(0.0);
    out.alpha = 0.0;
    return out;
  }

  float2 offset = float2(
    cos(angle) * spd * tau,
    sin(angle) * spd * tau - 0.5 * u->motion.w * tau * tau
  );
  float2 corner = float2(float(vid & 1u), float((vid >> 1u) & 1u));
  float2 pos_logical = u->rect.xy + (float2(float(col), float(row)) + corner) * cell_sz + offset;
  float2 pos_dev = pos_logical * u->view.z;
  out.position = float4(
    (pos_dev.x / max(u->view.x, 1.0)) * 2.0 - 1.0,
    1.0 - (pos_dev.y / max(u->view.y, 1.0)) * 2.0,
    0.0,
    1.0
  );
  out.uv = (float2(float(col), float(row)) + corner) / float2(float(cols), float(rows));
  out.alpha = clamp(life / max(u->life.z, 1e-4), 0.0, 1.0) * u->view.w;
  return out;
}

fragment float4 dust_quad_fragment(
    DustQuadOut in [[stage_in]],
    constant DustUniform *u [[buffer(0)]],
    texture2d<float> dust_tex [[texture(0)]]) {
  float2 p = in.position.xy;
  if (p.x < u->clip.x || p.y < u->clip.y || p.x > u->clip.z || p.y > u->clip.w) {
    discard_fragment();
  }
  uint2 sz = uint2(dust_tex.get_width(), dust_tex.get_height());
  if (sz.x == 0u || sz.y == 0u) {
    discard_fragment();
  }
  uint2 tc = uint2(clamp(in.uv * float2(sz), float2(0.0), float2(sz) - 1.0));
  float4 color = dust_tex.read(tc) * in.alpha;
  if (color.a < 0.004) {
    discard_fragment();
  }
  return color;
}
