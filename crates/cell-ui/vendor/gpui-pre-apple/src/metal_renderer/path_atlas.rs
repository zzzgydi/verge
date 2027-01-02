//! [bees] 路径与三角网的预排图集：一帧的 Path 批与 Mesh 批先在帧外光栅化完，帧上的编码器不再为它们断开。
//!
//! 为什么：原版每个 Path 批、每个 Mesh 批都结束帧上的编码器，在 MSAA 中间纹理上光栅化，再以 Load 重开帧。
//! Apple 的 GPU 是分块延迟渲染：一次断开即整帧的 store 加整帧的 load。Retina 全窗约 25 MB 一趟，
//! 一帧几十个批即几 GB 的带宽，Game View 的 present 因此掉到 20–30 毫秒。光栅化本身很便宜。
//!
//! 怎么做：Path 与 Mesh 的光栅化不读帧，所以能提前。
//! plan 收一帧的批，批内成员按框相交并成簇（设备像素，取整、夹进视口；簇框两两不相交，成员多过 CLUSTER_MAX 即整批一簇），
//! 每簇按高从大到小货架式装进视口大小的页，页满开新页。2026-11-14 前是整批一个并集框：一手牌散在整窗，一批即近乎整窗一页。
//! draw_pages 每页一趟 MSAA（memoryless），渲染区只取用到的右下角，各批按落点平移、以剪刀框隔开，resolve 进页纹理。
//! 页 0 即原有的 path_intermediate_texture，其余页懒建、随视口重建；多出的页闲过 IDLE_TRIM（3 秒）即落下（trim_atlas_pages），再用到再建。
//! 帧上，批在自己的画序处逐簇只画精灵：draw_atlas_sprites 以预乘 over 从页上按落点取样，复制回帧。
//! 同序的 Path 簇逐枚复制各自的覆盖区（同序即互不相交），混序的簇与网复制一次簇框；簇与簇不相交，所以没有一处复制两遍。
//! 精灵的取样只落在并集框内：屏外的像素不光栅化，屏内的像素都在框里，所以不会读到邻批。
//! 跨帧（Memo）：簇按内容取键，上一帧见过的稳定簇先装、独占前几页，有序键表不变即前几页跳过 MSAA 原样留用；变了的簇另起新页。
//! 复制回帧按 64 像素的瓦片走：只复制被成员三角形包围盒碰到的瓦片（整窗大的封边描线与机身静止网不再整框复制透明像素）。
//!
//! 着色器：光栅化沿用 path_rasterization 与 mesh 两条管线（只交页的渲染区大小与平移后的坐标）；
//! 复制是 shaders.metal 末尾的 atlas_sprite_vertex，AtlasSprite 两侧逐字段同布局。

use super::*;

/// 批与批在页上的间隔（设备像素）：剪刀框已隔开，留缝只为线性取样的保险
const GAP: f32 = 2.0;
/// 一批的成员多过这个数即不分簇、整批取一个并集框：分簇两两比框，成员多时规划比省下的光栅化还贵
const CLUSTER_MAX: usize = 64;

/// 设备像素的整数框：左、上、宽、高
type Rect4 = (f32, f32, f32, f32);

/// 复制回帧的瓦片边长（设备像素）：簇框里只有被三角形的包围盒碰到的瓦片才复制
const TILE: f32 = 64.0;

/// 一批在页上的落点
#[derive(Clone, Copy)]
pub(super) struct Slot {
    pub page: usize,
    /// 帧上并集框的左上角与大小（设备像素，整数值）
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// 页上的左上角
    pub ax: f32,
    pub ay: f32,
}

impl Slot {
    /// 帧坐标挪到页坐标的平移
    fn delta(&self) -> (f32, f32) {
        (self.ax - self.x, self.ay - self.y)
    }

    fn rect(&self) -> Bounds<ScaledPixels> {
        Bounds { origin: point(ScaledPixels(self.x), ScaledPixels(self.y)), size: size(ScaledPixels(self.w), ScaledPixels(self.h)) }
    }
}

/// 一批里的一簇：簇的落点与簇里的成员（批内下标，升序即画序）。同批的簇两两不相交，所以逐簇复制回帧不会把一处复制两遍
pub(super) struct Piece {
    pub slot: Slot,
    pub members: Vec<usize>,
    /// [bees] 复制回帧的框（帧坐标，按行并好的瓦片）：簇框里没有三角形的瓦片是透明的，不复制。
    /// 2026-11-14 实测：仪表盘的封边描线与机身的静止网各是一枚近乎整窗的簇，逐帧整框复制两屏多的透明像素
    pub tiles: Vec<Rect4>,
}

/// 一帧的排布：slots 按批序号，Path 与 Mesh 批各有几簇（别的批为空）；extents 是每页用到的渲染区；
/// 前 reuse 页与上一帧逐像素相同，draw_atlas_pages 跳过它们，帧上照旧从页上复制
pub(super) struct Plan {
    pub slots: Vec<Vec<Piece>>,
    pub extents: Vec<(u32, u32)>,
    pub reuse: usize,
}

/// [bees] 跨帧的记忆：上一帧每簇的键，与上一帧稳定簇（键在再上一帧也出现过）的有序键表与它们占的页数。
/// 拖一张牌时只有它与被它推开的牌在变，机身、导轨、提花这些静止网的簇每帧同键：
/// 稳定簇先装、独占前几页，变了的簇另起新页；稳定簇的有序键表与上一帧一样，装箱就一样，前几页即可原样留用。
/// 视口一变（页纹理重建）即清空
#[derive(Default)]
pub(super) struct Memo {
    /// 上一帧每簇的键与它的瓦片：键同即瓦片同，稳定簇不再逐三角形扫
    seen: std::collections::HashMap<u64, std::rc::Rc<Vec<Rect4>>>,
    stable: Vec<u64>,
    pages: usize,
    viewport: (i32, i32),
}

impl Memo {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}

/// 稳定与变了的分开：键在上一帧出现过即稳定。答两组的下标，各自保持入参的次序
fn split<V>(keys: &[u64], seen: &std::collections::HashMap<u64, V>) -> (Vec<usize>, Vec<usize>) {
    (0..keys.len()).partition(|&i| seen.contains_key(&keys[i]))
}

/// 一簇里有三角形的瓦片，按行并成框（帧坐标）。三角形取光栅化时的设备像素坐标、包围盒夹进成员的光栅框
fn tiles(scene: &Scene, batch: &PrimitiveBatch, members: &[usize], rect: Rect4) -> Vec<Rect4> {
    let cols = (rect.2 / TILE).ceil().max(1.0) as usize;
    let rows = (rect.3 / TILE).ceil().max(1.0) as usize;
    let mut hit = vec![false; cols * rows];
    let mut mark = |(x0, y0, x1, y1): (f32, f32, f32, f32), clip: Rect4| {
        let (x0, y0) = (x0.max(clip.0), y0.max(clip.1));
        let (x1, y1) = (x1.min(clip.0 + clip.2), y1.min(clip.1 + clip.3));
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let c0 = ((x0 - rect.0) / TILE).floor().max(0.0) as usize;
        let r0 = ((y0 - rect.1) / TILE).floor().max(0.0) as usize;
        let c1 = (((x1 - rect.0) / TILE).ceil() as usize).min(cols);
        let r1 = (((y1 - rect.1) / TILE).ceil() as usize).min(rows);
        for row in r0..r1 {
            hit[row * cols + c0..row * cols + c1].fill(true);
        }
    };
    let bbox = |pts: [[f32; 2]; 3]| {
        let xs = pts.map(|p| p[0]);
        let ys = pts.map(|p| p[1]);
        (xs[0].min(xs[1]).min(xs[2]).floor(), ys[0].min(ys[1]).min(ys[2]).floor(), xs[0].max(xs[1]).max(xs[2]).ceil(), ys[0].max(ys[1]).max(ys[2]).ceil())
    };
    let to4 = |b: Bounds<ScaledPixels>| (b.origin.x.0, b.origin.y.0, b.size.width.0, b.size.height.0);
    match batch {
        PrimitiveBatch::Paths(range) => {
            let paths = &scene.paths[range.clone()];
            for p in members.iter().map(|&m| &paths[m]) {
                let clip = to4(p.raster_bounds());
                for tri in p.vertices.chunks_exact(3) {
                    mark(bbox([0, 1, 2].map(|k| [tri[k].xy_position.x.0, tri[k].xy_position.y.0])), clip);
                }
            }
        }
        PrimitiveBatch::Meshes(range) => {
            let meshes = &scene.meshes[range.clone()];
            for m in members.iter().map(|&i| &meshes[i]) {
                let clip = to4(m.raster_bounds());
                let [[a, b], [c, d]] = m.transform.rotation_scale;
                let [tx, ty] = m.transform.translation;
                let pos = m.mesh.positions();
                let at = |i: u32| {
                    let [x, y] = pos[i as usize];
                    [a * x + b * y + tx, c * x + d * y + ty]
                };
                for tri in m.mesh.indices().chunks_exact(3) {
                    mark(bbox([at(tri[0]), at(tri[1]), at(tri[2])]), clip);
                }
            }
        }
        _ => return vec![rect],
    }
    let mut out = Vec::new();
    for row in 0..rows {
        let mut col = 0;
        while col < cols {
            if !hit[row * cols + col] {
                col += 1;
                continue;
            }
            let start = col;
            while col < cols && hit[row * cols + col] {
                col += 1;
            }
            let x = rect.0 + start as f32 * TILE;
            let y = rect.1 + row as f32 * TILE;
            let w = ((col - start) as f32 * TILE).min(rect.0 + rect.2 - x);
            let h = TILE.min(rect.1 + rect.3 - y);
            out.push((x, y, w, h));
        }
    }
    out
}

/// 一簇的键：批的种类、簇框与每个成员光栅化读到的全部字段。网只喂 id（MeshData 不可变、id 即内容）、框、裁剪、仿射、透明度与圆角遮罩；
/// Path 的 id 是逐帧流水号，不喂，顶点按位喂（Debug 浮点数太贵）
fn key(scene: &Scene, batch: &PrimitiveBatch, members: &[usize], rect: Rect4) -> u64 {
    use std::fmt::Write as _;
    use std::hash::Hasher as _;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for v in [rect.0, rect.1, rect.2, rect.3] {
        h.write_u32(v.to_bits());
    }
    let mut text = String::new();
    match batch {
        PrimitiveBatch::Paths(range) => {
            h.write_u8(1);
            let paths = &scene.paths[range.clone()];
            for p in members.iter().map(|&m| &paths[m]) {
                text.clear();
                let _ = write!(text, "{:?}{:?}{:?}{:?}", p.bounds, p.content_mask, p.corner_mask, p.color);
                h.write(text.as_bytes());
                h.write_usize(p.vertices.len());
                for v in &p.vertices {
                    for f in [v.xy_position.x.0, v.xy_position.y.0, v.st_position.x, v.st_position.y] {
                        h.write_u32(f.to_bits());
                    }
                }
            }
        }
        PrimitiveBatch::Meshes(range) => {
            h.write_u8(2);
            let meshes = &scene.meshes[range.clone()];
            for m in members.iter().map(|&i| &meshes[i]) {
                text.clear();
                let _ = write!(text, "{:?}{:?}{:?}{:?}{}{:?}", m.mesh.id(), m.bounds, m.content_mask, m.transform, m.opacity, m.corner_mask);
                h.write(text.as_bytes());
            }
        }
        _ => {}
    }
    h.finish()
}

/// 帧上复制的一枚精灵：帧上的框与它在页上的左上角。24 字节，shaders.metal 的 AtlasSprite 同布局
#[repr(C)]
struct AtlasSprite {
    bounds: Bounds<ScaledPixels>,
    atlas_origin: [f32; 2],
}

/// 并集框取整、夹进视口；空即 None
fn clamp_rect(bounds: Bounds<ScaledPixels>, viewport_size: Size<DevicePixels>) -> Option<(f32, f32, f32, f32)> {
    let x0 = bounds.origin.x.0.floor().max(0.0);
    let y0 = bounds.origin.y.0.floor().max(0.0);
    let x1 = (bounds.origin.x.0 + bounds.size.width.0).ceil().min(viewport_size.width.0 as f32);
    let y1 = (bounds.origin.y.0 + bounds.size.height.0).ceil().min(viewport_size.height.0 as f32);
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
}

/// 收一帧的批，给每个 Path 批与 Mesh 批分簇、每簇一个落点。
/// 为什么分簇：一批的网常散在整窗各处（一手牌、机架两端），整批的并集框近乎整窗，每帧白白清空、光栅化、resolve 与复制一整窗。
/// 按框相交把成员并成簇，簇框只比成员大一点，页数与带宽随真正画了的面积走
pub(super) fn plan(scene: &Scene, batches: &[PrimitiveBatch], viewport_size: Size<DevicePixels>, memo: &mut Memo) -> Plan {
    let mut slots: Vec<Vec<Piece>> = batches.iter().map(|_| Vec::new()).collect();
    let mut items: Vec<(usize, Vec<usize>, Rect4)> = Vec::new();
    for (at, batch) in batches.iter().enumerate() {
        let members: Vec<(usize, Rect4)> = match batch {
            PrimitiveBatch::Paths(_) if probe::skip("BEES_PERF_NOPATH") => continue,
            PrimitiveBatch::Meshes(_) if probe::skip("BEES_PERF_NOMESH") => continue,
            PrimitiveBatch::Paths(range) => scene.paths[range.clone()]
                .iter()
                .enumerate()
                .filter_map(|(i, p)| Some(p.raster_bounds()).filter(|b| !b.is_empty()).and_then(|b| clamp_rect(b, viewport_size)).map(|r| (i, r)))
                .collect(),
            PrimitiveBatch::Meshes(range) => scene.meshes[range.clone()]
                .iter()
                .enumerate()
                .filter(|(_, m)| mesh::drawn(m))
                .filter_map(|(i, m)| clamp_rect(m.raster_bounds(), viewport_size).map(|r| (i, r)))
                .collect(),
            _ => continue,
        };
        items.extend(cluster(members).into_iter().map(|(rect, members)| (at, members, rect)));
    }
    let page_size = (viewport_size.width.0 as f32, viewport_size.height.0 as f32);
    let viewport = (viewport_size.width.0, viewport_size.height.0);
    if memo.viewport != viewport {
        memo.clear();
        memo.viewport = viewport;
    }
    let keys: Vec<u64> = items.iter().map(|(at, members, rect)| key(scene, &batches[*at], members, *rect)).collect();
    let (steady, moved) = split(&keys, &memo.seen);
    // 稳定簇先装、独占前几页；变了的簇从下一页起另装
    let steady_rects: Vec<Rect4> = steady.iter().map(|&i| items[i].2).collect();
    let moved_rects: Vec<Rect4> = moved.iter().map(|&i| items[i].2).collect();
    let (steady_slots, mut extents) = pack(&steady_rects, page_size);
    let (moved_slots, moved_extents) = pack(&moved_rects, page_size);
    let base = extents.len();
    extents.extend(moved_extents);
    let mut placed = vec![None; items.len()];
    for (&i, slot) in steady.iter().zip(steady_slots) {
        placed[i] = Some(slot);
    }
    for (&i, mut slot) in moved.iter().zip(moved_slots) {
        slot.page += base;
        placed[i] = Some(slot);
    }
    let steady_keys: Vec<u64> = steady.iter().map(|&i| keys[i]).collect();
    let reuse = if steady_keys == memo.stable && memo.pages == base { base } else { 0 };
    memo.stable = steady_keys;
    memo.pages = base;
    let mut seen = std::collections::HashMap::with_capacity(keys.len());
    for (((at, members, rect), slot), k) in items.into_iter().zip(placed).zip(keys) {
        let cut = memo.seen.get(&k).cloned().unwrap_or_else(|| std::rc::Rc::new(tiles(scene, &batches[at], &members, rect)));
        seen.insert(k, cut.clone());
        slots[at].push(Piece { slot: slot.expect("每簇都装过"), members, tiles: (*cut).clone() });
    }
    memo.seen = seen;
    Plan { slots, extents, reuse }
}

/// 两个整数框相交（贴边不算）
fn overlaps(a: Rect4, b: Rect4) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

fn union(a: Rect4, b: Rect4) -> Rect4 {
    let (x0, y0) = (a.0.min(b.0), a.1.min(b.1));
    (x0, y0, (a.0 + a.2).max(b.0 + b.2) - x0, (a.1 + a.3).max(b.1 + b.3) - y0)
}

/// 按框相交把成员并成簇，直到簇框两两不相交；成员多过 CLUSTER_MAX 即整批一簇。框都是取整后的，与复制回帧用的同一个
fn cluster(members: Vec<(usize, Rect4)>) -> Vec<(Rect4, Vec<usize>)> {
    if members.len() > CLUSTER_MAX {
        let rect = members.iter().map(|m| m.1).reduce(union);
        return rect.map(|r| (r, members.into_iter().map(|m| m.0).collect())).into_iter().collect();
    }
    let mut groups: Vec<(Rect4, Vec<usize>)> = members.into_iter().map(|(i, r)| (r, vec![i])).collect();
    'merge: loop {
        for a in 0..groups.len() {
            for b in a + 1..groups.len() {
                if overlaps(groups[a].0, groups[b].0) {
                    let (rect, more) = groups.swap_remove(b);
                    groups[a].0 = union(groups[a].0, rect);
                    groups[a].1.extend(more);
                    continue 'merge;
                }
            }
        }
        break;
    }
    for group in &mut groups {
        group.1.sort_unstable();
    }
    groups
}

/// 货架式装箱：高的先放，一行放不下换行，一页放不下换页。框都夹进了视口，空页总放得下。落点与入参同序
fn pack(rects: &[Rect4], (page_w, page_h): (f32, f32)) -> (Vec<Slot>, Vec<(u32, u32)>) {
    let mut order: Vec<usize> = (0..rects.len()).collect();
    order.sort_by(|&a, &b| rects[b].3.total_cmp(&rects[a].3));
    let mut slots = vec![Slot { page: 0, x: 0.0, y: 0.0, w: 0.0, h: 0.0, ax: 0.0, ay: 0.0 }; rects.len()];
    let mut extents: Vec<(u32, u32)> = Vec::new();
    let (mut page, mut cx, mut cy, mut shelf) = (0usize, 0.0f32, 0.0f32, 0.0f32);
    for at in order {
        let (x, y, w, h) = rects[at];
        if cx > 0.0 && cx + w > page_w {
            cy += shelf + GAP;
            cx = 0.0;
            shelf = 0.0;
        }
        if cy > 0.0 && cy + h > page_h {
            page += 1;
            cx = 0.0;
            cy = 0.0;
            shelf = 0.0;
        }
        if extents.len() <= page {
            extents.resize(page + 1, (0, 0));
        }
        slots[at] = Slot { page, x, y, w, h, ax: cx, ay: cy };
        let extent = &mut extents[page];
        extent.0 = extent.0.max((cx + w) as u32);
        extent.1 = extent.1.max((cy + h) as u32);
        cx += w + GAP;
        shelf = shelf.max(h);
    }
    (slots, extents)
}

impl MetalRenderer {
    /// [bees] used 是这一帧用到的页数（含页 0）。懒建的页都用上即记下时刻；多出的页闲过 IDLE_TRIM 即截掉。
    /// 截掉的页都在这一帧的页号之外，Memo 的前几页（reuse）只会落在用到的页里，所以跨帧缓存照旧命中；
    /// 在途的命令缓冲自己持有纹理的引用，先落下句柄不影响它画完
    pub(super) fn trim_atlas_pages(&mut self, used: usize) {
        let keep = used.saturating_sub(1);
        if self.path_atlas_pages.len() <= keep {
            self.atlas_pages_full = std::time::Instant::now();
        } else if self.atlas_pages_full.elapsed() >= IDLE_TRIM {
            self.path_atlas_pages.truncate(keep);
            self.atlas_pages_full = std::time::Instant::now();
        }
    }

    /// 第 page 页的纹理：页 0 即 path_intermediate_texture，其余懒建，同尺寸同格式
    fn atlas_page(&mut self, page: usize) -> Result<metal::Texture> {
        let first = self.path_intermediate_texture.as_ref().context("missing path intermediate texture")?.to_owned();
        if page == 0 {
            return Ok(first);
        }
        while self.path_atlas_pages.len() < page {
            let descriptor = metal::TextureDescriptor::new();
            descriptor.set_width(first.width());
            descriptor.set_height(first.height());
            descriptor.set_pixel_format(first.pixel_format());
            descriptor.set_storage_mode(metal::MTLStorageMode::Private);
            descriptor.set_usage(metal::MTLTextureUsage::RenderTarget | metal::MTLTextureUsage::ShaderRead);
            self.path_atlas_pages.push(self.device.new_texture(&descriptor));
        }
        Ok(self.path_atlas_pages[page - 1].clone())
    }

    /// 每页一趟 MSAA：清空、各批按落点光栅化、resolve 进页纹理。在帧上的编码器开之前调
    pub(super) fn draw_atlas_pages(
        &mut self,
        scene: &Scene,
        batches: &[PrimitiveBatch],
        plan: &Plan,
        writer: &mut InstanceBufferWriter,
        command_buffer: &metal::CommandBufferRef,
    ) -> Result<()> {
        for (page, &(ew, eh)) in plan.extents.iter().enumerate() {
            // 前 reuse 页是稳定簇，上一帧画好的原样留在页纹理里
            if ew == 0 || eh == 0 || page < plan.reuse {
                continue;
            }
            let target = self.atlas_page(page)?;
            let render_pass_descriptor = metal::RenderPassDescriptor::new();
            let color_attachment = render_pass_descriptor.color_attachments().object_at(0).unwrap();
            color_attachment.set_load_action(metal::MTLLoadAction::Clear);
            color_attachment.set_clear_color(metal::MTLClearColor::new(0., 0., 0., 0.));
            if let Some(msaa_texture) = &self.path_intermediate_msaa_texture {
                color_attachment.set_texture(Some(msaa_texture));
                color_attachment.set_resolve_texture(Some(&target));
                color_attachment.set_store_action(metal::MTLStoreAction::MultisampleResolve);
            } else {
                color_attachment.set_texture(Some(&target));
                color_attachment.set_store_action(metal::MTLStoreAction::Store);
            }
            // 渲染区只取这页用到的右下角：TBDR 上清空与 resolve 只走这些 tile
            render_pass_descriptor.set_render_target_width(ew as u64);
            render_pass_descriptor.set_render_target_height(eh as u64);

            let encoder = command_buffer.new_render_command_encoder(render_pass_descriptor);
            encoder.set_viewport(metal::MTLViewport { originX: 0.0, originY: 0.0, width: ew as f64, height: eh as f64, znear: 0.0, zfar: 1.0 });
            let local: Size<DevicePixels> = size(DevicePixels(ew as i32), DevicePixels(eh as i32));
            for (at, piece) in plan.slots.iter().enumerate().flat_map(|(at, pieces)| pieces.iter().map(move |p| (at, p))) {
                let slot = piece.slot;
                if slot.page != page {
                    continue;
                }
                encoder.set_scissor_rect(metal::MTLScissorRect {
                    x: slot.ax as u64,
                    y: slot.ay as u64,
                    width: slot.w as u64,
                    height: slot.h as u64,
                });
                let (dx, dy) = slot.delta();
                match &batches[at] {
                    PrimitiveBatch::Paths(range) => {
                        let mut vertices = Vec::new();
                        let paths = &scene.paths[range.clone()];
                        for path in piece.members.iter().map(|&m| &paths[m]) {
                            let mut bounds = path.bounds.intersect(&path.content_mask.bounds);
                            bounds.origin.x.0 += dx;
                            bounds.origin.y.0 += dy;
                            // 遮罩按片元的渲染目标坐标判，与裁剪框同挪到页上
                            let mut corner_mask = path.corner_mask.clone();
                            corner_mask.bounds.origin.x.0 += dx;
                            corner_mask.bounds.origin.y.0 += dy;
                            vertices.extend(path.vertices.iter().map(|v| {
                                let mut xy = v.xy_position;
                                xy.x.0 += dx;
                                xy.y.0 += dy;
                                PathRasterizationVertex { xy_position: xy, st_position: v.st_position, color: path.color, bounds, corner_mask: corner_mask.clone() }
                            }));
                        }
                        if vertices.is_empty() {
                            continue;
                        }
                        let binding = writer.write(&vertices)?;
                        encoder.set_render_pipeline_state(&self.paths_rasterization_pipeline_state);
                        encoder.set_vertex_buffer(PathRasterizationInputIndex::Vertices as u64, Some(&binding.buffer), binding.offset as u64);
                        encoder.set_vertex_bytes(
                            PathRasterizationInputIndex::ViewportSize as u64,
                            mem::size_of_val(&local) as u64,
                            &local as *const Size<DevicePixels> as *const c_void,
                        );
                        encoder.set_fragment_buffer(PathRasterizationInputIndex::Vertices as u64, Some(&binding.buffer), binding.offset as u64);
                        encoder.draw_primitives(metal::MTLPrimitiveType::Triangle, 0, vertices.len() as u64);
                    }
                    PrimitiveBatch::Meshes(range) => {
                        let meshes = &scene.meshes[range.clone()];
                        self.draw_meshes_on_page(piece.members.iter().map(|&m| &meshes[m]), (dx, dy), local, encoder);
                    }
                    _ => {}
                }
            }
            encoder.end_encoding();
        }
        Ok(())
    }

    /// 帧上，一批的一簇在批的画序处：从页上按落点以预乘 over 复制回帧
    pub(super) fn draw_atlas_sprites(
        &mut self,
        scene: &Scene,
        batch: &PrimitiveBatch,
        piece: &Piece,
        writer: &mut InstanceBufferWriter,
        viewport_size: Size<DevicePixels>,
        command_encoder: &metal::RenderCommandEncoderRef,
    ) -> Result<()> {
        let slot = piece.slot;
        let rect = slot.rect();
        let (dx, dy) = slot.delta();
        let sprite = |bounds: Bounds<ScaledPixels>| {
            let bounds = bounds.intersect(&rect);
            (!bounds.is_empty()).then(|| AtlasSprite { atlas_origin: [bounds.origin.x.0 + dx, bounds.origin.y.0 + dy], bounds })
        };
        // 同序的 Path 互不相交，逐枚复制；混序的簇与网按有三角形的瓦片复制，瓦片两两不相交，交叠处不复制两遍
        let tiled = || piece.tiles.iter().filter_map(|&(x, y, w, h)| sprite(Bounds { origin: point(ScaledPixels(x), ScaledPixels(y)), size: size(ScaledPixels(w), ScaledPixels(h)) })).collect();
        let sprites: Vec<AtlasSprite> = match batch {
            PrimitiveBatch::Paths(range) => {
                let paths = &scene.paths[range.clone()];
                match (paths.first(), paths.last()) {
                    (Some(first), Some(last)) if first.order == last.order => piece.members.iter().filter_map(|&m| sprite(paths[m].raster_bounds())).collect(),
                    _ => tiled(),
                }
            }
            _ => tiled(),
        };
        if sprites.is_empty() {
            return Ok(());
        }
        let texture = self.atlas_page(slot.page)?;
        let binding = writer.write(&sprites)?;
        command_encoder.set_render_pipeline_state(&self.atlas_sprites_pipeline_state);
        command_encoder.set_vertex_buffer(SpriteInputIndex::Vertices as u64, Some(&self.unit_vertices), 0);
        command_encoder.set_vertex_buffer(SpriteInputIndex::Sprites as u64, Some(&binding.buffer), binding.offset as u64);
        command_encoder.set_vertex_bytes(
            SpriteInputIndex::ViewportSize as u64,
            mem::size_of_val(&viewport_size) as u64,
            &viewport_size as *const Size<DevicePixels> as *const c_void,
        );
        let texture_size = [texture.width() as f32, texture.height() as f32];
        command_encoder.set_vertex_bytes(5, mem::size_of_val(&texture_size) as u64, texture_size.as_ptr() as *const c_void);
        command_encoder.set_fragment_texture(SpriteInputIndex::AtlasTexture as u64, Some(&texture));
        command_encoder.draw_primitives_instanced(metal::MTLPrimitiveType::Triangle, 0, 6, sprites.len() as u64);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 同页的落点两两不相交、都在页里、都在渲染区里；装不下的换页
    #[test]
    fn pack_disjoint_and_inside() {
        let sizes = [(390.0, 290.0), (120.0, 80.0), (200.0, 80.0), (100.0, 60.0), (300.0, 200.0), (50.0, 50.0), (400.0, 300.0)];
        let rects: Vec<Rect4> = sizes.iter().map(|&(w, h)| (0.0, 0.0, w, h)).collect();
        let (placed, extents) = pack(&rects, (400.0, 300.0));
        assert_eq!(placed.len(), sizes.len(), "每批都有落点");
        assert!(extents.len() >= 3, "两张整页大的框各占一页");
        for (i, a) in placed.iter().enumerate() {
            let (ew, eh) = extents[a.page];
            assert!(a.ax + a.w <= ew as f32 && a.ay + a.h <= eh as f32);
            assert!(ew <= 400 && eh <= 300);
            for b in &placed[i + 1..] {
                if a.page == b.page {
                    let apart = a.ax + a.w <= b.ax || b.ax + b.w <= a.ax || a.ay + a.h <= b.ay || b.ay + b.h <= a.ay;
                    assert!(apart, "同页落点相交");
                }
            }
        }
    }

    /// 键在上一帧出现过即稳定；两组各保持入参次序
    #[test]
    fn split_keeps_order() {
        let seen: std::collections::HashMap<u64, ()> = [3, 7, 9].into_iter().map(|k| (k, ())).collect();
        let (steady, moved) = split(&[7, 1, 3, 4, 9], &seen);
        assert_eq!(steady, vec![0, 2, 4]);
        assert_eq!(moved, vec![1, 3]);
    }

    /// 散在两角的成员各成一簇；相交的并成一簇，且并出的框又碰到第三枚时连锁并进；簇框两两不相交，成员升序
    #[test]
    fn cluster_splits_scattered_and_chains_overlaps() {
        let members = vec![(0, (0.0, 0.0, 10.0, 10.0)), (1, (900.0, 900.0, 10.0, 10.0)), (2, (8.0, 8.0, 10.0, 10.0)), (3, (17.0, 0.0, 5.0, 5.0))];
        let groups = cluster(members);
        assert_eq!(groups.len(), 2);
        let corner = groups.iter().find(|g| g.1.contains(&0)).unwrap();
        assert_eq!(corner.1, vec![0, 2, 3], "2 碰 0，并出的框碰 3");
        assert_eq!(corner.0, (0.0, 0.0, 22.0, 18.0));
        for (i, a) in groups.iter().enumerate() {
            for b in &groups[i + 1..] {
                assert!(!overlaps(a.0, b.0));
            }
        }
        // 贴边不并：整数框的右沿即邻框的左沿
        assert_eq!(cluster(vec![(0, (0.0, 0.0, 10.0, 10.0)), (1, (10.0, 0.0, 10.0, 10.0))]).len(), 2);
    }
}
