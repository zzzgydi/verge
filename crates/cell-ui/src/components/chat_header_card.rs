// [INPUT]: 依赖 gpui-kit 的 div，components::button 的 OnClick，components::plan_coin 的 PlanCoin（八瓣会员认证章），effects::frosted::card（Metal/DX 磨砂液态玻璃），foundation::palette 与 theme（标题色），foundation::tokens（space 与 role::chat_header），primitives::{dsl, surface::Rounding}。
// [OUTPUT]: 提供 ChatHeaderCard：大端 GPUI 居中上下叠压式「头像压液态玻璃名片」对话顶栏按钮，与 Web ChatHeaderCard 及三小端 CCChatHeaderCard 五端同构。
// [POS]: components 层的对话顶栏名片原语：头像居正中在上，下沿压住下方磨砂液态玻璃胶囊顶边（-mt 12px），胶囊内居中排标题与副行，挂进 TabBar::center 绝对中轴槽位。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::button::OnClick;
use crate::components::plan_coin::{PlanCoin, PlanCoinSize, PlanCoinTone};
use crate::effects::frosted::{self, GlassSpec};
use crate::foundation::{palette as c, theme::ink, tokens};
use crate::primitives::{dsl::*, surface::Rounding};

/// 居中上下叠压式对话顶栏名片：头像居正中在上，向下压住液态玻璃胶囊顶边
#[derive(IntoElement)]
pub struct ChatHeaderCard {
    id: ElementId,
    face: AnyElement,
    title: SharedString,
    subtitle: Option<SharedString>,
    verified: bool,
    lucy: bool,
    on_click: Option<OnClick>,
}

impl ChatHeaderCard {
    /// 以 id、头像元素与会话标题造一张居中液态玻璃对话名片
    pub fn new(
        id: impl Into<ElementId>,
        face: impl IntoElement,
        title: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            face: face.into_any_element(),
            title: title.into(),
            subtitle: None,
            verified: false,
            lucy: false,
            on_click: None,
        }
    }

    /// 官方认证会员徽标（PlanCoin 八瓣印章，贴标题右侧）
    pub fn verified(mut self, yes: bool) -> Self {
        self.verified = yes;
        self
    }

    /// 对方是 Lucy：标题着主题粉
    pub fn lucy(mut self, yes: bool) -> Self {
        self.lucy = yes;
        self
    }

    /// 标题正下方的居中副行（群聊成员/在线数、私聊 @handle 或状态）
    pub fn subtitle(mut self, sub: impl Into<SharedString>) -> Self {
        let s: SharedString = sub.into();
        if !s.is_empty() {
            self.subtitle = Some(s);
        }
        self
    }

    /// 点击整块名片（打开群资料 / 对方个人资料 / Lucy 设置）
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for ChatHeaderCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // 下层液态玻璃胶囊：先穿液态玻璃（作 0 号底层），再挂居中标题与副行，避免玻璃盖住文字；
        // 向上负外距 -12px 承接上方居中头像压入，可点击时开启 Web 同款交互追光与抬亮
        let spec = GlassSpec::capsule()
            .interactive(self.on_click.is_some())
            .id((self.id.clone(), "glass"));
        let pill = frosted::surface(div(), Rounding::capsule(), spec, cx)
            .mt_n(-tokens::space::_12)
            .flex()
            .flex_col()
            .items_center()
            .px_n(tokens::space::_20)
            .ptb(tokens::space::_16, tokens::space::_6)
            .child(
                hstack(tokens::space::_4)
                    .items_center()
                    .max_w_n(tokens::role::chat_header::LABEL_MAX)
                    .child(
                        div()
                            .truncate()
                            .type_style(style::LABEL_MEDIUM)
                            .text_color(ink(if self.lucy { c::NEON_TYPE } else { c::FOREGROUND }, cx))
                            .child(self.title),
                    )
                    .when(self.verified, |d| {
                        d.child(PlanCoin::new(PlanCoinTone::OFFICIAL).size(PlanCoinSize::Inline))
                    }),
            )
            .when_some(self.subtitle, |d, sub| {
                d.child(
                    div()
                        .max_w_n(tokens::role::chat_header::LABEL_MAX)
                        .truncate()
                        .type_style(style::CAPTION)
                        .muted_fg(cx)
                        .child(sub),
                )
            });

        // 上层居中头像（后绘叠在玻璃之上，通过绝对定位叠压在胶囊顶边正中）
        // 在 GPUI 中后加的子元素画在上层：先画带 top 留白的胶囊，再绝对居中叠放头像确保头像压在玻璃上！
        let face_layer = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(self.face);

        col()
            .id(self.id)
            .relative()
            .items_center()
            .pt_n(tokens::avatar_size::ACCOUNT)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(self.on_click.is_some(), |d| d.cursor_pointer())
            .when_some(self.on_click, |d, f| {
                d.on_click(move |e, w, cx| f(e, w, cx))
            })
            .child(pill)
            .child(face_layer)
    }
}
