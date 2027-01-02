// [INPUT]: 依赖 gpui-kit（gpui 的 div、Stateful、ClickEvent），foundation::tokens 的 radius::CONTROL（行角），foundation::theme 的 ink，foundation::palette 的 foreground、muted-foreground（没选中的字）、primary、background、border-strong（没选中的圆点外圈）、inverse（选中圆点的白芯），foundation::tokens 的 style，foundation::motion 的 control（悬停与选中两道弹簧），primitives::skin 的 item 与 hairline_strong，primitives::surface 的 Look、Rounding、SurfaceExt，button 的 OnClick。
// [OUTPUT]: 提供 OptionRow。入参是 selected、disabled、dot、label、content、trailing、on_click。content 换掉字（「其他」就地换成宿主的 Input bare）；trailing 摆在圆点之前。
// [POS]: components 层的圆点选择行，web ui/option-row.tsx 的同形，统一承接单选与多选选项行。皮照 CellCode 的行：不自铺异色底、强发丝线收边、控件角，悬停叠 hover、选中叠 sidebar-selected，两道进度走 control 的弹簧；圆点在右缘：外圈 16、二像素边、选中填 primary 加 6 的白芯。Lucy 与细胞提问经它出选项。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use crate::foundation::tokens::role::state::DISABLED;
use crate::foundation::tokens::{radius, space};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::button::OnClick;
use crate::foundation::{motion::control, palette as c, theme::ink};
use crate::primitives::{
    dsl::*,
    skin::{hairline_strong, item},
    surface::{Look, Surface},
};

/// 圆点外圈边长（web Dot 的 size-4）
const DOT: f32 = 16.;
/// 圆点的圈宽（web border-2）
const DOT_RING: f32 = 2.;
/// 选中时的白芯（web size-1.5）
const DOT_CORE: f32 = 6.;

/// 圆点选择行：web OptionRow 的同形。
#[derive(IntoElement)]
pub struct OptionRow {
    id: ElementId,
    selected: bool,
    disabled: bool,
    dot: bool,
    label: Option<SharedString>,
    content: Option<AnyElement>,
    trailing: Option<AnyElement>,
    on_click: Option<OnClick>,
}

impl OptionRow {
    /// 以 id 造一行（缺省未选中、带圆点）。
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            selected: false,
            disabled: false,
            dot: true,
            label: None,
            content: None,
            trailing: None,
            on_click: None,
        }
    }
    /// 选中：发丝内边换 primary、外加柔光，圆点填 primary。
    pub fn selected(mut self, s: bool) -> Self {
        self.selected = s;
        self
    }
    /// 禁用：整行不透明度 role::state::DISABLED、不接点按。
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
    /// 不画右缘圆点（同一张皮、但不是一个选项的那行）。
    pub fn dot(mut self, on: bool) -> Self {
        self.dot = on;
        self
    }
    /// 选项字。
    pub fn label(mut self, l: impl Into<SharedString>) -> Self {
        self.label = Some(l.into());
        self
    }
    /// 换掉字的整块内容（「其他」选中后就地换成宿主的输入）。
    pub fn content(mut self, el: impl IntoElement) -> Self {
        self.content = Some(el.into_any_element());
        self
    }
    /// 圆点之前的附加节点（计数、图标）。
    pub fn trailing(mut self, el: impl IntoElement) -> Self {
        self.trailing = Some(el.into_any_element());
        self
    }
    /// 点按。
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(std::rc::Rc::new(f));
        self
    }
}

/// 右缘圆点：外圈 16、二像素边，选中填 primary、中间一粒白芯（全站选项行圆点的唯一形状）
fn dot(selected: bool, cx: &App) -> Surface<Div> {
    let (fill, ring) = if selected {
        (ink(c::PRIMARY, cx), ink(c::PRIMARY, cx))
    } else {
        (
            ink(c::BACKGROUND, cx),
            ink(c::BORDER_STRONG, cx),
        )
    };
    center_sq(DOT)
        .when(selected, |d| {
            d.child(
                div()
                    .size(px(DOT_CORE))
                    .capsule_look(Look::new().fill(ink(c::INVERSE, cx))),
            )
        })
        .capsule_look(Look::new().fill(fill).border(DOT_RING, ring))
}

impl RenderOnce for OptionRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let fg = ink(c::FOREGROUND, cx);
        // 悬停与选中走 control 的两道弹簧（同 SidebarButton）；禁用不收悬停
        let k = control(self.id.clone(), self.selected, window, cx);
        let body = self
            .content
            .unwrap_or_else(|| div().children(self.label).into_any_element());
        let mut el = row_full(space::_12)
            .id(self.id)
            .pxy(space::_16, space::_12)
            .type_style(style::BASE)
            .text_color(if self.selected {
                fg
            } else {
                ink(c::MUTED_FOREGROUND, cx)
            })
            .child(div().grow().child(body))
            .children(self.trailing)
            .when(self.dot, |d| d.child(dot(self.selected, cx)));
        let hover = if self.disabled { 0. } else { k.hover };
        if self.disabled {
            el = el.opacity(DISABLED).cursor_not_allowed();
        } else {
            el = k.track(el.cursor_pointer().hover(move |s| s.text_color(fg)));
            if let Some(f) = self.on_click {
                el = el.on_click(move |e, w, cx| f(e, w, cx));
            }
        }
        // 四层表面律：行不自铺异色底，落在所在层的底上，强发丝线收边；悬停叠 hover、选中叠 sidebar-selected（skin::item）
        let look = item(hover, k.on, cx).border(1., hairline_strong(cx));
        el.squircle_look(radius::CONTROL, look)
    }
}
