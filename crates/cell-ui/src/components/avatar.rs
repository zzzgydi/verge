// [INPUT]: 依赖 gpui-kit 的 canvas、div、linear_gradient、linear_color_stop 与 Global（几何缓存），geometry::avatar 的 AvatarKind、Rect、avatar_box、badge_rect、frame、inset、porthole，primitives::paint 的 fill、stroke，primitives::picture 的 Picture、Clip、request、layer，foundation::theme 的 ink，foundation::palette 的 avatar-*、muted、muted-foreground、background，foundation::tokens 的 avatar，foundation::icons 的 Icon（群字形），foundation::rules 的 name_initial（没有照片时的那个字），foundation::weight 的字重。
// [OUTPUT]: 提供 Avatar 与 AvatarKind。Avatar 收 kind（Person、Group、Bot、App）、size、name、photo、owner、owner_photo、loading；可克隆，resize 换边长（锚点飞行用）。
// [POS]: components 层画脸的唯一出处。次序同 web ui/avatar.tsx 与 iOS CCAvatar：裁形、底、图、光影。
//        头像律：每张脸都是 3:3.26 舷窗（porthole），形与厚度取 avatar 令牌。人、群、Bot、App 同一画法：细弱舷窗框与上下发丝，种类只决定占位。
//        群脸右下叠群主：avatarBadge 大的一张舷窗人脸，外圈留 avatarBadgeGap 的页底色缝。
//        几何缓存（两代轮换 Global）：轮廓、视窗、窗框与照片裁形 id 只是边长的函数，按它算一次存进 Shapes；照片层 id 按（同一把键, 图址）存。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::foundation::{
    icons::Icon,
    palette as c,
    rules::name_initial,
    theme::ink,
    tokens::avatar as M,
};
use crate::geometry::Outline;
pub use crate::geometry::avatar::AvatarKind;
use crate::geometry::avatar::{Rect, avatar_box, badge_rect, frame, inset, porthole};
use crate::primitives::{
    dsl::*,
    paint::{fill, stroke},
    picture::{self, Clip, Picture, PictureRequest},
};

/// 舷窗头像。可克隆：宿主可按不同边长重画同一张脸
#[derive(IntoElement, Clone)]
pub struct Avatar {
    kind: AvatarKind,
    size: f32,
    name: SharedString,
    loading: bool,
    photo: Option<Picture>,
    owner: Option<SharedString>,
    owner_photo: Option<Picture>,
}

impl Avatar {
    /// size 是令牌里的边长档；实际的盒是 avatar_box(size)，舷窗比它略高略窄
    pub fn new(kind: AvatarKind, size: f32) -> Self {
        Self {
            kind,
            size,
            name: SharedString::default(),
            loading: false,
            photo: None,
            owner: None,
            owner_photo: None,
        }
    }
    /// 换边长（锚点飞行里那一枚逐帧变大变小）；其余不动
    pub fn resize(mut self, size: f32) -> Self {
        self.size = size;
        self
    }
    /// 占位首字的来源
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = name.into();
        self
    }
    /// 照片（没有即落占位）
    pub fn photo(mut self, photo: Option<Picture>) -> Self {
        self.photo = photo;
        self
    }
    /// 群主那张小脸的照片
    pub fn owner_photo(mut self, photo: Option<Picture>) -> Self {
        self.owner_photo = photo;
        self
    }
    /// 群的脸叠群主（右下角 avatarBadge 大的一张人脸，外圈留 avatarBadgeGap 的页底色缝）；不是群不画
    pub fn owner(mut self, name: Option<SharedString>) -> Self {
        self.owner = name;
        self
    }
    /// 骨架行里的脸：只铺底、不落占位
    pub fn loading(mut self, l: bool) -> Self {
        self.loading = l;
        self
    }
}

impl RenderOnce for Avatar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (w, h) = avatar_box(self.size);
        let shape = shape(self.size, cx);
        let size = self.size;

        let photo = self.photo.filter(|_| !self.loading).map(|p| {
            let layer_id = layer_id(size, &shape.clip_id, &p.uri, cx);
            let clip = Clip {
                id: shape.clip_id.clone(),
                outline: shape.body.clone(),
                even_odd: false,
            };
            (
                layer_id,
                picture::request(
                    &PictureRequest {
                        picture: p,
                        size: (w, h),
                        clip: Some(clip),
                    },
                    window,
                    cx,
                ),
            )
        });
        let shown = photo.as_ref().is_some_and(|(_, s)| s.image.is_some());
        let pending = photo.as_ref().is_some_and(|(_, s)| s.pending());

        // 白钮底垫在图下：生成的脸是透明底，形要靠这层底才立得住
        let base = ink(if shown { c::AVATAR_FLOOR } else { c::MUTED }, cx);
        let hairline = ink(c::AVATAR_HAIRLINE, cx);
        let bevel_top = ink(c::AVATAR_BEVEL_TOP, cx);
        let lit = ink(c::AVATAR_PORTHOLE_LIT, cx);
        let shade = ink(c::AVATAR_PORTHOLE_SHADE, cx);
        let fg = ink(c::MUTED_FOREGROUND, cx);

        let light = M::AVATAR_PORTHOLE_LIGHT * M::AVATAR_PERSON_PORTHOLE_LIGHT;

        let under = canvas(|_, _, _| (), {
            let shape = shape.clone();
            move |bounds, _, window, _| fill(window, bounds, &shape.body, base, false)
        })
        .absolute()
        .size_full();

        let over = canvas(|_, _, _| (), {
            let shape = shape.clone();
            move |bounds, _, window, _| {
                // 经典舷窗：外轮廓与视窗之间那一圈按受光角从亮到暗
                let mut from = lit;
                from.a *= light;
                let mut to = shade;
                to.a *= light;
                fill(
                    window,
                    bounds,
                    &shape.band,
                    linear_gradient(
                        M::AVATAR_PORTHOLE_FRAME_ANGLE,
                        linear_color_stop(from, 0.0),
                        linear_color_stop(to, 1.0),
                    ),
                    true,
                );
                stroke(window, bounds, &shape.viewport, M::AVATAR_HAIRLINE, hairline);
                stroke(
                    window,
                    bounds,
                    &shape.outer,
                    M::AVATAR_HAIRLINE + M::AVATAR_BEVEL,
                    bevel_top,
                );
                stroke(window, bounds, &shape.outer, M::AVATAR_HAIRLINE, hairline);
            }
        })
        .absolute()
        .size_full();

        let placeholder = (!self.loading && !shown && !pending).then(|| match self.kind {
            AvatarKind::Group => Icon::Group.el(w / 2., fg).into_any_element(),
            _ => div()
                .drawn_type((w * 0.4).round(), w)
                .text_color(fg)
                .child(name_initial(&self.name))
                .into_any_element(),
        });

        // 群主：右下角一张人脸，外圈一道页底色的缝
        let owner_photo = self.owner_photo;
        let owner = self
            .owner
            .filter(|_| self.kind == AvatarKind::Group && !self.loading)
            .map(|name| {
                let b = badge_rect(w, h);
                let gap = w * M::AVATAR_BADGE_GAP;
                let page = ink(c::BACKGROUND, cx);
                let shape = shape.clone();
                div()
                    .absolute()
                    .left(px(b.x))
                    .top(px(b.y))
                    .wh(b.width, b.height)
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                stroke(window, bounds, &shape.badge_ring, gap, page)
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                    .child(
                        Avatar::new(AvatarKind::Person, self.size * M::AVATAR_BADGE)
                            .name(name)
                            .photo(owner_photo),
                    )
            });

        center()
            .relative()
            .fixed_box()
            .wh(w, h)
            .child(under)
            .when_some(photo, |d, (id, state)| d.child(picture::layer(id, &state)))
            .child(over)
            .when_some(placeholder, |d, p| d.child(p))
            .children(owner)
    }
}

// 几何缓存：两代轮换的表（热表满了整张降成冷表；命中冷表的提回热表）

const SHAPES_HOT: usize = 64;
const LAYERS_HOT: usize = 512;

/// 一张脸的几何：只是边长的函数，与明暗、屏幕缩放无关
struct Shape {
    outer: Outline,
    viewport: Outline,
    /// 窗框：外轮廓 + 视窗两条子路径（奇偶）
    band: Outline,
    /// 底与照片的裁形
    body: Arc<Outline>,
    /// 照片裁形的身份
    clip_id: SharedString,
    /// 群主那张小脸外圈的页底色缝
    badge_ring: Outline,
}

impl Shape {
    fn build(size: f32) -> Self {
        let (w, h) = avatar_box(size);
        let rect = Rect {
            x: 0.,
            y: 0.,
            width: w,
            height: h,
        };
        let outer = porthole(rect);
        let viewport = porthole(inset(rect, w * frame()));
        let body = Arc::new(outer.clone());
        let clip_id = format!("avatar:Porthole:{w}x{h}").into();

        let mut band = outer.clone();
        band.extend(&viewport);

        let b = badge_rect(w, h);
        let gap = w * M::AVATAR_BADGE_GAP;
        let badge_ring = porthole(inset(
            Rect {
                x: 0.,
                y: 0.,
                width: b.width,
                height: b.height,
            },
            -gap / 2.,
        ));
        Self {
            outer,
            viewport,
            band,
            body,
            clip_id,
            badge_ring,
        }
    }
}

/// 两代轮换的一张表
struct Gen<K, V> {
    hot: HashMap<K, V>,
    cold: HashMap<K, V>,
}

impl<K, V> Default for Gen<K, V> {
    fn default() -> Self {
        Self {
            hot: HashMap::new(),
            cold: HashMap::new(),
        }
    }
}

impl<K: Hash + Eq, V: Clone> Gen<K, V> {
    fn get(&mut self, key: K, cap: usize, make: impl FnOnce() -> V) -> V {
        if let Some(v) = self.hot.get(&key) {
            return v.clone();
        }
        let v = self.cold.remove(&key).unwrap_or_else(make);
        if self.hot.len() >= cap {
            self.cold = std::mem::take(&mut self.hot);
        }
        self.hot.insert(key, v.clone());
        v
    }
}

/// 几何键：边长的位型
type ShapeKey = u32;

#[derive(Default)]
struct Shapes {
    shapes: Gen<ShapeKey, Rc<Shape>>,
    layers: Gen<(ShapeKey, SharedString), SharedString>,
}

impl Global for Shapes {}

/// 一张脸的几何：同一边长只算一次
fn shape(size: f32, cx: &mut App) -> Rc<Shape> {
    cx.default_global::<Shapes>()
        .shapes
        .get(size.to_bits(), SHAPES_HOT, || Rc::new(Shape::build(size)))
}

/// 照片层的 id（裁形 id + 图址）：同一张脸、同一张图只拼一次
fn layer_id(
    size: f32,
    clip: &SharedString,
    uri: &SharedString,
    cx: &mut App,
) -> SharedString {
    cx.default_global::<Shapes>().layers.get(
        (size.to_bits(), uri.clone()),
        LAYERS_HOT,
        || format!("{clip}:{uri}").into(),
    )
}
