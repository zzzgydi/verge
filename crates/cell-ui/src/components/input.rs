// [INPUT]: 依赖 gpui-kit（gpui 的 div、Entity，component 的 input::{Input, InputState, Textarea, TextareaState} 编辑器与 Sizable），components::caret 的 caret（光标动画层），foundation::control 的 ControlSize，foundation::theme 的 ink，primitives::skin 的 field（静止输入面：card 底、hairline-strong 边），primitives::surface 的 Look、Rounding、SurfaceExt，foundation::palette 与 foundation::tokens 的 style、radius、space、role::state（禁用浓度）。
// [OUTPUT]: 提供 Input、InputVariant、TextArea 与 unseen_area（只收键盘与输入法，字由宿主画）；对 crate 内提供 editor、area、field_look、field_invalid 与 field_rounding。Input 支持 Field（全胶囊单行输入框，档高 36/40/48）与 Bare，克制聚焦仅收紧为 ring 边、零阴影杂讯；invalid 错误态边换 destructive；支持 leading/trailing。TextArea 是多行自长裸输入面。editor/area 统一剥除 gpui-kit 默认皮并挂 caret 动画层。
// [POS]: components 层的输入原子，web ui/input.tsx 的同形：单行 Input 统一全胶囊（Rounding::capsule），多行与选择器取 field_rounding（radius::XL 平滑角）；一切输入面聚焦克制仅换 ring 边、绝不叠加焦环阴影。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use crate::foundation::tokens::role::state::DISABLED;
use gpui_kit::component::Sizable;
use gpui_kit::component::input::{Input as Editor, InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::caret::caret;
use crate::foundation::{
    control::ControlSize,
    palette as c,
    theme::ink,
    tokens,
    tokens::radius,
};
use crate::primitives::{
    dsl::*,
    skin::field,
    surface::{Look, Rounding},
};

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 输入面的皮：克制聚焦——card 底、hairline-strong 边，聚焦仅柔和收紧为 ring 边、零阴影杂讯
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 多行输入面与选择器的角：radius::XL 平滑角
pub(crate) fn field_rounding() -> Rounding {
    Rounding::squircle(radius::XL)
}

/// 输入面的皮：静止取 skin::field（card 底、hairline-strong 边）；聚焦仅收紧为 ring 边，零阴影
pub(crate) fn field_look(focused: bool, cx: &App) -> Look {
    let rest = field(cx);
    if focused {
        rest.border(1., ink(c::RING, cx))
    } else {
        rest
    }
}

/// 输入的错误态（CellCode surface::invalid）：缺填或填错时边换 destructive，接在 field_look 之后；聚焦的实环与柔光照留，填对即由宿主撤掉
pub(crate) fn field_invalid(look: Look, invalid: bool, cx: &App) -> Look {
    if invalid {
        look.border(1., ink(c::DESTRUCTIVE, cx))
    } else {
        look
    }
}

/// 单行的裸编辑器：没有底、边、圆角与内距，高随外层，文字样式由调用方给；旁挂光标动画层
pub(crate) fn editor(state: &Entity<InputState>, style: TypeStyle, disabled: bool) -> Div {
    let edit = Editor::new(state)
        .appearance(false)
        .bordered(false)
        .p_0()
        .h_full()
        .type_style(style)
        .disabled(disabled);
    row()
        .w_full()
        .min_w_0()
        .h_full()
        .child(edit)
        .child(caret(state, disabled))
}

/// gpui-kit 多行编辑器在 XSmall 档内部自带的左右内距（上下为 0）
const EDITOR_INSET_X: f32 = 4.;

/// 多行的裸编辑器：高 = 行数 × 行高；按档垫内距，外层 p_0 取 XSmall 档并用负外距抵左右。
pub(crate) fn area(state: &Entity<TextareaState>, style: TypeStyle, disabled: bool) -> Div {
    let edit = Textarea::new(state)
        .xsmall()
        .appearance(false)
        .bordered(false)
        .p_0()
        .type_style(style)
        .disabled(disabled);
    div()
        .mx_n(-EDITOR_INSET_X)
        .child(edit)
        .child(caret(state, disabled))
}

/// 只收键盘与输入法、自己不显字的多行编辑器：字由宿主画在同一个位置，输入法的候选窗跟着它
pub fn unseen_area(state: &Entity<TextareaState>) -> impl IntoElement + use<> {
    div().size_full().opacity(0.).child(Textarea::new(state).appearance(false).bordered(false).size_full())
}

/// 输入框的形态。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum InputVariant {
    /// 输入框：control 同档全胶囊（36/40/48）、skin::field 皮，克制聚焦仅收紧为 ring 边、零阴影杂讯
    #[default]
    Field,
    /// 只有字：给自带表面的容器
    Bare,
}

/// 单行输入框：web ui/input.tsx 的同形，与 Button 同档同高。
#[derive(IntoElement)]
pub struct Input {
    state: Entity<InputState>,
    variant: InputVariant,
    size: ControlSize,
    disabled: bool,
    invalid: bool,
    leading: Option<AnyElement>,
    trailing: Vec<AnyElement>,
}

impl Input {
    /// 以宿主的编辑器状态造一个单行胶囊输入框（缺省 Small 档：高 36、全胶囊圆角）。
    pub fn new(state: &Entity<InputState>) -> Self {
        Self {
            state: state.clone(),
            variant: InputVariant::Field,
            size: ControlSize::Small,
            disabled: false,
            invalid: false,
            leading: None,
            trailing: Vec::new(),
        }
    }
    /// 编辑器左边的一件（字形）：同在 field 面里，件距 space.6
    pub fn leading(mut self, el: impl IntoElement) -> Self {
        self.leading = Some(el.into_any_element());
        self
    }
    /// 编辑器右边的一件（清空钮、胶囊），可多次追加：同在 field 面里，件距 space.6
    pub fn trailing(mut self, el: impl IntoElement) -> Self {
        self.trailing.push(el.into_any_element());
        self
    }
    /// 形态：field 自带面，bare 交给外层容器。
    pub fn variant(mut self, v: InputVariant) -> Self {
        self.variant = v;
        self
    }
    /// 与同排按钮齐平就传同一档
    pub fn size(mut self, s: ControlSize) -> Self {
        self.size = s;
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

impl RenderOnce for Input {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let text = if self.size == ControlSize::Small {
            style::LABEL
        } else {
            style::BASE
        };
        let edit = editor(&self.state, text, self.disabled);
        if self.variant == InputVariant::Bare {
            return row().w_full().child(edit).into_any_element();
        }
        let focused = self.state.read(cx).focus_handle(cx).is_focused(window);
        let look = field_invalid(field_look(focused, cx), self.invalid, cx);
        let pad_x = match self.size {
            ControlSize::Small => tokens::space::_14,
            ControlSize::Medium => tokens::space::_16,
            ControlSize::Large => tokens::space::_20,
        };
        row()
            .w_full()
            .h_n(self.size.height(window))
            .px_n(pad_x)
            .fg(cx)
            .when(self.disabled, |d| d.cursor_not_allowed().opacity(DISABLED))
            .when(self.leading.is_some() || !self.trailing.is_empty(), |d| {
                d.gap_n(tokens::space::_6)
            })
            .children(self.leading)
            .child(row().grow().child(edit))
            .children(self.trailing)
            .capsule_look(look)
            .into_any_element()
    }
}

/// 多行的裸写字面：web ui/textarea.tsx 的 bare 形（朋友圈的发帖框与评论框）。没有底、边与圆角，面由外层给；
/// 随字长高（行数由 TextareaState 的 auto_grow 定），文字样式由 type_style 定。
#[derive(IntoElement)]
pub struct TextArea {
    state: Entity<TextareaState>,
    style: TypeStyle,
    disabled: bool,
}

impl TextArea {
    /// 以宿主的多行编辑器状态造一块写字面（缺省 style::BASE）。
    pub fn new(state: &Entity<TextareaState>) -> Self {
        Self {
            state: state.clone(),
            style: style::BASE,
            disabled: false,
        }
    }
    /// 写字面的文字样式。
    pub fn type_style(mut self, style: TypeStyle) -> Self {
        self.style = style;
        self
    }
    /// 禁用：不透明度 role::state::DISABLED、不接输入。
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
}

impl RenderOnce for TextArea {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .w_full()
            .min_w_0()
            .fg(cx)
            .when(self.disabled, |d| d.opacity(DISABLED))
            .child(area(&self.state, self.style, self.disabled))
    }
}
