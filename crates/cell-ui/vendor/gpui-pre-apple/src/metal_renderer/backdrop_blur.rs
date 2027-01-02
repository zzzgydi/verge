//! [cell] backdrop 模糊的 Metal 实现（scene 的 BackdropBlur 一枚一批，[bees] 本模块跨批编组、一组一次整帧存取）。
//!
//! 一枚的流程：结束帧上的编码器 → 降采样（从帧上取 d×d 块均值进 scratch A）→ 横向高斯（A → B）
//! → 纵向高斯（B → A）→ 重开帧上的编码器（Load）→ 按圆角矩形 SDF × 竖向淡出 × 元素透明度把 A 预乘合成回帧上。
//! 提饱和（saturation ≠ 1）是亮度保持的线性矩阵，与高斯可交换，故只在合成一趟对糊开的结果施加。
//! 圆角矩形 SDF 是圆弧，或 corner_smoothing > 0 时的 Figma 平滑角（与 cell-ui smooth_rect 同形）。
//! 预乘合成让透孔与窗口透明处保持透明：视频透孔上的黑玻璃是透得出视频的暗卡，不是实黑块。
//! d 取 2 的幂，使降采样后的 σ ≤ 4（高斯半径 ≤ 12 个取样），大 σ 的代价与小 σ 同级。
//! scratch 纹理只增不减、跨帧复用；[bees] 这一帧排不到的槽闲过 IDLE_TRIM（3 秒）即连同 stamps 截掉（trim）；同一命令缓冲里的先后几趟由 Metal 的资源追踪排序。
//! 着色器在 shaders.metal 末尾的同名一节，两个参数结构逐字段同布局。
//! 画序由 scene 的材质纪元保证：取样时，先画的都已在帧上，后画的都还没画。
//! [bees] corner_shape > 1 时角走 Quad 同一个 CSS 超椭圆 SDF：模糊与它之上的 squircle 面逐像素同覆盖率。
//! [bees] 一组合一趟：scene 一枚一批，组由 plan_group 跨批编出。组首处只结束一次帧上的编码器，
//!        组内各枚全部从组首处的帧取样、各糊进自己的槽；合成仍在各枚自己的画序处，组外的画序不动。
//!        入组的条件：取样区（外扩 3σ，再外扩 1 像素）不碰组首之后已画的覆盖区，也不碰组内前几枚的合成区。
//!        于是取样时读到的像素与逐枚取样逐像素相同。唯一例外是叠着的渐进层（同一裁剪区、直角、相交）：
//!        σ 取方差和，与逐层取样在遮罩为 1 处相同。帧的整帧存取从每枚一次降到每组一次。
//! [bees] 每槽一张 A，横向一趟的中转 B 全组共用一张；离屏几趟的渲染区只取有效区，同 mesh.rs 的并集框。
//! [bees] 取样区夹进裁剪区（content mask）：裁剪区外的像素不进模糊，裁剪边上按边延伸，同 CSS backdrop-filter 的 backdrop root。
//! [bees] 合成按圆角内容遮罩（corner_mask）乘覆盖率：模态卡里的页顶软边不出卡角。参数末尾补一个 f32 对齐 MSL 的 8 字节。
//! [bees] 跨帧缓存（group_key、holds、stamp、cached）：槽按一帧里的组序连号、组与组不共槽；一组的键是组首之前覆盖区碰到取样区的图元内容、各枚参数、起槽与视口，
//!        与上一帧相同且每槽都是这一组糊的即不断开编码器、不再糊，直接合成槽里的结果；视频、粒子、地形、舞台、牌的特效与先合成的模糊碰到取样区即不缓存。

use super::*;

/// 降采样与高斯两趟的参数（shaders.metal 的 BackdropBlurPass）
#[repr(C)]
struct BackdropBlurPass {
    src_origin: [f32; 2],
    src_size: [f32; 2],
    step: [f32; 2],
    limit: [f32; 2],
    sigma: f32,
    taps: f32,
}

/// 合成一趟的参数（shaders.metal 的 BackdropBlurComposite，272 字节 = 17 × 16）
#[repr(C)]
pub(super) struct BackdropBlurComposite {
    bounds: Bounds<ScaledPixels>,
    clip: Bounds<ScaledPixels>,
    corner_radii: gpui::Corners<ScaledPixels>,
    region_origin: [f32; 2],
    region_scale: [f32; 2],
    fade_from: f32,
    fade_to: f32,
    opacity: f32,
    /// 0 走圆弧 quad_sdf，> 0 走 Figma 平滑角 SDF
    corner_smoothing: f32,
    /// [cell] 亮度保持的饱和度倍数：1 不变
    saturation: f32,
    /// [bees] CSS corner-shape 的 K：> 1 走 Quad 同一个超椭圆 SDF，压过 corner_smoothing。
    /// 占原先补齐到 8 字节的 pad 位，两侧同大小
    corner_shape: f32,
    /// [bees] 圆角内容遮罩：合成按它乘覆盖率（36 字节，加 _pad0 恰好落在 128 字节，与后续 float4 16 字节对齐）
    corner_mask: gpui::CornerMask<ScaledPixels>,
    _pad0: f32,
    /// [cell] 有效模糊区在 scratch 纹理中的 UV 夹界 [u_min, v_min, u_max, v_max]，折射位移绝不越界读脏像素
    uv_clamp: [f32; 4],
    /// [cell] 液态玻璃光学参数：enabled · bend · bevel · angle
    glass_optics: [f32; 4],
    /// [cell] 液态玻璃光照参数：spot_x · spot_y · light_pos · hairline
    glass_light: [f32; 4],
    /// [cell] 液态玻璃五色（非预乘 sRGB RGBA 0..1）
    glass_high: [f32; 4],
    glass_tint: [f32; 4],
    glass_edge: [f32; 4],
    glass_ray: [f32; 4],
    glass_reflection: [f32; 4],
    /// [cell] scale_factor · 留空 × 3
    glass_extra: [f32; 4],
}

const _: () = assert!(mem::size_of::<BackdropBlurComposite>() == 272);

pub(super) struct BackdropBlurRenderer {
    downsample: metal::RenderPipelineState,
    gaussian: metal::RenderPipelineState,
    composite: metal::RenderPipelineState,
    /// [bees] 每个槽一张 scratch A，尺寸只增不减：一组里的几枚各占一槽，糊好的结果留到该枚合成
    scratch: Vec<Option<metal::Texture>>,
    /// [bees] 横向一趟的中转 B，全组共用一张：先后几趟对它的读写由 Metal 的资源追踪排序
    spare: Option<metal::Texture>,
    /// [bees] 每个槽上一次是哪一组糊的（group_key）：跨帧缓存命中要组里每一槽都是这一组上一帧糊的
    stamps: Vec<Option<u64>>,
    /// [bees] 上一次每个槽都用上的时刻：多出的槽闲过 IDLE_TRIM 即连同 stamps 截掉（trim）
    full: std::time::Instant,
}

/// [bees] 一组最多几枚：槽数即 scratch A 的张数
const MAX_GROUP: usize = 16;

impl BackdropBlurRenderer {
    pub(super) fn new(device: &metal::DeviceRef, library: &metal::LibraryRef) -> Self {
        Self {
            downsample: build_pass_pipeline_state(device, library, "backdrop_downsample_fragment"),
            gaussian: build_pass_pipeline_state(device, library, "backdrop_gaussian_fragment"),
            // 预乘合成：帧是对透明清屏色的预乘值，糊开后仍是预乘值；
            // 透孔与窗口透明处糊出 (0,0,0,0)，合成后保持透明，不被抬成实黑
            composite: build_pipeline_state_with_alpha(
                device,
                library,
                "backdrop_composite",
                "backdrop_composite_vertex",
                "backdrop_composite_fragment",
                MTLPixelFormat::BGRA8Unorm,
                true,
            ),
            scratch: Vec::new(),
            spare: None,
            stamps: Vec::new(),
            full: std::time::Instant::now(),
        }
    }

    /// [bees] 跨帧缓存：base 起的 n 槽都是键为 key 的那一组糊的，这一组即可不断开帧上的编码器、不再糊，直接合成上一帧的结果
    pub(super) fn holds(&self, base: usize, n: usize, key: u64) -> bool {
        (base..base + n).all(|slot| self.stamps.get(slot).copied().flatten() == Some(key))
    }

    /// [bees] 记下 base 起的 n 槽是哪一组糊的；None 是这一组不可缓存（取样区里有逐帧在变的图元），下一帧必重糊
    pub(super) fn stamp(&mut self, base: usize, n: usize, key: Option<u64>) {
        if self.stamps.len() < base + n {
            self.stamps.resize(base + n, None);
        }
        self.stamps[base..base + n].fill(key);
    }

    /// [bees] 命中时的合成参数：与 blur 同一套区域与降采样，纹理取槽上现有的 A（区域没变，尺寸也没变）
    pub(super) fn cached(&self, blur: &BackdropBlur, sigma: f32, slot: usize, viewport_size: Size<DevicePixels>) -> Option<BackdropBlurComposite> {
        let sigma = sigma.max(0.0);
        let (clip, [x0, y0, x1, y1]) = sample_region(blur, sigma, viewport_size)?;
        let a = self.scratch.get(slot)?.as_ref()?;
        let d = downsample_factor(sigma);
        let tw = ((x1 - x0) / d).ceil().max(1.0);
        let th = ((y1 - y0) / d).ceil().max(1.0);
        Some(compose(blur, clip, [x0, y0], d, [tw, th], [a.width() as f32, a.height() as f32]))
    }

    /// 三趟离屏：把帧上 blur 之下的区域糊进第 slot 槽的 scratch A，返回合成参数；区域为空时不画。
    /// [bees] sigma 由 plan_group 给：组里叠着的渐进层从组首处的帧取样，σ 取前面叠着的各层的方差和（与逐层取样在遮罩为 1 处逐像素相同）
    #[allow(clippy::too_many_arguments)]
    pub(super) fn blur(
        &mut self,
        device: &metal::DeviceRef,
        blur: &BackdropBlur,
        sigma: f32,
        slot: usize,
        frame: &metal::TextureRef,
        viewport_size: Size<DevicePixels>,
        unit_vertices: &metal::BufferRef,
        command_buffer: &metal::CommandBufferRef,
    ) -> Option<BackdropBlurComposite> {
        let sigma = sigma.max(0.0);
        let (clip, [x0, y0, x1, y1]) = sample_region(blur, sigma, viewport_size)?;
        let (vw, vh) = (viewport_size.width.0 as f32, viewport_size.height.0 as f32);
        let d = downsample_factor(sigma);
        let tw = ((x1 - x0) / d).ceil() as u64;
        let th = ((y1 - y0) / d).ceil() as u64;
        let (a, b) = self.scratch(device, slot, tw, th);
        let tex_size = [a.width() as f32, a.height() as f32];

        // 1. 降采样：帧 → A
        let down = BackdropBlurPass {
            src_origin: [x0, y0],
            src_size: [vw, vh],
            step: [d, d],
            limit: [x1, y1],
            sigma: 0.0,
            taps: (d / 2.0).max(1.0),
        };
        self.pass(&self.downsample, &down, frame, &a, tw, th, unit_vertices, command_buffer);
        // 2–3. 横向 A → B，纵向 B → A；有效区是 tw × th（scratch 可能更大）
        // [bees] B 全组共用、与 A 不同大，src_size 各取源纹理自己的尺寸
        let gauss = |step, src_size| BackdropBlurPass {
            src_origin: [0.0, 0.0],
            src_size,
            step,
            limit: [tw as f32, th as f32],
            sigma: (sigma / d).max(0.01),
            taps: 0.0,
        };
        let spare_size = [b.width() as f32, b.height() as f32];
        self.pass(&self.gaussian, &gauss([1.0, 0.0], tex_size), &a, &b, tw, th, unit_vertices, command_buffer);
        self.pass(&self.gaussian, &gauss([0.0, 1.0], spare_size), &b, &a, tw, th, unit_vertices, command_buffer);

        Some(compose(blur, clip, [x0, y0], d, [tw as f32, th as f32], tex_size))
    }

    /// 合成：在帧上重开的编码器里把第 slot 槽的 scratch A 盖回去
    pub(super) fn composite(
        &self,
        params: &BackdropBlurComposite,
        slot: usize,
        viewport_size: Size<DevicePixels>,
        unit_vertices: &metal::BufferRef,
        encoder: &metal::RenderCommandEncoderRef,
    ) {
        let Some(Some(a)) = self.scratch.get(slot) else { return };
        encoder.set_render_pipeline_state(&self.composite);
        encoder.set_vertex_buffer(0, Some(unit_vertices), 0);
        encoder.set_vertex_bytes(1, mem::size_of_val(params) as u64, params as *const _ as *const c_void);
        encoder.set_vertex_bytes(
            2,
            mem::size_of_val(&viewport_size) as u64,
            &viewport_size as *const Size<DevicePixels> as *const c_void,
        );
        encoder.set_fragment_bytes(1, mem::size_of_val(params) as u64, params as *const _ as *const c_void);
        encoder.set_fragment_texture(0, Some(a));
        encoder.draw_primitives(metal::MTLPrimitiveType::Triangle, 0, 6);
    }

    /// [bees] 每帧末调，used 是这一帧排到的槽数。多出的槽闲过 IDLE_TRIM 即截掉，stamps 同截：
    /// 截掉的槽 holds 必答假，下次用到即重建、重糊，与首帧同路。一个槽都不用时 B 也落下
    pub(super) fn trim(&mut self, used: usize) {
        if self.scratch.len() <= used && self.stamps.len() <= used {
            self.full = std::time::Instant::now();
        } else if self.full.elapsed() >= IDLE_TRIM {
            self.scratch.truncate(used);
            self.stamps.truncate(used);
            if used == 0 {
                self.spare = None;
            }
            self.full = std::time::Instant::now();
        }
    }

    /// 第 slot 槽的 A 与共用的 B，不够大就换大的；前面的槽可能因区域为空从没建过，故按槽号补齐
    fn scratch(&mut self, device: &metal::DeviceRef, slot: usize, w: u64, h: u64) -> (metal::Texture, metal::Texture) {
        if self.scratch.len() <= slot {
            self.scratch.resize(slot + 1, None);
        }
        let a = grown(device, self.scratch[slot].take(), w, h);
        let b = grown(device, self.spare.take(), w, h);
        self.scratch[slot] = Some(a.clone());
        self.spare = Some(b.clone());
        (a, b)
    }

    #[allow(clippy::too_many_arguments)]
    fn pass(
        &self,
        pipeline: &metal::RenderPipelineStateRef,
        params: &BackdropBlurPass,
        source: &metal::TextureRef,
        target: &metal::TextureRef,
        width: u64,
        height: u64,
        unit_vertices: &metal::BufferRef,
        command_buffer: &metal::CommandBufferRef,
    ) {
        let descriptor = metal::RenderPassDescriptor::new();
        let attachment = descriptor.color_attachments().object_at(0).unwrap();
        attachment.set_texture(Some(target));
        attachment.set_load_action(metal::MTLLoadAction::DontCare);
        attachment.set_store_action(metal::MTLStoreAction::Store);
        // [bees] 渲染区只取有效区：scratch 只增不减，TBDR 上只存这些 tile，不再是整张 scratch
        descriptor.set_render_target_width(width);
        descriptor.set_render_target_height(height);
        let encoder = command_buffer.new_render_command_encoder(descriptor);
        encoder.set_viewport(metal::MTLViewport {
            originX: 0.0,
            originY: 0.0,
            width: width as f64,
            height: height as f64,
            znear: 0.0,
            zfar: 1.0,
        });
        encoder.set_render_pipeline_state(pipeline);
        encoder.set_vertex_buffer(0, Some(unit_vertices), 0);
        encoder.set_fragment_bytes(0, mem::size_of_val(params) as u64, params as *const _ as *const c_void);
        encoder.set_fragment_texture(0, Some(source));
        encoder.draw_primitives(metal::MTLPrimitiveType::Triangle, 0, 6);
        encoder.end_encoding();
    }
}

/// 合成参数：区域左上角、降采样倍数与 A 的纹理尺寸定取样的换算，其余照搬这一枚
fn compose(
    blur: &BackdropBlur,
    clip: Bounds<ScaledPixels>,
    [x0, y0]: [f32; 2],
    d: f32,
    valid: [f32; 2],
    tex_size: [f32; 2],
) -> BackdropBlurComposite {
    let uv_clamp = [
        0.5 / tex_size[0],
        0.5 / tex_size[1],
        (valid[0] - 0.5).max(0.5) / tex_size[0],
        (valid[1] - 0.5).max(0.5) / tex_size[1],
    ];
    let lg = blur.liquid;
    BackdropBlurComposite {
        bounds: blur.bounds,
        clip,
        corner_radii: blur.corner_radii,
        region_origin: [x0, y0],
        region_scale: [1.0 / (d * tex_size[0]), 1.0 / (d * tex_size[1])],
        fade_from: blur.fade_from,
        fade_to: blur.fade_to,
        opacity: blur.opacity.clamp(0.0, 1.0),
        corner_smoothing: blur.corner_smoothing.clamp(0.0, 1.0),
        saturation: blur.saturation.max(0.0),
        corner_shape: blur.corner_shape,
        corner_mask: blur.corner_mask,
        _pad0: 0.0,
        uv_clamp,
        glass_optics: [lg.enabled, lg.bend, lg.bevel, lg.angle],
        glass_light: [lg.spot[0], lg.spot[1], lg.light_pos, lg.hairline],
        glass_high: lg.high,
        glass_tint: lg.tint,
        glass_edge: lg.edge,
        glass_ray: lg.ray,
        glass_reflection: lg.reflection,
        glass_extra: [lg.scale_factor.max(1.0), 0.0, 0.0, 0.0],
    }
}

/// 尺寸够就原样返回，不够就新建一张：宽高各取新旧的大者
fn grown(device: &metal::DeviceRef, old: Option<metal::Texture>, w: u64, h: u64) -> metal::Texture {
    if let Some(t) = old.as_ref().filter(|t| t.width() >= w && t.height() >= h) {
        return t.clone();
    }
    let (ow, oh) = old.map_or((0, 0), |t| (t.width(), t.height()));
    let desc = metal::TextureDescriptor::new();
    desc.set_width(w.max(ow));
    desc.set_height(h.max(oh));
    desc.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
    desc.set_storage_mode(metal::MTLStorageMode::Private);
    desc.set_usage(metal::MTLTextureUsage::RenderTarget | metal::MTLTextureUsage::ShaderRead);
    device.new_texture(&desc)
}

/// 可见区与取样区 [x0, y0, x1, y1]：可见区外扩 3σ（边上的像素也有完整的邻域），夹进视口、取整到像素。
/// [bees] 再夹进裁剪区：玻璃只糊它背后的那块画布，不把裁剪区外的邻居（页首、侧栏）糊进来；裁剪边上按边延伸。
/// 可见区为空、透明度为 0 或取样区为空时为 None，这一枚不画。blur 与 plan_group 共用这一条
fn sample_region(
    blur: &BackdropBlur,
    sigma: f32,
    viewport_size: Size<DevicePixels>,
) -> Option<(Bounds<ScaledPixels>, [f32; 4])> {
    let clip = blur.bounds.intersect(&blur.content_mask.bounds);
    if clip.is_empty() || blur.opacity <= 0.0 {
        return None;
    }
    let margin = (sigma * 3.0).ceil();
    let (vw, vh) = (viewport_size.width.0 as f32, viewport_size.height.0 as f32);
    let mask = blur.content_mask.bounds;
    let (mx0, my0) = (mask.origin.x.0.floor().max(0.0), mask.origin.y.0.floor().max(0.0));
    let (mx1, my1) = ((mask.origin.x.0 + mask.size.width.0).ceil().min(vw), (mask.origin.y.0 + mask.size.height.0).ceil().min(vh));
    let x0 = (clip.origin.x.0 - margin).floor().max(mx0);
    let y0 = (clip.origin.y.0 - margin).floor().max(my0);
    let x1 = (clip.origin.x.0 + clip.size.width.0 + margin).ceil().min(mx1);
    let y1 = (clip.origin.y.0 + clip.size.height.0 + margin).ceil().min(my1);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some((clip, [x0, y0, x1, y1]))
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// [bees] 分组：从组首往后看，能提前到组首处取样的几枚编成一组
// 提前取样与原处取样读到同样的像素，当且仅当其间写帧的东西都不碰取样区。
// 其间写帧的是两类：别的图元（按 scene 排序用的同一份覆盖区）与组内前几枚的合成区。
// 只有模糊读帧；Path 与网先画在中间纹理上，回帧时只写自己的覆盖区。
// 遇到第一枚入不了组的即收组：它做下一组的组首，组与组不交错，槽可以每组从 0 重用。
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 组内一枚：模糊序号、取方差和之后的 σ、合成区（不画时为 None）
struct Member {
    index: usize,
    sigma: f32,
    clip: Option<Bounds<ScaledPixels>>,
}

/// 从第 at 批里的第 leader 枚起编一组，返回 (模糊序号, σ)，按画序排；组首恒在第一位
pub(super) fn plan_group(
    scene: &Scene,
    batches: &[PrimitiveBatch],
    at: usize,
    leader: usize,
    viewport_size: Size<DevicePixels>,
) -> Vec<(usize, f32)> {
    let blurs = &scene.backdrop_blurs;
    let mut group: Vec<Member> = Vec::new();
    // 组首之后已画的覆盖区
    let mut drawn: Vec<Bounds<ScaledPixels>> = Vec::new();
    let join = |index: usize, group: &mut Vec<Member>, drawn: &[Bounds<ScaledPixels>]| -> bool {
        if group.len() >= MAX_GROUP {
            return false;
        }
        let blur = &blurs[index];
        let stacked = |p: &BackdropBlur| {
            square(p) && square(blur) && p.content_mask.bounds == blur.content_mask.bounds && p.bounds.intersects(&blur.bounds)
        };
        let variance: f32 =
            group.iter().map(|m| &blurs[m.index]).filter(|p| stacked(p)).map(|p| p.blur_radius.0 * p.blur_radius.0).sum();
        let sigma = (variance + blur.blur_radius.0 * blur.blur_radius.0).sqrt().max(0.0);
        let region = sample_region(blur, sigma, viewport_size);
        if let Some((_, [x0, y0, x1, y1])) = region {
            // 外扩 1 像素：双线性取样贴着取样区的边
            let read = Bounds::from_corners(point(ScaledPixels(x0 - 1.0), ScaledPixels(y0 - 1.0)), point(ScaledPixels(x1 + 1.0), ScaledPixels(y1 + 1.0)));
            if drawn.iter().any(|r| r.intersects(&read)) {
                return false;
            }
            let composited_over = group.iter().any(|m| !stacked(&blurs[m.index]) && m.clip.is_some_and(|c| c.intersects(&read)));
            if composited_over {
                return false;
            }
        }
        group.push(Member { index, sigma, clip: region.map(|(clip, _)| clip) });
        true
    };

    join(leader, &mut group, &drawn);
    let Some(last) = batches.iter().rposition(|b| matches!(b, PrimitiveBatch::BackdropBlurs(_))) else {
        return group.into_iter().map(|m| (m.index, m.sigma)).collect();
    };
    // 组首所在批里排在它后面的几枚，其间什么都没画；再往后逐批看到最后一枚模糊为止
    let rest_of_first = match &batches[at] {
        PrimitiveBatch::BackdropBlurs(range) => leader + 1..range.end,
        _ => 0..0,
    };
    'scan: {
        for index in rest_of_first {
            if !join(index, &mut group, &drawn) {
                break 'scan;
            }
        }
        for batch in batches.iter().take(last + 1).skip(at + 1) {
            match batch {
                PrimitiveBatch::BackdropBlurs(range) => {
                    for index in range.clone() {
                        if !join(index, &mut group, &drawn) {
                            break 'scan;
                        }
                    }
                }
                other => push_coverage(scene, other, &mut drawn),
            }
        }
    }
    group.into_iter().map(|m| (m.index, m.sigma)).collect()
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// [bees] 跨帧缓存：一组糊的是组首之前画进取样区的东西。它们与组的参数逐帧不变，糊出来的就逐像素不变，
// 这一组即不断开帧上的编码器（5K 下一次整帧 store 加 load）、不再跑三趟离屏，直接合成上一帧留在槽里的结果。
// 侧栏底的软边与品牌字片是典型：底下的东西静止，却每帧各断一次编码器（2026-11-14 实测拖牌时约 6 毫秒）。
// 键是组首之前、覆盖区碰到取样区的每枚图元的内容，加组里各枚的参数、起槽与视口。逐帧在变或认不全的图元
// （视频帧、粒子、地形、通行证舞台、牌的特效，与先合成进这块的别的模糊）碰到取样区即不缓存：宁可多糊，不可糊旧。
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 零分配二进制哈希辅助：以 f32::to_bits 与整型直写 Hasher，取代 std::fmt::Debug 浮点转 ASCII
#[inline]
fn hash_f32(h: &mut impl std::hash::Hasher, v: f32) {
    h.write_u32(v.to_bits());
}

#[inline]
fn hash_bounds_scaled(h: &mut impl std::hash::Hasher, b: &Bounds<ScaledPixels>) {
    for v in [b.origin.x.0, b.origin.y.0, b.size.width.0, b.size.height.0] {
        h.write_u32(v.to_bits());
    }
}

#[inline]
fn hash_bounds_f32(h: &mut impl std::hash::Hasher, b: &Bounds<f32>) {
    for v in [b.origin.x, b.origin.y, b.size.width, b.size.height] {
        h.write_u32(v.to_bits());
    }
}

#[inline]
fn hash_corners(h: &mut impl std::hash::Hasher, c: &gpui::Corners<ScaledPixels>) {
    for v in [c.top_left.0, c.top_right.0, c.bottom_right.0, c.bottom_left.0] {
        h.write_u32(v.to_bits());
    }
}

#[inline]
fn hash_edges(h: &mut impl std::hash::Hasher, e: &gpui::Edges<ScaledPixels>) {
    for v in [e.top.0, e.right.0, e.bottom.0, e.left.0] {
        h.write_u32(v.to_bits());
    }
}

#[inline]
fn hash_hsla(h: &mut impl std::hash::Hasher, c: &gpui::Hsla) {
    for v in [c.h, c.s, c.l, c.a] {
        h.write_u32(v.to_bits());
    }
}

#[inline]
fn hash_corner_mask(h: &mut impl std::hash::Hasher, m: &gpui::CornerMask<ScaledPixels>) {
    hash_bounds_scaled(h, &m.bounds);
    hash_corners(h, &m.corner_radii);
    hash_f32(h, m.corner_shape);
}

#[inline]
fn hash_transform(h: &mut impl std::hash::Hasher, t: &gpui::TransformationMatrix) {
    for v in [
        t.rotation_scale[0][0],
        t.rotation_scale[0][1],
        t.rotation_scale[1][0],
        t.rotation_scale[1][1],
        t.translation[0],
        t.translation[1],
    ] {
        h.write_u32(v.to_bits());
    }
}

#[inline]
fn hash_atlas_tile(h: &mut impl std::hash::Hasher, t: &gpui::AtlasTile) {
    h.write_u32(t.texture_id.index);
    h.write_u8(t.texture_id.kind as u8);
    h.write_u32(t.tile_id.0);
    h.write_u32(t.padding);
    h.write_i32(t.bounds.origin.x.0);
    h.write_i32(t.bounds.origin.y.0);
    h.write_i32(t.bounds.size.width.0);
    h.write_i32(t.bounds.size.height.0);
}

/// 一组的缓存键；取样区里有不可缓存的图元即 None。group 是 plan_group 的结果，base 是组的起槽
pub(super) fn group_key(
    scene: &Scene,
    batches: &[PrimitiveBatch],
    at: usize,
    group: &[(usize, f32)],
    base: usize,
    viewport_size: Size<DevicePixels>,
) -> Option<u64> {
    use std::hash::Hasher as _;
    let blurs = &scene.backdrop_blurs;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    h.write_i32(viewport_size.width.0);
    h.write_i32(viewport_size.height.0);
    h.write_usize(base);
    // 组读的区：各枚取样区的并集，外扩 1 像素（双线性取样贴着边）
    let mut read: Option<Bounds<ScaledPixels>> = None;
    for &(i, sigma) in group {
        let blur = &blurs[i];
        hash_f32(&mut h, sigma);
        hash_bounds_scaled(&mut h, &blur.bounds);
        hash_bounds_scaled(&mut h, &blur.content_mask.bounds);
        hash_corners(&mut h, &blur.corner_radii);
        for v in [
            blur.fade_from,
            blur.fade_to,
            blur.opacity,
            blur.corner_smoothing,
            blur.saturation,
            blur.corner_shape,
        ] {
            hash_f32(&mut h, v);
        }
        hash_corner_mask(&mut h, &blur.corner_mask);
        if let Some((_, [x0, y0, x1, y1])) = sample_region(blur, sigma, viewport_size) {
            let r = Bounds::from_corners(point(ScaledPixels(x0 - 1.0), ScaledPixels(y0 - 1.0)), point(ScaledPixels(x1 + 1.0), ScaledPixels(y1 + 1.0)));
            read = Some(read.map_or(r, |u| u.union(&r)));
        }
    }
    let Some(read) = read else { return Some(h.finish()) };
    let clipped = |b: &Bounds<ScaledPixels>, m: &ContentMask<ScaledPixels>| b.intersect(&m.bounds);
    let yes = gpui::PaddedBool32::from(true);
    // 每枚碰到取样区的图元按位喂进哈希（零 Debug 浮点格式化，与 path_atlas.rs 同路）
    for batch in &batches[..at] {
        match batch {
            PrimitiveBatch::Shadows(r) => {
                for p in &scene.shadows[r.clone()] {
                    if p.coverage().intersects(&read) {
                        h.write_u8(1);
                        h.write_u32(p.order);
                        hash_f32(&mut h, p.blur_radius.0);
                        hash_bounds_scaled(&mut h, &p.bounds);
                        hash_corners(&mut h, &p.corner_radii);
                        hash_bounds_scaled(&mut h, &p.content_mask.bounds);
                        hash_hsla(&mut h, &p.color);
                        hash_bounds_scaled(&mut h, &p.element_bounds);
                        hash_corners(&mut h, &p.element_corner_radii);
                        h.write_u32(p.inset);
                        hash_f32(&mut h, p.corner_shape);
                        hash_corner_mask(&mut h, &p.corner_mask);
                    }
                }
            }
            PrimitiveBatch::Quads(r) => {
                for p in &scene.quads[r.clone()] {
                    if clipped(&p.bounds, &p.content_mask).intersects(&read) {
                        h.write_u8(2);
                        h.write_u32(p.order);
                        h.write_u8(p.border_style as u8);
                        hash_bounds_scaled(&mut h, &p.bounds);
                        hash_bounds_scaled(&mut h, &p.content_mask.bounds);
                        p.background.hash_bits(&mut h);
                        hash_hsla(&mut h, &p.border_color);
                        hash_corners(&mut h, &p.corner_radii);
                        hash_edges(&mut h, &p.border_widths);
                        hash_f32(&mut h, p.corner_shape);
                        hash_corner_mask(&mut h, &p.corner_mask);
                    }
                }
            }
            PrimitiveBatch::Underlines(r) => {
                for p in &scene.underlines[r.clone()] {
                    if clipped(&p.bounds, &p.content_mask).intersects(&read) {
                        h.write_u8(3);
                        h.write_u32(p.order);
                        hash_bounds_scaled(&mut h, &p.bounds);
                        hash_bounds_scaled(&mut h, &p.content_mask.bounds);
                        hash_hsla(&mut h, &p.color);
                        hash_f32(&mut h, p.thickness.0);
                        h.write_u8(u8::from(p.wavy == yes));
                        hash_corner_mask(&mut h, &p.corner_mask);
                    }
                }
            }
            PrimitiveBatch::MonochromeSprites { range, .. } => {
                for p in &scene.monochrome_sprites[range.clone()] {
                    if clipped(&p.bounds, &p.content_mask).intersects(&read) {
                        h.write_u8(4);
                        h.write_u32(p.order);
                        hash_f32(&mut h, p.blur);
                        hash_bounds_scaled(&mut h, &p.bounds);
                        hash_bounds_scaled(&mut h, &p.content_mask.bounds);
                        hash_hsla(&mut h, &p.color);
                        hash_atlas_tile(&mut h, &p.tile);
                        hash_transform(&mut h, &p.transformation);
                        hash_corner_mask(&mut h, &p.corner_mask);
                    }
                }
            }
            PrimitiveBatch::SubpixelSprites { range, .. } => {
                for p in &scene.subpixel_sprites[range.clone()] {
                    if clipped(&p.bounds, &p.content_mask).intersects(&read) {
                        h.write_u8(5);
                        h.write_u32(p.order);
                        hash_bounds_scaled(&mut h, &p.bounds);
                        hash_bounds_scaled(&mut h, &p.content_mask.bounds);
                        hash_hsla(&mut h, &p.color);
                        hash_atlas_tile(&mut h, &p.tile);
                        hash_transform(&mut h, &p.transformation);
                        hash_corner_mask(&mut h, &p.corner_mask);
                    }
                }
            }
            PrimitiveBatch::PolychromeSprites { range, .. } => {
                for p in &scene.polychrome_sprites[range.clone()] {
                    if clipped(&p.bounds, &p.content_mask).intersects(&read) {
                        h.write_u8(6);
                        h.write_u32(p.order);
                        hash_f32(&mut h, p.corner_shape);
                        h.write_u8(u8::from(p.grayscale == yes));
                        hash_f32(&mut h, p.opacity);
                        hash_bounds_scaled(&mut h, &p.bounds);
                        hash_bounds_scaled(&mut h, &p.content_mask.bounds);
                        hash_corners(&mut h, &p.corner_radii);
                        hash_atlas_tile(&mut h, &p.tile);
                        hash_corner_mask(&mut h, &p.corner_mask);
                    }
                }
            }
            PrimitiveBatch::GlassLights(r) => {
                for p in &scene.glass_lights[r.clone()] {
                    if clipped(&p.bounds, &p.content_mask).intersects(&read) {
                        h.write_u8(7);
                        h.write_u32(p.order);
                        hash_bounds_scaled(&mut h, &p.bounds);
                        hash_bounds_scaled(&mut h, &p.content_mask.bounds);
                        for v in [
                            p.corner_radius.0,
                            p.corner_smoothing,
                            p.opacity,
                            p.scale_factor,
                            f32::from(p.light.bevel),
                            p.light.tilt,
                            p.light.normal_scale,
                            f32::from(p.light.light.x),
                            f32::from(p.light.light.y),
                            f32::from(p.light.light_height),
                            p.light.specular,
                            p.light.falloff,
                            p.light.back_rim,
                            p.light.rim,
                            f32::from(p.light.touch.x),
                            f32::from(p.light.touch.y),
                            f32::from(p.light.touch_radius),
                            p.light.touch_strength,
                            p.light.flash,
                            f32::from(p.light.hairline),
                        ] {
                            hash_f32(&mut h, v);
                        }
                        hash_corner_mask(&mut h, &p.corner_mask);
                    }
                }
            }
            PrimitiveBatch::PixelImages(r) => {
                for p in &scene.pixel_images[r.clone()] {
                    if clipped(&p.bounds, &p.content_mask).intersects(&read) {
                        h.write_u8(8);
                        h.write_u32(p.order);
                        hash_bounds_scaled(&mut h, &p.bounds);
                        hash_bounds_scaled(&mut h, &p.content_mask.bounds);
                        hash_bounds_f32(&mut h, &p.rect);
                        hash_transform(&mut h, &p.transform);
                        hash_atlas_tile(&mut h, &p.tile);
                        for v in [
                            p.cell[0],
                            p.cell[1],
                            p.levels,
                            p.corner_radius,
                            p.corner_shape,
                            p.opacity,
                        ] {
                            hash_f32(&mut h, v);
                        }
                        h.write_u8(u8::from(p.grayscale));
                        hash_corner_mask(&mut h, &p.corner_mask);
                    }
                }
            }
            PrimitiveBatch::Paths(r) => {
                for p in &scene.paths[r.clone()] {
                    if p.raster_bounds().intersects(&read) {
                        h.write_u8(9);
                        hash_bounds_scaled(&mut h, &p.bounds);
                        hash_bounds_scaled(&mut h, &p.content_mask.bounds);
                        hash_corner_mask(&mut h, &p.corner_mask);
                        p.color.hash_bits(&mut h);
                        h.write_usize(p.vertices.len());
                        for v in &p.vertices {
                            for f in [v.xy_position.x.0, v.xy_position.y.0, v.st_position.x, v.st_position.y] {
                                hash_f32(&mut h, f);
                            }
                        }
                    }
                }
            }
            PrimitiveBatch::Meshes(r) => {
                for p in &scene.meshes[r.clone()] {
                    if p.raster_bounds().intersects(&read) {
                        h.write_u8(10);
                        h.write_u64(p.mesh.id().0);
                        hash_bounds_scaled(&mut h, &p.bounds);
                        hash_bounds_scaled(&mut h, &p.content_mask.bounds);
                        hash_transform(&mut h, &p.transform);
                        hash_f32(&mut h, p.opacity);
                        hash_corner_mask(&mut h, &p.corner_mask);
                    }
                }
            }
            PrimitiveBatch::Surfaces(r) => {
                if scene.surfaces[r.clone()].iter().any(|p| clipped(&p.bounds, &p.content_mask).intersects(&read)) {
                    return None;
                }
            }
            PrimitiveBatch::Particles(r) => {
                if scene.particles[r.clone()].iter().any(|p| clipped(&p.bounds, &p.content_mask).intersects(&read)) {
                    return None;
                }
            }
            PrimitiveBatch::Terrains(r) => {
                if scene.terrains[r.clone()].iter().any(|p| clipped(&p.bounds, &p.content_mask).intersects(&read)) {
                    return None;
                }
            }
            PrimitiveBatch::PassStages(r) => {
                if scene.pass_stages[r.clone()].iter().any(|p| clipped(&p.bounds, &p.content_mask).intersects(&read)) {
                    return None;
                }
            }
            // [cell] 贴边流光逐帧在变：碰到取样区即不缓存
            PrimitiveBatch::EdgeAuras(r) => {
                if scene.edge_auras[r.clone()].iter().any(|p| clipped(&p.bounds, &p.content_mask).intersects(&read)) {
                    return None;
                }
            }
            // [cell] 粉尘溶解逐帧在变：碰到取样区即不缓存
            PrimitiveBatch::Dusts(r) => {
                if scene.dusts[r.clone()].iter().any(|p| clipped(&p.bounds, &p.content_mask).intersects(&read)) {
                    return None;
                }
            }
            PrimitiveBatch::Fxs(r) => {
                if scene.fxs[r.clone()].iter().any(|p| clipped(&p.bounds, &p.content_mask).intersects(&read)) {
                    return None;
                }
            }
            PrimitiveBatch::BackdropBlurs(r) => {
                if scene.backdrop_blurs[r.clone()].iter().any(|p| p.bounds.intersect(&p.content_mask.bounds).intersects(&read)) {
                    return None;
                }
            }
        }
    }
    // 组首所在批里排在组首前面的几枚模糊已合成进帧：碰到取样区即不缓存
    if let (PrimitiveBatch::BackdropBlurs(r), Some(&(leader, _))) = (&batches[at], group.first())
        && scene.backdrop_blurs[r.start..leader].iter().any(|p| p.bounds.intersect(&p.content_mask.bounds).intersects(&read))
    {
        return None;
    }
    Some(h.finish())
}

/// 直角：叠着的渐进层只认直角，圆角卡的角上逐层取样与方差和不等价
fn square(b: &BackdropBlur) -> bool {
    let r = b.corner_radii;
    r.top_left.0 == 0.0 && r.top_right.0 == 0.0 && r.bottom_left.0 == 0.0 && r.bottom_right.0 == 0.0
}

/// 一批图元写帧的覆盖区，与 scene 排序用的同一份：阴影走 Shadow::coverage，Path 与网走 raster_bounds，其余是裁后的 bounds
fn push_coverage(scene: &Scene, batch: &PrimitiveBatch, out: &mut Vec<Bounds<ScaledPixels>>) {
    let clipped = |b: &Bounds<ScaledPixels>, m: &ContentMask<ScaledPixels>| b.intersect(&m.bounds);
    match batch {
        PrimitiveBatch::Shadows(r) => out.extend(scene.shadows[r.clone()].iter().map(|p| p.coverage())),
        PrimitiveBatch::Quads(r) => out.extend(scene.quads[r.clone()].iter().map(|p| clipped(&p.bounds, &p.content_mask))),
        PrimitiveBatch::Paths(r) => out.extend(scene.paths[r.clone()].iter().map(|p| p.raster_bounds())),
        PrimitiveBatch::Underlines(r) => out.extend(scene.underlines[r.clone()].iter().map(|p| clipped(&p.bounds, &p.content_mask))),
        PrimitiveBatch::MonochromeSprites { range, .. } => {
            out.extend(scene.monochrome_sprites[range.clone()].iter().map(|p| clipped(&p.bounds, &p.content_mask)))
        }
        PrimitiveBatch::SubpixelSprites { range, .. } => {
            out.extend(scene.subpixel_sprites[range.clone()].iter().map(|p| clipped(&p.bounds, &p.content_mask)))
        }
        PrimitiveBatch::PolychromeSprites { range, .. } => {
            out.extend(scene.polychrome_sprites[range.clone()].iter().map(|p| clipped(&p.bounds, &p.content_mask)))
        }
        PrimitiveBatch::Surfaces(r) => out.extend(scene.surfaces[r.clone()].iter().map(|p| clipped(&p.bounds, &p.content_mask))),
        PrimitiveBatch::GlassLights(r) => out.extend(scene.glass_lights[r.clone()].iter().map(|p| clipped(&p.bounds, &p.content_mask))),
        PrimitiveBatch::Meshes(r) => out.extend(scene.meshes[r.clone()].iter().map(|p| p.raster_bounds())),
        PrimitiveBatch::Particles(r) => out.extend(scene.particles[r.clone()].iter().map(|p| clipped(&p.bounds, &p.content_mask))),
        PrimitiveBatch::Terrains(r) => out.extend(scene.terrains[r.clone()].iter().map(|p| clipped(&p.bounds, &p.content_mask))),
        PrimitiveBatch::PassStages(r) => out.extend(scene.pass_stages[r.clone()].iter().map(|p| clipped(&p.bounds, &p.content_mask))),
        PrimitiveBatch::EdgeAuras(r) => out.extend(scene.edge_auras[r.clone()].iter().map(|p| clipped(&p.bounds, &p.content_mask))),
        PrimitiveBatch::Dusts(r) => out.extend(scene.dusts[r.clone()].iter().map(|p| clipped(&p.bounds, &p.content_mask))),
        // [bees] 像素图的覆盖区取仿射后的轴对齐包围盒，偏大不偏小
        PrimitiveBatch::PixelImages(r) => out.extend(scene.pixel_images[r.clone()].iter().map(|p| clipped(&p.bounds, &p.content_mask))),
        // [bees] 特效的覆盖区取画的四边形仿射后的轴对齐包围盒；快照不写帧，算进去只会偏保守
        PrimitiveBatch::Fxs(r) => out.extend(scene.fxs[r.clone()].iter().map(|p| clipped(&p.bounds, &p.content_mask))),
        PrimitiveBatch::BackdropBlurs(_) => {}
    }
}

/// 降采样倍数 d（2 的幂，≤ 32）：让 σ / d ≤ 4（Retina 2x 下大 σ 仍将高斯半径封顶在 12 taps 内）
fn downsample_factor(sigma: f32) -> f32 {
    let mut d = 1.0;
    while sigma / d > 4.0 && d < 32.0 {
        d *= 2.0;
    }
    d
}

/// 离屏几趟的管线：不混合（整块覆写 scratch）
fn build_pass_pipeline_state(
    device: &metal::DeviceRef,
    library: &metal::LibraryRef,
    fragment_fn_name: &str,
) -> metal::RenderPipelineState {
    let vertex_fn = library
        .get_function("backdrop_blur_pass_vertex", None)
        .expect("error locating vertex function");
    let fragment_fn = library
        .get_function(fragment_fn_name, None)
        .expect("error locating fragment function");
    let descriptor = metal::RenderPipelineDescriptor::new();
    descriptor.set_label(fragment_fn_name);
    descriptor.set_vertex_function(Some(vertex_fn.as_ref()));
    descriptor.set_fragment_function(Some(fragment_fn.as_ref()));
    let attachment = descriptor.color_attachments().object_at(0).unwrap();
    attachment.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
    attachment.set_blending_enabled(false);
    device
        .new_render_pipeline_state(&descriptor)
        .expect("could not create render pipeline state")
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Corners, Hsla, Quad, white};

    fn px(v: f32) -> ScaledPixels {
        ScaledPixels(v)
    }

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<ScaledPixels> {
        Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) }
    }

    fn quad(bounds: Bounds<ScaledPixels>, color: Hsla) -> Quad {
        Quad {
            bounds,
            content_mask: ContentMask { bounds: rect(0., 0., 64., 64.) },
            background: color.into(),
            ..Default::default()
        }
    }

    /// 左白右黑的帧上盖一条横贯的模糊带：带内的黑白交界被糊成灰，带外原样、远离交界处不变
    #[test]
    fn blurs_what_was_painted_below() {
        let mut scene = Scene::default();
        scene.insert_primitive(quad(rect(0., 0., 32., 64.), white()));
        scene.insert_primitive(quad(rect(32., 0., 32., 64.), Hsla { h: 0., s: 0., l: 0., a: 1. }));
        scene.insert_primitive(BackdropBlur {
            blur_radius: px(4.),
            bounds: rect(0., 16., 64., 32.),
            content_mask: ContentMask { bounds: rect(0., 0., 64., 64.) },
            corner_radii: Corners::default(),
            ..Default::default()
        });
        scene.finish();

        let mut renderer = MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())));
        let image = renderer.render_scene_to_image(&scene, size(DevicePixels(64), DevicePixels(64))).unwrap();
        let luma = |x, y| image.get_pixel(x, y).0[0];

        assert_eq!(luma(31, 4), 255, "outside the blur band the edge stays sharp");
        assert_eq!(luma(32, 4), 0);
        let (l, r) = (luma(30, 32), luma(33, 32));
        assert!(l < 250 && l > 128, "left of the edge turns light grey, got {l}");
        assert!(r > 5 && r < 128, "right of the edge turns dark grey, got {r}");
        assert!(luma(2, 32) > 250 && luma(61, 32) < 5, "far from the edge stays put");
    }

    /// [bees] 跨帧缓存：同一渲染器连画三帧。底下没变的第二帧命中、像素与第一帧逐个相同；
    /// 第三帧把交界挪开，模糊必须重糊（缓存的键认得出），带内跟着新交界走，不留上一帧的灰
    #[test]
    fn cache_reuses_unchanged_and_redoes_changed() {
        let frame = |edge: f32| {
            let mut scene = Scene::default();
            scene.insert_primitive(quad(rect(0., 0., edge, 64.), white()));
            scene.insert_primitive(quad(rect(edge, 0., 64. - edge, 64.), Hsla { h: 0., s: 0., l: 0., a: 1. }));
            scene.insert_primitive(BackdropBlur {
                blur_radius: px(4.),
                bounds: rect(0., 16., 64., 32.),
                content_mask: ContentMask { bounds: rect(0., 0., 64., 64.) },
                corner_radii: Corners::default(),
                opacity: 1.,
                ..Default::default()
            });
            scene.finish();
            scene
        };
        let mut renderer = MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())));
        let full = size(DevicePixels(64), DevicePixels(64));
        let first = renderer.render_scene_to_image(&frame(32.), full).unwrap();
        let again = renderer.render_scene_to_image(&frame(32.), full).unwrap();
        assert_eq!(first.as_raw(), again.as_raw(), "底下没变：命中缓存，逐像素相同");
        let moved = renderer.render_scene_to_image(&frame(16.), full).unwrap();
        let luma = |img: &image::RgbaImage, x, y| img.get_pixel(x, y).0[0];
        // 交界挪到 16：原交界 32 处现在远离交界，糊完是纯黑；若误用缓存会是灰
        assert!(luma(&moved, 32, 32) < 5, "挪开交界后原处应是黑，得 {}", luma(&moved, 32, 32));
        let (l, r) = (luma(&moved, 14, 32), luma(&moved, 17, 32));
        assert!(l < 250 && l > 128 && r > 5 && r < 128, "新交界处糊成灰：{l} / {r}");
    }

    /// 大 σ 走降采样（d = 8）：交界两侧对称地糊成中灰，带外仍锐利
    #[test]
    fn large_sigma_goes_through_downsampling() {
        let mut scene = Scene::default();
        scene.insert_primitive(quad(rect(0., 0., 32., 64.), white()));
        scene.insert_primitive(quad(rect(32., 0., 32., 64.), Hsla { h: 0., s: 0., l: 0., a: 1. }));
        scene.insert_primitive(BackdropBlur {
            blur_radius: px(24.),
            bounds: rect(0., 16., 64., 32.),
            content_mask: ContentMask { bounds: rect(0., 0., 64., 64.) },
            ..Default::default()
        });
        scene.finish();

        let mut renderer = MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())));
        let image = renderer.render_scene_to_image(&scene, size(DevicePixels(64), DevicePixels(64))).unwrap();
        let luma = |x, y| image.get_pixel(x, y).0[0] as i32;
        assert_eq!(luma(31, 4), 255);
        let (l, r) = (luma(28, 32), luma(35, 32));
        assert!((100..230).contains(&l) && (25..155).contains(&r), "grey across the edge, got {l} / {r}");
        assert!((l + r - 255).abs() < 40, "symmetric around the edge, got {l} / {r}");
    }

    /// 材质纪元：先画、与带不相交却在 3σ 内的白块要被糊进带顶；后画、落在 3σ 内的白块不许糊进带底
    #[test]
    fn captures_everything_before_and_nothing_after() {
        let black = Hsla { h: 0., s: 0., l: 0., a: 1. };
        let mut scene = Scene::default();
        scene.insert_primitive(quad(rect(0., 0., 64., 64.), black));
        // 同位叠两层，把上面白块的画序抬到带之上：只按相交排序时，它会在模糊取样之后才画
        scene.insert_primitive(quad(rect(0., 0., 32., 16.), black));
        scene.insert_primitive(quad(rect(0., 0., 32., 16.), white()));
        scene.insert_primitive(BackdropBlur {
            blur_radius: px(4.),
            bounds: rect(0., 18., 64., 28.),
            content_mask: ContentMask { bounds: rect(0., 0., 64., 64.) },
            ..Default::default()
        });
        // 带下 2px 的白块：只按相交排序时，它与带同序而先画，会被糊进带底
        scene.insert_primitive(quad(rect(0., 48., 32., 16.), white()));
        scene.finish();

        let mut renderer = MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())));
        let image = renderer.render_scene_to_image(&scene, size(DevicePixels(64), DevicePixels(64))).unwrap();
        let luma = |x, y| image.get_pixel(x, y).0[0];
        let top = luma(8, 18);
        assert!(top > 30, "the white block painted before bleeds into the top of the band, got {top}");
        let bottom = luma(8, 45);
        assert!(bottom < 5, "the white block painted after stays out of the band, got {bottom}");
        assert_eq!(luma(8, 50), 255, "the block painted after is drawn on top, sharp");
    }

    /// 元素透明度：opacity 0.5 时，交界处的值落在清晰与全糊的正中
    #[test]
    fn opacity_scales_the_blur() {
        let render = |opacity: f32| {
            let mut scene = Scene::default();
            scene.insert_primitive(quad(rect(0., 0., 32., 64.), white()));
            scene.insert_primitive(quad(rect(32., 0., 32., 64.), Hsla { h: 0., s: 0., l: 0., a: 1. }));
            scene.insert_primitive(BackdropBlur {
                blur_radius: px(4.),
                bounds: rect(0., 16., 64., 32.),
                content_mask: ContentMask { bounds: rect(0., 0., 64., 64.) },
                opacity,
                ..Default::default()
            });
            scene.finish();
            let mut renderer = MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())));
            renderer.render_scene_to_image(&scene, size(DevicePixels(64), DevicePixels(64))).unwrap()
        };
        let (full, half) = (render(1.), render(0.5));
        let luma = |image: &RgbaImage, x, y| image.get_pixel(x, y).0[0] as i32;
        let (f, h) = (luma(&full, 33, 32), luma(&half, 33, 32));
        assert!(f > 5, "full opacity blurs white across the edge, got {f}");
        assert!((2 * h - f).abs() <= 4, "half opacity sits halfway between sharp (0) and blurred ({f}), got {h}");
    }

    /// 预乘合成：左白右空（透明，同视频透孔）的帧上盖模糊，空处仍透明，交界处是预乘的半透白
    #[test]
    fn transparent_backdrop_stays_transparent() {
        let mut scene = Scene::default();
        scene.insert_primitive(quad(rect(0., 0., 32., 64.), white()));
        scene.insert_primitive(BackdropBlur {
            blur_radius: px(4.),
            bounds: rect(0., 16., 64., 32.),
            content_mask: ContentMask { bounds: rect(0., 0., 64., 64.) },
            ..Default::default()
        });
        scene.finish();

        let mut renderer = MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())));
        // 透明清屏 (0,0,0,0)：与 destination-out 擦出的透孔同值
        renderer.update_transparency(true);
        let image = renderer.render_scene_to_image(&scene, size(DevicePixels(64), DevicePixels(64))).unwrap();
        let alpha = |x, y| image.get_pixel(x, y).0[3] as i32;
        assert!(alpha(61, 32) < 5, "far into the transparent half the blur adds no ink, got {}", alpha(61, 32));
        let [r, _, _, a] = image.get_pixel(33, 32).0.map(i32::from);
        assert!(a > 5 && a < 250, "next to the edge the blur is translucent, got alpha {a}");
        assert!((r - a).abs() <= 3, "white bleeding into the hole stays premultiplied, got {r} / {a}");
        assert_eq!(alpha(2, 32), 255, "the opaque half stays opaque");
    }

    /// 平滑角：同一半径下，Figma 平滑角（0.6）比圆弧更早离开上边，上边离角约一个半径处的像素少盖一截模糊；
    /// 上边中段两者同值。像素位置与覆盖率由 geometry::corner::smooth_rect 的曲线离线算出（r = 32，128 见方）
    #[test]
    fn smooth_corners_follow_the_figma_outline() {
        let full = rect(0., 0., 128., 128.);
        let render = |corner_smoothing: f32| {
            let mut scene = Scene::default();
            let mask = ContentMask { bounds: full };
            // 顶上两行黑、其余白：上边的模糊值是灰，与清晰的黑分得开
            let black = Hsla { h: 0., s: 0., l: 0., a: 1. };
            scene.insert_primitive(Quad { content_mask: mask, ..quad(rect(0., 0., 128., 2.), black) });
            scene.insert_primitive(Quad { content_mask: mask, ..quad(rect(0., 2., 128., 126.), white()) });
            scene.insert_primitive(BackdropBlur {
                blur_radius: px(4.),
                bounds: full,
                content_mask: mask,
                corner_radii: Corners::all(px(32.)),
                corner_smoothing,
                ..Default::default()
            });
            scene.finish();
            let mut renderer = MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())));
            renderer.render_scene_to_image(&scene, size(DevicePixels(128), DevicePixels(128))).unwrap()
        };
        let (arc, smooth) = (render(0.), render(0.6));
        let luma = |image: &RgbaImage, x, y| image.get_pixel(x, y).0[0] as i32;
        // (30, 0) 的覆盖率：圆弧 0.96、平滑角 0.59
        let (a, s) = (luma(&arc, 30, 0), luma(&smooth, 30, 0));
        assert!(a > 40, "the arc covers the top edge one radius from the corner, got {a}");
        assert!(a - s > 12, "the smooth corner leaves the edge earlier, got arc {a} / smooth {s}");
        assert!((luma(&arc, 64, 0) - luma(&smooth, 64, 0)).abs() <= 2, "mid edge is the same for both");
        assert_eq!(luma(&smooth, 0, 0), 0, "the corner itself stays sharp black");
    }

    /// 淡出遮罩：fade_from 0 → fade_to 1 时，带顶全糊、带底几乎不糊
    #[test]
    fn fade_mask_runs_top_to_bottom() {
        let mut scene = Scene::default();
        scene.insert_primitive(quad(rect(0., 0., 32., 64.), white()));
        scene.insert_primitive(quad(rect(32., 0., 32., 64.), Hsla { h: 0., s: 0., l: 0., a: 1. }));
        scene.insert_primitive(BackdropBlur {
            blur_radius: px(4.),
            bounds: rect(0., 0., 64., 64.),
            content_mask: ContentMask { bounds: rect(0., 0., 64., 64.) },
            fade_from: 0.,
            fade_to: 1.,
            ..Default::default()
        });
        scene.finish();

        let mut renderer = MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())));
        let image = renderer.render_scene_to_image(&scene, size(DevicePixels(64), DevicePixels(64))).unwrap();
        let top = image.get_pixel(33, 2).0[0];
        let bottom = image.get_pixel(33, 62).0[0];
        assert!(top > bottom + 20, "top blurred ({top}) more than bottom ({bottom})");
        assert!(bottom < 8, "bottom nearly untouched, got {bottom}");
    }
}
