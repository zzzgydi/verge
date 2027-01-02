// [INPUT]: 依赖 std 的 Rc 与 Arc，gpui-kit（div、img、ObjectFit、RenderImage、ScrollHandle、ElementId、SharedString、AnyElement、ClickEvent、Window、App、FluentBuilder），components::button::OnClick，foundation::{icons::Icon, motion::{spinner, transition, tween}, palette, theme::{ink, ink_alpha}, tokens::{style, icon, role::focus, space}}，primitives::{dsl, skin::{hairline, hairline_strong}, soft_edge::rims_x, surface::Look}。
// [OUTPUT]: 提供 ComposerAttachmentStrip（横向可滚动、带左右渐隐软边的待发附件条，按次序给每格排位并让换位滑过去）、ComposerMediaCapsule（136×56px 全圆角胶囊：小图、左下角徽标、铅笔或加载环、关闭钮）、ComposerFileCapsule（220×56px 文件与音频胶囊），以及常量 ATTACHMENT_CAPSULE_W、ATTACHMENT_CAPSULE_H、ATTACHMENT_FILE_W、ATTACHMENT_GAP、ATTACHMENT_ACTION_SIZE。
// [POS]: chat/ 的输入卡行内待发附件胶囊原语，嵌在 ComposerBar 统一大圆角输入卡顶部、文本区正上方。所有附件共用一套 56px 全圆角几何。点开、拖动、右键与焦点归宿主，胶囊只画焦点圈。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::button::OnClick;
use crate::foundation::{
    icons::Icon,
    motion::{spinner, transition, tween},
    palette as c,
    theme::{ink, ink_alpha},
    tokens::{icon, role, space},
};
use crate::primitives::{
    dsl::*,
    skin::{hairline, hairline_strong},
    soft_edge::rims_x,
    surface::Look,
};

/// 媒体附件胶囊宽（逻辑 px，与 56px 高构成宽幅全圆角胶囊）
pub const ATTACHMENT_CAPSULE_W: f32 = 136.;
/// 附件胶囊高（逻辑 px，全圆角半径 28px）
pub const ATTACHMENT_CAPSULE_H: f32 = 56.;
/// 胶囊右侧内置圆形磨砂白操作钮边长（逻辑 px，与 28px 胶囊半径同心）
pub const ATTACHMENT_ACTION_SIZE: f32 = 28.;
/// 圆形磨砂白操作钮内图标边长
const ATTACHMENT_ACTION_ICON: f32 = 13.;
/// 视频胶囊左下角小播放徽标边长
const VIDEO_BADGE_SIZE: f32 = 18.;
/// 文件胶囊宽：条里每一格的宽都定住，换位时算得出各格的去处
pub const ATTACHMENT_FILE_W: f32 = 220.;
/// 条里两格的间隔
pub const ATTACHMENT_GAP: f32 = space::_8;
/// 操作钮之间的间隔与它们到胶囊右沿的距离
const ACTION_GAP: f32 = space::_6;
const ACTION_INSET: f32 = space::_12;
/// 左下角徽标到胶囊左沿的距离与最宽
const BADGE_INSET: f32 = space::_10;
const BADGE_MAX_W: f32 = ATTACHMENT_CAPSULE_W - 2. * ATTACHMENT_ACTION_SIZE - ACTION_GAP - ACTION_INSET - BADGE_INSET + space::_2;
/// 文件胶囊左侧图标圆座边长
const FILE_ICON_BADGE: f32 = 32.;

/// 胶囊子元素 id 派生
fn sub_id(id: &ElementId, suffix: &'static str) -> ElementId {
    (id.clone(), suffix).into()
}

/// 胶囊右侧内置的 28×28 圆形磨砂白图标钮（点击拦截冒泡，避免触发整枚胶囊的预览/编辑）
fn frosted_action_btn(
    id: ElementId,
    glyph: Icon,
    on_click: Option<OnClick>,
    cx: &App,
) -> impl IntoElement {
    click_center_sq(id, ATTACHMENT_ACTION_SIZE)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .when_some(on_click, |d, f| {
            d.on_click(move |e, w, cx| {
                cx.stop_propagation();
                f(e, w, cx);
            })
        })
        .child(glyph.el(ATTACHMENT_ACTION_ICON, ink(c::SCRIM, cx)))
        .capsule_look(
            Look::new()
                .fill(ink_alpha(c::INVERSE, 0.88, cx))
                .hover(ink(c::INVERSE, cx))
                .border(1., hairline(cx)),
        )
}

/// 胶囊处理态的 28×28 圆形磨砂白加载指示器
fn frosted_spinner(id: ElementId, cx: &App) -> impl IntoElement {
    center_sq(ATTACHMENT_ACTION_SIZE)
        .child(spinner(id, 16., ink(c::SCRIM, cx)))
        .capsule_look(
            Look::new()
                .fill(ink_alpha(c::INVERSE, 0.82, cx))
                .border(1., hairline(cx)),
        )
}

/// 条里的一格
struct Tile {
    key: ElementId,
    width: f32,
    el: AnyElement,
}

/// 输入卡顶部的横向可滚动待发附件条（左右 CARD 渐隐软边）。每格按次序排位，次序一变就从旧位置滑到新位置
#[derive(IntoElement)]
pub struct ComposerAttachmentStrip {
    id: ElementId,
    scroll: Option<ScrollHandle>,
    tiles: Vec<Tile>,
}

impl ComposerAttachmentStrip {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            scroll: None,
            tiles: Vec::new(),
        }
    }

    /// 宿主自持的滚动位置（拖动近边时滚、键盘换位后跟）；不给即由条自持
    pub fn track(mut self, scroll: &ScrollHandle) -> Self {
        self.scroll = Some(scroll.clone());
        self
    }

    /// 接一格。key 跟着附件走，位移动画据它认出同一格
    pub fn tile(mut self, key: impl Into<ElementId>, width: f32, el: impl IntoElement) -> Self {
        self.tiles.push(Tile {
            key: key.into(),
            width,
            el: el.into_any_element(),
        });
        self
    }
}

impl RenderOnce for ComposerAttachmentStrip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scroll = self.scroll.unwrap_or_else(|| {
            window
                .use_keyed_state(sub_id(&self.id, "scroll"), cx, |_, _| ScrollHandle::new())
                .read(cx)
                .clone()
        });
        let scrolled = -f32::from(scroll.offset().x);
        let rest = f32::from(scroll.max_offset().x) - scrolled;

        let mut next = 0.;
        let mut cells = Vec::with_capacity(self.tiles.len());
        for tile in self.tiles {
            let x = tween(sub_id(&tile.key, "x"), next, transition::GROW, true, window, cx);
            next += tile.width + ATTACHMENT_GAP;
            cells.push(div().absolute().top_0().left(px(x)).w_n(tile.width).child(tile.el));
        }
        let strip = div()
            .id(self.id)
            .relative()
            .w_full()
            .min_w_0()
            .h_n(ATTACHMENT_CAPSULE_H)
            .overflow_x_scroll()
            .track_scroll(&scroll)
            .children(cells);

        div()
            .relative()
            .w_full()
            .min_w_0()
            .child(strip)
            .child(rims_x(ink(c::CARD, cx), scrolled.max(0.), rest.max(0.), cx))
    }
}

/// 键盘焦点在这枚胶囊上：沿边一圈 ring 色，画在胶囊里面，条的裁切碰不到它
fn focus_rim(cx: &App) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .capsule_look(Look::new().border(role::focus::WIDTH, ink(c::RING, cx)))
}

/// 136×56px 全圆角（28px）图片/视频待发胶囊：aspect-fill 裁切预览 + 细发丝边 + 右侧内置圆形磨砂白操作钮（编辑/加载 + 关闭）。
/// 点胶囊本体、拖动与右键归宿主套在外面的那一层
#[derive(IntoElement)]
pub struct ComposerMediaCapsule {
    id: ElementId,
    preview: Option<Arc<RenderImage>>,
    video: bool,
    badge: Option<SharedString>,
    processing: bool,
    focused: bool,
    on_edit: Option<OnClick>,
    on_remove: Option<OnClick>,
}

impl ComposerMediaCapsule {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            preview: None,
            video: false,
            badge: None,
            processing: false,
            focused: false,
            on_edit: None,
            on_remove: None,
        }
    }

    /// 图片或视频首帧的小图，由宿主在后台解好（Cover 等比裁切铺满胶囊）
    pub fn preview(mut self, image: Option<Arc<RenderImage>>) -> Self {
        self.preview = image;
        self
    }

    /// 是否为视频附件（就绪态左下角附极轻播放徽标）
    pub fn video(mut self, video: bool) -> Self {
        self.video = video;
        self
    }

    /// 左下角徽标里的字：视频的时长（如 "0:12"），或图片按原图发的一句
    pub fn badge(mut self, badge: Option<SharedString>) -> Self {
        self.badge = badge.filter(|s| !s.is_empty());
        self
    }

    /// 是否仍在后台解码/提取缩略图（为真时展示轻雾面与圆形加载环，替代编辑钮）
    pub fn processing(mut self, processing: bool) -> Self {
        self.processing = processing;
        self
    }

    /// 键盘焦点在宿主那一层：沿边画焦点圈
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// 点铅笔钮；不给即没有铅笔
    pub fn on_edit(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_edit = Some(Rc::new(f));
        self
    }

    /// 点击右侧关闭 ✕ 钮移出待发队列
    pub fn on_remove(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_remove = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for ComposerMediaCapsule {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let has_preview = self.preview.is_some();
        let preview_el: AnyElement = match self.preview {
            Some(image) => img(image)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            None => center()
                .size_full()
                .child(
                    (if self.video { Icon::Video } else { Icon::Photo })
                        .el(icon::LG, ink(c::MUTED_FOREGROUND, cx)),
                )
                .into_any_element(),
        };

        // 播放键与字同装一枚徽标：视频两样都可有，图片只有字
        let badge = (!self.processing && has_preview && (self.video || self.badge.is_some())).then(|| {
            let tone = ink(c::INVERSE, cx);
            hstack(space::_4)
                .absolute()
                .left(px(BADGE_INSET))
                .bottom(px(space::_8))
                .h_n(VIDEO_BADGE_SIZE)
                .max_w_n(BADGE_MAX_W)
                .px_n(space::_4)
                .children(self.video.then(|| Icon::PlayFill.el(9., tone)))
                .children(self.badge.map(|text| {
                    div()
                        .type_style(style::CAPTION_MEDIUM.tabular())
                        .text_color(tone)
                        .truncate_line()
                        .child(text)
                }))
                .capsule_look(Look::new().fill(ink_alpha(c::MEDIA_STAGE, 0.62, cx)))
        });

        let processing_veil = self
            .processing
            .then(|| div().absolute().inset_0().bg_tone_alpha(c::CARD, 0.34, cx));

        let edit_btn = self.on_edit.filter(|_| !self.processing).map(|f| {
            frosted_action_btn(sub_id(&id, "edit"), Icon::Pen, Some(f), cx).into_any_element()
        });
        let spin_el = self
            .processing
            .then(|| frosted_spinner(sub_id(&id, "spin"), cx).into_any_element());
        let remove_btn = frosted_action_btn(sub_id(&id, "rm"), Icon::Close, self.on_remove, cx);

        let actions = hstack(ACTION_GAP)
            .absolute()
            .inset_0()
            .justify_end()
            .pr_n(ACTION_INSET)
            .children(spin_el)
            .children(edit_btn)
            .child(remove_btn);

        div()
            .id(id)
            .relative()
            .fixed_box()
            .wh(ATTACHMENT_CAPSULE_W, ATTACHMENT_CAPSULE_H)
            .child(preview_el)
            .children(badge)
            .children(processing_veil)
            .child(actions)
            .children(self.focused.then(|| focus_rim(cx)))
            .capsule_look(
                Look::new()
                    .fill(ink(c::MUTED, cx))
                    .border(1., hairline_strong(cx))
                    .clip(),
            )
    }
}

/// 同高 56px 全圆角非媒体文件待发胶囊（文件圆标 + 截断文件名 + 右侧 28px 圆形磨砂白关闭钮）
#[derive(IntoElement)]
pub struct ComposerFileCapsule {
    id: ElementId,
    name: SharedString,
    icon: Icon,
    note: Option<SharedString>,
    processing: bool,
    focused: bool,
    on_remove: Option<OnClick>,
}

impl ComposerFileCapsule {
    pub fn new(id: impl Into<ElementId>, name: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            icon: Icon::File,
            note: None,
            processing: false,
            focused: false,
            on_remove: None,
        }
    }

    /// 圆标里的图形，缺省是文件
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = icon;
        self
    }

    /// 名字下面的一行轻声字（音频的时长）
    pub fn note(mut self, note: Option<SharedString>) -> Self {
        self.note = note.filter(|s| !s.is_empty());
        self
    }

    /// 键盘焦点在宿主那一层：沿边画焦点圈
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn processing(mut self, processing: bool) -> Self {
        self.processing = processing;
        self
    }

    pub fn on_remove(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_remove = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for ComposerFileCapsule {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let badge = center_sq(FILE_ICON_BADGE)
            .child(self.icon.el(icon::MD, ink(c::MUTED_FOREGROUND, cx)))
            .capsule_look(
                Look::new()
                    .fill(ink(c::CARD, cx))
                    .border(1., hairline(cx)),
            );
        let spin_el = self
            .processing
            .then(|| frosted_spinner(sub_id(&id, "spin"), cx).into_any_element());
        let remove_btn = frosted_action_btn(sub_id(&id, "rm"), Icon::Close, self.on_remove, cx);

        hstack(space::_8)
            .id(id)
            .relative()
            .fixed_box()
            .wh(ATTACHMENT_FILE_W, ATTACHMENT_CAPSULE_H)
            .px_n(space::_12)
            .child(badge)
            .child(
                vstack(0.)
                    .grow()
                    .child(trunc_label(self.name, style::LABEL_MEDIUM, c::FOREGROUND, cx))
                    .children(self.note.map(|note| muted_label(note, style::CAPTION.tabular(), cx))),
            )
            .children(spin_el)
            .child(remove_btn)
            .children(self.focused.then(|| focus_rim(cx)))
            .capsule_look(
                Look::new()
                    .fill(ink(c::MUTED, cx))
                    .border(1., hairline_strong(cx))
                    .clip(),
            )
    }
}
