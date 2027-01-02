// [INPUT]: 依赖 std::rc::Rc，gpui-kit（div、SharedString、Window、App），components::paper::elbow_tree，foundation::icons::Icon，foundation::motion::spring_chevron，foundation::palette（FOREGROUND · MUTED_FOREGROUND · FAINT_FOREGROUND · GLYPH · HOVER · SUCCESS · DESTRUCTIVE），foundation::theme::ink，foundation::tokens，primitives::{dsl, surface::Look}。
// [OUTPUT]: 提供 TurnFileChange（单文件增删行统计）、OnOpenFile（点选文件路径回调）与 TurnFilesCard（回合末尾可折叠单色改动文件卡：文件图标 + 汇总文案 + 90° 弹簧箭头 + 等宽 +add/-del 统计）。
// [POS]: maker/ 的回合改动文件卡原语，照 CellCode agent/turn_files.rs 1:1 移植。纯数据与回调，文案由调用方传入。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::paper;
use crate::foundation::{icons::Icon, motion, palette as c, theme::ink, tokens};
use crate::primitives::{dsl::*, surface::Look};

/// 点击文件项时的回调（传出文件路径）
pub type OnOpenFile = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;

/// 单条改动文件记录
#[derive(Clone, Debug)]
pub struct TurnFileChange {
    pub path: SharedString,
    pub added: u32,
    pub deleted: u32,
}

impl TurnFileChange {
    pub fn new(path: impl Into<SharedString>, added: u32, deleted: u32) -> Self {
        Self {
            path: path.into(),
            added,
            deleted,
        }
    }
}

/// 回合改动文件卡（可折叠单色行，展开以 16pt elbow_tree 列出每个文件及 +add / −del）
#[derive(IntoElement)]
pub struct TurnFilesCard {
    id: ElementId,
    summary: SharedString,
    files: Vec<TurnFileChange>,
    on_open: Option<OnOpenFile>,
}

impl TurnFilesCard {
    pub fn new(
        id: impl Into<ElementId>,
        summary: impl Into<SharedString>,
        files: Vec<TurnFileChange>,
    ) -> Self {
        Self {
            id: id.into(),
            summary: summary.into(),
            files,
            on_open: None,
        }
    }

    pub fn on_open(
        mut self,
        f: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for TurnFilesCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.files.is_empty() {
            return div().into_any_element();
        }
        let open_state =
            window.use_keyed_state((self.id.clone(), "turn-files-open"), cx, |_, _| false);
        let is_open = *open_state.read(cx);

        let total_add: u32 = self.files.iter().map(|f| f.added).sum();
        let total_del: u32 = self.files.iter().map(|f| f.deleted).sum();
        let add_col = ink(c::SUCCESS, cx);
        let del_col = ink(c::DESTRUCTIVE, cx);

        let toggle = open_state.clone();
        let header = click_row(
            ElementId::from((self.id.clone(), "turn-files-head")),
            tokens::space::_6,
        )
        .w_full()
        .h_n(tokens::role::row::item::HEIGHT)
        .px_n(tokens::space::_8)
        .type_style(style::CHAT)
        .on_click(move |_, _, cx| {
            toggle.update(cx, |v, cx| {
                *v = !*v;
                cx.notify();
            });
        })
        .child(Icon::FileText.el(tokens::icon::SM, ink(c::GLYPH, cx)))
        .child(div().grow().truncate().muted_fg(cx).child(self.summary))
        .when(total_add > 0, |d| {
            d.child(div().type_style(style::CAPTION.tabular()).text_color(add_col).child(format!("+{total_add}")))
        })
        .when(total_del > 0, |d| {
            d.child(div().type_style(style::CAPTION.tabular()).text_color(del_col).child(format!("−{total_del}")))
        })
        .child(motion::spring_chevron(
            ElementId::from((self.id.clone(), "turn-files-chev")),
            is_open,
            tokens::icon::XS,
            ink(c::FAINT_FOREGROUND, cx),
            window,
            cx,
        ))
        .squircle_look(tokens::radius::MD, Look::new().hover(ink(c::HOVER, cx)));

        let body = is_open.then(|| {
            let on_open = self.on_open.clone();
            let rows: Vec<AnyElement> = self
                .files
                .into_iter()
                .enumerate()
                .map(|(i, f)| {
                    let open_cb = on_open.clone();
                    let path = f.path.clone();
                    let mut item = row_full(tokens::space::_6)
                        .id(ElementId::from((self.id.clone(), format!("file-{i}"))))
                        .h_n(tokens::role::row::item::HEIGHT)
                        .px_n(tokens::space::_6)
                        .type_style(style::LABEL)
                        .child(Icon::File.el(tokens::icon::XS, ink(c::GLYPH, cx)))
                        .child(div().grow().truncate().fg(cx).child(f.path))
                        .when(f.added > 0, |d| {
                            d.child(
                                div()
                                    .type_style(style::CAPTION.tabular())
                                    .text_color(add_col)
                                    .child(format!("+{}", f.added)),
                            )
                        })
                        .when(f.deleted > 0, |d| {
                            d.child(
                                div()
                                    .type_style(style::CAPTION.tabular())
                                    .text_color(del_col)
                                    .child(format!("−{}", f.deleted)),
                            )
                        });
                    if let Some(cb) = open_cb {
                        item = item
                            .cursor_pointer()
                            .on_click(move |_, window, cx| cb(path.clone(), window, cx));
                    }
                    item.squircle_look(tokens::radius::SM, Look::new().hover(ink(c::HOVER, cx)))
                        .into_any_element()
                })
                .collect();
            div().w_full().pl_n(tokens::space::_8).child(paper::elbow_tree(rows, cx))
        });

        vstack_full(tokens::space::_2)
            .child(header)
            .children(body)
            .into_any_element()
    }
}
