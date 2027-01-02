// [INPUT]: 依赖 gpui-kit（gpui 的 div、Entity，component 的 InputState、TextareaState），components::input 的 editor、area（裸编辑器）与 field_look、field_invalid、field_rounding（输入面的皮、错误态与角），primitives::surface 的 SurfaceExt，foundation::theme 的 ink，foundation::palette 与 foundation::tokens 的 role::group 与 role::row::group（分组行高与侧距）、role::field（footer 间距）、style（表单字号）。
// [OUTPUT]: 提供 TextField。TextField是new 单行、multiline 自长、footer 面下一行说明、disabled、invalid（错误态，边换 destructive）。
// [POS]: components 层的表单输入面，web ui/text-field.tsx（手机 CCTextInput、CCFieldSurface）的同形。面照 CellCode surface::field：与 Input 同一副皮与角（background 底、hairline-strong 边、radius.md 6 平滑角），聚焦边换 ring 并加 skin::focus，不缩放、不外扩托。高与侧距取分组行。群组设定与 Lucy / 细胞设定的字段编辑都用它。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md


use crate::foundation::tokens::role::group as G;
use crate::foundation::tokens::role::row::group::HEIGHT as ROW_HEIGHT;
use crate::foundation::tokens::role::state::DISABLED;
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::input::{area, editor, field_invalid, field_look, field_rounding};
use crate::foundation::tokens::role::field;
use crate::primitives::{dsl::*, surface::SurfaceExt};

/// 多行至多长到几行再区内滚动（web 的 maxLines 缺省 6 = fieldMaxLines）
const MAX_LINES: usize = 6;

enum Editor {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
}

/// 表单输入面：CellCode field 的皮，单行或多行自长。
#[derive(IntoElement)]
pub struct TextField {
    editor: Editor,
    footer: Option<SharedString>,
    disabled: bool,
    invalid: bool,
}

impl TextField {
    /// 单行：高 = 分组行高
    pub fn new(state: &Entity<InputState>) -> Self {
        Self {
            editor: Editor::Line(state.clone()),
            footer: None,
            disabled: false,
            invalid: false,
        }
    }
    /// 多行：从一行起按内容长高（TextareaState 宜 auto_grow(1, 6)），至多 6 行
    pub fn multiline(state: &Entity<TextareaState>) -> Self {
        Self {
            editor: Editor::Area(state.clone()),
            footer: None,
            disabled: false,
            invalid: false,
        }
    }
    /// 面下的一行说明
    pub fn footer(mut self, text: impl Into<SharedString>) -> Self {
        self.footer = Some(text.into());
        self
    }
    /// 禁用：不透明度 role::state::DISABLED、不接输入。
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
    /// 错误态：边换 destructive（CellCode surface::invalid），填对即由宿主撤掉
    pub fn invalid(mut self, on: bool) -> Self {
        self.invalid = on;
        self
    }
}

impl RenderOnce for TextField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let text = style::BASE;
        let line = text.line;
        let focus: FocusHandle = match &self.editor {
            Editor::Line(s) => s.read(cx).focus_handle(cx),
            Editor::Area(s) => s.read(cx).focus_handle(cx),
        };
        let focused = focus.is_focused(window);
        let control = match self.editor {
            Editor::Line(s) => row()
                .h_n(ROW_HEIGHT)
                .px_n(G::ROW_INSET)
                .child(editor(&s, text, self.disabled))
                .into_any_element(),
            Editor::Area(s) => div()
                .min_h_n(ROW_HEIGHT)
                .max_h_n(MAX_LINES as f32 * line + ROW_HEIGHT - line)
                .pxy(G::ROW_INSET, (ROW_HEIGHT - line) / 2.)
                .child(area(&s, text, self.disabled))
                .into_any_element(),
        };
        vstack_full(field::FOOTER_GAP)
            .type_style(text)
            // 照 CellCode surface::field：聚焦只换边与影，面不缩放、不外扩托
            .child(
                div()
                    .relative()
                    .fg(cx)
                    .when(self.disabled, |d| d.opacity(DISABLED))
                    .child(control)
                    .surface(
                        field_rounding(),
                        field_invalid(field_look(focused, cx), self.invalid, cx),
                    ),
            )
            .when_some(self.footer, |d, f| {
                d.child(div().px_n(G::ROW_INSET).muted_fg(cx).child(f))
            })
    }
}
