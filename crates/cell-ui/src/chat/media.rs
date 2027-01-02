// [INPUT]: 依赖 gpui-kit 的 div、canvas、keyed state、Global，primitives::dsl，primitives::picture 的 Picture、Clip、PictureRequest、request、layer，primitives::surface（底色），primitives::paint 的 fill 与 stroke，geometry 的 Outline，viewer 的 Anchor、MediaAnchor，foundation::palette（MUTED、MEDIA_STAGE、INVERSE、BUBBLE_INCOMING_LIT、BUBBLE_INCOMING_EDGE），foundation::theme 的 ink 与 ink_alpha，foundation::icons 的 Icon，foundation::tokens 的 bubble、chat、icon、space。宿主提供内核排好的拼图格。
// [OUTPUT]: 提供 MediaAlbum、稳定身份的 MediaTile、MediaCell、video_pill（缩略图上的播放形与时长）与含活锚点的点击回调。
// [POS]: chat/ 的对话媒体相册。64 项全局 LRU ClipPathCache 复用平滑圆角裁剪轮廓；整块不投影，边由与对侧气泡同构的亮线与暗线勾勒。每格登记 viewer 的活锚点。取数与打开查看器交宿主。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use crate::foundation::{
    icons::Icon,
    palette as c,
    theme::{ink, ink_alpha},
    tokens::{bubble as B, chat as C, icon, space},
};
use crate::geometry::Outline;
use crate::primitives::{
    dsl::*,
    paint::{fill, stroke},
    picture::{self, Clip, Picture, PictureRequest},
    surface::{Look, Rounding, SurfaceExt},
};
use crate::viewer::{Anchor, MediaAnchor};
use std::{rc::Rc, sync::Arc};

use gpui_kit::*;

/// 裁剪轮廓 LRU 缓存容量：覆盖数屏对话媒体，消除每帧重复的平滑圆角三角计算与 Arc 分配
const CLIP_CACHE_CAP: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct ClipKey {
    w: i32,
    h: i32,
    x: i32,
    y: i32,
}

#[derive(Default)]
struct ClipPathCache {
    entries: Vec<(ClipKey, Arc<Outline>)>,
}

impl Global for ClipPathCache {}

impl ClipPathCache {
    fn get_or_build(&mut self, w: f32, h: f32, x: f32, y: f32) -> Arc<Outline> {
        let key = ClipKey {
            w: (w * 10.0).round() as i32,
            h: (h * 10.0).round() as i32,
            x: (x * 10.0).round() as i32,
            y: (y * 10.0).round() as i32,
        };
        if let Some(pos) = self.entries.iter().position(|(k, _)| *k == key) {
            let entry = self.entries.remove(pos);
            let out = entry.1.clone();
            self.entries.push(entry);
            return out;
        }
        let base = MediaAlbum::ROUNDING.rect(w, h).outline();
        let shifted = if x == 0.0 && y == 0.0 {
            base
        } else {
            base.map(|[px, py]| [px - x, py - y])
        };
        let outline = Arc::new(shifted);
        if self.entries.len() >= CLIP_CACHE_CAP {
            self.entries.remove(0);
        }
        self.entries.push((key, outline.clone()));
        outline
    }
}

/// 一格媒体：图（没有来路即只铺底，比如还在本机哈希的乐观消息）、是不是视频与它的时长字样
#[derive(Clone, Debug)]
pub struct MediaTile {
    pub id: SharedString,
    pub picture: Option<Picture>,
    pub video: bool,
    pub duration: Option<SharedString>,
}

/// 一格的框（点，原点在整块左上）
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaCell {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// 点开一格：格序与各格的活锚点（查看器从锚点飞出、飞回）
type OnOpen = Rc<dyn Fn(usize, Vec<Anchor>, &mut Window, &mut App)>;

/// 媒体相册：按内核给的拼图画一组图与视频封面。
#[derive(IntoElement)]
pub struct MediaAlbum {
    id: ElementId,
    tiles: Vec<MediaTile>,
    cells: Vec<MediaCell>,
    size: (f32, f32),
    time: Option<SharedString>,
    on_open: Option<OnOpen>,
}

impl MediaAlbum {
    /// 格与 tiles 同序（宿主用内核的 mosaic 排好），整块尺寸取各格外沿
    pub fn new(id: impl Into<ElementId>, tiles: Vec<MediaTile>, cells: Vec<MediaCell>) -> Self {
        let w = cells
            .iter()
            .map(|c| c.x + c.width)
            .fold(0., f32::max)
            .round();
        let h = cells
            .iter()
            .map(|c| c.y + c.height)
            .fold(0., f32::max)
            .round();
        Self {
            id: id.into(),
            tiles,
            cells,
            size: (w, h),
            time: None,
            on_open: None,
        }
    }

    /// 组尾时刻：压在右下角的签上
    pub fn time(mut self, t: Option<SharedString>) -> Self {
        self.time = t;
        self
    }

    /// 点开某一格：交出格的序号与全部格的活锚点，宿主据此开查看器。
    pub fn on_open(
        mut self,
        open: impl Fn(usize, Vec<Anchor>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open = Some(Rc::new(open));
        self
    }

    /// 整块的角（与气泡同一平滑度）：面、影与各格预裁同读
    const ROUNDING: Rounding = Rounding::new(C::IMAGE_RADIUS, B::CORNER_SMOOTHING);

    /// 整块的外轮廓
    fn outline(&self) -> Outline {
        Self::ROUNDING.rect(self.size.0, self.size.1).outline()
    }

    /// 各格的取图请求，宿主据此预取
    pub fn requests(&self) -> Vec<PictureRequest> {
        let outline = self.outline();
        let (w, h) = self.size;
        self.tiles
            .iter()
            .zip(&self.cells)
            .filter_map(|(t, cell)| {
                let picture = t.picture.clone()?;
                let (x, y) = (cell.x, cell.y);
                let clip = Clip {
                    id: format!("album:{w}x{h}:{x},{y}").into(),
                    outline: Arc::new(outline.map(|[px, py]| [px - x, py - y])),
                    even_odd: false,
                };
                Some(PictureRequest {
                    picture,
                    size: (cell.width, cell.height),
                    clip: Some(clip),
                })
            })
            .collect()
    }

    /// 渲染路径专用：走 64 项全局 LRU ClipPathCache 复用裁剪轮廓，避免每帧重复计算超椭圆
    fn cached_requests(&self, cx: &mut App) -> Vec<PictureRequest> {
        let (w, h) = self.size;
        let cache = cx.default_global::<ClipPathCache>();
        self.tiles
            .iter()
            .zip(&self.cells)
            .filter_map(|(t, cell)| {
                let picture = t.picture.clone()?;
                let (x, y) = (cell.x, cell.y);
                let outline = cache.get_or_build(w, h, x, y);
                let clip = Clip {
                    id: format!("album:{w}x{h}:{x},{y}").into(),
                    outline,
                    even_odd: false,
                };
                Some(PictureRequest {
                    picture,
                    size: (cell.width, cell.height),
                    clip: Some(clip),
                })
            })
            .collect()
    }
}

/// 视频缩略图上的一枚签：播放形，后随时长（时长不明即只有播放形）；停在哪一角由宿主摆
pub fn video_pill(duration: Option<SharedString>, cx: &App) -> Div {
    let fg = ink(c::INVERSE, cx);
    pill_shell(cx)
        .flex()
        .items_center()
        .gap_n(space::_4)
        .child(Icon::PlayFill.el(icon::XS, fg))
        .children(duration)
}

fn pill(text: SharedString, cx: &App) -> Div {
    pill_shell(cx).child(text)
}

/// 媒体上的小签（时长签、时间签、视频签同一画法）：压暗的胶囊、白字
fn pill_shell(cx: &App) -> Div {
    div()
        .absolute()
        .round_full()
        .pxy(C::MEDIA_PILL_PAD_H, C::MEDIA_PILL_PAD_V)
        .bg(ink_alpha(c::MEDIA_STAGE, C::MEDIA_PILL_SHADE, cx))
        .type_style(style::LABEL)
        .text_color(ink(c::INVERSE, cx))
        .whitespace_nowrap()
}

/// 视频封面正中的播放圆钮（压暗底 + 白三角，web PlayButton 的 16 格路径）
fn play(cx: &App) -> Div {
    let s = C::VIDEO_PLAY_SIZE;
    let k = s * 0.4 / 16.;
    let o = (s - s * 0.4) / 2.;
    let mut tri = Outline::new();
    tri.move_to([o + 5. * k, o + 3.2 * k]);
    tri.line_to([o + 5. * k, o + 12.8 * k]);
    tri.line_to([o + 13.4 * k, o + 8. * k]);
    tri.close();
    let fg = ink(c::INVERSE, cx);
    center().absolute().size_full().child(
        div()
            .size(px(s))
            .round_full()
            .bg(ink_alpha(c::MEDIA_STAGE, C::MEDIA_PILL_SHADE, cx))
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, window, _| fill(window, b, &tri, fg, false),
                )
                .size_full(),
            ),
    )
}

impl RenderOnce for MediaAlbum {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (w, h) = self.size;
        let requests = self.cached_requests(cx);
        let muted = ink(c::MUTED, cx);
        let rim_lit = ink(c::BUBBLE_INCOMING_LIT, cx);
        let rim_edge = ink(c::BUBBLE_INCOMING_EDGE, cx);
        let rim_outline = cx
            .default_global::<ClipPathCache>()
            .get_or_build(w, h, 0.0, 0.0);
        let mut reqs = requests.into_iter();
        let mut cells = Vec::with_capacity(self.tiles.len());
        let anchors: Vec<_> = self
            .tiles
            .iter()
            .map(|tile| {
                window.use_keyed_state(
                    SharedString::from(format!("media-anchor:{}", tile.id)),
                    cx,
                    |_, _| MediaAnchor::default(),
                )
            })
            .collect();
        let weak: Vec<_> = anchors.iter().map(Entity::downgrade).collect();
        for (i, (tile, cell)) in self.tiles.iter().zip(&self.cells).enumerate() {
            let layer = tile.picture.as_ref().and_then(|_| reqs.next()).map(|req| {
                let state = picture::request(&req, window, cx);
                let id = format!("media:{}@{}x{}", req.picture.uri, cell.width, cell.height);
                picture::layer(id, &state).into_any_element()
            });
            let duration = tile.duration.clone().filter(|_| tile.video).map(|d| {
                pill(d, cx)
                    .left(px(C::VIDEO_BADGE_INSET))
                    .top(px(C::VIDEO_BADGE_INSET))
            });
            let anchor = anchors[i].clone();
            let (left, top) = (cell.x <= 0.5, cell.y <= 0.5);
            let (right, bottom) = (
                (cell.x + cell.width - w).abs() <= 0.5,
                (cell.y + cell.height - h).abs() <= 0.5,
            );
            let radii = [left && top, right && top, right && bottom, left && bottom]
                .map(|outer| if outer { C::IMAGE_RADIUS } else { 0. });
            let (open, weak) = (self.on_open.clone(), weak.clone());
            cells.push(
                div()
                    .id(i)
                    .absolute()
                    .left(px(cell.x))
                    .top(px(cell.y))
                    .wh(cell.width, cell.height)
                    .cursor_pointer()
                    .child(
                        canvas(
                            move |bounds, window, cx| {
                                let visible = bounds.intersect(&window.content_mask().bounds);
                                let live = (visible == bounds
                                    && bounds.size.width > px(0.)
                                    && bounds.size.height > px(0.))
                                .then(|| crate::viewer::rect(bounds));
                                anchor.update(cx, |a, _| {
                                    a.bounds = live;
                                    a.radii = radii;
                                });
                            },
                            |_, _, _, _| (),
                        )
                        .absolute()
                        .size_full(),
                    )
                    .on_click(move |_, window, cx| {
                        if let Some(open) = &open {
                            cx.stop_propagation();
                            open(i, weak.clone(), window, cx);
                        }
                    })
                    .children(layer)
                    .children(tile.video.then(|| play(cx)))
                    .children(duration),
            );
        }
        let time = self.time.map(|t| {
            pill(t, cx)
                .right(px(C::VIDEO_BADGE_INSET))
                .bottom(px(C::VIDEO_BADGE_INSET))
        });
        // 对侧用户气泡同构轮廓：亮线 lit + 外沿暗线 edge 勾勒在图片顶层（零外投影）
        let rim = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                stroke(window, bounds, &rim_outline, B::SKIN_LIT, rim_lit);
                stroke(window, bounds, &rim_outline, B::SKIN_EDGE, rim_edge);
            },
        )
        .absolute()
        .size_full();
        div()
            .id(self.id)
            .relative()
            .fixed_box()
            .wh(w, h)
            .children(cells)
            .children(time)
            .child(rim)
            .surface(Self::ROUNDING, Look::new().fill(muted))
            .into_any_element()
    }
}
