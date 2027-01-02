// [INPUT]: 依赖 gpui-kit（div、canvas、linear_gradient、linear_color_stop、Bounds、Hsla、SharedString、AnyElement），components::button::OnClick，components::paper::probe，components::tip::tip，foundation::icons::Icon，foundation::palette（BUBBLE_OUTGOING_* · FAINT_FOREGROUND · GLYPH · HOVER），foundation::theme::ink，foundation::tokens（bubble · icon · radius · space · role::maker），geometry::bubble（BubbleForm · BubbleSide · bubble_drop · bubble_outline），primitives::{dsl, paint::{fill, stroke}, surface::Look}。
// [OUTPUT]: 提供 fold_user_text（超长主人消息自动折叠纯函数：>10 行或 >600 字符）、BubbleAction（气泡下悬停动作项）与 MakerBubble（我方气泡 180° 渐变 + LIT + EDGE + 5 段三次贝塞尔尾巴 + 长文自动折叠 + 等宽 token 读数 + 悬停动作栏 + LaunchJet 飞行落位探针）。
// [POS]: maker/ 的主人气泡原语。与 chat::MessageBubble 共用同一套 geometry::bubble 轮廓与我方气泡五色令牌。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::button::OnClick;
use crate::components::paper;
use crate::components::tip::tip;
use crate::foundation::{
    icons::Icon,
    palette as c,
    theme::ink,
    tokens::{self, bubble as B, role::maker as MK},
};
use crate::geometry::bubble::{BubbleForm, BubbleSide, bubble_drop, bubble_outline};
use crate::primitives::{
    dsl::*,
    paint::{fill, stroke},
    surface::Look,
};

/// 超长主人消息自动折叠判定：超过 10 行或 600 个 Unicode 字符即在未展开时截断；返回 (展示文案, 是否被折叠)
pub fn fold_user_text(text: &str, expanded: bool) -> (String, bool) {
    let max_lines = MK::BUBBLE_FOLD_LINES as usize;
    let max_chars = MK::BUBBLE_FOLD_CHARS as usize;
    let line_count = text.lines().count();
    let char_count = text.chars().count();
    if expanded || (line_count <= max_lines && char_count <= max_chars) {
        return (text.to_string(), false);
    }
    let mut out = String::new();
    let mut taken_chars = 0usize;
    for (i, line) in text.lines().enumerate() {
        if i >= max_lines || taken_chars >= max_chars {
            break;
        }
        if i > 0 {
            out.push('\n');
            taken_chars += 1;
        }
        let budget = max_chars.saturating_sub(taken_chars);
        let mut line_chars = 0usize;
        for ch in line.chars() {
            if line_chars >= budget {
                break;
            }
            out.push(ch);
            line_chars += 1;
            taken_chars += 1;
        }
    }
    out.push('…');
    (out, true)
}

/// 气泡下方悬停动作按钮描述（如 Edit / Copy / Fork）
pub struct BubbleAction {
    pub id: SharedString,
    pub icon: Icon,
    pub tooltip: SharedString,
    pub on_click: OnClick,
}

impl BubbleAction {
    pub fn new(
        id: impl Into<SharedString>,
        icon: Icon,
        tooltip: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            tooltip: tooltip.into(),
            on_click: Rc::new(on_click),
        }
    }
}

/// 主人蜂蜜气泡（180° 蜂蜜渐变 + LIT + EDGE + 5 段三次贝塞尔尾巴 + 长文自动折行 + Token 读数 + 悬停动作 + LaunchJet 落位探针）
#[derive(IntoElement)]
pub struct MakerBubble {
    id: ElementId,
    text: SharedString,
    tail: bool,
    monospace: bool,
    queued: bool,
    in_flight: bool,
    show_more_label: SharedString,
    show_less_label: SharedString,
    tokens_label: Option<SharedString>,
    time_label: Option<SharedString>,
    actions: Vec<BubbleAction>,
    on_bounds: Option<Rc<dyn Fn(Bounds<Pixels>)>>,
}

impl MakerBubble {
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            tail: true,
            monospace: false,
            queued: false,
            in_flight: false,
            show_more_label: "Show more".into(),
            show_less_label: "Show less".into(),
            tokens_label: None,
            time_label: None,
            actions: Vec::new(),
            on_bounds: None,
        }
    }

    /// 组尾气泡带 5 段三次贝塞尔尾巴，连发气泡中间项设为 false
    pub fn tail(mut self, tail: bool) -> Self {
        self.tail = tail;
        self
    }

    /// 斜杠/终端命令用等宽字体渲染
    pub fn monospace(mut self, mono: bool) -> Self {
        self.monospace = mono;
        self
    }

    /// 排队态：降低不透明度提示尚未发出
    pub fn queued(mut self, queued: bool) -> Self {
        self.queued = queued;
        self
    }

    /// 正在经 LaunchJet 飞行途中：保留占位与落位探针，本体暂隐，落地瞬间无缝接手
    pub fn in_flight(mut self, flying: bool) -> Self {
        self.in_flight = flying;
        self
    }

    /// 本地化的展开/收起文案
    pub fn fold_labels(
        mut self,
        show_more: impl Into<SharedString>,
        show_less: impl Into<SharedString>,
    ) -> Self {
        self.show_more_label = show_more.into();
        self.show_less_label = show_less.into();
        self
    }

    /// 回合产出 Token 等宽读数（显示在气泡下沿左侧）
    pub fn tokens_label(mut self, label: impl Into<SharedString>) -> Self {
        self.tokens_label = Some(label.into());
        self
    }

    /// 时刻标签（显示在悬停动作行内）
    pub fn time_label(mut self, label: impl Into<SharedString>) -> Self {
        self.time_label = Some(label.into());
        self
    }

    /// 追加气泡下方悬停小图标钮（复制 / 编辑等）
    pub fn action(mut self, action: BubbleAction) -> Self {
        self.actions.push(action);
        self
    }

    /// 汇报气泡外框给 LaunchJet 追踪飞行落点
    pub fn on_bounds(mut self, f: impl Fn(Bounds<Pixels>) + 'static) -> Self {
        self.on_bounds = Some(Rc::new(f));
        self
    }
}

/// 绘制我方气泡皮（供 MakerBubble 与 LaunchJet 飞行气泡共用，零重复）
pub(crate) fn paint_outgoing_skin(
    bounds: Bounds<Pixels>,
    form: BubbleForm,
    top: Hsla,
    bottom: Hsla,
    lit: Hsla,
    edge: Hsla,
    window: &mut Window,
) {
    let outline = bubble_outline(
        BubbleSide::Outgoing,
        form,
        bounds.size.width.into(),
        bounds.size.height.into(),
        [0.0, 0.0],
    );
    fill(
        window,
        bounds,
        &outline,
        linear_gradient(
            180.0,
            linear_color_stop(top, 0.0),
            linear_color_stop(bottom, 1.0),
        ),
        false,
    );
    stroke(window, bounds, &outline, B::SKIN_LIT, lit);
    stroke(window, bounds, &outline, B::SKIN_EDGE, edge);
}

impl RenderOnce for MakerBubble {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let form = BubbleForm::Capsule {
            tail: self.tail,
            joined: false,
        };
        let expanded_state =
            window.use_keyed_state((self.id.clone(), "maker-bubble-fold"), cx, |_, _| false);
        let is_expanded = *expanded_state.read(cx);
        let (shown_text, is_folded) = fold_user_text(&self.text, is_expanded);
        let can_collapse = is_expanded && fold_user_text(&self.text, false).1;

        let top = ink(c::BUBBLE_OUTGOING_TOP, cx);
        let bottom = ink(c::BUBBLE_OUTGOING_BOTTOM, cx);
        let lit = ink(c::BUBBLE_OUTGOING_LIT, cx);
        let edge = ink(c::BUBBLE_OUTGOING_EDGE, cx);
        let text_color = ink(c::BUBBLE_OUTGOING_INK, cx);

        let skin_canvas = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                paint_outgoing_skin(bounds, form, top, bottom, lit, edge, window)
            },
        )
        .absolute()
        .size_full();

        let toggle_el = (is_folded || can_collapse).then(|| {
            let toggle_text = if is_folded {
                self.show_more_label.clone()
            } else {
                self.show_less_label.clone()
            };
            let state = expanded_state.clone();
            div()
                .id(ElementId::from((self.id.clone(), "fold-toggle")))
                .mt_n(tokens::space::_4)
                .cursor_pointer()
                .type_style(style::LABEL_MEDIUM)
                .text_color(text_color)
                .child(toggle_text)
                .on_click(move |_, _, cx| {
                    state.update(cx, |v, cx| {
                        *v = !*v;
                        cx.notify();
                    });
                })
        });

        let bubble_body = col()
            .id(self.id.clone())
            .relative()
            .max_w(relative(MK::BUBBLE_MAX_RATIO))
            .min_w_n(B::MIN_WIDTH)
            .when(self.queued, |d| d.opacity(0.68))
            .when(self.in_flight, |d| d.opacity(0.0))
            .child(skin_canvas)
            .when_some(self.on_bounds.clone(), |d, cb| {
                d.child(paper::probe(move |b| cb(b)))
            })
            .child(
                div()
                    .relative()
                    .pxy(B::PADDING_H, B::PADDING_V)
                    .type_style(style::CHAT)
                    .text_color(text_color)
                    .when(self.monospace, |d| d.mono())
                    .child(shown_text)
                    .children(toggle_el),
            );

        // 下方元信息行：Token 读数 + 悬停动作按钮
        let has_meta =
            self.tokens_label.is_some() || self.time_label.is_some() || !self.actions.is_empty();
        let group_name = SharedString::from(format!("maker-bubble-row-{:?}", self.id));
        let meta_row = has_meta.then(|| {
            let mut meta = hstack(tokens::space::_6)
                .justify_end()
                .mt_n(tokens::space::_4)
                .px_n(tokens::space::_4);
            if let Some(tok) = self.tokens_label {
                meta = meta.child(div().type_style(style::CAPTION.tabular()).faint_fg(cx).child(tok));
            }
            if self.time_label.is_some() || !self.actions.is_empty() {
                let mut hover_strip = hstack(tokens::space::_4)
                    .opacity(0.0)
                    .group_hover(group_name.clone(), |s| s.opacity(1.0));
                if let Some(t) = self.time_label {
                    hover_strip = hover_strip.child(div().type_style(style::CAPTION.tabular()).faint_fg(cx).child(t));
                }
                for act in self.actions {
                    let on_click = act.on_click;
                    hover_strip = hover_strip.child(
                        center()
                            .id(ElementId::from((self.id.clone(), act.id)))
                            .wh(tokens::icon::XL, tokens::icon::XL)
                            .cursor_pointer()
                            .tooltip(tip(act.tooltip))
                            .child(act.icon.el(tokens::icon::XS, ink(c::GLYPH, cx)))
                            .on_click(move |ev, window, cx| on_click(ev, window, cx))
                            .squircle_look(tokens::radius::SM, Look::new().hover(ink(c::HOVER, cx))),
                    );
                }
                meta = meta.child(hover_strip);
            }
            meta
        });

        col_full()
            .group(group_name)
            .items_end()
            .mb_n(bubble_drop(form))
            .child(bubble_body)
            .children(meta_row)
    }
}
