// [INPUT]: 依赖 gpui-kit（gpui 的 div），foundation::theme 的 ink、ink_alpha，foundation::palette 的 inverse 与 scrim（缩略图角标的白字与黑底，浓度 role::scrim::BADGE），primitives::surface 的 Look、Rounding、SurfaceExt（角标与行首图块按平滑圆角路径画），foundation::tokens 的 role::profile、style 与 role::group（行的侧距与字形距），components::button 的 OnClick。
// [OUTPUT]: 提供 shared_grid、SharedTile、SharedRow。shared_grid是媒体方格：三列、格间 sharedGap。SharedTile是一格：图铺满、左下压一行小字。SharedRow是文件、语音、链接的一行：行首图块、标题、灰字、行尾。
// [POS]: components 层的共享内容画法，web ui/shared-items.tsx（手机 CCSharedItems）的同形：资料页与群资料页分段里「媒体、文件、语音、链接」四栏。只画、不取数—— 条目、图与空态由宿主给（格里的图由宿主的图片管线交来，没有就是 muted 底）。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use crate::foundation::tokens::role::group as G;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::button::OnClick;
use crate::foundation::{
    palette as c,
    theme::{ink, ink_alpha},
    tokens::{self, role::profile as P},
};
use crate::primitives::{dsl::*, surface::Look};

/// 三列方格：一行三格、格间 sharedGap，格宽均分、高 = 宽（末行不足三格以空位补齐，格宽不变）
pub fn shared_grid(tiles: Vec<SharedTile>) -> Div {
    let mut rows = Vec::new();
    let mut it = tiles.into_iter().peekable();
    while it.peek().is_some() {
        let mut line = div().flex().w_full().gap_n(P::SHARED_GAP);
        for _ in 0..3 {
            line = match it.next() {
                Some(t) => line.child(t),
                None => line.child(spacer()),
            };
        }
        rows.push(line);
    }
    vstack_full(P::SHARED_GAP).children(rows)
}

/// 共享媒体的一格：图铺满，左下压一行小字。
#[derive(IntoElement)]
pub struct SharedTile {
    id: ElementId,
    thumb: Option<AnyElement>,
    badge: Option<SharedString>,
    on_click: Option<OnClick>,
}

impl SharedTile {
    /// 以 id 造一格。
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            thumb: None,
            badge: None,
            on_click: None,
        }
    }
    /// 格里的图。
    pub fn thumb(mut self, el: impl IntoElement) -> Self {
        self.thumb = Some(el.into_any_element());
        self
    }
    /// 左下一行小字（视频时长）
    pub fn badge(mut self, b: impl Into<SharedString>) -> Self {
        self.badge = Some(b.into());
        self
    }
    /// 点按。
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for SharedTile {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .id(self.id)
            .relative()
            .flex_1()
            .aspect_ratio(1.)
            .overflow_hidden()
            .bg_muted(cx)
            .children(self.thumb.map(|t| div().absolute().inset_0().child(t)))
            // 缩略图角标（时长）是角标，不是阅读字：字号留在 xs（可读字不小于 sm 的例外）
            .when_some(self.badge, |d, b| {
                d.child(
                    div()
                        .absolute()
                        .bottom_1()
                        .left(px(6.))
                        .px_n(tokens::space::_4)
                        .type_style(style::CAPTION)
                        .tone_fg(c::INVERSE, cx)
                        .child(b)
                        .squircle_look(
                            tokens::radius::SM,
                            Look::new().fill(ink_alpha(c::SCRIM, tokens::role::scrim::BADGE, cx)),
                        ),
                )
            })
            .when_some(self.on_click, |d, f| {
                d.cursor_pointer().on_click(move |e, w, cx| f(e, w, cx))
            })
    }
}

/// 共享文件、语音或链接的一行：行首图块、标题、灰字。
#[derive(IntoElement)]
pub struct SharedRow {
    id: ElementId,
    tile: AnyElement,
    bare_tile: bool,
    title: SharedString,
    subtitle: Option<SharedString>,
    on_click: Option<OnClick>,
}

impl SharedRow {
    /// tile：放进边长 sharedTile、圆角 sharedTileRadius 的 muted 方块里的东西（字形或预览图）
    pub fn new(
        id: impl Into<ElementId>,
        tile: impl IntoElement,
        title: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            tile: tile.into_any_element(),
            bare_tile: false,
            title: title.into(),
            subtitle: None,
            on_click: None,
        }
    }
    /// 裸露图块：不套额外灰色底框（供实体折角纸张 FilePaperSheet 直接呈现）
    pub fn bare_tile(mut self, bare: bool) -> Self {
        self.bare_tile = bare;
        self
    }
    /// 标题下的灰字。
    pub fn subtitle(mut self, s: impl Into<SharedString>) -> Self {
        self.subtitle = Some(s.into());
        self
    }
    /// 点按。
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for SharedRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = ink(c::MUTED_FOREGROUND, cx);
        let look = if self.on_click.is_some() {
            Look::new().hover(ink(c::HOVER, cx))
        } else {
            Look::new()
        };
        let tile_el: AnyElement = if self.bare_tile {
            center_sq(P::SHARED_TILE)
                .text_color(muted)
                .child(self.tile)
                .into_any_element()
        } else {
            center_sq(P::SHARED_TILE)
                .overflow_hidden()
                .text_color(muted)
                .child(self.tile)
                .squircle_look(P::SHARED_TILE_RADIUS, Look::new().fill(ink(c::MUTED, cx)))
                .into_any_element()
        };
        row_full(G::ICON_GAP)
            .id(self.id)
            .h_n(P::SHARED_ROW_HEIGHT)
            .px_n(tokens::space::_12)
            .child(tile_el)
            .child(
                grow_col_gap(tokens::space::_2)
                    .child(div().truncate().type_style(style::BASE).fg(cx).child(self.title))
                    .when_some(self.subtitle, |d, s| {
                        d.child(div().truncate().type_style(style::LABEL).text_color(muted).child(s))
                    }),
            )
            .when_some(self.on_click, |d, f| {
                d.cursor_pointer().on_click(move |e, w, cx| f(e, w, cx))
            })
            .squircle_look(tokens::radius::CONTROL, look)
    }
}
