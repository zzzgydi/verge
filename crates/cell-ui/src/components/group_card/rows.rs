// [INPUT]: 依赖 gpui-kit 的 div、svg；依赖 primitives::dsl、primitives::surface 的 Look、SurfaceExt（悬停与按下块）；依赖 foundation 的 Icon、palette、theme、foundation::tokens 的 role::profile（行首头像）、role::group 与 role::row::group（分组行的侧距、字形与行高）；依赖 components::button 的 OnClick；依赖 mod.rs 的 GroupCardRow、RowPosition 与行首字形、行尾 › 的画法。
// [OUTPUT]: 提供 GroupRow、GroupInfoRow、GroupPersonRow。
// [POS]: group_card 的三种行。GroupRow 是 [字形 | 脸] 名字、副字、现值、行尾控件 ›。GroupInfoRow 是灰色小标题在上、值在下，可点整格，行尾可挂一颗字形钮。GroupPersonRow 是小标题、名字，脸在行尾；无字形时脸在行首。三种行都实现 GroupCardRow：卡给的 RowPosition 定悬停块的角，块经 surface 原语按卡的平滑圆角画（wgpu 的 Linux 只按矩形裁，卡的 clip 裁不圆行块，行块自己圆）。行间线归 frame，行不画线。GroupRow 另有 accent 按下块，与 web 的 active 同。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use crate::foundation::tokens::role::group as G;
use crate::foundation::tokens::role::row::group::HEIGHT as ROW_HEIGHT;
use std::rc::Rc;

use crate::foundation::tokens::role::state::DISABLED;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::button::OnClick;
use crate::foundation::{icons::Icon, palette as c, theme::ink, tokens::role::profile as P};

use crate::primitives::{
    dsl::*,
    surface::{Look, SurfaceExt},
};

use super::{GroupCardRow, RowPosition, chevron, leading};

/// \[字形 | 脸\] 名字（副字）… 现值 · 行尾控件 ›
#[derive(IntoElement)]
pub struct GroupRow {
    id: ElementId,
    title: SharedString,
    subtitle: Option<SharedString>,
    icon: Option<Icon>,
    face: Option<AnyElement>,
    value: Option<SharedString>,
    trailing: Option<AnyElement>,
    chevron: Option<bool>,
    destructive: bool,
    accent: bool,
    disabled: bool,
    position: RowPosition,
    on_click: Option<OnClick>,
}

impl GroupRow {
    /// 以 id 与名字造一行。
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            icon: None,
            face: None,
            value: None,
            trailing: None,
            chevron: None,
            destructive: false,
            accent: false,
            disabled: false,
            position: RowPosition::Middle,
            on_click: None,
        }
    }
    /// 行首字形。
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }
    /// 行首一张脸（名册、管理员行）
    pub fn face(mut self, el: impl IntoElement) -> Self {
        self.face = Some(el.into_any_element());
        self
    }
    /// 名字下一行灰字（角色、禁言中）
    pub fn subtitle(mut self, s: impl Into<SharedString>) -> Self {
        self.subtitle = Some(s.into());
        self
    }
    /// 行尾灰色的现值。
    pub fn value(mut self, v: impl Into<SharedString>) -> Self {
        self.value = Some(v.into());
        self
    }
    /// 现值之后、› 之前的控件（开关、对勾、小钮）
    pub fn trailing(mut self, el: impl IntoElement) -> Self {
        self.trailing = Some(el.into_any_element());
        self
    }
    /// 行尾 ›；缺省可点即有
    pub fn chevron(mut self, on: bool) -> Self {
        self.chevron = Some(on);
        self
    }
    /// 危险行：名字着 destructive。
    pub fn destructive(mut self, d: bool) -> Self {
        self.destructive = d;
        self
    }
    /// 强调行（如「添加为联系人」）：名字着 primary 主色并加一档字重。
    pub fn accent(mut self, on: bool) -> Self {
        self.accent = on;
        self
    }
    /// 禁用：不透明度 role::state::DISABLED、不接点按。
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
    /// 点按：整行悬停出底，行尾缺省出 ›。
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl GroupCardRow for GroupRow {
    fn position(mut self, position: RowPosition) -> Self {
        self.position = position;
        self
    }
}

impl RenderOnce for GroupRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let fg = if self.destructive {
            ink(c::DESTRUCTIVE, cx)
        } else if self.accent {
            ink(c::PRIMARY, cx)
        } else {
            ink(c::FOREGROUND, cx)
        };
        let muted = ink(c::MUTED_FOREGROUND, cx);
        let wash = ink(c::HOVER, cx);
        let clickable = self.on_click.is_some() && !self.disabled;
        let show_chevron = self.chevron.unwrap_or(self.on_click.is_some());
        let title = grow_col_gap(P::INFO_LABEL_GAP)
            .child(
                div()
                    .truncate()
                    .text_color(fg)
                    .type_style(if self.accent {
                        style::BASE_MEDIUM
                    } else {
                        style::BASE
                    })
                    .child(self.title),
            )
            .when_some(self.subtitle, |d, s| {
                d.child(div().truncate().type_style(style::LABEL).text_color(muted).child(s))
            });
        hstack(G::ICON_GAP)
            .id(self.id)
            .relative()
            .min_h_n(ROW_HEIGHT)
            .px_n(G::ROW_INSET)
            .when(self.face.is_some(), |d| d.py_n(P::INFO_PAD_V))
            .type_style(style::BASE)
            .when(self.disabled, |d| d.opacity(DISABLED))
            .when_some(self.icon, |d, i| d.child(leading(i, fg)))
            .when_some(self.face, |d, f| d.child(div().fixed_box().child(f)))
            .child(title)
            .when_some(self.value, |d, v| {
                d.child(
                    div()
                        .fixed_box()
                        .max_w(relative(0.55))
                        .truncate()
                        .text_color(muted)
                        .child(v),
                )
            })
            .children(self.trailing)
            .when(show_chevron, |d| d.child(chevron(cx)))
            .when(clickable, |d| d.cursor_pointer())
            .when_some(self.on_click.filter(|_| clickable), |d, f| {
                d.on_click(move |e, w, cx| f(e, w, cx))
            })
            .surface(
                self.position.rounding(),
                if clickable {
                    Look::new().hover(wash).press(ink(c::ACCENT, cx))
                } else {
                    Look::new()
                },
            )
    }
}

/// 行尾字形钮：字形 + 动作（撤销、二维码）
struct InfoAction {
    icon: Icon,
    on_click: OnClick,
}

/// \[字形\] 灰色小标题在上、值在下；可点整格（复制链接、创建邀请），行尾可挂一颗字形钮
#[derive(IntoElement)]
pub struct GroupInfoRow {
    id: ElementId,
    label: SharedString,
    value: SharedString,
    icon: Option<Icon>,
    one_line: bool,
    position: RowPosition,
    on_click: Option<OnClick>,
    action: Option<InfoAction>,
}

impl GroupInfoRow {
    /// 以 id、小标题与值造一行。
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        value: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            value: value.into(),
            icon: None,
            one_line: false,
            position: RowPosition::Middle,
            on_click: None,
            action: None,
        }
    }
    /// 行首字形。
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }
    /// 值只露一行（用户名、链接）
    pub fn one_line(mut self) -> Self {
        self.one_line = true;
        self
    }
    /// 点按整格。
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
    /// 行尾一颗字形钮（高与行同、方形热区），字形悬停转主色
    pub fn action(
        mut self,
        icon: Icon,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some(InfoAction {
            icon,
            on_click: Rc::new(f),
        });
        self
    }
}

impl GroupCardRow for GroupInfoRow {
    fn position(mut self, position: RowPosition) -> Self {
        self.position = position;
        self
    }
}

impl RenderOnce for GroupInfoRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let fg = ink(c::FOREGROUND, cx);
        let primary = ink(c::PRIMARY, cx);
        let wash = ink(c::HOVER, cx);
        let has_action = self.action.is_some();
        let pressable = self.on_click.is_some();
        let text = grow_row(G::ICON_GAP)
            .id(self.id.clone())
            .min_h_n(ROW_HEIGHT)
            .py_n(P::INFO_PAD_V)
            .pl_n(G::ROW_INSET)
            .when(!has_action, |d| d.pr_n(G::ROW_INSET))
            .when_some(self.icon, |d, i| d.child(leading(i, fg)))
            .child(
                grow_col_gap(P::INFO_LABEL_GAP)
                    .child(div().truncate().muted_fg(cx).child(self.label))
                    .child(
                        div()
                            .text_color(fg)
                            .when(self.one_line, |d| d.truncate())
                            .child(self.value),
                    ),
            )
            .when_some(self.on_click, |d, f| {
                d.cursor_pointer().on_click(move |e, w, cx| f(e, w, cx))
            });
        // 字形钮的热区与行同高，右沿让字形与行内其他字形对齐（web 的 mr calc）
        let action = self.action.map(|a| {
            let f = a.on_click;
            center()
                .id(ElementId::Name(format!("{}-action", self.id).into()))
                .fixed_box()
                .w_n(ROW_HEIGHT)
                .mr_n(G::ROW_INSET - (ROW_HEIGHT - G::ICON) / 2.)
                .cursor_pointer()
                .text_color(fg)
                .hover(move |s| s.text_color(primary))
                .child(svg().path(a.icon.path()).sq(G::ICON).text_color(fg))
                .on_click(move |e, w, cx| f(e, w, cx))
        });
        div()
            .relative()
            .flex()
            .items_stretch()
            .type_style(style::BASE)
            .child(text)
            .children(action)
            .surface(
                self.position.rounding(),
                if pressable {
                    Look::new().hover(wash)
                } else {
                    Look::new()
                },
            )
    }
}

/// \[字形\] 小标题 / 名字，脸在行尾（这一行说的是「谁」）；无字形时脸在行首；行尾可再挂一颗钮（「聊天」）
#[derive(IntoElement)]
pub struct GroupPersonRow {
    id: ElementId,
    label: SharedString,
    name: SharedString,
    avatar: AnyElement,
    icon: Option<Icon>,
    trailing: Option<AnyElement>,
    position: RowPosition,
    on_click: Option<OnClick>,
}

impl GroupPersonRow {
    /// avatar：边长 profileInfoAvatar（40）的脸
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        name: impl Into<SharedString>,
        avatar: impl IntoElement,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            name: name.into(),
            avatar: avatar.into_any_element(),
            icon: None,
            trailing: None,
            position: RowPosition::Middle,
            on_click: None,
        }
    }
    /// 行首字形：脸随之挪到行尾。
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }
    /// 行尾再挂的一颗钮。
    pub fn trailing(mut self, el: impl IntoElement) -> Self {
        self.trailing = Some(el.into_any_element());
        self
    }
    /// 点按。
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl GroupCardRow for GroupPersonRow {
    fn position(mut self, position: RowPosition) -> Self {
        self.position = position;
        self
    }
}

impl RenderOnce for GroupPersonRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let fg = ink(c::FOREGROUND, cx);
        let wash = ink(c::HOVER, cx);
        let face_trailing = self.icon.is_some();
        let has_trailing = self.trailing.is_some();
        let pressable = self.on_click.is_some();
        let words = grow_col_gap(P::INFO_LABEL_GAP)
            .child(div().truncate().muted_fg(cx).child(self.label))
            .child(div().truncate().text_color(fg).child(self.name));
        let face = div().fixed_box().child(self.avatar);
        let mut person = grow_row(G::ICON_GAP)
            .id(self.id)
            .min_h_n(ROW_HEIGHT)
            .py_n(P::INFO_PAD_V)
            .pl_n(G::ROW_INSET)
            .when(face_trailing || !has_trailing, |d| d.pr_n(G::ROW_INSET))
            .when_some(self.icon, |d, i| d.child(leading(i, fg)));
        person = if face_trailing {
            person.child(words).child(face)
        } else {
            person.child(face).child(words)
        };
        let person = person.when_some(self.on_click.clone(), |d, f| {
            d.cursor_pointer().on_click(move |e, w, cx| f(e, w, cx))
        });
        row()
            .relative()
            .type_style(style::BASE)
            .child(person)
            .when_some(self.trailing, |d, t| {
                d.child(row().fixed_box().pr_n(G::ROW_INSET).child(t))
            })
            .surface(
                self.position.rounding(),
                if pressable {
                    Look::new().hover(wash)
                } else {
                    Look::new()
                },
            )
    }
}
