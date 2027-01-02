// [INPUT]: 依赖 std::rc::Rc，gpui-kit，components::button 的 Button · ButtonVariant::Icon · OnClick，components::scroll 的 ScrollBody，components::tip 的 tip，foundation::{icons::Icon, palette, theme::ink, tokens}，primitives::skin（hairline_strong · modal · part · rim），primitives::soft_edge（HeaderFrost · FooterFrost · FrostStage · FrostEdgeSize），primitives::surface（Look · Rounding · Surface · SurfaceExt）。
// [OUTPUT]: 提供 AlertShell、ModalFooter、ModalShell（含 `.tall(bool)` 长表单舒展档）、modal_close、set_modal_close_label 与 modal_card。
// [POS]: components/modal 的卡面壳体子模块，统一素白 24px 圆角模态卡、呼吸内距、渐进模糊滚动边缘与页脚按钮排；普通档自适应内容并在 61.8% 视口高处启用内滚，tall 档以 88% 视口定高承载双栏与长表单滚动且页脚永不压盖正文。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::*;

use crate::components::button::{Button, ButtonVariant, OnClick};
use crate::components::scroll::ScrollBody;
use crate::components::tip::tip;
use crate::foundation::{icons::Icon, palette as c, theme::ink, tokens};
use crate::primitives::{
    dsl::*,
    skin::{self, hairline_strong},
    soft_edge::{FooterFrost, FrostEdgeSize, FrostStage, HeaderFrost},
    surface::{Look, Surface},
};

/// 弹窗标准底部操作排（对齐 Figma 3035:2018）：右对齐 gap-8；可选左侧危险钮（justify-between）
#[derive(IntoElement)]
pub struct ModalFooter {
    leading: Option<AnyElement>,
    actions: Vec<AnyElement>,
}

impl ModalFooter {
    /// 造一排右对齐操作区
    pub fn new() -> Self {
        Self {
            leading: None,
            actions: Vec::new(),
        }
    }

    /// 左侧操作（如删除危险钮）：给出时自动左右两端对齐
    pub fn leading(mut self, el: impl IntoElement) -> Self {
        self.leading = Some(el.into_any_element());
        self
    }

    /// 右侧追加一颗动作按钮
    pub fn child(mut self, el: impl IntoElement) -> Self {
        self.actions.push(el.into_any_element());
        self
    }
}

impl Default for ModalFooter {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for ModalFooter {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.actions.extend(elements);
    }
}

impl RenderOnce for ModalFooter {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let right = hstack(tokens::space::_8)
            .justify_end()
            .children(self.actions);
        match self.leading {
            Some(lead) => row_between_gap(tokens::space::_12).child(lead).child(right),
            None => row().w_full().justify_end().child(right),
        }
    }
}

/// 长表单 / 双栏工作台模态高度占比（对齐 Web `ModalShell tall` 的 `88dvh`）
const TALL_MAX_HEIGHT: f32 = 0.88;
/// 卡面外框上下 1px 描边总高（与 `seal` 的 `Look::border(1., ...)` 同源）
const SEAL_BORDER_Y: f32 = 2.0;

/// 居中模态的卡（全面对齐 Figma 3035:2018）：rounded-3xl 素白卡面、24px 呼吸内距、20px medium 标题 + 右侧 36×36 正圆关闭钮、无顶底分割线、compact 渐进模糊滚动边缘。
#[derive(IntoElement)]
pub struct ModalShell {
    width: f32,
    tall: bool,
    title: Option<SharedString>,
    description: Option<SharedString>,
    on_close: Option<OnClick>,
    footer: Option<AnyElement>,
    children: Vec<AnyElement>,
}

impl ModalShell {
    /// 一张空卡（宽 modal_width::_2XL 500px，落在 460–512px 档）。
    pub fn new() -> Self {
        Self {
            width: tokens::modal_width::_2XL,
            tall: false,
            title: None,
            description: None,
            on_close: None,
            footer: None,
            children: Vec::new(),
        }
    }
    /// 卡宽：只收 tokens::modal_width 的档。
    pub fn width(mut self, w: f32) -> Self {
        self.width = w;
        self
    }
    /// 长表单 / 双栏工作台档（对齐 Web `ModalShell tall`）：以 88% 视口定高舒展承载长内容滚动。
    pub fn tall(mut self, on: bool) -> Self {
        self.tall = on;
        self
    }
    /// 标题（style::TITLE）。
    pub fn title(mut self, t: impl Into<SharedString>) -> Self {
        self.title = Some(t.into());
        self
    }
    /// 标题下的说明（SM regular FAINT_FOREGROUND）。
    pub fn description(mut self, d: impl Into<SharedString>) -> Self {
        self.description = Some(d.into());
        self
    }
    /// 右上 36×36 正圆关闭钮。
    pub fn on_close(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(f));
        self
    }
    /// 页脚：正文之下一行（px-24 pt-16 pb-20，无顶线），推荐传 ModalFooter。
    pub fn footer(mut self, el: impl IntoElement) -> Self {
        self.footer = Some(el.into_any_element());
        self
    }
    /// 追加正文。
    pub fn child(mut self, el: impl IntoElement) -> Self {
        self.children.push(el.into_any_element());
        self
    }
}

impl Default for ModalShell {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for ModalShell {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for ModalShell {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        use tokens::space;
        let card_bg = ink(c::CARD, cx);
        let show_close = self.on_close.is_some();
        let has_header = self.title.is_some() || show_close;
        let has_footer = self.footer.is_some();

        // 页头：透明绝对悬浮、px-24 pt-24 pb-12，20px medium 标题 + 36px 正圆 ✕，背后铺 compact HeaderFrost
        let head = has_header.then(|| {
            let close = self.on_close.map(|f| {
                div()
                    .mr_n(-space::_6)
                    .child(modal_close(true, move |e, w, cx| f(e, w, cx), cx))
            });
            let title_el = match self.title {
                Some(t) => div()
                    .grow()
                    .truncate()
                    .type_style(style::TITLE)
                    .fg(cx)
                    .child(t)
                    .into_any_element(),
                None => spacer().into_any_element(),
            };
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .child(HeaderFrost::new(card_bg).size(FrostEdgeSize::Compact))
                .child(
                    row_between_gap(space::_16)
                        .relative()
                        .px_n(space::_24)
                        .ptb(space::_24, space::_12)
                        .child(title_el)
                        .children(close),
                )
        });

        let description = self
            .description
            .map(|d| faint_label(d, style::NOTE, cx).mb_n(space::_16));

        // 正文铺满全高穿行悬浮页头背后：24px 呼吸距 + 有页头时顶让 84px（64 + 20）
        // 内层包裹 fixed_box()（flex_shrink: 0）：阻止 Taffy 压缩长正文至滚动视口高，保证溢出可滚
        let pad_top = if has_header {
            space::_64 + space::_20
        } else {
            space::_24
        };
        let pad_bottom = if has_footer { space::_16 } else { space::_24 };
        let inner = col()
            .w_full()
            .fixed_box()
            .px_n(space::_24)
            .ptb(pad_top, pad_bottom)
            .children(description)
            .children(self.children);

        let scroll_id = ElementId::NamedInteger(
            "modal-body".into(),
            ((self.width.max(0.) as u64) << 1) | u64::from(self.tall),
        );
        let body = if self.tall {
            ScrollBody::new(scroll_id)
                .flex()
                .flex_col()
                .flex_1()
                .w_full()
                .min_h_0()
                .bar()
                .child(inner)
        } else {
            ScrollBody::new(scroll_id)
                .flex()
                .flex_col()
                .flex_initial()
                .w_full()
                .min_h_0()
                .bar()
                .child(inner)
        };

        // 页脚：px-24 pt-16 pb-20 无顶线，fixed_box 在弹性列底端占位、永不压正文；无页脚时底部铺 compact FooterFrost
        let footer = self.footer.map(|f| {
            div()
                .relative()
                .fixed_box()
                .w_full()
                .bg(card_bg)
                .px_n(space::_24)
                .ptb(space::_16, space::_20)
                .child(f)
        });
        let bottom_frost =
            (!has_footer).then(|| FooterFrost::new(card_bg).size(FrostEdgeSize::Compact));

        let viewport = window.viewport_size();
        let ratio = if self.tall {
            TALL_MAX_HEIGHT
        } else {
            tokens::role::modal::MAX_HEIGHT
        };
        let max_h = viewport.height * ratio;
        let inner_max_h = (max_h - px(SEAL_BORDER_Y)).max(px(0.));
        let max_w = (viewport.width - px(space::_32)).max(px(0.));

        let stage = if self.tall {
            FrostStage::new().overflow_hidden()
        } else {
            // 非 tall 模式由正文自然撑高并在 inner_max_h 封顶，避免不定高父盒下的 h-full/flex-1 导致正文裁切失滚
            FrostStage::new()
                .h(Length::Auto)
                .flex_initial()
                .max_h(inner_max_h)
                .overflow_hidden()
        }
        .child(body)
        .children(head)
        .children(footer)
        .children(bottom_frost);

        let content = if self.tall {
            col().min_h_0().w_n(self.width).max_w(max_w).h(max_h).max_h(max_h)
        } else {
            col().min_h_0().w_n(self.width).max_w(max_w).max_h(max_h)
        }
        .fg(cx)
        .child(stage);
        seal(content, cx)
    }
}

/// 关闭钮悬停签的字：宿主按语言取 CCi18N（common.close）交进来，cell-ui 不读文案
#[derive(Default)]
struct CloseLabel(SharedString);

impl Global for CloseLabel {}

    /// 装关闭钮悬停签的字（「关闭」）；字没变不写。签上另缀「(Esc)」键名
pub fn set_modal_close_label(label: impl Into<SharedString>, cx: &mut App) {
    let label = label.into();
    if cx.try_global::<CloseLabel>().is_some_and(|l| l.0 == label) {
        return;
    }
    cx.set_global(CloseLabel(label));
}

/// 全站唯一 Alert 确认弹窗范式（1:1 对齐 Web AlertModal）：
/// - 宽 480px（tokens::modal_width::CONFIRM），舒展大圆角素白卡面
/// - 点击遮罩背景、Esc 或取消关闭
/// - 大标题（style::HEAD）+ 说明正文（style::BODY）
/// - 确认动作采用纯黑底极简胶囊（ButtonVariant::Primary）
#[derive(IntoElement)]
pub struct AlertShell {
    title: SharedString,
    description: Option<SharedString>,
    cancel_label: Option<SharedString>,
    confirm_label: Option<SharedString>,
    on_cancel: Option<OnClick>,
    on_confirm: Option<OnClick>,
    children: Vec<AnyElement>,
}

impl AlertShell {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            description: None,
            cancel_label: None,
            confirm_label: None,
            on_cancel: None,
            on_confirm: None,
            children: Vec::new(),
        }
    }

    /// 标题下方的说明正文（style::BODY）
    pub fn description(mut self, desc: impl Into<SharedString>) -> Self {
        let s: SharedString = desc.into();
        if !s.is_empty() {
            self.description = Some(s);
        }
        self
    }

    /// 取消钮（浅灰极简胶囊）
    pub fn cancel(
        mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.cancel_label = Some(label.into());
        self.on_cancel = Some(Rc::new(f));
        self
    }

    /// 确认钮（纯黑底极简胶囊 ButtonVariant::Primary）
    pub fn confirm(
        mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.confirm_label = Some(label.into());
        self.on_confirm = Some(Rc::new(f));
        self
    }

    /// 可选附加正文区（如输入框或勾选开关）
    pub fn child(mut self, el: impl IntoElement) -> Self {
        self.children.push(el.into_any_element());
        self
    }
}

impl RenderOnce for AlertShell {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        use tokens::space;
        let max_h = window.viewport_size().height * tokens::role::modal::MAX_HEIGHT;

        let title_el = div()
            .w_full()
            .type_style(style::HEAD)
            .fg(cx)
            .child(self.title);

        let desc_el = self.description.map(|d| {
            div()
                .mt_n(space::_14)
                .w_full()
                .type_style(style::BODY)
                .muted_fg(cx)
                .child(d)
        });

        let extra_el = (!self.children.is_empty())
            .then(|| col().mt_n(space::_16).w_full().children(self.children));

        let mut footer = hstack(space::_10).mt_n(space::_28).w_full().justify_end();
        if let (Some(label), Some(on_cancel)) = (self.cancel_label, self.on_cancel) {
            footer = footer.child(
                Button::new("alert-cancel")
                    .variant(ButtonVariant::Secondary)
                    .label(label)
                    .on_click(move |e, w, cx| on_cancel(e, w, cx)),
            );
        }
        if let (Some(label), Some(on_confirm)) = (self.confirm_label, self.on_confirm) {
            footer = footer.child(
                Button::new("alert-confirm")
                    .variant(ButtonVariant::Primary)
                    .label(label)
                    .on_click(move |e, w, cx| on_confirm(e, w, cx)),
            );
        }

        let content = col()
            .w_n(tokens::modal_width::CONFIRM)
            .max_h(max_h)
            .px_n(space::_28)
            .ptb(space::_28, space::_24)
            .fg(cx)
            .child(title_el)
            .children(desc_el)
            .children(extra_el)
            .child(footer);

        seal(content, cx)
    }
}

/// 模态的统一关闭钮：ButtonVariant::Icon（36×36 正圆透明钮，18px 细线 ✕），悬停签「关闭 (Esc)」（esc_hint 为否只写「关闭」）；
/// ModalShell 右端与宿主自排模态卡（设置窗右上角）同取这一枚，点按不冒泡
pub fn modal_close(
    esc_hint: bool,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let label = cx
        .try_global::<CloseLabel>()
        .map(|l| l.0.clone())
        .unwrap_or_default();
    let hint: SharedString = if esc_hint {
        format!("{label} (Esc)").into()
    } else {
        label
    };
    div().id("modal-close-slot").tooltip(tip(hint)).child(
        Button::new("modal-close")
            .variant(ButtonVariant::Icon)
            .icon(Icon::Close)
            .on_click(move |e, w, cx| {
                cx.stop_propagation();
                on_close(e, w, cx)
            }),
    )
}

/// 宿主自排的整块模态卡：与 ModalShell 同一张 seal，content 是唯一内容，厚度 rim 压在它之上。
pub fn modal_card(content: impl IntoElement, cx: &App) -> Surface<Div> {
    seal(div().child(content), cx)
}

/// 卡（对齐 Figma 3035:2018）：card 实底、hairline-strong 边、radius::SURFACE（24px）与 modal 远影，内容裁圆角，内影归 skin::rim。
fn seal(el: Div, cx: &App) -> Surface<Div> {
    let look = Look::new()
        .fill(ink(c::CARD, cx))
        .border(1., hairline_strong(cx))
        .shadows(skin::part(skin::modal(cx), false))
        .clip();
    el.relative()
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(skin::rim(skin::modal(cx), tokens::radius::SURFACE))
        .squircle_look(tokens::radius::SURFACE, look)
}
