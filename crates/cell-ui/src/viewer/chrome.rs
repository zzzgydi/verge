// [INPUT]: 依赖 gpui-kit 的 div、Stateful；依赖 foundation 的 Icon、motion::spinner（载入圈）、foundation::palette 的 MEDIA_* 色、theme::ink、foundation::tokens 的 media_viewer；依赖 primitives::dsl、primitives::skin 的 media_glass、media_button 与 surface；依赖 components 的 Button、tip；依赖 slider.rs 的 ViewerSlider。
// [OUTPUT]: 提供查看器的件 overlay、backdrop、surface、stage_fill、content、layer、control、named、text_control、chrome_button、top_right、counter、edge、bottom_bar、filmstrip、pill、card、center、center_button、center_spinner、notice、key_tip、progress、volume；对 viewer 提供 tip_chip。
// [POS]: viewer 的皮。一切玻璃件都是 skin::media_glass，白钮都是 Button media。媒体面与舞台底的角是 GPUI 圆弧：动画盒的角每帧在变，位图与视频只能走精灵圆弧裁切。ast-grep 的 desktop-surface-only 因此放行本文件。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::{
    button::{Button, ButtonVariant},
    tip::tip,
};
use crate::foundation::{
    icons::Icon, motion, palette as c, theme::ink, tokens::media_viewer as V,
};
use crate::primitives::{
    dsl::*,
    skin::{media_button, media_glass},
    surface::{Rounding, Surface},
};

use super::{Rect, slider::ViewerSlider};

/// 中央大钮里的字形：圆的一半
const CENTER_ICON: f32 = V::CENTER_PLAY / 2.;
/// 小签（悬停时间、键盘反馈）的高与进度行热区同高，圆角取半高
const TIP_HEIGHT: f32 = V::SCRUB_ROW;

pub(super) fn positioned(bounds: Rect) -> Div {
    div()
        .absolute()
        .left(px(bounds[0]))
        .top(px(bounds[1]))
        .wh(bounds[2], bounds[3])
}

/// 媒体面保持单独的圆角与裁剪，Surface / 图片都由宿主作为 child 传入。
pub fn surface(bounds: Rect, radius: f32, content: impl IntoElement) -> Div {
    positioned(bounds)
        .rounded(px(radius))
        .overflow_hidden()
        .child(content)
}

/// 查看器的根：铺满窗口、挡住下面的点按。
pub fn overlay() -> Stateful<Div> {
    div().id("media-viewer").absolute().inset_0().occlude()
}
/// 背幕：media-backdrop 近黑、日夜同值、不模糊（背后本就看不见，模糊整页是纯开销）
pub fn backdrop(opacity: f32, cx: &App) -> Stateful<Div> {
    div()
        .id("viewer-backdrop")
        .absolute()
        .inset_0()
        .bg_tone(c::MEDIA_BACKDROP, cx)
        .opacity(opacity)
}
/// 舞台底：纯黑，竖视频两侧的留黑
pub fn stage_fill(bounds: Rect, corners: Corners<Pixels>, cx: &App) -> Div {
    positioned(bounds)
        .bg_tone(c::MEDIA_STAGE, cx)
        .rounded_tl(corners.top_left)
        .rounded_tr(corners.top_right)
        .rounded_br(corners.bottom_right)
        .rounded_bl(corners.bottom_left)
}
/// 媒体面里的内容盒。
pub fn content() -> Div {
    div().size_full().relative()
}
/// 按不透明度叠的一层。
pub fn layer(opacity: f32) -> Div {
    div().absolute().inset_0().opacity(opacity)
}

/// 卡内白钮：Button media，几何自带 barButton / barIcon
pub fn control(id: impl Into<ElementId>) -> Button {
    Button::new(id).variant(ButtonVariant::Media)
}

/// 带 Tip 名字的包装。
pub fn named(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    child: impl IntoElement,
) -> Stateful<Div> {
    div().id(id).tooltip(tip(text)).child(child)
}

/// 字样件（时间、倍速、缩放比例）：同 media 白钮的皮，高 barButton、最窄一颗钮、左右 speedPadH 的胶囊，13 号等宽数字；pressed 是菜单开着的常亮
pub fn text_control(id: impl Into<ElementId>, pressed: bool, cx: &App) -> Surface<Stateful<Div>> {
    div()
        .id(id)
        .cursor_pointer()
        .tone_fg(c::INVERSE, cx)
        .centered()
        .fixed_box()
        .h_n(V::BAR_BUTTON)
        .min_w_n(V::BAR_BUTTON)
        .px_n(V::SPEED_PAD_H)
        .whitespace_nowrap()
        .type_style(style::BASE.tabular())
        .capsule_look(media_button(false, pressed, cx))
}

/// 玻璃圆钮：chromeButton 的玻璃环托一颗 media 白钮（40 = 36 + 2 × 2），字形 chromeIcon
pub fn chrome_button(button: Button, cx: &App) -> Div {
    media_glass(Rounding::capsule(), cx)
        .sq(V::CHROME_BUTTON)
        .centered()
        .child(button.icon_size(V::CHROME_ICON).round())
}

/// 右上：关闭
pub fn top_right(child: impl IntoElement) -> Div {
    div()
        .absolute()
        .right(px(V::CHROME_INSET))
        .top(px(V::CHROME_INSET))
        .child(child)
}
/// 左上：计数「3 / 12」，与关闭钮中线对齐，13 号 media-foreground-muted 等宽数字
pub fn counter(text: impl Into<SharedString>, cx: &App) -> Div {
    row()
        .absolute()
        .left(px(V::CHROME_INSET))
        .top(px(V::CHROME_INSET))
        .h_n(V::CHROME_BUTTON)
        .type_style(style::BASE.tabular())
        .tone_fg(c::MEDIA_FOREGROUND_MUTED, cx)
        .child(text.into())
}
/// 左右边缘、竖直居中：上一个 / 下一个
pub fn edge(left: bool, child: impl IntoElement) -> Div {
    row()
        .absolute()
        .top_0()
        .bottom_0()
        .map(|d| {
            if left {
                d.left(px(V::CHROME_INSET))
            } else {
                d.right(px(V::CHROME_INSET))
            }
        })
        .child(child)
}
/// 全屏底部三栏浮条：左发件人/时间，中胶片缩略图带，右液态玻璃工具胶囊（Telegram macOS 全屏查看器范式）
pub fn bottom_bar(
    left: impl IntoElement,
    center: impl IntoElement,
    right: impl IntoElement,
) -> Stateful<Div> {
    div()
        .id("viewer-bottom-bar")
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .px_n(V::CHROME_INSET)
        .pb_n(V::CHROME_INSET)
        .pt_n(V::BAR_PADDING)
        .flex()
        .items_center()
        .justify_between()
        .gap_n(V::BAR_CLUSTER_GAP)
        .occlude()
        .child(div().flex_1().min_w_0().flex().items_center().child(left))
        .child(div().flex_none().flex().items_center().justify_center().child(center))
        .child(div().flex_1().min_w_0().flex().items_center().justify_end().child(right))
}

/// 胶片缩略图托盘：薄黑玻璃底托起多图缩略条
pub fn filmstrip(cx: &App) -> Div {
    media_glass(Rounding::squircle(V::BAR_PADDING + 4.), cx)
        .px_n(V::BAR_BUTTON_GAP)
        .py_n(V::BAR_BUTTON_GAP)
        .flex()
        .items_center()
        .gap_n(V::BAR_BUTTON_GAP)
}

/// 缩放胶囊：同皮、高 chromeButton，钮是 media 白钮
pub fn pill(cx: &App) -> Div {
    media_glass(Rounding::capsule(), cx)
        .h_n(V::CHROME_BUTTON)
        .px_n((V::CHROME_BUTTON - V::BAR_BUTTON) / 2.)
        .flex()
        .items_center()
        .gap_n(V::BAR_BUTTON_GAP)
}

/// 控制卡：舞台里的两行黑玻璃（上行整宽进度、下行左右两簇钮）
pub fn card(
    bar: Rect,
    scrub: impl IntoElement,
    left: Vec<AnyElement>,
    right: Vec<AnyElement>,
    cx: &App,
) -> Div {
    media_glass(Rounding::squircle(V::BAR_RADIUS), cx)
        .absolute()
        .left(px(bar[0]))
        .top(px(bar[1]))
        .wh(bar[2], bar[3])
        .p_n(V::BAR_PADDING)
        .flex()
        .flex_col()
        .child(
            row()
                .relative()
                .h_n(V::SCRUB_ROW)
                .px_n(V::SCRUB_INSET)
                .child(scrub),
        )
        .child(
            row()
                .relative()
                .h_n(V::BAR_BUTTON)
                .justify_between()
                .child(hstack(V::BAR_BUTTON_GAP).children(left))
                .child(hstack(V::BAR_BUTTON_GAP).children(right)),
        )
}

/// 中央件的位：舞台正中
pub fn center(stage: Rect, child: impl IntoElement) -> Div {
    positioned(stage).centered().child(child)
}
/// 中央大钮（重播）：玻璃圆 centerPlay，字形取圆的一半
pub fn center_button(id: impl Into<ElementId>, icon: Icon, cx: &App) -> Stateful<Div> {
    media_glass(Rounding::capsule(), cx)
        .id(id)
        .size(px(V::CENTER_PLAY))
        .centered()
        .cursor_pointer()
        .child(icon.el(CENTER_ICON, ink(c::INVERSE, cx)))
}
/// 中央转圈：玻璃圆里的 spinner；减弱动效时 spinner 停在起点、显静止字形
pub fn center_spinner(cx: &App) -> AnyElement {
    media_glass(Rounding::capsule(), cx)
        .size(px(V::CENTER_PLAY))
        .centered()
        .child(motion::spinner(
            "viewer-spinner",
            CENTER_ICON,
            ink(c::INVERSE, cx),
        ))
        .into_any_element()
}
/// 玻璃卡：一行状态字（失败 / 不支持 / 加载中），可带 media 文字钮（重试）
pub fn notice(text: impl Into<SharedString>, action: Option<AnyElement>, cx: &App) -> Div {
    media_glass(Rounding::squircle(V::BAR_RADIUS), cx)
        .flex()
        .items_center()
        .gap_n(V::BAR_CLUSTER_GAP)
        .p_n(V::BAR_PADDING)
        .type_style(style::BASE)
        .max_w_full()
        .child(div().grow().px_n(V::SPEED_PAD_H).child(text.into()))
        .children(action)
}

/// 玻璃小签：12 号等宽数字，高同进度行热区（悬停时间、键盘调音量与倍速的反馈）
pub(super) fn tip_chip(text: impl Into<SharedString>, cx: &App) -> Div {
    media_glass(Rounding::capsule(), cx)
        .fixed_box()
        .h_n(TIP_HEIGHT)
        .px_n(V::SPEED_PAD_H)
        .flex()
        .items_center()
        .type_style(style::LABEL.tabular())
        .whitespace_nowrap()
        .child(div().relative().child(text.into()))
}

/// 键盘反馈的小签：控制卡上方 tipGap 处、居中
pub fn key_tip(bar: Rect, text: impl Into<SharedString>, cx: &App) -> Div {
    positioned([bar[0], bar[1] - V::TIP_GAP - TIP_HEIGHT, bar[2], TIP_HEIGHT])
        .flex()
        .justify_center()
        .child(tip_chip(text, cx))
}

/// 进度条 / 音量条（gpui-base 无皮 slider 的行为，皮只在这里）
pub fn progress(slider: ViewerSlider) -> impl IntoElement {
    div().id("viewer-progress").w_full().min_w_0().child(slider)
}
/// 音量：静音钮右侧展开 volumeWidth（收起时宽 0、不占位）
pub fn volume(slider: ViewerSlider, open: bool) -> Stateful<Div> {
    div()
        .id("viewer-volume")
        .fixed_box()
        .overflow_hidden()
        .w_n(if open { V::VOLUME_WIDTH } else { 0. })
        .child(slider)
}
