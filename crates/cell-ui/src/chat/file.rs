// [INPUT]: 依赖 std::path::PathBuf，gpui-kit（gpui 的 div、img、canvas、ObjectFit、FluentBuilder），同级 file_paper::{FilePaperSheet, PAPER_W, PAPER_H}，primitives::dsl，primitives::paint::stroke（径向进度环），primitives::skin 的 hairline，同级 message_card 的 card_look，primitives::surface 的 Look 与 Rounding，geometry 的 Outline，foundation::theme 的 ink、ink_alpha，foundation::icons::Icon，components::button::OnClick，foundation::{palette, tokens}。
// [OUTPUT]: 提供 FileCardState（Remote / Transferring / Cached 三态）与 FileCard（支持 mime、state、thumbnail、meta_tabular、action_label、time、on_open、on_icon_click、on_action，对齐 Telegram macOS/Windows 文件气泡），并转出 FilePaperSheet。
// [POS]: chat/ 层的三态文件气泡原语（未下载箭头、下载/上传中圆形径向进度环 + 中心取消 ×、已下载干净图标或缩略图 + 独立可点击 Show in Finder/Folder 链接），实体折角纸张视觉委托同级 file_paper.rs。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::f32::consts::{FRAC_PI_2, TAU};
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::button::OnClick;
use crate::foundation::{
    icons::Icon,
    palette as c,
    theme::{ink, ink_alpha},
    tokens::{self, bubble as B, chat as C},
};
use crate::geometry::Outline;
use crate::primitives::{
    dsl::*,
    paint::stroke,
    skin,
    surface::{Look, Rounding, SurfaceExt},
};

pub use super::file_paper::FilePaperSheet;
use super::file_paper::{PAPER_H, PAPER_W};
use super::message_card::card_look;

/// 左侧槽位径向传输环的边长、线宽与离散段数（36pt 圆环，48 段平滑圆弧）
const TRANSFER_RING: f32 = 36.;
const TRANSFER_RING_WIDTH: f32 = 2.5;
const RING_STEPS: usize = 48;
/// 径向进度环底轨不透明度
const RING_TRACK_ALPHA: f32 = 0.28;
/// 未下载圆章边长与箭头尺寸
const DOWNLOAD_BADGE: f32 = 28.;
const DOWNLOAD_GLYPH: f32 = 14.;
/// 传输环中心 × 取消字形尺寸
const CANCEL_GLYPH: f32 = 12.;
/// 文件名中间省略的字符数阈值（保留扩展名不丢后缀）
const NAME_MID_ELLIPSIS_CHARS: usize = 32;



/// 文件卡传输与本地缓存状态（100% 对齐 Telegram macOS/Windows 文件气泡三态）
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FileCardState {
    /// 未下载到本地：左侧图标叠加下载箭头标识
    Remote,
    /// 下载中或上传中：左侧圆槽展示径向进度环 + 中心 × 取消字形（progress 0.0..=1.0）
    Transferring { progress: f32 },
    /// 已在本地缓存：左侧展示干净文件图标或圆角缩略图（进度层完全消失）
    Cached,
}

/// 中间省略超长文件名：保留开头与完整后缀，单行清晰不吞扩展名
fn middle_ellipsis_filename(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= NAME_MID_ELLIPSIS_CHARS {
        return name.to_owned();
    }
    let tail_keep = if let Some(dot) = name.rfind('.') {
        let ext_chars = name[dot..].chars().count();
        if (2..=9).contains(&ext_chars) {
            (ext_chars + 4).min(NAME_MID_ELLIPSIS_CHARS / 2)
        } else {
            10
        }
    } else {
        10
    };
    let head_keep = NAME_MID_ELLIPSIS_CHARS.saturating_sub(tail_keep + 1).max(6);
    let head: String = chars[..head_keep].iter().collect();
    let tail: String = chars[chars.len() - tail_keep..].iter().collect();
    format!("{head}…{tail}")
}

/// 文件卡（对齐 Telegram macOS/Windows）：左侧独立热区图标/缩略图/径向进度环 + 右侧文件名、等宽进度或内嵌 Show in Finder/Folder 链接与时刻。
#[derive(IntoElement)]
pub struct FileCard {
    id: ElementId,
    name: SharedString,
    mime: Option<SharedString>,
    meta: SharedString,
    meta_tabular: bool,
    state: FileCardState,
    thumbnail: Option<PathBuf>,
    action_label: Option<SharedString>,
    time: Option<SharedString>,
    on_open: Option<OnClick>,
    on_icon_click: Option<OnClick>,
    on_action: Option<OnClick>,
}

impl FileCard {
    /// name 是文件名，meta 是副标题（大小、等宽实时字节进度「12.4 / 27.2 KB」或「未发出」）
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        meta: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            mime: None,
            meta: meta.into(),
            meta_tabular: false,
            state: FileCardState::Remote,
            thumbnail: None,
            action_label: None,
            time: None,
            on_open: None,
            on_icon_click: None,
            on_action: None,
        }
    }
    /// 可选 MIME 类型：无后缀文件据此精准匹配样式
    pub fn mime(mut self, mime: Option<impl Into<SharedString>>) -> Self {
        self.mime = mime.map(Into::into);
        self
    }
    /// 设置文件卡三态（Remote / Transferring / Cached）
    pub fn state(mut self, state: FileCardState) -> Self {
        self.state = state;
        self
    }
    /// 兼容旧接口：给了 0…1 进度即切入 Transferring 态
    pub fn progress(mut self, p: Option<f32>) -> Self {
        if let Some(progress) = p {
            self.state = FileCardState::Transferring { progress };
            self.meta_tabular = true;
        }
        self
    }
    /// 副标题是否使用等宽数字（下载/上传实时字节防抖动）
    pub fn meta_tabular(mut self, on: bool) -> Self {
        self.meta_tabular = on;
        self
    }
    /// 本地图片或 PDF 首页缩略图路径（仅 Cached 态生效，替代默认折角纸张）
    pub fn thumbnail(mut self, path: Option<PathBuf>) -> Self {
        self.thumbnail = path;
        self
    }
    /// 已本地缓存时的副标题内嵌操作链接文案（如 'Show in Finder' / 'Show in Folder'）
    pub fn action_label(mut self, label: Option<impl Into<SharedString>>) -> Self {
        self.action_label = label.map(Into::into);
        self
    }
    /// 组尾时刻：卡内右下
    pub fn time(mut self, t: Option<SharedString>) -> Self {
        self.time = t;
        self
    }
    /// 点击气泡主体回调（未下载触发下载；已下载打开；传输中留 None 避免误触）
    pub fn on_open(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(f));
        self
    }
    /// 点击左侧图标/进度环槽位的独立热区回调（传输中取消；未下载触发下载；已下载打开）
    pub fn on_icon_click(
        mut self,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_icon_click = Some(Rc::new(f));
        self
    }
    /// 点击副标题内嵌链接（Show in Finder / Show in Folder）的独立回调
    pub fn on_action(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_action = Some(Rc::new(f));
        self
    }
}

/// 圆心 (r, r)、半径 r − 线宽的一段弧：从 12 点顺时针走 sweep（弧度）
fn transfer_arc(sweep: f32) -> Outline {
    let r = TRANSFER_RING / 2.;
    let radius = r - TRANSFER_RING_WIDTH;
    let steps = ((sweep / TAU) * RING_STEPS as f32).ceil().max(1.) as usize;
    let at = |t: f32| {
        let a = -FRAC_PI_2 + t;
        [r + radius * a.cos(), r + radius * a.sin()]
    };
    let mut o = Outline::new();
    o.move_to(at(0.));
    for k in 1..=steps {
        o.line_to(at(sweep * k as f32 / steps as f32));
    }
    o
}

/// 传输中径向进度环 + 中心 × 取消字形（压暗圆形背板 + 细轨道 + 高亮顺时针进度弧 + ×）
fn transfer_ring_badge(progress: f32, cx: &App) -> AnyElement {
    let track = ink_alpha(c::INVERSE, RING_TRACK_ALPHA, cx);
    let fg = ink(c::INVERSE, cx);
    let sweep = progress.clamp(0.04, 1.) * TAU;
    let ring = canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            stroke(window, bounds, &transfer_arc(TAU), TRANSFER_RING_WIDTH, track);
            stroke(window, bounds, &transfer_arc(sweep), TRANSFER_RING_WIDTH, fg);
        },
    )
    .absolute()
    .inset_0()
    .size_full();

    center_sq(TRANSFER_RING)
        .relative()
        .child(ring)
        .child(Icon::Close.el(CANCEL_GLYPH, fg))
        .capsule_look(Look::new().fill(ink_alpha(
            c::MEDIA_STAGE,
            C::MEDIA_PILL_SHADE,
            cx,
        )))
        .into_any_element()
}

/// 未下载标识：居中半透圆座 + 下载箭头
fn download_arrow_badge(cx: &App) -> AnyElement {
    center_sq(DOWNLOAD_BADGE)
        .child(Icon::Download.el(DOWNLOAD_GLYPH, ink(c::INVERSE, cx)))
        .capsule_look(Look::new().fill(ink_alpha(
            c::MEDIA_STAGE,
            C::MEDIA_PILL_SHADE,
            cx,
        )))
        .into_any_element()
}

impl RenderOnce for FileCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = ink(c::MUTED_FOREGROUND, cx);
        let link_ink = ink(c::INFO, cx);
        let display_name = middle_ellipsis_filename(&self.name);

        // 左侧图标/缩略图槽位（独立点击热区，阻止冒泡到气泡主体）
        let base_visual: AnyElement = match (&self.state, self.thumbnail) {
            (FileCardState::Cached, Some(thumb_path)) => div()
                .fixed_box()
                .wh(PAPER_W, PAPER_H)
                .child(img(thumb_path).size_full().object_fit(ObjectFit::Cover))
                .squircle_look(
                    tokens::radius::MD,
                    Look::new()
                        .fill(ink(c::MUTED, cx))
                        .border(1., skin::hairline(cx))
                        .clip(),
                )
                .into_any_element(),
            _ => FilePaperSheet::new(self.name.clone())
                .mime(self.mime)
                .into_any_element(),
        };

        let slot_overlay: Option<AnyElement> = match self.state {
            FileCardState::Remote => Some(download_arrow_badge(cx)),
            FileCardState::Transferring { progress } => Some(transfer_ring_badge(progress, cx)),
            FileCardState::Cached => None,
        };

        let icon_slot = div()
            .id((self.id.clone(), "icon"))
            .relative()
            .fixed_box()
            .wh(PAPER_W, PAPER_H)
            .child(base_visual)
            .when_some(slot_overlay, |d, badge| {
                d.child(center().absolute().inset_0().child(badge))
            })
            .when_some(self.on_icon_click, |d, f| {
                d.cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |e, w, cx| {
                        cx.stop_propagation();
                        f(e, w, cx);
                    })
            });

        // 第 1 行：单行文件名（超长中间省略保扩展名）
        let title_row = label(display_name, style::CHAT_MEDIUM, cx)
            .grow()
            .truncate_line();

        // 第 2 行：副标题（未下载纯体积 / 传输中等宽字节进度 / 已缓存体积 - 独立可点击 Show in Finder/Folder 链接）+ 组尾时刻
        let meta_el = div()
            .flex_shrink_0()
            .type_style(if self.meta_tabular {
                style::LABEL.tabular()
            } else {
                style::LABEL
            })
            .text_color(muted)
            .whitespace_nowrap()
            .child(self.meta);

        let action_el = match (self.state, self.action_label, self.on_action) {
            (FileCardState::Cached, Some(lbl), Some(f)) => Some(
                hstack(tokens::space::_4)
                    .min_w_0()
                    .child(
                        div()
                            .flex_shrink_0()
                            .type_style(style::LABEL)
                            .text_color(muted)
                            .child("-"),
                    )
                    .child(
                        div()
                            .id((self.id.clone(), "reveal"))
                            .min_w_0()
                            .truncate_line()
                            .type_style(style::LABEL_MEDIUM)
                            .text_color(link_ink)
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |e, w, cx| {
                                cx.stop_propagation();
                                f(e, w, cx);
                            })
                            .child(lbl),
                    ),
            ),
            _ => None,
        };

        let subtitle_cluster = hstack(tokens::space::_4)
            .grow()
            .min_w_0()
            .overflow_hidden()
            .child(meta_el)
            .children(action_el);

        let bottom_row = hstack(tokens::space::_8)
            .justify_between()
            .min_w_0()
            .child(subtitle_cluster)
            .when_some(self.time, |d, t| {
                d.child(
                    div()
                        .fixed_box()
                        .type_style(style::CAPTION.tabular())
                        .text_color(muted)
                        .child(t),
                )
            });

        // 对侧用户气泡同构轮廓：与 BubbleSide::Incoming 共享上下线性底、亮线 lit 与外沿暗线 edge（零外投影）
        let look = card_look(cx);
        let look = if self.on_open.is_some() {
            look.hover(ink(c::HOVER, cx))
        } else {
            look
        };

        row_full(tokens::space::_12)
            .id(self.id)
            .min_w_n(C::IMAGE_MAX_WIDTH)
            .pxy(C::CARD_PADDING_H, C::CARD_PADDING_V)
            .child(icon_slot)
            .child(
                grow_col_gap(tokens::space::_4)
                    .child(title_row)
                    .child(bottom_row),
            )
            .when_some(self.on_open, |d, f| {
                d.cursor_pointer().on_click(move |e, w, cx| f(e, w, cx))
            })
            .surface(Rounding::new(B::CORNER_RADIUS, B::CORNER_SMOOTHING), look)
    }
}
