// [INPUT]: 依赖 gpui-kit（gpui 的 div、StyledText、HighlightStyle），foundation::theme 的 ink，foundation::palette 与 foundation::tokens 的 home（头像、间距、字号、角标）、role::row::chat（行高）、role::shell 的 ROW_PAD、avatar（列表脸）与 avatar_size（小档脸）与 icon（图钉的档），foundation::tokens 的 radius::CONTROL（卡式行的角，CellCode radius.lg）与 radius::SM（行内媒体微缩图圆角），primitives::picture 的 Picture，primitives::skin 的 card_item（会话行的卡皮：静止、悬停与极淡浅灰选中三种色），primitives::surface 的 Look、Rounding、SurfaceExt（卡与 @ 标的面按平滑圆角路径画），components::avatar 的 Avatar（骨架脸），components::count_badge 的 CountBadge，components::remote_image 的 RemoteImage（2 行预览行内媒体微缩图），components::button 的 OnClick，foundation::icons 的 Icon，foundation::weight 的字重。
// [OUTPUT]: 提供 MessageRow、Preview、MessageRowSkeleton；对 crate 提供 OnMenu。MessageRow 的入参是 avatar、name、time、preview、preview_thumbs（至多 3 枚 14×14 行内图片/视频封面微缩图）、unread、mention、pinned、verified、accent_name、active、cursor、small、chat、on_click、on_menu；三档行高是常数 MessageRow::HEIGHT（64px，role::row::chat::HEIGHT）、SMALL_HEIGHT（48px）与 CHAT_HEIGHT（同 HEIGHT，42×46 舷窗头像 + 顶对齐至多 3 行字，全部读取全局字阶令牌，零特例字号），文字起点偏移 CHAT_TEXT_INSET 供会话列表左对齐分割线。Preview 是一行或多行预览：正文色 + 着色段（前缀与搜索命中）。
// [POS]: components 层的列表行，web ui/message-row.tsx（iOS HomeCell）的同一副几何：壳里一切侧栏列表（会话、资源名单、Apps、搜索结果）同用这一行。字号全局统一读大端令牌（名字 base 14px · 预览与时间 sm 12px），不设会话列表特例字号；chat 档仅启用顶对齐与至多 2 行预览（1 行昵称 + 至多 2 行预览 = 最多 3 行字，贴合 42×46 舷窗头像）；medium / small 档保持垂直居中单行预览。未读角标的左端圆心落在头像盒右上角向内 badgeInset 处、向右长，至多长到文字列左沿再整枚左让。
//        行恒是一张卡（照 CellCode sidebar_card）：色全取 skin::card_item，角取控件角 radius::CONTROL 的平滑角；悬停即刻换悬停色，键盘游标常取悬停色，选中铺极淡浅灰 row-selected-warm、不描边。皮是即刻的换色：没有弹簧、没有按下底、不缩放、选中不浮起影。名字墨色（accent_name 时着主题粉 c::NEON_TYPE）、时刻 faint、预览色由宿主给（muted）；角标与 @ 标保持常色。行内左右距 ROW_PAD_X = role.shell.rowPad（缝律）；行不自内缩：内缩由所在的 PaneBody（或列表容器）给。置顶是预览行尾一枚淡色图钉，不铺底。
//        small 是小档（高 48，资源名单等）；chat 是会话列表三行档（脸取 home.rowAvatar 42，高取 role.row.chat.height 64）；medium 是搜索结果等中档。会话菜单只从右键落点回调，行上不挂悬停按钮，菜单归宿主。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::foundation::{
    icons::Icon,
    palette as c,
    theme::ink,
    tokens::{self, avatar as A, avatar_size as AS, home as H},
};

/// 行内左右距：role.shell.rowPad（大端；手机读 home.rowPad*）
const ROW_PAD_X: f32 = tokens::role::shell::ROW_PAD;
use crate::components::{
    avatar::{Avatar, AvatarKind},
    button::OnClick,
    count_badge::CountBadge,
    plan_coin::{PlanCoin, PlanCoinSize, PlanCoinTone},
    remote_image::RemoteImage,
};
use crate::primitives::{dsl::*, picture::Picture, skin::card_item, surface::Look};

/// 预览行内媒体微缩图边长与播放三角尺寸（贴合 sm 12px 预览首行高度）
/// 三行大头像档的上下内距：行高 64 减名字一行与预览两行的行框 52，余数上下均分
const CHAT_PAD_Y: f32 =
    (MessageRow::CHAT_HEIGHT - style::BASE_MEDIUM.line - 2. * style::LABEL.line) / 2.;
const PREVIEW_THUMB_SIDE: f32 = 14.;
const PREVIEW_THUMB_PLAY: f32 = 8.;

/// 实心 45° 置顶图钉（对齐 Telegram 会话行右下角实心 pin，1:1 同构于 Web PinFillGlyph）
fn solid_pin_glyph(size: f32, color: Hsla) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            // 粗笨可爱实心 45° 图钉（饱满圆帽 + 敦实圆肚 + 粗圆针，对齐 Web PinFillGlyph）
            let s = f32::from(bounds.size.width) / 24.0;
            let pt = |x: f32, y: f32| {
                point(
                    bounds.origin.x + px(x * s),
                    bounds.origin.y + px(y * s),
                )
            };
            let mut body = PathBuilder::fill();
            body.move_to(pt(14.7, 2.8));
            body.cubic_bezier_to(pt(17.7, 2.8), pt(15.6, 2.1), pt(16.8, 2.1));
            body.line_to(pt(21.2, 6.3));
            body.cubic_bezier_to(pt(20.4, 9.8), pt(22.1, 7.3), pt(21.8, 9.1));
            body.line_to(pt(18.7, 10.4));
            body.line_to(pt(16.3, 12.8));
            body.line_to(pt(16.7, 14.9));
            body.cubic_bezier_to(pt(13.1, 16.8), pt(16.9, 16.4), pt(14.5, 17.6));
            body.line_to(pt(7.2, 10.9));
            body.cubic_bezier_to(pt(9.1, 7.3), pt(6.4, 9.5), pt(7.6, 7.1));
            body.line_to(pt(11.2, 7.7));
            body.line_to(pt(13.6, 5.3));
            body.close();
            if let Ok(path) = body.build() {
                window.paint_path(path, color);
            }
            let mut needle = PathBuilder::stroke(px(2.6 * s));
            needle.move_to(pt(10.6, 13.4));
            needle.line_to(pt(4.8, 19.2));
            if let Ok(path) = needle.build() {
                window.paint_path(path, color);
            }
            // 圆润针尾封帽
            window.paint_quad(
                fill(
                    Bounds::new(pt(3.5, 17.9), gpui_kit::size(px(2.6 * s), px(2.6 * s))),
                    color,
                )
                .corner_radii(Corners::all(px(1.3 * s))),
            );
        },
    )
    .sq(size)
    .flex_none()
    .into_any_element()
}

/// 一行预览：正文（着 color），着色段另着一色；着色段是前缀（发送者「某某：」、草稿）与搜索命中，UTF-8 字节区间，互不重叠；整行一行截断
#[derive(Clone, Debug)]
pub struct Preview {
    pub text: SharedString,
    pub color: Hsla,
    pub accents: Vec<(Range<usize>, Hsla)>,
}

impl Preview {
    /// 一行没有着色段的预览。
    pub fn plain(text: impl Into<SharedString>, color: Hsla) -> Self {
        Self {
            text: text.into(),
            color,
            accents: Vec::new(),
        }
    }

    fn element(self) -> StyledText {
        let mut accents = self.accents;
        if accents.is_empty() {
            return StyledText::new(self.text);
        }
        accents.sort_by_key(|(r, _)| r.start);
        StyledText::new(self.text).with_highlights(accents.into_iter().map(|(r, color)| {
            (
                r,
                HighlightStyle {
                    color: Some(color),
                    ..Default::default()
                },
            )
        }))
    }
}

/// 消息行：头像、名字、时刻、着色预览、角标、@ 与置顶图钉；行是一张 CellCode sidebar_card 式的卡。
#[derive(IntoElement)]
pub struct MessageRow {
    id: ElementId,
    avatar: AnyElement,
    name: SharedString,
    time: Option<SharedString>,
    preview: Preview,
    /// 预览行内媒体微缩图（至多 3 枚）：(Picture, is_video)
    preview_thumbs: Vec<(Picture, bool)>,
    /// Some(None) = 手动标未读（不写数）；第二项 = 静音（角标转灰）
    unread: Option<(Option<u64>, bool)>,
    mention: bool,
    pinned: bool,
    muted: bool,
    verified: bool,
    accent_name: bool,
    active: bool,
    cursor: bool,
    small: bool,
    chat: bool,
    on_click: Option<OnClick>,
    on_menu: Option<OnMenu>,
}

/// 右键：落点（窗坐标）交宿主开会话菜单
pub(crate) type OnMenu = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;

impl MessageRow {
    /// 以 id、头像、名字与预览造一行。
    pub fn new(
        id: impl Into<ElementId>,
        avatar: impl IntoElement,
        name: impl Into<SharedString>,
        preview: Preview,
    ) -> Self {
        Self {
            id: id.into(),
            avatar: avatar.into_any_element(),
            name: name.into(),
            time: None,
            preview,
            preview_thumbs: Vec::new(),
            unread: None,
            mention: false,
            pinned: false,
            muted: false,
            verified: false,
            accent_name: false,
            active: false,
            cursor: false,
            small: false,
            chat: false,
            on_click: None,
            on_menu: None,
        }
    }
    /// 行尾时刻。
    pub fn time(mut self, t: impl Into<SharedString>) -> Self {
        self.time = Some(t.into());
        self
    }
    /// 预览行内媒体微缩图（图片与视频封面，至多 3 枚；视频叠加极小白色播放三角）
    pub fn preview_thumbs(mut self, thumbs: Vec<(Picture, bool)>) -> Self {
        self.preview_thumbs = thumbs;
        self
    }
    /// 未读：count 为 None 是手动标未读，muted 换灰角标。
    pub fn unread(mut self, count: Option<u64>, muted: bool) -> Self {
        self.unread = Some((count, muted));
        self
    }
    /// 有人 @ 我：预览行尾一枚主色圆底的 @ 标。
    pub fn mention(mut self, m: bool) -> Self {
        self.mention = m;
        self
    }
    /// 置顶：行右下角一枚实心 45° 淡色图钉。
    pub fn pinned(mut self, p: bool) -> Self {
        self.pinned = p;
        self
    }
    /// 静音：紧贴昵称右侧一枚线性静音图标，长昵称截断时永不挤压静音标与时间。
    pub fn muted(mut self, m: bool) -> Self {
        self.muted = m;
        self
    }
    /// 官方认证会员徽标（PlanCoin 八瓣印章，贴名字右侧）
    pub fn verified(mut self, yes: bool) -> Self {
        self.verified = yes;
        self
    }
    /// 主题粉昵称（Lucy 会话行对齐 iOS HomeCell Color.cc.neonType）
    pub fn accent_name(mut self, yes: bool) -> Self {
        self.accent_name = yes;
        self
    }
    /// dashboard 正摆着这一项
    pub fn active(mut self, a: bool) -> Self {
        self.active = a;
        self
    }
    /// 键盘游标停在这一行（↑ / ↓）：与选中不同，长相同悬停
    pub fn cursor(mut self, c: bool) -> Self {
        self.cursor = c;
        self
    }
    /// 小档：脸换头像小档（宿主按 small_avatar 给脸），行高随两档脸之差收矮。资源名单用它
    pub fn small(mut self, s: bool) -> Self {
        self.small = s;
        self
    }
    /// 会话列表三行大头像档（对齐 iOS HomeCell）：48×52 舷窗头像 + 顶对齐 1 行昵称 + 至多 2 行预览（共最多 3 行字），行高 72
    pub fn chat(mut self, c: bool) -> Self {
        self.chat = c;
        self
    }
    /// 点按。
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
    /// 右键开会话菜单（落点为锚）
    pub fn on_menu(mut self, f: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static) -> Self {
        self.on_menu = Some(Rc::new(f));
        self
    }

    /// 会话列表头像边长（home.rowAvatar = avatar_size::MEDIUM = 42，舷窗外框 42×46 对齐 TG Desktop photoSize 46）
    pub const CHAT_AVATAR: f32 = H::ROW_AVATAR;

    /// 会话列表三行档行高（role::row::chat::HEIGHT = 64：8 上距 + 48 三行字/头像 + 8 下距）
    pub const CHAT_HEIGHT: f32 = tokens::role::row::chat::HEIGHT;

    /// 会话列表文字列起点相对行左沿的水平偏移（供列表分割线左对齐文字）
    pub const CHAT_TEXT_INSET: f32 = ROW_PAD_X + Self::CHAT_AVATAR + H::ROW_AVATAR_GAP;

    /// 中档的行高（常数）：定高列表的格高由它推
    pub const HEIGHT: f32 = tokens::role::row::chat::HEIGHT;

    /// 小档的行高（常数）：对齐 web role.row.chatSmall.height = 48
    pub const SMALL_HEIGHT: f32 = 48.;
}

/// 三档的脸盒宽、高与行高：chat 是大头像三行会话档（48×52 / 72），small 是小档，默认是中档
fn metrics(chat: bool, small: bool) -> (f32, f32, f32) {
    if chat {
        (MessageRow::CHAT_AVATAR, MessageRow::CHAT_AVATAR + 4., MessageRow::CHAT_HEIGHT)
    } else if small {
        (AS::SMALL, AS::SMALL, MessageRow::SMALL_HEIGHT)
    } else {
        (H::ROW_AVATAR, H::ROW_AVATAR, MessageRow::HEIGHT)
    }
}

impl RenderOnce for MessageRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (face_w, face_h, height) = metrics(self.chat, self.small);
        let name_color = if self.accent_name {
            ink(c::NEON_TYPE, cx)
        } else {
            ink(c::FOREGROUND, cx)
        };
        let time_color = ink(c::FAINT_FOREGROUND, cx);
        let preview = self.preview;
        // 角标框（CCMessageRowMath.badge）：左端半圆的圆心在头像盒右上角向内 badgeInset 处、上沿 = badgeInset − 半高；
        // 这块托的右沿钉在文字列左沿、最窄是「左端到文字列」那一截：角标窄就贴左、宽了就贴右整枚左让，永不压名字
        let face = div()
            .relative()
            .flex()
            .flex_none()
            .w_n(face_w)
            .h_n(face_h)
            .items_center()
            .justify_center()
            .child(self.avatar)
            .when_some(self.unread, |d, (count, muted)| {
                d.child(
                    div()
                        .absolute()
                        .top(px(H::BADGE_INSET - H::BADGE_HEIGHT / 2.))
                        .right(px(-H::ROW_AVATAR_GAP))
                        .flex()
                        .min_w_n(H::ROW_AVATAR_GAP + H::BADGE_INSET + H::BADGE_HEIGHT / 2.)
                        .child(CountBadge::new(count).muted(muted)),
                )
            });
        // 顶行：昵称紧贴官方标与线性静音标，长昵称自动省略，永不挤压静音标与右侧时间（对齐 Telegram）
        let name_line = hstack(tokens::space::_8)
            .w_full()
            .items_center()
            .child(
                hstack(tokens::space::_4)
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .items_center()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .type_style(if self.chat {
                                style::BASE_MEDIUM
                            } else {
                                style::BASE
                            })
                            .text_color(name_color)
                            .child(self.name),
                    )
                    .when(self.verified, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .child(PlanCoin::new(PlanCoinTone::OFFICIAL).size(PlanCoinSize::Inline)),
                        )
                    })
                    .when(self.muted, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .child(Icon::BellOff.el(13., time_color)),
                        )
                    }),
            )
            .when_some(self.time, |d, t| {
                d.child(
                    div()
                        .flex_none()
                        .type_style(style::LABEL.tabular())
                        .text_color(time_color)
                        .child(t),
                )
            });
        let preview_color = preview.color;
        let preview_thumbs = self.preview_thumbs;
        let play_scrim = ink(c::MEDIA_STAGE, cx).opacity(0.35);
        let play_ink = ink(c::INVERSE, cx);
        let thumb_strip = (!preview_thumbs.is_empty()).then(|| {
            hstack(tokens::space::_2)
                .fixed_box()
                .when(self.chat, |d| d.mt_n(1.))
                .children(preview_thumbs.into_iter().take(3).map(|(pic, is_video)| {
                    div()
                        .relative()
                        .fixed_box()
                        .sq(PREVIEW_THUMB_SIDE)
                        .child(
                            RemoteImage::new(Some(pic), PREVIEW_THUMB_SIDE, PREVIEW_THUMB_SIDE)
                                .radius(tokens::radius::SM),
                        )
                        .when(is_video, |d| {
                            d.child(
                                center()
                                    .absolute()
                                    .inset_0()
                                    .child(Icon::PlayFill.el(PREVIEW_THUMB_PLAY, play_ink))
                                    .squircle_look(tokens::radius::SM, Look::new().fill(play_scrim)),
                            )
                        })
                }))
        });
        // 预览：chat 档至多 2 行（与 1 行名字凑齐最多 3 行字），其余单行截断
        let preview_body = grow_row(tokens::space::_6)
            .when(self.chat, |d| d.items_start())
            .children(thumb_strip)
            .child(
                div()
                    .grow()
                    .overflow_hidden()
                    .type_style(style::LABEL)
                    .text_color(preview_color)
                    .when(self.chat, |d| d.line_clamp(2))
                    .when(!self.chat, |d| d.truncate())
                    .child(preview.element()),
            );
        let trailing_badges = (self.mention || self.pinned).then(|| {
            hstack(tokens::space::_6)
                .flex_none()
                .items_center()
                .when(self.mention, |d| {
                    d.child(
                        center_sq(H::BADGE_HEIGHT)
                            .child(
                                Icon::Mention.el(H::BADGE_HEIGHT - 7., ink(c::PRIMARY_FOREGROUND, cx)),
                            )
                            .capsule_look(Look::new().fill(ink(c::PRIMARY, cx))),
                    )
                })
                .when(self.pinned, |d| d.child(solid_pin_glyph(13., time_color)))
        });
        let preview_line = hstack(tokens::space::_10)
            .w_full()
            .when(self.chat, |d| d.flex_1().items_end())
            .when(!self.chat, |d| d.items_center())
            .child(div().flex_1().min_w_0().when(self.chat, |d| d.h_full()).child(preview_body))
            .children(trailing_badges);
        // 卡皮照 CellCode sidebar_card 的色，去掉弹簧与浮起：选中、游标、静止三态即刻取色，静止行悬停即刻换悬停色；剥掉影，按下不换底、不缩放
        let rest = card_item(
            if self.cursor { 1. } else { 0. },
            if self.active { 1. } else { 0. },
            cx,
        );
        let mut look = Look {
            shadows: Vec::new(),
            ..rest
        };
        if !self.active && !self.cursor {
            look.hover = card_item(1., 0., cx).fill;
        }
        click_row(self.id, H::ROW_AVATAR_GAP)
            .relative()
            .h_n(height)
            .w_full()
            .px_n(ROW_PAD_X)
            .when(self.chat, |d| d.items_start().py_n(CHAT_PAD_Y))
            .child(face)
            .child(
                grow_col()
                    .when(self.chat, |d| d.h_full())
                    .child(name_line)
                    .child(preview_line),
            )
            .when_some(self.on_click, |d, f| {
                d.on_click(move |e, w, cx| f(e, w, cx))
            })
            .when_some(self.on_menu, |d, f| {
                d.on_mouse_down(MouseButton::Right, move |e, w, cx| f(e.position, w, cx))
            })
            .squircle_look(tokens::radius::CONTROL, look)
    }
}

/// 骨架行：与 MessageRow 同一副几何（头像、文字块的高与起点），等列表时铺几行
#[derive(IntoElement)]
pub struct MessageRowSkeleton {
    seed: usize,
    small: bool,
    chat: bool,
}

impl MessageRowSkeleton {
    /// seed 决定骨架线的长短（行与行错落）
    pub fn new(seed: usize) -> Self {
        Self {
            seed,
            small: false,
            chat: false,
        }
    }
    /// 小档（与 MessageRow::small 同几何）
    pub fn small(mut self, s: bool) -> Self {
        self.small = s;
        self
    }
    /// 会话列表三行大头像档（与 MessageRow::chat 同几何）
    pub fn chat(mut self, c: bool) -> Self {
        self.chat = c;
        self
    }
}

impl RenderOnce for MessageRowSkeleton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let bar = ink(c::MUTED, cx);
        let w1 = 30. + (self.seed * 37 % 25) as f32;
        let w2 = 55. + (self.seed * 53 % 35) as f32;
        let w3 = 40. + (self.seed * 29 % 30) as f32;
        let (face_w, face_h, height) = metrics(self.chat, self.small);
        let face = if self.chat {
            MessageRow::CHAT_AVATAR
        } else if self.small {
            AS::SMALL
        } else {
            A::LIST_AVATAR
        };
        let mut lines = vstack(if self.chat { tokens::space::_4 } else { tokens::space::_10 })
            .flex_1()
            .child(
                div()
                    .h_n(if self.chat { 12. } else { 14. })
                    .w(relative(w1 / 100.))
                    .round_full()
                    .bg(bar),
            )
            .child(
                div()
                    .h_n(if self.chat { 10. } else { 12. })
                    .w(relative(w2 / 100.))
                    .round_full()
                    .bg(bar),
            );
        if self.chat {
            lines = lines.child(div().h_n(10.).w(relative(w3 / 100.)).round_full().bg(bar));
        }
        hstack(H::ROW_AVATAR_GAP)
            .h_n(height)
            .px_n(ROW_PAD_X)
            .when(self.chat, |d| d.items_start().py_n(CHAT_PAD_Y))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .w_n(face_w)
                    .h_n(face_h)
                    .items_center()
                    .justify_center()
                    .child(Avatar::new(AvatarKind::Person, face).loading(true)),
            )
            .child(lines)
    }
}
