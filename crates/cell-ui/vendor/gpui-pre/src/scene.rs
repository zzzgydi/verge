//! [INPUT]: 依赖 [cell] 窗口提交的逻辑图元与设备像素覆盖区。
//! [OUTPUT]: 提供 Scene 排序、批次、Path 的离屏整像素覆盖区、BackdropBlur（带元素透明度、平滑角、[bees] 与 Quad 同义的 corner-shape 与提饱和）的材质纪元、GlassLight 参数与 PaintGlassLight 高光图元、MeshData 三角网与 PaintMesh 图元、[bees] ParticleBurst 粒子爆与 PaintParticles 图元（含 SEED_PIXEL / THINK_PIXEL 播种与思考方像素常量）、[bees] Terrain 地形参数与 PaintTerrain 图元、[bees] PassStage 通行证舞台参数与 PaintPassStage 图元、[bees] PaintPixelImage 像素化图片图元与其纯函数（transform_magnification、pixel_cell_texels、pixel_cell_span，带单测）、[bees] FxMode、Fx、PaintFx 与 FxUniform 牌的特效图元（版本光、溶解与快照、计分火焰、PrismSweep 棱镜扫光、GlyphField 硬件字符场、DreamBubble 梦幻泡影）、[cell] EdgeAura 贴边流光参数与 PaintEdgeAura 图元、[cell] DustId、DustToken、DustMode、DustUniform 与 PaintDust GPU 截帧与无状态实例粉尘溶解图元、本帧是否透出原生视频底层；
//!           [bees] Quad、Shadow、Underline、三种 Sprite、Surface、BackdropBlur、PaintGlassLight、PaintMesh 与 Path 末尾的 corner_mask（圆角内容遮罩，只在 macOS 与 Windows 存在）；[bees] MonochromeSprite 的 blur（> 0 高斯 σ，< 0 粒子凝聚成字打包参数，0 原路；占原 pad 位，三平台同布局）。
//! [POS]: 绘制调度真相。阴影按实体覆盖区（Shadow::coverage，[bees] Metal 的模糊分组共用）、路径与三角网按 MSAA 覆盖区排次序，不改轮廓与渐变坐标。BackdropBlur 开一个材质纪元：先画的一律在它之前，后画的一律在它之后；[bees] 读帧的 PaintFx（多彩、负片）与快照以及 [cell] PaintDust::Capture 同样开纪元，其余特效与 PaintDust::Draw 是普通图元。PaintGlassLight、PaintMesh、PaintParticles、PaintTerrain、PaintPassStage、PaintPixelImage、[cell] PaintEdgeAura 与 [cell] PaintDust::Draw 是普通图元，按 BoundsTree 排序、可合批，不开纪元。[bees] Meshes、Particles、Terrains、PassStages、PixelImages、Fxs、[cell] EdgeAuras 与 [cell] Dusts 八种批次在 macOS 与 Windows 发出（Metal 与 DirectX 各有管线），Linux 跳过。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md
//!
//! 材质纪元（order_base、max_order、start_material_epoch 与带 bounds 的 layer_stack）移植自
//! AprilNEA/gpui-alloy 的 GPUI-007（Apache-2.0，https://github.com/AprilNEA/gpui-alloy/blob/main/ALLOY.md），已按本补丁改写。

// todo("windows"): remove
#![cfg_attr(windows, allow(dead_code))]

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    AtlasTextureId, AtlasTile, Background, Bounds, ContentMask, CornerMask, Corners, Edges, Hsla, Pixels,
    Point, Radians, ScaledPixels, Size, bounds_tree::BoundsTree, point,
};
use std::{
    fmt::Debug,
    iter::Peekable,
    ops::{Add, Range, Sub},
    slice,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

#[allow(non_camel_case_types, unused)]
#[expect(missing_docs)]
pub type PathVertex_ScaledPixels = PathVertex<ScaledPixels>;

#[expect(missing_docs)]
pub type DrawOrder = u32;

/// A boolean stored as a `u32` so that GPU-facing structs contain no
/// compiler-inserted padding bytes, which would be undefined behavior to
/// reinterpret as `&[u8]` when writing instance buffers. Guaranteed to be
/// `0` or `1` by construction; shaders read it as a `u32`/`uint`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct PaddedBool32(u32);

impl From<bool> for PaddedBool32 {
    fn from(value: bool) -> Self {
        PaddedBool32(value as u32)
    }
}

#[derive(Default)]
#[expect(missing_docs)]
pub struct Scene {
    pub(crate) paint_operations: Vec<PaintOperation>,
    primitive_bounds: BoundsTree<ScaledPixels>,
    // [cell] 层带 bounds：材质纪元清空 BoundsTree 后，按 bounds 给仍开着的层重算画序
    layer_stack: Vec<(Bounds<ScaledPixels>, DrawOrder)>,
    // [cell] 本纪元的画序基与全场已发出的最大画序
    order_base: DrawOrder,
    max_order: DrawOrder,
    pub shadows: Vec<Shadow>,
    pub quads: Vec<Quad>,
    pub paths: Vec<Path<ScaledPixels>>,
    pub underlines: Vec<Underline>,
    pub monochrome_sprites: Vec<MonochromeSprite>,
    pub subpixel_sprites: Vec<SubpixelSprite>,
    pub polychrome_sprites: Vec<PolychromeSprite>,
    pub surfaces: Vec<PaintSurface>,
    // [cell] backdrop 模糊：只在 macOS 进批次（Metal 实现），别的平台照常收下、不画
    pub backdrop_blurs: Vec<BackdropBlur>,
    // [cell] 磨砂玻璃高光：同上，只在 macOS 进批次
    pub glass_lights: Vec<PaintGlassLight>,
    // [cell] 留在 GPU 上的三角网：[bees] 在 macOS 与 Windows 进批次；Linux 由 Window::paint_mesh 转成 Path，不进这里
    pub meshes: Vec<PaintMesh>,
    // [bees] GPU 粒子：在 macOS 与 Windows 进批次；Linux 由 Window::paint_particles 在 CPU 上近似成 Path，不进这里
    pub particles: Vec<PaintParticles>,
    // [bees] 等高线地形飞越：在 macOS 与 Windows 进批次；Linux 不收，Window::paint_terrain 什么也不画
    pub terrains: Vec<PaintTerrain>,
    // [bees] 通行证舞台：在 macOS 与 Windows 进批次；Linux 不收，Window::paint_pass_stage 什么也不画
    pub pass_stages: Vec<PaintPassStage>,
    // [bees] 像素化图片：在 macOS 与 Windows 进批次；Linux 由 Window::paint_pixel_image 退回普通图片，不进这里
    pub pixel_images: Vec<PaintPixelImage>,
    // [bees] 牌的特效（版本光、溶解、计分火焰）：在 macOS 与 Windows 进批次；Linux 不收，Window::paint_fx 什么也不画
    pub fxs: Vec<PaintFx>,
    // [cell] 贴边流光：在 macOS 与 Windows 进批次；Linux 不收，Window::paint_edge_aura 什么也不画
    pub edge_auras: Vec<PaintEdgeAura>,
    // [cell] 粉尘溶解（截帧 + 无状态解析式实例粒）：在 macOS 与 Windows 进批次；Linux 不收
    pub dusts: Vec<PaintDust>,
}

#[expect(missing_docs)]
impl Scene {
    pub fn clear(&mut self) {
        self.paint_operations.clear();
        self.primitive_bounds.clear();
        self.layer_stack.clear();
        self.order_base = 0;
        self.max_order = 0;
        self.paths.clear();
        self.shadows.clear();
        self.quads.clear();
        self.underlines.clear();
        self.monochrome_sprites.clear();
        self.subpixel_sprites.clear();
        self.polychrome_sprites.clear();
        self.surfaces.clear();
        self.backdrop_blurs.clear();
        self.glass_lights.clear();
        self.meshes.clear();
        self.particles.clear();
        self.terrains.clear();
        self.pass_stages.clear();
        self.pixel_images.clear();
        self.fxs.clear();
        self.edge_auras.clear();
        self.dusts.clear();
    }

    pub fn len(&self) -> usize {
        self.paint_operations.len()
    }

    pub fn push_layer(&mut self, bounds: Bounds<ScaledPixels>) {
        let order = self.insert_bounds(bounds);
        self.layer_stack.push((bounds, order));
        self.paint_operations
            .push(PaintOperation::StartLayer(bounds));
    }

    pub fn pop_layer(&mut self) {
        self.layer_stack.pop();
        self.paint_operations.push(PaintOperation::EndLayer);
    }

    /// [cell] 本纪元内按覆盖区取画序：与它相交的最大画序 + 1，再加纪元基
    fn insert_bounds(&mut self, bounds: Bounds<ScaledPixels>) -> DrawOrder {
        let order = self.order_base + self.primitive_bounds.insert(bounds);
        self.max_order = self.max_order.max(order);
        order
    }

    /// [cell] 材质纪元：BackdropBlur 取样的是 bounds 外扩 3σ 的帧，BoundsTree 只看相交，
    /// 先画而不相交的图元可能排到它之后（取样时还没画），后画而落在外扩区的图元可能排到它之前（被糊进去）。
    /// 纪元把它放在已发出的一切之后、并让此后的一切排在它之后；仍开着的层按 bounds 在新纪元里重算画序。
    fn start_material_epoch(&mut self) -> DrawOrder {
        self.order_base = self.max_order + 1;
        self.max_order = self.order_base;
        self.primitive_bounds.clear();
        for (bounds, order) in &mut self.layer_stack {
            *order = self.order_base + self.primitive_bounds.insert(*bounds);
            self.max_order = self.max_order.max(*order);
        }
        self.order_base
    }

    pub fn insert_primitive(&mut self, primitive: impl Into<Primitive>) {
        let mut primitive = primitive.into();
        // [cell] 排序看实际覆盖区，不把内影的孔 / 外影的实体误当绘制区。
        // 路径的 MSAA 覆盖可能只落在像素的一角，合成和排序必须认同一批整像素。
        let clipped_bounds = match &primitive {
            Primitive::Shadow(shadow) => shadow.coverage(),
            Primitive::Path(path) => path.raster_bounds(),
            Primitive::Mesh(mesh) => mesh.raster_bounds(),
            _ => primitive.bounds().intersect(&primitive.content_mask().bounds),
        };

        if clipped_bounds.is_empty() {
            return;
        }

        // [cell] BackdropBlur 不进 BoundsTree，开一个材质纪元（层里也一样：材质切开仍开着的层）
        // [bees] 读帧的特效（多彩、负片）与快照、[cell] 粉尘截帧同理：取样时先画的都已在帧上，后画的都不进来
        let order = match &primitive {
            Primitive::BackdropBlur(_) => self.start_material_epoch(),
            Primitive::Fx(fx) if fx.fx.mode.opens_epoch() => self.start_material_epoch(),
            Primitive::Dust(dust) if dust.mode == DustMode::Capture => self.start_material_epoch(),
            _ => self
                .layer_stack
                .last()
                .map(|(_, order)| *order)
                .unwrap_or_else(|| self.insert_bounds(clipped_bounds)),
        };
        match &mut primitive {
            Primitive::Shadow(shadow) => {
                shadow.order = order;
                self.shadows.push(*shadow);
            }
            Primitive::Quad(quad) => {
                quad.order = order;
                self.quads.push(*quad);
            }
            Primitive::Path(path) => {
                path.order = order;
                path.id = PathId(self.paths.len());
                self.paths.push(path.clone());
            }
            Primitive::Underline(underline) => {
                underline.order = order;
                self.underlines.push(*underline);
            }
            Primitive::MonochromeSprite(sprite) => {
                sprite.order = order;
                self.monochrome_sprites.push(*sprite);
            }
            Primitive::SubpixelSprite(sprite) => {
                sprite.order = order;
                self.subpixel_sprites.push(*sprite);
            }
            Primitive::PolychromeSprite(sprite) => {
                sprite.order = order;
                self.polychrome_sprites.push(*sprite);
            }
            Primitive::Surface(surface) => {
                surface.order = order;
                self.surfaces.push(surface.clone());
            }
            Primitive::BackdropBlur(blur) => {
                blur.order = order;
                self.backdrop_blurs.push(*blur);
            }
            Primitive::GlassLight(light) => {
                light.order = order;
                self.glass_lights.push(*light);
            }
            Primitive::Mesh(mesh) => {
                mesh.order = order;
                self.meshes.push(mesh.clone());
            }
            Primitive::Particles(particles) => {
                particles.order = order;
                self.particles.push(particles.clone());
            }
            Primitive::Terrain(terrain) => {
                terrain.order = order;
                self.terrains.push(*terrain);
            }
            Primitive::PassStage(stage) => {
                stage.order = order;
                self.pass_stages.push(*stage);
            }
            Primitive::PixelImage(image) => {
                image.order = order;
                self.pixel_images.push(*image);
            }
            Primitive::Fx(fx) => {
                fx.order = order;
                self.fxs.push(*fx);
            }
            Primitive::EdgeAura(aura) => {
                aura.order = order;
                self.edge_auras.push(*aura);
            }
            Primitive::Dust(dust) => {
                dust.order = order;
                self.dusts.push(dust.clone());
            }
        }
        self.paint_operations
            .push(PaintOperation::Primitive(primitive));
    }

    pub fn replay(&mut self, range: Range<usize>, prev_scene: &Scene) {
        for operation in &prev_scene.paint_operations[range] {
            match operation {
                PaintOperation::Primitive(primitive) => self.insert_primitive(primitive.clone()),
                PaintOperation::StartLayer(bounds) => self.push_layer(*bounds),
                PaintOperation::EndLayer => self.pop_layer(),
            }
        }
    }

    pub fn finish(&mut self) {
        self.shadows.sort_by_key(|shadow| shadow.order);
        self.quads.sort_by_key(|quad| quad.order);
        self.paths.sort_by_key(|path| path.order);
        self.underlines.sort_by_key(|underline| underline.order);
        self.monochrome_sprites
            .sort_by_key(|sprite| (sprite.order, sprite.tile.tile_id));
        self.subpixel_sprites
            .sort_by_key(|sprite| (sprite.order, sprite.tile.tile_id));
        self.polychrome_sprites
            .sort_by_key(|sprite| (sprite.order, sprite.tile.tile_id));
        self.surfaces.sort_by_key(|surface| surface.order);
        self.backdrop_blurs.sort_by_key(|blur| blur.order);
        self.glass_lights.sort_by_key(|light| light.order);
        // [cell] 稳定排序：同一层里同序的网保持发出的先后
        self.meshes.sort_by_key(|mesh| mesh.order);
        // [bees] 稳定排序：同序的粒子爆保持发出的先后
        self.particles.sort_by_key(|particles| particles.order);
        self.terrains.sort_by_key(|terrain| terrain.order);
        self.pass_stages.sort_by_key(|stage| stage.order);
        // [bees] 稳定排序：同序的像素图保持发出的先后
        self.pixel_images.sort_by_key(|image| image.order);
        // [bees] 稳定排序：同序的特效保持发出的先后
        self.fxs.sort_by_key(|fx| fx.order);
        // [cell] 稳定排序：同序的贴边流光与粉尘保持发出的先后
        self.edge_auras.sort_by_key(|aura| aura.order);
        self.dusts.sort_by_key(|dust| dust.order);
    }

    /// [bees] 本帧是否包含需要透出原生底层（视频或原生 WebView 门户）的透孔图元；渲染器据此切透明合成并与系统合成器同步呈现。
    pub fn has_underlay(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            self.surfaces.iter().any(|surface| surface.image_buffer.is_none())
        }
        #[cfg(target_os = "windows")]
        {
            !self.surfaces.is_empty()
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            false
        }
    }

    /// [cell] 本帧是否透出原生视频底层；渲染器据此让窗口层透明并与 CA 事务同步呈现。
    #[cfg(target_os = "macos")]
    pub fn has_video_underlay(&self) -> bool {
        self.has_underlay()
    }

    #[cfg_attr(
        all(
            any(target_os = "linux", target_os = "freebsd"),
            not(any(feature = "x11", feature = "wayland"))
        ),
        allow(dead_code)
    )]
    pub fn batches(&self) -> impl Iterator<Item = PrimitiveBatch> + '_ {
        BatchIterator {
            shadows_start: 0,
            shadows_iter: self.shadows.iter().peekable(),
            quads_start: 0,
            quads_iter: self.quads.iter().peekable(),
            paths_start: 0,
            paths_iter: self.paths.iter().peekable(),
            underlines_start: 0,
            underlines_iter: self.underlines.iter().peekable(),
            monochrome_sprites_start: 0,
            monochrome_sprites_iter: self.monochrome_sprites.iter().peekable(),
            subpixel_sprites_start: 0,
            subpixel_sprites_iter: self.subpixel_sprites.iter().peekable(),
            polychrome_sprites_start: 0,
            polychrome_sprites_iter: self.polychrome_sprites.iter().peekable(),
            surfaces_start: 0,
            surfaces_iter: self.surfaces.iter().peekable(),
            backdrop_blurs_start: 0,
            backdrop_blurs_iter: self.backdrop_blurs.iter().peekable(),
            glass_lights_start: 0,
            glass_lights_iter: self.glass_lights.iter().peekable(),
            meshes_start: 0,
            meshes_iter: self.meshes.iter().peekable(),
            particles_start: 0,
            particles_iter: self.particles.iter().peekable(),
            terrains_start: 0,
            terrains_iter: self.terrains.iter().peekable(),
            pass_stages_start: 0,
            pass_stages_iter: self.pass_stages.iter().peekable(),
            pixel_images_start: 0,
            pixel_images_iter: self.pixel_images.iter().peekable(),
            fxs_start: 0,
            fxs_iter: self.fxs.iter().peekable(),
            edge_auras_start: 0,
            edge_auras_iter: self.edge_auras.iter().peekable(),
            dusts_start: 0,
            dusts_iter: self.dusts.iter().peekable(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Default)]
#[cfg_attr(
    all(
        any(target_os = "linux", target_os = "freebsd"),
        not(any(feature = "x11", feature = "wayland"))
    ),
    allow(dead_code)
)]
pub(crate) enum PrimitiveKind {
    Shadow,
    #[default]
    Quad,
    Path,
    Underline,
    MonochromeSprite,
    SubpixelSprite,
    PolychromeSprite,
    Surface,
    BackdropBlur,
    GlassLight,
    Mesh,
    Particles,
    Terrain,
    PassStage,
    PixelImage,
    Fx,
    EdgeAura,
    Dust,
}

pub(crate) enum PaintOperation {
    Primitive(Primitive),
    StartLayer(Bounds<ScaledPixels>),
    EndLayer,
}

#[derive(Clone)]
#[expect(missing_docs)]
pub enum Primitive {
    Shadow(Shadow),
    Quad(Quad),
    Path(Path<ScaledPixels>),
    Underline(Underline),
    MonochromeSprite(MonochromeSprite),
    SubpixelSprite(SubpixelSprite),
    PolychromeSprite(PolychromeSprite),
    Surface(PaintSurface),
    BackdropBlur(BackdropBlur),
    GlassLight(PaintGlassLight),
    Mesh(PaintMesh),
    Particles(PaintParticles),
    Terrain(PaintTerrain),
    PassStage(PaintPassStage),
    PixelImage(PaintPixelImage),
    Fx(PaintFx),
    EdgeAura(PaintEdgeAura),
    Dust(PaintDust),
}

#[expect(missing_docs)]
impl Primitive {
    pub fn bounds(&self) -> &Bounds<ScaledPixels> {
        match self {
            Primitive::Shadow(shadow) => &shadow.bounds,
            Primitive::Quad(quad) => &quad.bounds,
            Primitive::Path(path) => &path.bounds,
            Primitive::Underline(underline) => &underline.bounds,
            Primitive::MonochromeSprite(sprite) => &sprite.bounds,
            Primitive::SubpixelSprite(sprite) => &sprite.bounds,
            Primitive::PolychromeSprite(sprite) => &sprite.bounds,
            Primitive::Surface(surface) => &surface.bounds,
            Primitive::BackdropBlur(blur) => &blur.bounds,
            Primitive::GlassLight(light) => &light.bounds,
            Primitive::Mesh(mesh) => &mesh.bounds,
            Primitive::Particles(particles) => &particles.bounds,
            Primitive::Terrain(terrain) => &terrain.bounds,
            Primitive::PassStage(stage) => &stage.bounds,
            Primitive::PixelImage(image) => &image.bounds,
            Primitive::Fx(fx) => &fx.bounds,
            Primitive::EdgeAura(aura) => &aura.bounds,
            Primitive::Dust(dust) => &dust.bounds,
        }
    }

    pub fn content_mask(&self) -> &ContentMask<ScaledPixels> {
        match self {
            Primitive::Shadow(shadow) => &shadow.content_mask,
            Primitive::Quad(quad) => &quad.content_mask,
            Primitive::Path(path) => &path.content_mask,
            Primitive::Underline(underline) => &underline.content_mask,
            Primitive::MonochromeSprite(sprite) => &sprite.content_mask,
            Primitive::SubpixelSprite(sprite) => &sprite.content_mask,
            Primitive::PolychromeSprite(sprite) => &sprite.content_mask,
            Primitive::Surface(surface) => &surface.content_mask,
            Primitive::BackdropBlur(blur) => &blur.content_mask,
            Primitive::GlassLight(light) => &light.content_mask,
            Primitive::Mesh(mesh) => &mesh.content_mask,
            Primitive::Particles(particles) => &particles.content_mask,
            Primitive::Terrain(terrain) => &terrain.content_mask,
            Primitive::PassStage(stage) => &stage.content_mask,
            Primitive::PixelImage(image) => &image.content_mask,
            Primitive::Fx(fx) => &fx.content_mask,
            Primitive::EdgeAura(aura) => &aura.content_mask,
            Primitive::Dust(dust) => &dust.content_mask,
        }
    }
}

#[cfg_attr(
    all(
        any(target_os = "linux", target_os = "freebsd"),
        not(any(feature = "x11", feature = "wayland"))
    ),
    allow(dead_code)
)]
struct BatchIterator<'a> {
    shadows_start: usize,
    shadows_iter: Peekable<slice::Iter<'a, Shadow>>,
    quads_start: usize,
    quads_iter: Peekable<slice::Iter<'a, Quad>>,
    paths_start: usize,
    paths_iter: Peekable<slice::Iter<'a, Path<ScaledPixels>>>,
    underlines_start: usize,
    underlines_iter: Peekable<slice::Iter<'a, Underline>>,
    monochrome_sprites_start: usize,
    monochrome_sprites_iter: Peekable<slice::Iter<'a, MonochromeSprite>>,
    subpixel_sprites_start: usize,
    subpixel_sprites_iter: Peekable<slice::Iter<'a, SubpixelSprite>>,
    polychrome_sprites_start: usize,
    polychrome_sprites_iter: Peekable<slice::Iter<'a, PolychromeSprite>>,
    surfaces_start: usize,
    surfaces_iter: Peekable<slice::Iter<'a, PaintSurface>>,
    backdrop_blurs_start: usize,
    backdrop_blurs_iter: Peekable<slice::Iter<'a, BackdropBlur>>,
    glass_lights_start: usize,
    glass_lights_iter: Peekable<slice::Iter<'a, PaintGlassLight>>,
    meshes_start: usize,
    meshes_iter: Peekable<slice::Iter<'a, PaintMesh>>,
    particles_start: usize,
    particles_iter: Peekable<slice::Iter<'a, PaintParticles>>,
    terrains_start: usize,
    terrains_iter: Peekable<slice::Iter<'a, PaintTerrain>>,
    pass_stages_start: usize,
    pass_stages_iter: Peekable<slice::Iter<'a, PaintPassStage>>,
    pixel_images_start: usize,
    pixel_images_iter: Peekable<slice::Iter<'a, PaintPixelImage>>,
    fxs_start: usize,
    fxs_iter: Peekable<slice::Iter<'a, PaintFx>>,
    edge_auras_start: usize,
    edge_auras_iter: Peekable<slice::Iter<'a, PaintEdgeAura>>,
    dusts_start: usize,
    dusts_iter: Peekable<slice::Iter<'a, PaintDust>>,
}

impl<'a> Iterator for BatchIterator<'a> {
    type Item = PrimitiveBatch;

    fn next(&mut self) -> Option<Self::Item> {
        let mut orders_and_kinds = [
            (
                self.shadows_iter.peek().map(|s| s.order),
                PrimitiveKind::Shadow,
            ),
            (self.quads_iter.peek().map(|q| q.order), PrimitiveKind::Quad),
            (self.paths_iter.peek().map(|q| q.order), PrimitiveKind::Path),
            (
                self.underlines_iter.peek().map(|u| u.order),
                PrimitiveKind::Underline,
            ),
            (
                self.monochrome_sprites_iter.peek().map(|s| s.order),
                PrimitiveKind::MonochromeSprite,
            ),
            (
                self.subpixel_sprites_iter.peek().map(|s| s.order),
                PrimitiveKind::SubpixelSprite,
            ),
            (
                self.polychrome_sprites_iter.peek().map(|s| s.order),
                PrimitiveKind::PolychromeSprite,
            ),
            (
                self.surfaces_iter.peek().map(|s| s.order),
                PrimitiveKind::Surface,
            ),
            (
                self.backdrop_blurs_iter.peek().map(|b| b.order),
                PrimitiveKind::BackdropBlur,
            ),
            (
                self.glass_lights_iter.peek().map(|l| l.order),
                PrimitiveKind::GlassLight,
            ),
            (
                self.meshes_iter.peek().map(|m| m.order),
                PrimitiveKind::Mesh,
            ),
            (
                self.particles_iter.peek().map(|p| p.order),
                PrimitiveKind::Particles,
            ),
            (
                self.terrains_iter.peek().map(|t| t.order),
                PrimitiveKind::Terrain,
            ),
            (
                self.pass_stages_iter.peek().map(|t| t.order),
                PrimitiveKind::PassStage,
            ),
            (
                self.pixel_images_iter.peek().map(|i| i.order),
                PrimitiveKind::PixelImage,
            ),
            (
                self.fxs_iter.peek().map(|f| f.order),
                PrimitiveKind::Fx,
            ),
            (
                self.edge_auras_iter.peek().map(|a| a.order),
                PrimitiveKind::EdgeAura,
            ),
            (
                self.dusts_iter.peek().map(|d| d.order),
                PrimitiveKind::Dust,
            ),
        ];
        orders_and_kinds.sort_by_key(|(order, kind)| (order.unwrap_or(u32::MAX), *kind));

        let first = orders_and_kinds[0];
        let second = orders_and_kinds[1];
        let (batch_kind, max_order_and_kind) = if first.0.is_some() {
            (first.1, (second.0.unwrap_or(u32::MAX), second.1))
        } else {
            return None;
        };

        match batch_kind {
            PrimitiveKind::Shadow => {
                let shadows_start = self.shadows_start;
                let mut shadows_end = shadows_start + 1;
                self.shadows_iter.next();
                while self
                    .shadows_iter
                    .next_if(|shadow| (shadow.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    shadows_end += 1;
                }
                self.shadows_start = shadows_end;
                Some(PrimitiveBatch::Shadows(shadows_start..shadows_end))
            }
            PrimitiveKind::Quad => {
                let quads_start = self.quads_start;
                let mut quads_end = quads_start + 1;
                self.quads_iter.next();
                while self
                    .quads_iter
                    .next_if(|quad| (quad.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    quads_end += 1;
                }
                self.quads_start = quads_end;
                Some(PrimitiveBatch::Quads(quads_start..quads_end))
            }
            PrimitiveKind::Path => {
                let paths_start = self.paths_start;
                let mut paths_end = paths_start + 1;
                self.paths_iter.next();
                while self
                    .paths_iter
                    .next_if(|path| (path.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    paths_end += 1;
                }
                self.paths_start = paths_end;
                Some(PrimitiveBatch::Paths(paths_start..paths_end))
            }
            PrimitiveKind::Underline => {
                let underlines_start = self.underlines_start;
                let mut underlines_end = underlines_start + 1;
                self.underlines_iter.next();
                while self
                    .underlines_iter
                    .next_if(|underline| (underline.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    underlines_end += 1;
                }
                self.underlines_start = underlines_end;
                Some(PrimitiveBatch::Underlines(underlines_start..underlines_end))
            }
            PrimitiveKind::MonochromeSprite => {
                let texture_id = self.monochrome_sprites_iter.peek().unwrap().tile.texture_id;
                let sprites_start = self.monochrome_sprites_start;
                let mut sprites_end = sprites_start + 1;
                self.monochrome_sprites_iter.next();
                while self
                    .monochrome_sprites_iter
                    .next_if(|sprite| {
                        (sprite.order, batch_kind) < max_order_and_kind
                            && sprite.tile.texture_id == texture_id
                    })
                    .is_some()
                {
                    sprites_end += 1;
                }
                self.monochrome_sprites_start = sprites_end;
                Some(PrimitiveBatch::MonochromeSprites {
                    texture_id,
                    range: sprites_start..sprites_end,
                })
            }
            PrimitiveKind::SubpixelSprite => {
                let texture_id = self.subpixel_sprites_iter.peek().unwrap().tile.texture_id;
                let sprites_start = self.subpixel_sprites_start;
                let mut sprites_end = sprites_start + 1;
                self.subpixel_sprites_iter.next();
                while self
                    .subpixel_sprites_iter
                    .next_if(|sprite| {
                        (sprite.order, batch_kind) < max_order_and_kind
                            && sprite.tile.texture_id == texture_id
                    })
                    .is_some()
                {
                    sprites_end += 1;
                }
                self.subpixel_sprites_start = sprites_end;
                Some(PrimitiveBatch::SubpixelSprites {
                    texture_id,
                    range: sprites_start..sprites_end,
                })
            }
            PrimitiveKind::PolychromeSprite => {
                let texture_id = self.polychrome_sprites_iter.peek().unwrap().tile.texture_id;
                let sprites_start = self.polychrome_sprites_start;
                let mut sprites_end = sprites_start + 1;
                self.polychrome_sprites_iter.next();
                while self
                    .polychrome_sprites_iter
                    .next_if(|sprite| {
                        (sprite.order, batch_kind) < max_order_and_kind
                            && sprite.tile.texture_id == texture_id
                    })
                    .is_some()
                {
                    sprites_end += 1;
                }
                self.polychrome_sprites_start = sprites_end;
                Some(PrimitiveBatch::PolychromeSprites {
                    texture_id,
                    range: sprites_start..sprites_end,
                })
            }
            PrimitiveKind::Surface => {
                let surfaces_start = self.surfaces_start;
                let mut surfaces_end = surfaces_start + 1;
                self.surfaces_iter.next();
                while self
                    .surfaces_iter
                    .next_if(|surface| (surface.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    surfaces_end += 1;
                }
                self.surfaces_start = surfaces_end;
                Some(PrimitiveBatch::Surfaces(surfaces_start..surfaces_end))
            }
            // [cell] 一枚一批：每枚都读它之前已画好的帧，不能与同类合批；Metal 与 DirectX 之外跳过。
            // [bees] 合趟不在这里：Metal 渲染器按取样区与其间的覆盖区把几枚编成一组（metal_renderer/backdrop_blur.rs）
            PrimitiveKind::BackdropBlur => {
                let start = self.backdrop_blurs_start;
                self.backdrop_blurs_iter.next();
                self.backdrop_blurs_start = start + 1;
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                return Some(PrimitiveBatch::BackdropBlurs(start..start + 1));
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                return self.next();
            }
            // [cell] 同序相邻的高光合成一批（各枚只加光、互不读帧）；Metal 与 DirectX 之外跳过
            PrimitiveKind::GlassLight => {
                let start = self.glass_lights_start;
                let mut end = start + 1;
                self.glass_lights_iter.next();
                while self
                    .glass_lights_iter
                    .next_if(|light| (light.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    end += 1;
                }
                self.glass_lights_start = end;
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                return Some(PrimitiveBatch::GlassLights(start..end));
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                return self.next();
            }
            // [cell] 序区间里没有别的图元插进来的网合成一批，共用一次 MSAA 中间纹理；[bees] macOS 与 Windows 之外跳过
            PrimitiveKind::Mesh => {
                let start = self.meshes_start;
                let mut end = start + 1;
                self.meshes_iter.next();
                while self
                    .meshes_iter
                    .next_if(|mesh| (mesh.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    end += 1;
                }
                self.meshes_start = end;
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                return Some(PrimitiveBatch::Meshes(start..end));
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                return self.next();
            }
            // [bees] 同序相邻的粒子爆合成一批（各爆只往帧上叠色、互不读帧）；macOS 与 Windows 之外跳过
            PrimitiveKind::Particles => {
                let start = self.particles_start;
                let mut end = start + 1;
                self.particles_iter.next();
                while self
                    .particles_iter
                    .next_if(|particles| (particles.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    end += 1;
                }
                self.particles_start = end;
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                return Some(PrimitiveBatch::Particles(start..end));
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                return self.next();
            }
            // [bees] 同序相邻的地形合成一批（各自直接画在帧上、互不读帧）；macOS 与 Windows 之外跳过
            PrimitiveKind::Terrain => {
                let start = self.terrains_start;
                let mut end = start + 1;
                self.terrains_iter.next();
                while self
                    .terrains_iter
                    .next_if(|terrain| (terrain.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    end += 1;
                }
                self.terrains_start = end;
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                return Some(PrimitiveBatch::Terrains(start..end));
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                return self.next();
            }
            // [bees] 同序相邻的通行证舞台合成一批（各自直接画在帧上、互不读帧）；macOS 与 Windows 之外跳过
            PrimitiveKind::PassStage => {
                let start = self.pass_stages_start;
                let mut end = start + 1;
                self.pass_stages_iter.next();
                while self
                    .pass_stages_iter
                    .next_if(|stage| (stage.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    end += 1;
                }
                self.pass_stages_start = end;
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                return Some(PrimitiveBatch::PassStages(start..end));
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                return self.next();
            }
            // [bees] 同序相邻的像素图合成一批（各自直接画在帧上、互不读帧；渲染器逐枚换图集纹理）；macOS 与 Windows 之外跳过
            PrimitiveKind::PixelImage => {
                let start = self.pixel_images_start;
                let mut end = start + 1;
                self.pixel_images_iter.next();
                while self
                    .pixel_images_iter
                    .next_if(|image| (image.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    end += 1;
                }
                self.pixel_images_start = end;
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                return Some(PrimitiveBatch::PixelImages(start..end));
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                return self.next();
            }
            // [bees] 同序相邻的特效合成一批；渲染器逐枚画，读帧与快照的那几枚在自己之前取样（纪元保证之前的都已在帧上）；macOS 与 Windows 之外跳过
            PrimitiveKind::Fx => {
                let start = self.fxs_start;
                let mut end = start + 1;
                self.fxs_iter.next();
                while self
                    .fxs_iter
                    .next_if(|fx| (fx.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    end += 1;
                }
                self.fxs_start = end;
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                return Some(PrimitiveBatch::Fxs(start..end));
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                return self.next();
            }
            // [cell] 同序相邻的贴边流光合成一批（各自直接画在帧上、互不读帧）；macOS 与 Windows 之外跳过
            PrimitiveKind::EdgeAura => {
                let start = self.edge_auras_start;
                let mut end = start + 1;
                self.edge_auras_iter.next();
                while self
                    .edge_auras_iter
                    .next_if(|aura| (aura.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    end += 1;
                }
                self.edge_auras_start = end;
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                return Some(PrimitiveBatch::EdgeAuras(start..end));
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                return self.next();
            }
            // [cell] 同序相邻的粉尘合成一批；Capture 先 blit 帧上局部区域（纪元保证先画的都在帧上），Draw 无状态实例粒绘制；macOS 与 Windows 之外跳过
            PrimitiveKind::Dust => {
                let start = self.dusts_start;
                let mut end = start + 1;
                self.dusts_iter.next();
                while self
                    .dusts_iter
                    .next_if(|dust| (dust.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    end += 1;
                }
                self.dusts_start = end;
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                return Some(PrimitiveBatch::Dusts(start..end));
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                return self.next();
            }
        }
    }
}

// [bees] Clone：Metal 渲染器先收齐一帧的批次，模糊分组要往后看
#[derive(Debug, Clone)]
#[cfg_attr(
    all(
        any(target_os = "linux", target_os = "freebsd"),
        not(any(feature = "x11", feature = "wayland"))
    ),
    allow(dead_code)
)]
#[allow(missing_docs)]
pub enum PrimitiveBatch {
    Shadows(Range<usize>),
    Quads(Range<usize>),
    Paths(Range<usize>),
    Underlines(Range<usize>),
    MonochromeSprites {
        texture_id: AtlasTextureId,
        range: Range<usize>,
    },
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    SubpixelSprites {
        texture_id: AtlasTextureId,
        range: Range<usize>,
    },
    PolychromeSprites {
        texture_id: AtlasTextureId,
        range: Range<usize>,
    },
    Surfaces(Range<usize>),
    /// [cell] Metal 与 [bees] DirectX 实现；wgpu 的 match 不必认它
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    BackdropBlurs(Range<usize>),
    /// [cell] Metal 与 [bees] DirectX 实现；wgpu 的 match 不必认它
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    GlassLights(Range<usize>),
    /// [cell] Metal 与 DirectX 实现（[bees] Windows 管线在 gpui-pre-windows）；wgpu 的 match 不必认它
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    Meshes(Range<usize>),
    /// [bees] Metal 与 DirectX 实现；wgpu 的 match 不必认它
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    Particles(Range<usize>),
    /// [bees] Metal 与 DirectX 实现；wgpu 的 match 不必认它
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    Terrains(Range<usize>),
    /// [bees] Metal 与 DirectX 实现；wgpu 的 match 不必认它
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    PassStages(Range<usize>),
    /// [bees] Metal 与 DirectX 实现；wgpu 的 match 不必认它
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    PixelImages(Range<usize>),
    /// [bees] Metal 与 DirectX 实现；wgpu 的 match 不必认它
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    Fxs(Range<usize>),
    /// [cell] Metal 与 DirectX 实现；wgpu 的 match 不必认它
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    EdgeAuras(Range<usize>),
    /// [cell] Metal 与 DirectX 实现；wgpu 的 match 不必认它
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    Dusts(Range<usize>),
}

impl PrimitiveBatch {
    #[expect(missing_docs)]
    pub fn label(&self) -> String {
        match self {
            Self::Shadows(range) => format!("shadows ({})", range.len()),
            Self::Quads(range) => format!("quads ({})", range.len()),
            Self::Paths(range) => format!("paths ({})", range.len()),
            Self::Underlines(range) => format!("underlines ({})", range.len()),
            Self::MonochromeSprites { texture_id, range } => {
                format!(
                    "monochrome sprites ({}) on atlas {}",
                    range.len(),
                    texture_id.index
                )
            }
            Self::SubpixelSprites { texture_id, range } => {
                format!(
                    "subpixel sprites ({}) on atlas {}",
                    range.len(),
                    texture_id.index
                )
            }
            Self::PolychromeSprites { texture_id, range } => {
                format!(
                    "polychrome sprites ({}) on atlas {}",
                    range.len(),
                    texture_id.index
                )
            }
            Self::Surfaces(range) => format!("surfaces ({})", range.len()),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Self::BackdropBlurs(range) => format!("backdrop blurs ({})", range.len()),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Self::GlassLights(range) => format!("glass lights ({})", range.len()),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Self::Meshes(range) => format!("meshes ({})", range.len()),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Self::Particles(range) => format!("particles ({})", range.len()),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Self::Terrains(range) => format!("terrains ({})", range.len()),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Self::PassStages(range) => format!("pass stages ({})", range.len()),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Self::PixelImages(range) => format!("pixel images ({})", range.len()),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Self::Fxs(range) => format!("fxs ({})", range.len()),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Self::EdgeAuras(range) => format!("edge auras ({})", range.len()),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Self::Dusts(range) => format!("dusts ({})", range.len()),
        }
    }
}

#[derive(Default, Debug, Copy, Clone)]
#[repr(C)]
#[expect(missing_docs)]
pub struct Quad {
    pub order: DrawOrder,
    pub border_style: BorderStyle,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub background: Background,
    pub border_color: Hsla,
    pub corner_radii: Corners<ScaledPixels>,
    pub border_widths: Edges<ScaledPixels>,
    /// [cell] CSS `corner-shape: superellipse(K)`；K ≤ 1 是圆角（缺省）。只在 macOS 与 [bees] Windows 存在：
    /// Metal 与 HLSL 的 Quad 都在末尾多这一个 float；wgpu 的着色器按原步长读 Quad 数组，多一个字段就错位
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub corner_shape: f32,
    /// [bees] 圆角内容遮罩（Window::with_corner_mask）：片元按它的 SDF 乘覆盖率，四角全 0 即跳过。
    /// 只在 macOS 与 Windows 存在，排在末尾：wgpu 的着色器按原步长读，多一个字段就错位
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub corner_mask: CornerMask<ScaledPixels>,
}

impl From<Quad> for Primitive {
    fn from(quad: Quad) -> Self {
        Primitive::Quad(quad)
    }
}

#[derive(Debug, Copy, Clone)]
#[repr(C)]
#[expect(missing_docs)]
pub struct Underline {
    pub order: DrawOrder,
    pub pad: u32, // align to 8 bytes
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub thickness: ScaledPixels,
    pub wavy: PaddedBool32,
    /// [bees] 圆角内容遮罩（Window::with_corner_mask）：片元按它的 SDF 乘覆盖率，四角全 0 即跳过。
    /// 只在 macOS 与 Windows 存在，排在末尾：wgpu 的着色器按原步长读，多一个字段就错位
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub corner_mask: CornerMask<ScaledPixels>,
}

impl From<Underline> for Primitive {
    fn from(underline: Underline) -> Self {
        Primitive::Underline(underline)
    }
}

#[derive(Debug, Copy, Clone)]
#[repr(C)]
#[expect(missing_docs)]
pub struct Shadow {
    pub order: DrawOrder,
    pub blur_radius: ScaledPixels,
    pub bounds: Bounds<ScaledPixels>,
    pub corner_radii: Corners<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub element_bounds: Bounds<ScaledPixels>,
    pub element_corner_radii: Corners<ScaledPixels>,
    /// 0 = drop shadow (rendered outside the element), 1 = inset shadow (rendered inside).
    pub inset: u32,
    /// [cell] 占原先的 pad 位（布局不变）：CSS `corner-shape: superellipse(K)`，K ≤ 1 是圆角
    pub corner_shape: f32,
    /// [bees] 圆角内容遮罩（Window::with_corner_mask）：片元按它的 SDF 乘覆盖率，四角全 0 即跳过。
    /// 只在 macOS 与 Windows 存在，排在末尾：wgpu 的着色器按原步长读，多一个字段就错位
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub corner_mask: CornerMask<ScaledPixels>,
}

impl Shadow {
    /// [cell] 裁后的实际覆盖区：外影（inset == 0 或 2 镂空外影）是外扩 3σ 的实体，内影（inset == 1）只落在元素里。
    /// [bees] 排序与 Metal 的模糊分组共用这一条，不各写一份
    pub fn coverage(&self) -> Bounds<ScaledPixels> {
        let bounds = if self.inset == 1 {
            self.element_bounds
        } else {
            self.bounds.dilate((self.blur_radius * 3.).max(ScaledPixels(0.5)))
        };
        bounds.intersect(&self.content_mask.bounds)
    }
}

impl From<Shadow> for Primitive {
    fn from(shadow: Shadow) -> Self {
        Primitive::Shadow(shadow)
    }
}

/// The style of a border.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[repr(C)]
pub enum BorderStyle {
    /// A solid border.
    #[default]
    Solid = 0,
    /// A dashed border.
    Dashed = 1,
}

/// A data type representing a 2 dimensional transformation that can be applied to an element.
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct TransformationMatrix {
    /// 2x2 matrix containing rotation and scale,
    /// stored row-major
    pub rotation_scale: [[f32; 2]; 2],
    /// translation vector
    pub translation: [f32; 2],
}

impl Eq for TransformationMatrix {}

impl TransformationMatrix {
    /// The unit matrix, has no effect.
    pub fn unit() -> Self {
        Self {
            rotation_scale: [[1.0, 0.0], [0.0, 1.0]],
            translation: [0.0, 0.0],
        }
    }

    /// Move the origin by a given point
    pub fn translate(mut self, point: Point<ScaledPixels>) -> Self {
        self.compose(Self {
            rotation_scale: [[1.0, 0.0], [0.0, 1.0]],
            translation: [point.x.0, point.y.0],
        })
    }

    /// Clockwise rotation in radians around the origin
    pub fn rotate(self, angle: Radians) -> Self {
        self.compose(Self {
            rotation_scale: [
                [angle.0.cos(), -angle.0.sin()],
                [angle.0.sin(), angle.0.cos()],
            ],
            translation: [0.0, 0.0],
        })
    }

    /// Scale around the origin
    pub fn scale(self, size: Size<f32>) -> Self {
        self.compose(Self {
            rotation_scale: [[size.width, 0.0], [0.0, size.height]],
            translation: [0.0, 0.0],
        })
    }

    /// Perform matrix multiplication with another transformation
    /// to produce a new transformation that is the result of
    /// applying both transformations: first, `other`, then `self`.
    #[inline]
    pub fn compose(self, other: TransformationMatrix) -> TransformationMatrix {
        if other == Self::unit() {
            return self;
        }
        // Perform matrix multiplication
        TransformationMatrix {
            rotation_scale: [
                [
                    self.rotation_scale[0][0] * other.rotation_scale[0][0]
                        + self.rotation_scale[0][1] * other.rotation_scale[1][0],
                    self.rotation_scale[0][0] * other.rotation_scale[0][1]
                        + self.rotation_scale[0][1] * other.rotation_scale[1][1],
                ],
                [
                    self.rotation_scale[1][0] * other.rotation_scale[0][0]
                        + self.rotation_scale[1][1] * other.rotation_scale[1][0],
                    self.rotation_scale[1][0] * other.rotation_scale[0][1]
                        + self.rotation_scale[1][1] * other.rotation_scale[1][1],
                ],
            ],
            translation: [
                self.translation[0]
                    + self.rotation_scale[0][0] * other.translation[0]
                    + self.rotation_scale[0][1] * other.translation[1],
                self.translation[1]
                    + self.rotation_scale[1][0] * other.translation[0]
                    + self.rotation_scale[1][1] * other.translation[1],
            ],
        }
    }

    /// Apply transformation to a point, mainly useful for debugging
    pub fn apply(&self, point: Point<Pixels>) -> Point<Pixels> {
        let input = [point.x.0, point.y.0];
        let mut output = self.translation;
        for (i, output_cell) in output.iter_mut().enumerate() {
            for (k, input_cell) in input.iter().enumerate() {
                *output_cell += self.rotation_scale[i][k] * *input_cell;
            }
        }
        Point::new(output[0].into(), output[1].into())
    }
}

impl Default for TransformationMatrix {
    fn default() -> Self {
        Self::unit()
    }
}

#[derive(Copy, Clone, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct MonochromeSprite {
    pub order: DrawOrder,
    /// [bees] 占上游 pad 位，布局与字节数完全不变（Linux 的 wgpu 仍按 u32 的 pad 读而不认它）：
    /// > 0 为字形自身高斯 σ（设备像素）；< 0 为粒子凝聚成字打包参数 `-(round(scale*4) + progress)`；0 走原路
    pub blur: f32,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub tile: AtlasTile,
    pub transformation: TransformationMatrix,
    /// [bees] 圆角内容遮罩（Window::with_corner_mask）：片元按它的 SDF 乘覆盖率，四角全 0 即跳过。
    /// 只在 macOS 与 Windows 存在，排在末尾：wgpu 的着色器按原步长读，多一个字段就错位
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub corner_mask: CornerMask<ScaledPixels>,
}

impl From<MonochromeSprite> for Primitive {
    fn from(sprite: MonochromeSprite) -> Self {
        Primitive::MonochromeSprite(sprite)
    }
}

#[derive(Copy, Clone, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct SubpixelSprite {
    pub order: DrawOrder,
    pub pad: u32, // align to 8 bytes
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub tile: AtlasTile,
    pub transformation: TransformationMatrix,
    /// [bees] 圆角内容遮罩（Window::with_corner_mask）：片元按它的 SDF 乘覆盖率，四角全 0 即跳过。
    /// 只在 macOS 与 Windows 存在，排在末尾：wgpu 的着色器按原步长读，多一个字段就错位
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub corner_mask: CornerMask<ScaledPixels>,
}

impl From<SubpixelSprite> for Primitive {
    fn from(sprite: SubpixelSprite) -> Self {
        Primitive::SubpixelSprite(sprite)
    }
}

#[derive(Copy, Clone, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct PolychromeSprite {
    pub order: DrawOrder,
    /// [cell] 占原先的 pad 位（布局不变）：图片裁进同一种角，K ≤ 1 是圆角
    pub corner_shape: f32,
    pub grayscale: PaddedBool32,
    pub opacity: f32,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub corner_radii: Corners<ScaledPixels>,
    pub tile: AtlasTile,
    /// [bees] 圆角内容遮罩（Window::with_corner_mask）：片元按它的 SDF 乘覆盖率，四角全 0 即跳过。
    /// 只在 macOS 与 Windows 存在，排在末尾：wgpu 的着色器按原步长读，多一个字段就错位
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub corner_mask: CornerMask<ScaledPixels>,
}

impl From<PolychromeSprite> for Primitive {
    fn from(sprite: PolychromeSprite) -> Self {
        Primitive::PolychromeSprite(sprite)
    }
}

#[derive(Clone, Debug)]
#[allow(missing_docs)]
pub struct PaintSurface {
    pub order: DrawOrder,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    /// [cell] None 是原生视频底层的透孔：按圆角覆盖率擦薄已画内容，露出窗口视图之下的系统视频层。
    #[cfg(target_os = "macos")]
    pub image_buffer: Option<core_video::pixel_buffer::CVPixelBuffer>,
    // [cell] Surface 独立携带绘制状态，不能假设父 Div 的样式会进入视频片元。
    pub corner_radii: Corners<ScaledPixels>,
    /// [bees] 自身角形（CSS superellipse K，<= 1 为圆弧，2.0 为 squircle），供透孔片元与 Quad 共享同一超椭圆曲线。
    pub corner_shape: f32,
    pub opacity: f32,
    pub uv_transform: [f32; 6],
    pub yuv_rows: [[f32; 4]; 3],
    /// [bees] 圆角内容遮罩（Window::with_corner_mask）：片元按它的 SDF 乘覆盖率，四角全 0 即跳过。
    /// 只在 macOS 与 Windows 存在，排在末尾：wgpu 的着色器按原步长读，多一个字段就错位
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub corner_mask: CornerMask<ScaledPixels>,
}

impl From<PaintSurface> for Primitive {
    fn from(surface: PaintSurface) -> Self {
        Primitive::Surface(surface)
    }
}

/// [cell] 一块 backdrop 模糊（CSS `backdrop-filter: blur(σ)` 的同义）：把它之前已画进帧的
/// 内容按高斯 σ = `blur_radius` 糊开，裁进 `bounds` 的圆角矩形（`corner_smoothing` > 0 时是 Figma 平滑角，
/// 与 cell-ui 的 geometry::corner::smooth_rect 同形），再乘一道竖向淡出遮罩——
/// 遮罩在 `bounds` 高的 `fade_from` 处为 1、`fade_to` 处为 0（smoothstep），两数相等即不淡。
/// 整块再乘元素透明度 `opacity`：淡入淡出时模糊与色层同步变薄。
/// `saturation` 是亮度保持的提饱和（Rec.709 亮度权重，1 = 不变）：线性矩阵与高斯可交换，合成时施加于糊开的结果。
/// Metal 与 [bees] DirectX 渲染器画它；wgpu 丢弃。
/// [cell] Web 液态玻璃光学与材质参数（逐式移植 cell-ui/web glass-optics.ts + glass.tsx + glass.css）。
/// 随 [`BackdropBlur`] 同趟合成，在 GPU 片元里实时算出物理折射位移、倒角反光蒙版、三层体色、鼠标追光与 1px 切面环绕边。
/// `enabled == 0.0` 时走原有纯模糊合成路径，零额外开销。
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct LiquidGlass {
    /// > 0.5 启用液态玻璃完整光学着色；0.0 走原有纯模糊合成
    pub enabled: f32,
    /// 折射弯曲系数（逻辑像素：胶囊 10.0、36px 圆钮 8.0、大卡 14.0）
    pub bend: f32,
    /// 倒角深度（逻辑像素：胶囊 10.0、圆钮 8.0、大卡 12.0；片元内按 min(bevel, min(w,h)*0.36) 钳位）
    pub bevel: f32,
    /// 指针反光角（弧度，默认 30°；悬停时 atan2(spot_x - 0.5, 0.5 - spot_y)）
    pub angle: f32,
    /// 指针高光归一化落点 (x, y)（默认 (0.72, -0.16)）
    pub spot: [f32; 2],
    /// 对角扫光带位置（默认 1.28，对应 CSS --glass-light: 128%）
    pub light_pos: f32,
    /// 1px 切面环绕边逻辑宽度（默认 1.0）
    pub hairline: f32,
    /// 顶部线性渐变起点色 --glass-high（非预乘 sRGB RGBA 0..1）
    pub high: [f32; 4],
    /// 底部线性渐变终点色 --glass-tint（非预乘 sRGB RGBA 0..1）
    pub tint: [f32; 4],
    /// 底缘与倒角暗面色 --glass-edge（非预乘 sRGB RGBA 0..1）
    pub edge: [f32; 4],
    /// 倒角高光与反光射线色 --glass-ray（非预乘 sRGB RGBA 0..1）
    pub ray: [f32; 4],
    /// 顶部环境天光反射色 --glass-reflection（非预乘 sRGB RGBA 0..1，即 --azure）
    pub reflection: [f32; 4],
    /// 逻辑像素到设备像素的缩放比（由 Window::paint_liquid_glass 自动填充）
    pub scale_factor: f32,
}

impl Default for LiquidGlass {
    fn default() -> Self {
        Self {
            enabled: 0.0,
            bend: 10.0,
            bevel: 10.0,
            angle: 30.0_f32.to_radians(),
            spot: [0.72, -0.16],
            light_pos: 1.28,
            hairline: 1.0,
            high: [0.0; 4],
            tint: [0.0; 4],
            edge: [0.0; 4],
            ray: [0.0; 4],
            reflection: [0.0; 4],
            scale_factor: 1.0,
        }
    }
}

/// [cell] backdrop 模糊图元（Metal 与 DirectX 渲染器支持，含可选 Web 液态玻璃光学与材质合成）。
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct BackdropBlur {
    /// 画序，由 Scene 填
    pub order: DrawOrder,
    /// 高斯的 σ（设备像素）
    pub blur_radius: ScaledPixels,
    /// 模糊区
    pub bounds: Bounds<ScaledPixels>,
    /// 当前裁剪
    pub content_mask: ContentMask<ScaledPixels>,
    /// 模糊区的四角圆角
    pub corner_radii: Corners<ScaledPixels>,
    /// 遮罩为 1 的位置（占 bounds 高的比例，自上而下）
    pub fade_from: f32,
    /// 遮罩为 0 的位置
    pub fade_to: f32,
    /// 元素透明度（0..1），合成时乘进覆盖率
    pub opacity: f32,
    /// Figma corner smoothing（0..1）：0 是圆弧，> 0 时 corner_radii 是平滑角的半径
    pub corner_smoothing: f32,
    /// 饱和度倍数：1 不变，> 1 提饱和（CSS `saturate()` 的同义）
    pub saturation: f32,
    /// [bees] CSS `corner-shape: superellipse(K)`，与 Quad 的 corner_shape 同义：K > 1 时角走 Quad 同一个
    /// 超椭圆 SDF，corner_radii 是 CSS 半径，压过 corner_smoothing。于是模糊与它之上的面同一条轮廓、同一道抗锯齿
    pub corner_shape: f32,
    /// [cell] Web 液态玻璃光学与材质参数（enabled == 0.0 时保持原有纯磨砂路径）
    pub liquid: LiquidGlass,
    /// [bees] 圆角内容遮罩（Window::with_corner_mask）：片元按它的 SDF 乘覆盖率，四角全 0 即跳过。
    /// 只在 macOS 与 Windows 存在，排在末尾：wgpu 的着色器按原步长读，多一个字段就错位
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub corner_mask: CornerMask<ScaledPixels>,
}

// 缺省不透明：opacity 取 0 会让 `..Default::default()` 造出一枚看不见的模糊
impl Default for BackdropBlur {
    fn default() -> Self {
        Self {
            order: 0,
            blur_radius: ScaledPixels::default(),
            bounds: Bounds::default(),
            content_mask: ContentMask::default(),
            corner_radii: Corners::default(),
            fade_from: 0.,
            fade_to: 0.,
            opacity: 1.,
            corner_smoothing: 0.,
            saturation: 1.,
            corner_shape: 0.,
            liquid: LiquidGlass::default(),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            corner_mask: CornerMask::default(),
        }
    }
}

impl From<BackdropBlur> for Primitive {
    fn from(blur: BackdropBlur) -> Self {
        Primitive::BackdropBlur(blur)
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// [cell] 磨砂玻璃高光（Linear 式玻璃的 SDF 高光层）
// 片元逐式移植 iOS cell-ui 的 ccLinearGlassLight（Shaders/CCLinearGlass.metal）：
// 平板加窄倒角，倒角带的法线 → 点光源只算比平面多出的那份、背光一侧弱亮边、整圈发丝、
// 手指光斑与整面 flash。输出预乘白，以 one / one 加法（Plus Lighter）叠在模糊与色层之上。
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// [cell] 高光层的参数。长度与坐标全是逻辑像素，光源与光斑是窗口坐标。
/// 与 iOS ccLinearGlassLight 的对应：bevel.xyz = bevel / tilt / normal_scale，
/// light.xyz = light.x / light.y / light_height，shade = specular / falloff / back_rim / rim，
/// touch = touch.x / touch.y / touch_radius / touch_strength。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GlassLight {
    /// 倒角带宽：轮廓向内这么宽的一圈有倾角
    pub bevel: Pixels,
    /// 轮廓处的最大倾角（法线的横向分量，钳到 0..0.95）
    pub tilt: f32,
    /// 求法线的圆角倍数：法线按放大这么多倍的圆角取，直边与角的交界不起折痕
    pub normal_scale: f32,
    /// 点光源的位置（窗口坐标）
    pub light: Point<Pixels>,
    /// 点光源离面的高
    pub light_height: Pixels,
    /// 镜面峰值
    pub specular: f32,
    /// 镜面衰减指数
    pub falloff: f32,
    /// 背光一侧亮边与迎光一侧之比
    pub back_rim: f32,
    /// 整圈发丝的浓度
    pub rim: f32,
    /// 手指光斑的中心（窗口坐标）
    pub touch: Point<Pixels>,
    /// 手指光斑的半径：内半段满强，外半段淡尽
    pub touch_radius: Pixels,
    /// 手指光斑的强度（0 不画）
    pub touch_strength: f32,
    /// 整面加亮
    pub flash: f32,
    /// 发丝宽
    pub hairline: Pixels,
}

/// [cell] 高光图元：`bounds` 内按圆角（`corner_smoothing` > 0 时是 Figma 平滑角）的形画 [`GlassLight`]，
/// 形的边以同一个 SDF 抗锯齿，整体乘元素透明度 `opacity`。`light` 保持逻辑像素，
/// 渲染器按 `scale_factor` 换成设备像素。Metal 与 [bees] DirectX 渲染器画它；wgpu 丢弃。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaintGlassLight {
    /// 画序，由 Scene 填
    pub order: DrawOrder,
    /// 形的框（设备像素）
    pub bounds: Bounds<ScaledPixels>,
    /// 当前裁剪
    pub content_mask: ContentMask<ScaledPixels>,
    /// 圆角（设备像素）
    pub corner_radius: ScaledPixels,
    /// Figma corner smoothing（0..1）：0 是圆弧
    pub corner_smoothing: f32,
    /// 元素透明度（0..1）
    pub opacity: f32,
    /// 逻辑像素到设备像素的倍数（只用于 `light`）
    pub scale_factor: f32,
    /// 高光参数（逻辑像素）
    pub light: GlassLight,
    /// [bees] 圆角内容遮罩（Window::with_corner_mask）：片元按它的 SDF 乘覆盖率，四角全 0 即跳过。
    /// 只在 macOS 与 Windows 存在，排在末尾：wgpu 的着色器按原步长读，多一个字段就错位
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub corner_mask: CornerMask<ScaledPixels>,
}

impl From<PaintGlassLight> for Primitive {
    fn from(light: PaintGlassLight) -> Self {
        Primitive::GlassLight(light)
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// [cell] 留在 GPU 上的三角网
// MeshData 是不可变的三角网：位置是网内单位，颜色是按顶点给的预乘 RGBA。它以 Arc 共享。
// id 在构造时取自原子计数，进程内不复用。渲染器按 id 缓存缓冲，网不变即不再上传。
// PaintMesh 是网在一帧里的一次绘制：网内单位 → 设备像素的仿射、透明度与裁剪。每帧只换这三样。
//
// 画法与 Path 同一条路：渲染器结束帧上的编码器，在 MSAA 中间纹理（PATH_SAMPLE_COUNT）上光栅化一批网，
// resolve 后把整批的整像素覆盖区以预乘 over 复制回帧。不给帧本身开 MSAA：帧是单采样的 drawable，
// 改它要动每一条管线。一批是 order 区间里没有别的图元插入的一串网，所以复制回帧与画序一致；
// 代价只是每批一次编码器切换。三角形的边与裁剪框都按 MSAA 样本抗锯齿。
// 排序与 Path 同：按裁后向外取整的设备像素覆盖区进 BoundsTree，不开材质纪元。
// 最后一个 Arc 落下后，渲染器在下一帧回收缓冲（缓存条目持 Weak，每帧扫一遍）。
// [bees] Metal 与 DirectX 收 PaintMesh；Linux 的 wgpu 不收：Window::paint_mesh 把三角网按变换转成 Path 发出。
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// [cell] 三角网的稳定 id：构造时取自进程内的原子计数，不复用。渲染器以它为缓存键。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MeshId(pub u64);

impl MeshId {
    fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        MeshId(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// [cell] 不可变的三角网，以 `Arc<MeshData>` 共享。`positions` 是网内单位，`colors` 是逐顶点的
/// 预乘 RGBA（0..1），`indices` 每三个一个三角形。网内的局部包围盒在构造时求一次。
/// 构造放在后台线程上做：校验与包围盒都是 O(n)，绘制时不再重算。
pub struct MeshData {
    id: MeshId,
    positions: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
    bounds: Bounds<f32>,
}

impl MeshData {
    /// 造一张网，取一个新 id。
    ///
    /// # Panics
    /// 顶点数与颜色数不等、索引数不是 3 的倍数、或有索引越界时 panic：越界索引会让 GPU 读到缓冲之外。
    pub fn new(mut positions: Vec<[f32; 2]>, mut colors: Vec<[f32; 4]>, mut indices: Vec<u32>) -> Self {
        // [bees] 网不可变、常驻：倍增留下的余量（至多一半）在这里还掉，常驻的只有真用到的字节。
        // 余量不足四分之一或不到 1024 个元素即不动：每帧现织的小网不多一次 realloc
        fn trim<T>(v: &mut Vec<T>) {
            if v.capacity() > v.len() + v.len() / 4 + 1024 {
                v.shrink_to_fit();
            }
        }
        trim(&mut positions);
        trim(&mut colors);
        trim(&mut indices);
        assert_eq!(positions.len(), colors.len(), "MeshData: 每个顶点一份颜色");
        assert_eq!(indices.len() % 3, 0, "MeshData: 索引数须是 3 的倍数");
        assert!(
            indices.iter().all(|&index| (index as usize) < positions.len()),
            "MeshData: 索引越界"
        );
        let mut corners: Option<([f32; 2], [f32; 2])> = None;
        for &[x, y] in &positions {
            corners = Some(match corners {
                None => ([x, y], [x, y]),
                Some((min, max)) => ([min[0].min(x), min[1].min(y)], [max[0].max(x), max[1].max(y)]),
            });
        }
        let bounds = corners
            .map(|(min, max)| Bounds::from_corners(point(min[0], min[1]), point(max[0], max[1])))
            .unwrap_or_default();
        Self { id: MeshId::next(), positions, colors, indices, bounds }
    }

    /// 稳定 id
    pub fn id(&self) -> MeshId {
        self.id
    }

    /// 顶点位置（网内单位）
    pub fn positions(&self) -> &[[f32; 2]] {
        &self.positions
    }

    /// 逐顶点的预乘 RGBA
    pub fn colors(&self) -> &[[f32; 4]] {
        &self.colors
    }

    /// 三角形索引，每三个一个
    pub fn indices(&self) -> &[u32] {
        &self.indices
    }

    /// 网内单位的局部包围盒
    pub fn bounds(&self) -> Bounds<f32> {
        self.bounds
    }

    /// 没有三角形
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    /// 局部包围盒四角经 `transform` 之后的轴对齐包围盒
    pub fn transformed_bounds(&self, transform: &TransformationMatrix) -> Bounds<ScaledPixels> {
        let [[a, b], [c, d]] = transform.rotation_scale;
        let [tx, ty] = transform.translation;
        let near = self.bounds.origin;
        let far = self.bounds.bottom_right();
        let corners = [(near.x, near.y), (far.x, near.y), (near.x, far.y), (far.x, far.y)]
            .map(|(x, y)| (a * x + b * y + tx, c * x + d * y + ty));
        let (mut min, mut max) = (corners[0], corners[0]);
        for &(x, y) in &corners[1..] {
            min = (min.0.min(x), min.1.min(y));
            max = (max.0.max(x), max.1.max(y));
        }
        Bounds::from_corners(
            point(ScaledPixels(min.0), ScaledPixels(min.1)),
            point(ScaledPixels(max.0), ScaledPixels(max.1)),
        )
    }
}

// 只报 id 与规模：几十万个顶点不进日志
impl Debug for MeshData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MeshData")
            .field("id", &self.id)
            .field("vertices", &self.positions.len())
            .field("triangles", &(self.indices.len() / 3))
            .field("bounds", &self.bounds)
            .finish()
    }
}

/// [cell] 三角网图元：`mesh` 经 `transform`（网内单位 → 设备像素）画出，逐顶点颜色乘 `opacity`，
/// 裁进 `content_mask`。Metal 与 DirectX 渲染器收它；Linux 由 Window::paint_mesh 转成 Path。
#[derive(Clone, Debug)]
pub struct PaintMesh {
    /// 画序，由 Scene 填
    pub order: DrawOrder,
    /// 变换后的轴对齐包围盒（设备像素）
    pub bounds: Bounds<ScaledPixels>,
    /// 当前裁剪（设备像素）
    pub content_mask: ContentMask<ScaledPixels>,
    /// 共享的三角网
    pub mesh: Arc<MeshData>,
    /// 网内单位 → 设备像素（已乘 scale_factor）
    pub transform: TransformationMatrix,
    /// 网的透明度乘元素透明度（0..1）
    pub opacity: f32,
    /// [bees] 圆角内容遮罩（Window::with_corner_mask）：片元按它的 SDF 乘覆盖率，四角全 0 即跳过。
    /// 只在 macOS 与 Windows 存在，排在末尾：wgpu 的着色器按原步长读，多一个字段就错位
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub corner_mask: CornerMask<ScaledPixels>,
}

impl PaintMesh {
    /// 与 [`Path::raster_bounds`] 同义：裁后 MSAA 光栅触及的整像素，排序与复制回帧共用
    pub fn raster_bounds(&self) -> Bounds<ScaledPixels> {
        let bounds = self.bounds.intersect(&self.content_mask.bounds);
        if bounds.is_empty() {
            return bounds;
        }
        Bounds::from_corners(bounds.origin.map(|p| p.floor()), bounds.bottom_right().map(|p| p.ceil()))
    }
}

impl From<PaintMesh> for Primitive {
    fn from(mesh: PaintMesh) -> Self {
        Primitive::Mesh(mesh)
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// [bees] GPU 粒子：一次上传，逐帧只交一个时刻
// ParticleBurst 是不可变的一爆粒子，以 Arc 共享。每粒是一条受阻尼与恒力的光痕：起点、初速、阻尼、
// 恒力加速度（重力或浮力）、生时、寿命、拖尾时长、线宽与尾端线宽比、预乘色与头部辉光。位置不存：
// 顶点着色器按 (时刻 − 生时) 现算 x'' = g − k·x' 的解析解：起点 + 初速 × travel + 恒力 × fall。
// 拖尾是真运动模糊：尾端取「拖尾时长」之前的位置，阻尼让光痕减速时自己收短，恒力让光痕弯成抛物。
// 渲染器按 id 缓存实例缓冲，首见即上传；之后每帧只交仿射、时刻、透明度与裁剪（与 PaintMesh 同一种缓存与回收）。
// PaintParticles 不走 MSAA 中间纹理：光痕的边由片元的软边自己抗锯齿，直接画在帧上。
// 混合两种：Add 是 one / one 加法（暗底上的光），Over 是预乘 over（亮底上的墨与蜜）。
// 包围盒在构造时求一次：每粒一生的轨迹取样外扩线宽与辉光（有恒力时取九点，无恒力时取两端）。排序按它进 BoundsTree，不开纪元。
// Metal 与 DirectX 收 PaintParticles；Linux 的 wgpu 不收：Window::paint_particles 在 CPU 上把活着的光痕近似成细长的 Path。
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// [bees] 粒子爆的稳定 id：构造时取自进程内的原子计数，不复用。渲染器以它为缓存键。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ParticleBurstId(pub u64);

/// [bees] 一粒光痕。五个 float4，与 Metal、HLSL 的 Particle 逐字段同布局（80 字节）。单位是爆内单位与秒
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct Particle {
    /// 起点 x · y · 初速 x · y（单位/秒）
    pub motion: [f32; 4],
    /// 生时 · 寿命 · 拖尾时长 · 线宽（秒 · 秒 · 秒 · 单位）
    pub timing: [f32; 4],
    /// 预乘 RGBA
    pub color: [f32; 4],
    /// 阻尼（1/秒，0 即匀速）· 头部辉光半径（单位）· 辉光强度 · 淡出起点（寿命的分数，0 即缺省 0.55）
    pub shape: [f32; 4],
    /// 恒力加速度 x · y（单位/秒²，y 向下为正）· 形态编号（<=0 传统圆头光痕，1 正立发光方像素，2..=8 正立 5×5 ASCII 微字形中后段蜕变为方像素种，9 播种方像素 SEED_PIXEL，10 思考反向方像素 THINK_PIXEL）· 尾端线宽比（寿命终点的线宽 ÷ 线宽，0 即缺省 1）
    pub force: [f32; 4],
}

impl Particle {
    /// 无恒力、线宽不变：与加恒力之前的光痕逐像素相同
    pub const NO_FORCE: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
    /// 形态编号 9：播种方像素（Agent 正文播种成字）。拖尾封顶 SEED_TRAIL_SIDES 个边长，画成实心方块加残影方块
    pub const SEED_PIXEL: f32 = 9.0;
    /// 形态编号 10：思考反向方像素（出发时为梦幻泡影彩色，飞行中平滑退饱和为 ASCII 山丘灰色）
    pub const THINK_PIXEL: f32 = 10.0;
    /// 播种方像素的拖尾上限（自身边长的倍数）。与 shaders.metal 的 kSeedTrailSides、particles.hlsl 的 SEED_TRAIL_SIDES 同值
    pub const SEED_TRAIL_SIDES: f32 = 4.0;

    /// 生后 `t` 秒的位置（爆内单位）。与 shaders.metal、particles.hlsl 的 particle_at 同式
    pub fn position(&self, t: f32) -> [f32; 2] {
        let (k, f) = (travel(t, self.shape[0]), fall(t, self.shape[0]));
        [
            self.motion[0] + self.motion[2] * k + self.force[0] * f,
            self.motion[1] + self.motion[3] * k + self.force[1] * f,
        ]
    }

    /// 寿命分数 `life` 时的线宽：从线宽线性收到 线宽 × 尾端线宽比
    pub fn width_at(&self, life: f32) -> f32 {
        let end = if self.force[3] > 0.0 { self.force[3] } else { 1.0 };
        self.timing[3] * (1.0 + (end - 1.0) * life.clamp(0.0, 1.0))
    }

    /// 爆内时刻 `time` 的头与尾；不在生时与寿命之间时为 None。播种方像素的尾与着色器同样封顶
    pub fn streak_at(&self, time: f32) -> Option<([f32; 2], [f32; 2], f32)> {
        let t = time - self.timing[0];
        if t < 0.0 || t > self.timing[1] {
            return None;
        }
        let life = t / self.timing[1].max(1e-3);
        let head = self.position(t);
        let mut tail = self.position((t - self.timing[2]).max(0.0));
        let (dx, dy) = (head[0] - tail[0], head[1] - tail[1]);
        let (len, cap) = ((dx * dx + dy * dy).sqrt(), Self::SEED_TRAIL_SIDES * self.width_at(life));
        if (self.force[2] - Self::SEED_PIXEL).abs() < 0.5 && len > cap {
            tail = [head[0] - dx * cap / len, head[1] - dy * cap / len];
        }
        Some((head, tail, life))
    }
}

/// [bees] 阻尼运动走过的「初速倍数」：(1 − e^(−k·t)) / k，k = 0 时退回 t。与 shaders.metal 的 particle_travel 同式
pub fn travel(t: f32, drag: f32) -> f32 {
    if drag > 0.0 { (1.0 - (-drag * t).exp()) / drag } else { t }
}

/// [bees] 阻尼下恒力走过的「加速度倍数」：(t − travel) / k，k 近 0 时退回 t²/2（避开相消）。与 shaders.metal 的 particle_fall 同式
pub fn fall(t: f32, drag: f32) -> f32 {
    if drag > FALL_DRAG_FLOOR { (t - travel(t, drag)) / drag } else { 0.5 * t * t }
}

/// 阻尼低于它时 fall 取无阻尼的 t²/2：f32 下 t − travel 在这里开始相消
const FALL_DRAG_FLOOR: f32 = 1e-3;

/// 有恒力时包围盒沿轨迹取的段数（取段数 + 1 个点）
const BOUNDS_SAMPLES: usize = 8;

/// [bees] 不可变的一爆粒子，以 `Arc<ParticleBurst>` 共享。
pub struct ParticleBurst {
    id: ParticleBurstId,
    particles: Vec<Particle>,
    bounds: Bounds<f32>,
    end: f32,
}

impl ParticleBurst {
    /// 造一爆，取一个新 id；包围盒与熄灭时刻在这里求一次
    pub fn new(particles: Vec<Particle>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let mut corners: Option<([f32; 2], [f32; 2])> = None;
        let mut end = 0f32;
        for p in &particles {
            // 无恒力时轨迹是直线，两端即够；有恒力时轨迹弯，沿寿命取样，取样间的弦差由外扩一并兜住
            let forced = p.force[0] != 0.0 || p.force[1] != 0.0;
            let steps = if forced { BOUNDS_SAMPLES } else { 1 };
            let pad = p.timing[3].max(p.shape[1]) + if forced { 4.0 } else { 1.0 };
            let (mut min, mut max) = ([f32::MAX; 2], [f32::MIN; 2]);
            for i in 0..=steps {
                let [x, y] = p.position(p.timing[1] * i as f32 / steps as f32);
                min = [min[0].min(x), min[1].min(y)];
                max = [max[0].max(x), max[1].max(y)];
            }
            let (min, max) = ([min[0] - pad, min[1] - pad], [max[0] + pad, max[1] + pad]);
            corners = Some(match corners {
                None => (min, max),
                Some((a, b)) => ([a[0].min(min[0]), a[1].min(min[1])], [b[0].max(max[0]), b[1].max(max[1])]),
            });
            end = end.max(p.timing[0] + p.timing[1]);
        }
        let bounds = corners
            .map(|(min, max)| Bounds::from_corners(point(min[0], min[1]), point(max[0], max[1])))
            .unwrap_or_default();
        Self { id: ParticleBurstId(NEXT.fetch_add(1, Ordering::Relaxed)), particles, bounds, end }
    }

    /// 稳定 id
    pub fn id(&self) -> ParticleBurstId {
        self.id
    }

    /// 全部粒子
    pub fn particles(&self) -> &[Particle] {
        &self.particles
    }

    /// 爆内单位的包围盒：每粒一生走过的范围外扩线宽与辉光
    pub fn bounds(&self) -> Bounds<f32> {
        self.bounds
    }

    /// 最后一粒熄灭的爆内时刻（秒）。过了它，调用方即可放下这一爆
    pub fn end(&self) -> f32 {
        self.end
    }
}

impl Debug for ParticleBurst {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ParticleBurst").field("id", &self.id).field("particles", &self.particles.len()).field("end", &self.end).finish()
    }
}

/// [bees] 粒子的混合
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ParticleBlend {
    /// one / one 加法：只加光（暗底）
    #[default]
    Add,
    /// 预乘 over：亮底上也看得见
    Over,
}

/// [bees] 粒子图元：`burst` 经 `transform`（爆内单位 → 设备像素）在爆内时刻 `time` 画出，乘 `opacity`，裁进 `content_mask`。
/// Metal 与 DirectX 渲染器收它；Linux 由 Window::paint_particles 近似成 Path。
#[derive(Clone, Debug)]
pub struct PaintParticles {
    /// 画序，由 Scene 填
    pub order: DrawOrder,
    /// 变换后的轴对齐包围盒（设备像素）
    pub bounds: Bounds<ScaledPixels>,
    /// 当前裁剪（设备像素）
    pub content_mask: ContentMask<ScaledPixels>,
    /// 共享的粒子爆
    pub burst: Arc<ParticleBurst>,
    /// 爆内单位 → 设备像素（已乘 scale_factor）
    pub transform: TransformationMatrix,
    /// 爆内时刻（秒）
    pub time: f32,
    /// 透明度乘元素透明度（0..1）
    pub opacity: f32,
    /// 混合
    pub blend: ParticleBlend,
}

impl From<PaintParticles> for Primitive {
    fn from(particles: PaintParticles) -> Self {
        Primitive::Particles(particles)
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// [bees] 等高线地形飞越：VibeLoft 首页 Topography 的 Metal 移植
// 一张按行实例化的地面网格，顶点着色器现算噪声地貌并投影，片元按逐像素高度画等高线。
// 相机、取景框与网格布局由调用方在 CPU 上算好，整份放进 Terrain，每帧只交这一块参数，没有缓冲要缓存。
// 遮挡不靠深度缓冲：相机偏航恒 0、只朝 +z 看，实例按行从远到近画，近处的地面盖住远处的线（画家算法对高度场严格成立）。
// 所以地面是不透明的：片元把线色合进 ground 底色再整块输出，乘元素透明度后以预乘 over 落帧。
// Metal 与 DirectX 收 PaintTerrain；Linux 的 wgpu 不收，那里只露出宿主的底色。
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// [bees] 一帧地形的全部参数，与 Metal 的 TerrainUniform 逐字段同布局（17 个 16 字节）。
/// 世界坐标以相机所在格为原点；色是 sRGB 编码的 0..1，与帧同一空间
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct Terrain {
    /// 视图投影，列主序（GL 约定：裁剪 z 在 −w..w，渲染器换成 Metal 的 0..w）
    pub view_proj: [[f32; 4]; 4],
    /// 相机位置 xyz · 参考深度（线宽随透视缩放的基准）
    pub eye: [f32; 4],
    /// 相机前向 xyz · 地貌高度倍数
    pub forward: [f32; 4],
    /// 近处压平：起点深度 · 终点深度 · 起点的高度倍数 · 噪声频率
    pub near: [f32; 4],
    /// 地貌形变 xy · 细节强度 · 每单位高度的等高线数
    pub morph: [f32; 4],
    /// 网格原点格 k0 · m0 · 相机所在格 x · z
    pub origin: [i32; 4],
    /// 网格列数 · 行数 · 步长 · 留空
    pub grid: [i32; 4],
    /// 相机格内小数位移 x · z · 格边长 · 线宽（设备像素）
    pub cell: [f32; 4],
    /// 主线（1 即每五条一粗）· 线的透明度 · 亮色外观（1 即墨水叠色，0 即发光叠色）· 留空
    pub style: [f32; 4],
    /// 远处淡出起点 · 终点 · 亮度 · 入场显影
    pub fade: [f32; 4],
    /// 景深：对焦深度 · 散焦强度 · 散焦上限 · 留空
    pub focus: [f32; 4],
    /// 太阳方向 xyz · 留空
    pub sun: [f32; 4],
    /// 线色 rgb · 留空
    pub ink: [f32; 4],
    /// 地面底色 rgb · 留空：与宿主的底同色，地面因此不透明而无缝
    pub ground: [f32; 4],
}

/// [bees] 地形图元：`terrain` 画满 `bounds`（视口即 bounds），乘 `opacity`，裁进 `content_mask`。
/// Metal 与 DirectX 渲染器收它
#[derive(Clone, Copy, Debug)]
pub struct PaintTerrain {
    /// 画序，由 Scene 填
    pub order: DrawOrder,
    /// 地形的视口（设备像素）
    pub bounds: Bounds<ScaledPixels>,
    /// 当前裁剪（设备像素）
    pub content_mask: ContentMask<ScaledPixels>,
    /// 这一帧的参数
    pub terrain: Terrain,
    /// 透明度乘元素透明度（0..1）
    pub opacity: f32,
}

impl From<PaintTerrain> for Primitive {
    fn from(terrain: PaintTerrain) -> Self {
        Primitive::Terrain(terrain)
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// [bees] 通行证舞台：Cell 单仓 cell-ui 的 CCPassStage 与 CCGrainient 的 Metal 移植
// 一枚图元画四趟：颗粒渐变的背景（从中央浸染开，起吸后已起飞的格子露白）→ 卡身（投影与卡里的墨与流体，另有芯片）→
// 粒子（背景的每一格碎成一粒，被力场拖进卡里）→ 卡的玻璃（描边、内高光、斜面与透光）。
// iOS 的粒子与墨迹是逐帧积分的状态（计算着色器与乒乓纹理）；GPUI 的图元是无状态的一帧，所以这里改成解析式：
// 一粒的位置只由格号、种子与起吸后的秒算出，墨的浓度由六个晕点的落地量与散开度算出。起飞时刻、落点、晕点、颜色与卡的画法逐式照搬。
// 整份参数每帧交一块，没有缓冲要缓存。Metal 与 DirectX 渲染器收它；Linux 什么也不画，宿主自己铺底。
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// [bees] 一帧通行证舞台的全部参数，与 Metal 的 PassStageUniform 逐字段同布局（28 个 16 字节）。
/// 长度是舞台坐标的点（左上原点，y 朝下）；卡面色是 sRGB 编码的 0..1，色带与页底是 OKLab
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct PassStage {
    /// 舞台宽 · 高（点）· 每点的设备像素 · 颗粒帧号
    pub view: [f32; 4],
    /// 卡框左上 x · y · 宽 · 高（点）
    pub card: [f32; 4],
    /// 卡的颤抖位移 x · y · 转角（弧度）· 卡角半径（点）
    pub shake: [f32; 4],
    /// 卡的出现（0..1）· 卡的缩放 · 流体铺满度 · 起吸后的秒（负即未起）
    pub beat: [f32; 4],
    /// 起飞从近扫到远的秒 · 起飞时刻的随机幅度 · 顺对角线错开的秒 · 一粒飞行的秒
    pub flight: [f32; 4],
    /// 一粒化开的秒 · 舞台最远点到卡心的距离 · 场的流动时间 · 浸染进度（0 全白，1 落定）
    pub field: [f32; 4],
    /// 色带走向（弧度）· flow · waves · silk
    pub shape: [f32; 4],
    /// 图样种子 x · y · 颗粒浓度 · 卡里流体的时间
    pub seed: [f32; 4],
    /// 芯片在卡里的框 x · y · 宽 · 高（点，卡的左上原点）
    pub chip: [f32; 4],
    /// 芯片的不透明度 · 芯片的角 · 粒子格的边长（点）· 留空
    pub face: [f32; 4],
    /// 粒子格的列数 · 行数 · 随机种子 · 留空
    pub grid: [u32; 4],
    /// OKLab 色带五档，从底到高光（xyz）
    pub ramp: [[f32; 4]; 5],
    /// 浸染的起点：页底的 OKLab（xyz）
    pub paper: [f32; 4],
    /// 卡面的 sRGB：流体深 · 中 · 亮 · 玻璃亮边 · 卡纸 · 芯片亮 · 芯片浅 · 芯片暗 · 芯片刻线 · 深字（投影）
    pub colors: [[f32; 4]; 10],
    /// 宿主的老电视：背景撕裂带横向错开的最大距离（点，0 即不撕）· RGB 分离（点）· 拍号（撕哪几行随它换）· 留空
    pub glitch: [f32; 4],
}

/// [bees] 通行证舞台图元：`stage` 画满 `bounds`，乘 `opacity`，裁进 `content_mask`。
/// Metal 与 DirectX 渲染器收它
#[derive(Clone, Copy, Debug)]
pub struct PaintPassStage {
    /// 画序，由 Scene 填
    pub order: DrawOrder,
    /// 舞台的视口（设备像素）
    pub bounds: Bounds<ScaledPixels>,
    /// 当前裁剪（设备像素）
    pub content_mask: ContentMask<ScaledPixels>,
    /// 这一帧的参数
    pub stage: PassStage,
    /// 透明度乘元素透明度（0..1）
    pub opacity: f32,
}

impl From<PaintPassStage> for Primitive {
    fn from(stage: PaintPassStage) -> Self {
        Primitive::PassStage(stage)
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// [cell] 贴边流光：iOS CCAura 的波前与贴边光的桌面移植，罩在一张浮卡上
// 一枚图元画一个四顶点的四边形，盖住卡框外扩 outset 的一圈。片元逐像素现算两层：
//   贴边光：卡的圆角距离场两侧一道提了饱和的光带，色沿周长按 tone 轮转、随时间沿边走（跑马灯）；波前扫过之后才亮
//   波前：从 origin 扩出的一到两圈，前沿一线淡白，身后拖一段天青
// 节拍（包络、波前半径、强度、流光时刻）由调用方在 CPU 上算好，整份放进 EdgeAura，每帧只交这一块参数，没有缓冲要缓存。
// 光在外扩带的外沿前淡尽，不硬切。Metal 与 DirectX 渲染器收它；Linux 什么也不画。
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// [cell] 一帧贴边流光的全部参数，与 Metal、HLSL 的 EdgeAuraUniform 逐字段同布局（9 个 16 字节）。
/// 长度是卡的点（卡框左上原点，y 朝下）；色是 sRGB 编码的 0..1，与帧同一空间
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct EdgeAura {
    /// 卡宽 · 高（点，Window::paint_edge_aura 填）· 卡角半径（点）· 每点的设备像素（Window::paint_edge_aura 填）
    pub card: [f32; 4],
    /// 外扩（点）· 贴边光往里化开的带宽（点）· 贴边光的强度（包络，0..1）· 提饱和倍数
    pub rim: [f32; 4],
    /// 波前圆心 x · y（卡的点）· 首圈半径（点）· 波前带宽（点）
    pub wave: [f32; 4],
    /// 圈数（0..2，0 即不画波前、贴边光不等扫过）· 两圈半径之差（点）· 波前强度（0..1）· 流光的相位（弧度）
    pub beat: [f32; 4],
    /// 五色 rgb：mist · sky · pink · mint · gold（alpha 不读）
    pub tones: [[f32; 4]; 5],
}

/// [cell] 贴边流光图元：画满 `bounds`（卡框外扩 outset），乘 `opacity`，按矩形裁进 `content_mask`。
/// Metal 与 DirectX 渲染器收它
#[derive(Clone, Copy, Debug)]
pub struct PaintEdgeAura {
    /// 画序，由 Scene 填
    pub order: DrawOrder,
    /// 卡框外扩 outset 之后的视口（设备像素）
    pub bounds: Bounds<ScaledPixels>,
    /// 当前裁剪（设备像素）
    pub content_mask: ContentMask<ScaledPixels>,
    /// 这一帧的参数
    pub aura: EdgeAura,
    /// 透明度乘元素透明度（0..1）
    pub opacity: f32,
}

impl From<PaintEdgeAura> for Primitive {
    fn from(aura: PaintEdgeAura) -> Self {
        Primitive::EdgeAura(aura)
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// [cell] 粉尘溶解（iOS CCDust.metal 的桌面同构移植）：
//   Capture：开材质纪元，纯 GPU blit 当前帧目标矩形至紧凑独立纹理（零 CPU 回读，零整窗拷贝）
//   Draw：无状态解析式实例四边形（TRIANGLE_STRIP 4 顶点 × cols*rows，零可变粒子 VBO），
//         片元按整数纹素坐标直取截取纹理并乘以解析寿命包络。
//   令牌 DustToken 弱引用回收显存；Metal 与 DirectX 渲染器收它，Linux 跳过。
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// [cell] 一块 GPU 粉尘截取纹理的唯一键（单调递增）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DustId(pub u64);

/// [cell] 粉尘截取令牌：调用方持 `Arc<DustToken>` 期间，渲染器保留该截取纹理；落下后下一帧自动释放
#[derive(Debug)]
pub struct DustToken {
    /// 唯一键
    pub id: DustId,
}

impl DustToken {
    /// 新建一枚令牌（唯一 id）
    pub fn new() -> Arc<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Arc::new(Self {
            id: DustId(NEXT.fetch_add(1, Ordering::Relaxed)),
        })
    }
}

/// [cell] 粉尘图元阶段：Capture 截取当前帧局部纹理（开纪元），Draw 无状态绘制飞散粒子
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DustMode {
    /// 截帧：开材质纪元，blit 紧贴 bounds 的帧像素进 token 对应的独立纹理
    Capture,
    /// 绘制：无状态解析式 instanced quads，按 token 取样截取纹理
    Draw,
}

/// [cell] 一帧粉尘溶解的全部 GPU 参数（8 个 16 字节 = 128 字节），与 Metal / HLSL 逐字段同布局。
/// 除 clip 与 viewport（设备像素）外，其余长度均为逻辑像素（左上原点，y 朝下）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct DustUniform {
    /// 截取区原点 x · y · 宽 · 高（逻辑像素）
    pub rect: [f32; 4],
    /// 裁剪框 x0 · y0 · x1 · y1（设备像素，Window::paint_dust_draw 填）
    pub clip: [f32; 4],
    /// 视口宽 · 高（设备像素，渲染器填）· scale_factor（Window 填）· opacity（Window 填）
    pub view: [f32; 4],
    /// 网格列数 · 行数 · 随机种子 · 留空
    pub grid: [u32; 4],
    /// 时刻 phase（秒）· sweep（秒）· sweep_window · time_scale
    pub timing: [f32; 4],
    /// speed_min · speed_max · speed_scale · gravity（删除向上为正，撤回向下为负）
    pub motion: [f32; 4],
    /// life_min · life_max · fade · 留空
    pub life: [f32; 4],
    /// 四角圆角半径 tl · tr · br · bl（逻辑像素；顶点阶段剔除圆角外背景粒）
    pub corner_radii: [f32; 4],
}

/// [cell] 粉尘图元：Capture 按 bounds 截帧，Draw 按 uniform 无状态绘制粉尘粒子。Metal 与 DirectX 渲染器收它
#[derive(Clone, Debug)]
pub struct PaintDust {
    /// 画序，由 Scene 填
    pub order: DrawOrder,
    /// Capture 时为整像素对齐的截取区；Draw 时为粒子可见区（设备像素）
    pub bounds: Bounds<ScaledPixels>,
    /// 当前裁剪（设备像素）
    pub content_mask: ContentMask<ScaledPixels>,
    /// 截取纹理所有权令牌
    pub token: Arc<DustToken>,
    /// Capture 或 Draw
    pub mode: DustMode,
    /// Draw 阶段的参数块（Capture 阶段忽略）
    pub uniform: DustUniform,
}

impl From<PaintDust> for Primitive {
    fn from(dust: PaintDust) -> Self {
        Primitive::Dust(dust)
    }
}

// ---- [bees] 像素化图片 --------------------------------------------------------------
// 一张图集里的图按仿射画进局部矩形，片元把取样点吸到格心，于是高清插画画成粗颗粒的像素画。
// 格钉在图上（纹素空间），不钉在屏幕上：卡平移、旋转、翻面时像素随卡刚性地走，不闪。
// 格的纹素边长在 CPU 上按仿射的放大率求一次（pixel_cell_texels），着色器只做吸附（pixel_cell_span 的同一式）。
// 格边长为 0 是平滑档：片元不吸格，按纹素坐标直取一个线性样本，即一张随仿射走的高清图（牌面插画用它）。
// Metal 与 DirectX 收 PaintPixelImage；Linux 的 wgpu 不收，Window::paint_pixel_image 退回普通图片。

/// [bees] 像素化图片图元：图集里的 `tile` 经 `transform` 画进局部矩形 `rect`，按格取色、可量化色阶，
/// 裁进局部的圆角与 `content_mask`。Metal 与 DirectX 渲染器收它
#[derive(Clone, Copy, Debug)]
pub struct PaintPixelImage {
    /// 画序，由 Scene 填
    pub order: DrawOrder,
    /// 仿射后的轴对齐覆盖区（设备像素），排序与裁剪用
    pub bounds: Bounds<ScaledPixels>,
    /// 当前裁剪（设备像素）
    pub content_mask: ContentMask<ScaledPixels>,
    /// 局部矩形（局部单位）
    pub rect: Bounds<f32>,
    /// 局部单位 → 设备像素（已乘 scale_factor）
    pub transform: TransformationMatrix,
    /// 图在图集里的块
    pub tile: AtlasTile,
    /// 一格的边长（纹素）横 · 纵，整数且 ≥ 1；[0, 0] 是平滑档（不吸格，直取线性样本）
    pub cell: [f32; 2],
    /// 每通道的色阶数，0 即不量化
    pub levels: f32,
    /// 局部矩形的角半径（局部单位）
    pub corner_radius: f32,
    /// CSS `corner-shape: superellipse(K)`；K ≤ 1 是圆角
    pub corner_shape: f32,
    /// 透明度乘元素透明度（0..1）
    pub opacity: f32,
    /// 取色后转灰度
    pub grayscale: bool,
    /// 圆角内容遮罩（Window::with_corner_mask），四角全 0 即没有遮罩
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub corner_mask: CornerMask<ScaledPixels>,
}

impl From<PaintPixelImage> for Primitive {
    fn from(image: PaintPixelImage) -> Self {
        Primitive::PixelImage(image)
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// [bees] 牌的特效：「AI 研发大乱斗」的版本光（闪箔、全息、多彩、负片）、溶解燃烧与计分火焰，照小丑牌的着色器手法自写。
// 一枚是一块按仿射摆放的牌框（与 paint_mesh、paint_pixel_image 同一个仿射：牌转、缩放、翻面都跟着走），
// 圆角矩形 SDF 遮罩与牌的圆角同一条；片元按模式现算，参数只有相位、秒、种子、量与三种颜色，整份每帧现交、没有缓冲要缓存。
// 闪箔、全息是叠层（预乘 over，rgb 略高过 alpha 作微弱的加光）；多彩、负片读牌框下的帧改写颜色：它们开一个材质纪元，
// 渲染器画前把牌框的轴对齐包围盒拷进帧拷贝。溶解要露出牌下的背景，牌由十几枚网与图组成、没法逐枚挖洞，所以分两枚：
// Snapshot 在画牌之前开纪元、把牌框下的帧拷进快照纹理（不画），Dissolve 在牌之后按噪声阈值把快照画回来（即「挖洞」）并描两带燃烧色。
// 一帧共用一张快照：宿主须把同一张牌的 Snapshot、牌与 Dissolve 连着发出；下一枚 Snapshot 开纪元，排在上一枚 Dissolve 之后，覆写安全。
// 溶解正反两向跑：amount 0 → 1 是退场（烧掉），1 → 0 是显形（开包的牌由噪声斑块长满），燃烧色入参。
// 火焰贴着一只读窗（rect 即读窗、角半径即窗的圆角）的上沿与上两角的弧往外窜：画的四边形 quad 是 rect 往上与两侧外扩（fx_quad），
// 片元只在窗外（圆角 SDF > 0）且在窗的上半截画平涂的火舌，颜色取读窗自己的色；与其余模式一样是预乘 over。Metal 与 DirectX 收它；Linux 什么也不画。
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// [bees] 特效的模式，封闭枚举；着色器按编号分派，次序即两侧的编号
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum FxMode {
    /// 闪箔：冷色的细同心环、慢转的辐条与一道扫光，叠在牌面上
    Foil = 0,
    /// 全息：噪声场推的彩虹色相加三向衍射细线网，叠在牌面上
    Holo = 1,
    /// 多彩：读牌面颜色做色相旋转与提饱和（替换颜色）
    Poly = 2,
    /// 负片：读牌面颜色做亮度翻转（色相不变）、偏一层冷色，再叠一层流动的丝光
    Negative = 3,
    /// 溶解：噪声阈值随 amount 0 → 1 吃掉牌，洞里画回快照，边缘两带燃烧色
    Dissolve = 4,
    /// 火焰：从读窗的上沿（连同上两角的弧）往上窜的平涂火舌，amount 是强度（0..1，过 1 更高更密）
    Flame = 5,
    /// 快照：不画，只把牌框下的帧拷进快照纹理，供其后的 Dissolve 挖洞
    Snapshot = 6,
    /// 全窗棱镜扫光（复刻 Laper glimm@0.1.4，配色对齐 Cell 蜂蜜暖纸设计系统；不读帧、预乘 over）
    PrismSweep = 7,
    /// GPU 硬件字符场（内置 26 枚 5×7 等宽 ASCII 点阵字形表与亚像素抗锯齿，不读帧、预乘 over；按 phase 分派子模式：phase >= 0 为底部有机乱码字符山丘，phase <= -10 为思考强度 ASCII 乱码密度条；rect.zw 传逻辑宽高，params.z 直通不取 fract）
    GlyphField = 8,
    /// 梦幻泡影（1:1 复刻 Laper StudioPipBubbleShader：四阶液态椭圆轮廓抖动 + 3D 穹顶折射 + 斜向丝绸扫光 + 薄膜菲涅尔虹彩 + 双镜面高光 + 彗星柔雾光环与外扩涟漪 + rawLen 1.04..1.32 严格零矩形裁切消光；配色由 colors 0..2 传入 CellCode 语义色，不读帧、预乘 over）
    DreamBubble = 9,
}

impl FxMode {
    /// 画前要把牌框下的帧拷进帧拷贝：多彩与负片
    pub fn reads_frame(self) -> bool {
        matches!(self, Self::Poly | Self::Negative)
    }

    /// 开材质纪元：读帧的两种与快照（取样时先画的都已在帧上）
    pub fn opens_epoch(self) -> bool {
        self.reads_frame() || self == Self::Snapshot
    }
}

/// [bees] 一枚特效实际画的四边形（局部单位）：火焰把 rect 往上外扩一个窗高、两侧各外扩 0.25 窗高（火舌与火星的余地），其余即 rect
pub fn fx_quad(rect: Bounds<f32>, mode: FxMode) -> Bounds<f32> {
    if mode != FxMode::Flame {
        return rect;
    }
    let h = rect.size.height;
    Bounds::new(
        point(rect.origin.x - h * 0.25, rect.origin.y - h),
        Size { width: rect.size.width + h * 0.5, height: rect.size.height + h },
    )
}

/// [bees] 一枚特效的参数
#[derive(Clone, Copy, Debug, PartialEq)]
#[expect(missing_docs)]
pub struct Fx {
    pub mode: FxMode,
    /// 相位：光随它流（宿主由牌的转角、位置与指针揉出，静止时不变）
    pub phase: f32,
    /// 秒：只有演出期间（溶解、火焰）随时间走，静止的版本光不随它动
    pub time: f32,
    /// 每牌一个固定种子：同模式的两张牌花纹不同
    pub seed: f32,
    /// 量：版本光的浓度（1 是常态）、溶解的进度（0..1）、火焰的强度（0..1+）
    pub amount: f32,
    /// 三种颜色，sRGB 编码的直通 RGBA 0..1。闪箔：冷亮 · 冷暗；全息：偏色；负片：偏色 · 丝光；溶解：燃烧芯 · 燃烧边（显形用白金，退场用橙红）；火焰：读窗色 · 更亮的内焰 · 舌尖与火星
    pub colors: [[f32; 4]; 3],
}

/// [bees] 特效图元：`fx` 经 `transform` 画进局部矩形 `rect`，裁进局部圆角（火焰不裁角）与 `content_mask`。Metal 与 DirectX 渲染器收它
#[derive(Clone, Copy, Debug)]
pub struct PaintFx {
    /// 画序，由 Scene 填
    pub order: DrawOrder,
    /// 仿射后的轴对齐覆盖区（设备像素），排序、裁剪与取样区用
    pub bounds: Bounds<ScaledPixels>,
    /// 当前裁剪（设备像素）
    pub content_mask: ContentMask<ScaledPixels>,
    /// 局部矩形（局部单位）：牌框或火焰贴着的读窗，圆角 SDF 按它算
    pub rect: Bounds<f32>,
    /// 实际画的四边形（局部单位），fx_quad 求
    pub quad: Bounds<f32>,
    /// 局部单位 → 设备像素（已乘 scale_factor）
    pub transform: TransformationMatrix,
    /// 局部矩形的角半径（局部单位）
    pub corner_radius: f32,
    /// CSS `corner-shape: superellipse(K)`；K ≤ 1 是圆角
    pub corner_shape: f32,
    /// 透明度乘元素透明度（0..1）
    pub opacity: f32,
    /// 这一枚的参数
    pub fx: Fx,
    /// 圆角内容遮罩（Window::with_corner_mask），四角全 0 即没有遮罩
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub corner_mask: CornerMask<ScaledPixels>,
}

impl From<PaintFx> for Primitive {
    fn from(fx: PaintFx) -> Self {
        Primitive::Fx(fx)
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
impl PaintFx {
    /// 读帧与快照的取样区 [x0, y0, x1, y1]（设备像素，取整、夹进视口与裁剪区）；为空即 None。Metal 与 DirectX 共用
    pub fn sample_region(&self, viewport: [f32; 2]) -> Option<[u32; 4]> {
        let clip = self.bounds.intersect(&self.content_mask.bounds);
        let x0 = clip.origin.x.0.floor().max(0.0);
        let y0 = clip.origin.y.0.floor().max(0.0);
        let x1 = (clip.origin.x.0 + clip.size.width.0).ceil().min(viewport[0]);
        let y1 = (clip.origin.y.0 + clip.size.height.0).ceil().min(viewport[1]);
        (x1 > x0 && y1 > y0).then(|| [x0 as u32, y0 as u32, x1 as u32, y1 as u32])
    }

    /// 两侧着色器的参数块（14 个 float4），与 shaders.metal 的 FxParams、fx.hlsl 的 cbuffer 逐字段同布局
    pub fn uniform(&self, viewport: [f32; 2]) -> FxUniform {
        let [[m00, m01], [m10, m11]] = self.transform.rotation_scale;
        let [tx, ty] = self.transform.translation;
        let clip = self.bounds.intersect(&self.content_mask.bounds);
        let fx = &self.fx;
        let m = &self.corner_mask;
        let r = &m.corner_radii;
        FxUniform {
            rect: [self.rect.origin.x, self.rect.origin.y, self.rect.size.width, self.rect.size.height],
            quad: [self.quad.origin.x, self.quad.origin.y, self.quad.size.width, self.quad.size.height],
            rotation_scale: [m00, m01, m10, m11],
            translation: [tx, ty, viewport[0], viewport[1]],
            style: [self.corner_radius, self.corner_shape, self.opacity.clamp(0.0, 1.0), fx.mode as u32 as f32],
            params: [fx.phase, fx.time, fx.seed, fx.amount],
            colors: fx.colors,
            clip: [clip.origin.x.0, clip.origin.y.0, clip.origin.x.0 + clip.size.width.0, clip.origin.y.0 + clip.size.height.0],
            mask_bounds: [m.bounds.origin.x.0, m.bounds.origin.y.0, m.bounds.size.width.0, m.bounds.size.height.0],
            mask_radii: [r.top_left.0, r.top_right.0, r.bottom_right.0, r.bottom_left.0],
            mask_style: [m.corner_shape, 0.0, 0.0, 0.0],
        }
    }
}

/// [bees] 特效的参数块，14 个 float4（224 字节），Metal 与 DirectX 的着色器逐字段同布局
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct FxUniform {
    /// 局部矩形 x · y · 宽 · 高（局部单位）
    pub rect: [f32; 4],
    /// 实际画的四边形 x · y · 宽 · 高（局部单位）
    pub quad: [f32; 4],
    /// 仿射的 2×2，行主序 m00 · m01 · m10 · m11
    pub rotation_scale: [f32; 4],
    /// 平移 x · y（设备像素）· 帧宽 · 帧高
    pub translation: [f32; 4],
    /// 角半径（局部单位）· 角形 K · 透明度 · 模式编号
    pub style: [f32; 4],
    /// 相位 · 秒 · 种子 · 量
    pub params: [f32; 4],
    /// 三种颜色
    pub colors: [[f32; 4]; 3],
    /// 裁剪框 x0 · y0 · x1 · y1（设备像素）
    pub clip: [f32; 4],
    /// 圆角内容遮罩的框 x · y · 宽 · 高（设备像素）
    pub mask_bounds: [f32; 4],
    /// 圆角内容遮罩的四角：左上 · 右上 · 右下 · 左下；全 0 即没有遮罩
    pub mask_radii: [f32; 4],
    /// 遮罩的 K · 留空 · 留空 · 留空
    pub mask_style: [f32; 4],
}

/// [bees] 仿射的放大率（每局部单位多少设备像素）：取两列长的较大者。
/// 旋转不改它；翻面时 x 列缩到 0、y 列不变，所以翻面途中格不跳
pub fn transform_magnification(transform: &TransformationMatrix) -> f32 {
    let [[a, b], [c, d]] = transform.rotation_scale;
    (a * a + c * c).sqrt().max((b * b + d * d).sqrt())
}

/// [bees] 一格的纹素边长（横 · 纵）：`cell` 设备像素按仿射的放大率换成局部单位，再按图的纹素密度换成纹素。
/// 取整到整纹素且 ≥ 1：格边落在纹素边上，放大率不变时格网逐帧相同。放大率为 0 即整张图一格。
/// `cell` ≤ 0 答 [0, 0]，即平滑档：不像素化，着色器直取线性样本
pub fn pixel_cell_texels(cell: f32, transform: &TransformationMatrix, rect_size: [f32; 2], tile_size: [f32; 2]) -> [f32; 2] {
    let magnification = transform_magnification(transform);
    // cell ≤ 0 是平滑档：不吸格，着色器按纹素坐标直取一个线性样本（牌面插画的高清画法）
    if !(cell > 0.0) {
        return [0.0, 0.0];
    }
    if !(magnification > 0.0) || rect_size[0] <= 0.0 || rect_size[1] <= 0.0 {
        return [tile_size[0].max(1.0), tile_size[1].max(1.0)];
    }
    let cell_local = cell / magnification;
    [0, 1].map(|axis| (cell_local * tile_size[axis] / rect_size[axis]).round().max(1.0))
}

/// [bees] 纹素坐标 `texel` 所在格的下沿与上沿（纹素）：格从图的左上角起算，末格被图边截短。
/// 着色器逐式相同：格心取 (下沿 + 上沿) / 2，四个取样点在格心 ± 格宽 / 4
pub fn pixel_cell_span(texel: f32, cell: f32, extent: f32) -> (f32, f32) {
    let texel = texel.clamp(0.0, (extent - 1e-3).max(0.0));
    let low = (texel / cell).floor() * cell;
    (low, (low + cell).min(extent))
}

/// [bees] 局部包围盒四角经仿射之后的轴对齐包围盒
pub(crate) fn transform_bounds(bounds: Bounds<f32>, transform: &TransformationMatrix) -> Bounds<ScaledPixels> {
    let [[a, b], [c, d]] = transform.rotation_scale;
    let [tx, ty] = transform.translation;
    let (near, far) = (bounds.origin, bounds.bottom_right());
    let corners = [(near.x, near.y), (far.x, near.y), (near.x, far.y), (far.x, far.y)].map(|(x, y)| (a * x + b * y + tx, c * x + d * y + ty));
    let (mut min, mut max) = (corners[0], corners[0]);
    for &(x, y) in &corners[1..] {
        min = (min.0.min(x), min.1.min(y));
        max = (max.0.max(x), max.1.max(y));
    }
    Bounds::from_corners(point(ScaledPixels(min.0), ScaledPixels(min.1)), point(ScaledPixels(max.0), ScaledPixels(max.1)))
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[expect(missing_docs)]
pub struct PathId(pub usize);

/// A line made up of a series of vertices and control points.
#[derive(Clone, Debug)]
#[expect(missing_docs)]
pub struct Path<P: Clone + Debug + Default + PartialEq> {
    pub id: PathId,
    pub order: DrawOrder,
    pub bounds: Bounds<P>,
    pub content_mask: ContentMask<P>,
    /// [bees] 圆角内容遮罩，同 Quad 的 corner_mask；光栅化时逐顶点交给片元
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub corner_mask: CornerMask<P>,
    pub vertices: Vec<PathVertex<P>>,
    pub color: Background,
    start: Point<P>,
    current: Point<P>,
    contour_count: usize,
}

impl Path<Pixels> {
    /// Create a new path with the given starting point.
    pub fn new(start: Point<Pixels>) -> Self {
        Self {
            id: PathId(0),
            order: DrawOrder::default(),
            vertices: Vec::new(),
            start,
            current: start,
            bounds: Bounds {
                origin: start,
                size: Default::default(),
            },
            content_mask: Default::default(),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            corner_mask: Default::default(),
            color: Default::default(),
            contour_count: 0,
        }
    }

    /// Scale this path by the given factor.
    pub fn scale(&self, factor: f32) -> Path<ScaledPixels> {
        Path {
            id: self.id,
            order: self.order,
            bounds: self.bounds.scale(factor),
            content_mask: self.content_mask.scale(factor),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            corner_mask: self.corner_mask.scale(factor),
            vertices: self
                .vertices
                .iter()
                .map(|vertex| vertex.scale(factor))
                .collect(),
            start: self.start.map(|start| start.scale(factor)),
            current: self.current.scale(factor),
            contour_count: self.contour_count,
            color: self.color,
        }
    }

    /// Move the start, current point to the given point.
    pub fn move_to(&mut self, to: Point<Pixels>) {
        self.contour_count += 1;
        self.start = to;
        self.current = to;
    }

    /// Draw a straight line from the current point to the given point.
    pub fn line_to(&mut self, to: Point<Pixels>) {
        self.contour_count += 1;
        if self.contour_count > 1 {
            self.push_triangle(
                (self.start, self.current, to),
                (point(0., 1.), point(0., 1.), point(0., 1.)),
            );
        }
        self.current = to;
    }

    /// Draw a curve from the current point to the given point, using the given control point.
    pub fn curve_to(&mut self, to: Point<Pixels>, ctrl: Point<Pixels>) {
        self.contour_count += 1;
        if self.contour_count > 1 {
            self.push_triangle(
                (self.start, self.current, to),
                (point(0., 1.), point(0., 1.), point(0., 1.)),
            );
        }

        self.push_triangle(
            (self.current, ctrl, to),
            (point(0., 0.), point(0.5, 0.), point(1., 1.)),
        );
        self.current = to;
    }

    /// Push a triangle to the Path.
    pub fn push_triangle(
        &mut self,
        xy: (Point<Pixels>, Point<Pixels>, Point<Pixels>),
        st: (Point<f32>, Point<f32>, Point<f32>),
    ) {
        self.bounds = self
            .bounds
            .union(&Bounds {
                origin: xy.0,
                size: Default::default(),
            })
            .union(&Bounds {
                origin: xy.1,
                size: Default::default(),
            })
            .union(&Bounds {
                origin: xy.2,
                size: Default::default(),
            });

        self.vertices.push(PathVertex {
            xy_position: xy.0,
            st_position: st.0,
            content_mask: Default::default(),
        });
        self.vertices.push(PathVertex {
            xy_position: xy.1,
            st_position: st.1,
            content_mask: Default::default(),
        });
        self.vertices.push(PathVertex {
            xy_position: xy.2,
            st_position: st.2,
            content_mask: Default::default(),
        });
    }
}

impl Path<ScaledPixels> {
    /// [cell] 裁后 MSAA 路径触及的整像素，供合成与排序共用。
    /// 轮廓与渐变的边界仍保留小数；只有 resolve 纹理的复制区向外取整。
    pub fn raster_bounds(&self) -> Bounds<ScaledPixels> {
        let bounds = self.clipped_bounds();
        if bounds.is_empty() {
            return bounds;
        }
        Bounds::from_corners(bounds.origin.map(|p| p.floor()), bounds.bottom_right().map(|p| p.ceil()))
    }
}

impl<T> Path<T>
where
    T: Clone + Debug + Default + PartialEq + PartialOrd + Add<T, Output = T> + Sub<Output = T>,
{
    #[allow(unused)]
    #[expect(missing_docs)]
    pub fn clipped_bounds(&self) -> Bounds<T> {
        self.bounds.intersect(&self.content_mask.bounds)
    }
}

impl From<Path<ScaledPixels>> for Primitive {
    fn from(path: Path<ScaledPixels>) -> Self {
        Primitive::Path(path)
    }
}

#[derive(Clone, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct PathVertex<P: Clone + Debug + Default + PartialEq> {
    pub xy_position: Point<P>,
    pub st_position: Point<f32>,
    pub content_mask: ContentMask<P>,
}

#[expect(missing_docs)]
impl PathVertex<Pixels> {
    pub fn scale(&self, factor: f32) -> PathVertex<ScaledPixels> {
        PathVertex {
            xy_position: self.xy_position.scale(factor),
            st_position: self.st_position,
            content_mask: self.content_mask.scale(factor),
        }
    }
}

// [bees] 像素化图片的纯函数：格的纹素边长与格的上下沿（着色器逐式相同）
#[cfg(test)]
mod pixel_image_tests {
    use super::*;

    fn affine(m: [[f32; 2]; 2]) -> TransformationMatrix {
        TransformationMatrix { rotation_scale: m, translation: [37.0, -11.0] }
    }

    #[test]
    fn magnification_ignores_rotation_and_flip() {
        let base = affine([[2.0, 0.0], [0.0, 2.0]]);
        let (s, c) = (0.7f32.sin(), 0.7f32.cos());
        let rotated = affine([[2.0 * c, -2.0 * s], [2.0 * s, 2.0 * c]]);
        let flipped = affine([[-2.0, 0.0], [0.0, 2.0]]);
        let squashed = affine([[0.1, 0.0], [0.0, 2.0]]);
        for m in [rotated, flipped, squashed] {
            assert!((transform_magnification(&m) - transform_magnification(&base)).abs() < 1e-5);
        }
    }

    #[test]
    fn cell_texels_follow_density_and_round() {
        // 卡面 100 × 150 局部单位，图 400 × 600 纹素，放大 2 倍：8 设备像素一格 = 4 局部单位 = 16 纹素
        let m = affine([[2.0, 0.0], [0.0, 2.0]]);
        assert_eq!(pixel_cell_texels(8.0, &m, [100.0, 150.0], [400.0, 600.0]), [16.0, 16.0]);
        // 翻面途中格不变
        let flipping = affine([[-0.3, 0.0], [0.0, 2.0]]);
        assert_eq!(pixel_cell_texels(8.0, &flipping, [100.0, 150.0], [400.0, 600.0]), [16.0, 16.0]);
        // 格小于一纹素即一纹素
        assert_eq!(pixel_cell_texels(0.1, &m, [100.0, 150.0], [400.0, 600.0]), [1.0, 1.0]);
        // 退化的仿射：整张图一格
        let zero = affine([[0.0, 0.0], [0.0, 0.0]]);
        assert_eq!(pixel_cell_texels(8.0, &zero, [100.0, 150.0], [400.0, 600.0]), [400.0, 600.0]);
        // cell ≤ 0 即平滑档
        assert_eq!(pixel_cell_texels(0.0, &m, [100.0, 150.0], [400.0, 600.0]), [0.0, 0.0]);
    }

    #[test]
    fn cell_span_is_fixed_to_the_image() {
        assert_eq!(pixel_cell_span(0.0, 16.0, 600.0), (0.0, 16.0));
        assert_eq!(pixel_cell_span(15.9, 16.0, 600.0), (0.0, 16.0));
        assert_eq!(pixel_cell_span(16.0, 16.0, 600.0), (16.0, 32.0));
        // 末格被图边截短：600 = 37 × 16 + 8
        assert_eq!(pixel_cell_span(599.0, 16.0, 600.0), (592.0, 600.0));
        // 图外的点夹回图内
        assert_eq!(pixel_cell_span(-5.0, 16.0, 600.0), (0.0, 16.0));
        assert_eq!(pixel_cell_span(600.0, 16.0, 600.0), (592.0, 600.0));
        // 同一格里的任意点吸到同一个格心
        let center = |t: f32| {
            let (low, high) = pixel_cell_span(t, 16.0, 600.0);
            (low + high) / 2.0
        };
        assert_eq!(center(33.0), center(47.5));
        assert_eq!(center(33.0), 40.0);
    }
}
