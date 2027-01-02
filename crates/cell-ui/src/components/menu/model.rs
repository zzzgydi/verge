// [INPUT]: 依赖 gpui-kit、components::button 的 OnClick、foundation::{icons::Icon, palette, theme::ink, tokens}、primitives::dsl、primitives::surface::Look 与同级 mod 的 ROW_H · ROW_ICON。
// [OUTPUT]: 提供 MenuItem、OnPick、SubItem 与 MenuSub 的数据模型、构造器及 MenuItem 渲染实现。
// [POS]: components/menu 的数据与单行渲染子模块，子菜单浮层展开与安全三角逻辑归同级 render.rs。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{ROW_H, ROW_ICON};
use crate::components::button::OnClick;
use crate::foundation::tokens::role::state::DISABLED;
use crate::foundation::{icons::Icon, palette as c, theme::ink, tokens};
use crate::primitives::{dsl::*, surface::Look};

/// 菜单的一项：字形或脸、名字、副字、行尾提示与动作。
#[derive(IntoElement)]
pub struct MenuItem {
    id: ElementId,
    icon: Option<Icon>,
    icon_size: f32,
    face: Option<AnyElement>,
    label: SharedString,
    subtitle: Option<SharedString>,
    hint: Option<SharedString>,
    hint_tabular: bool,
    destructive: bool,
    active: bool,
    trailing: Option<Icon>,
    trailing_el: Option<AnyElement>,
    disabled: bool,
    media: bool,
    on_click: Option<OnClick>,
}

impl MenuItem {
    /// 以 id 与名字造一项。
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            icon: None,
            icon_size: ROW_ICON,
            face: None,
            label: label.into(),
            subtitle: None,
            hint: None,
            hint_tabular: false,
            destructive: false,
            active: false,
            trailing: None,
            trailing_el: None,
            disabled: false,
            media: false,
            on_click: None,
        }
    }
    /// 行首字形。
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }
    /// 字形边长：会话菜单与消息菜单 14，「+」菜单 16（与 web 同）
    pub fn icon_size(mut self, s: f32) -> Self {
        self.icon_size = s;
        self
    }
    /// 行首一张脸（账户头：头像 36），在字形的位置
    pub fn face(mut self, el: impl IntoElement) -> Self {
        self.face = Some(el.into_any_element());
        self
    }
    /// 名字下一行灰字（账户头的邮箱）；有它时名字 medium
    pub fn subtitle(mut self, s: impl Into<SharedString>) -> Self {
        self.subtitle = Some(s.into());
        self
    }
    /// 行尾一段灰字（快捷键「⌘ .」）
    pub fn hint(mut self, s: impl Into<SharedString>) -> Self {
        self.hint = Some(s.into());
        self.hint_tabular = false;
        self
    }
    /// 行尾等宽数字浅灰值（如账户菜单 Cell 代币余额「700」，faint-foreground + tabular-nums）
    pub fn trailing_text(mut self, s: impl Into<SharedString>) -> Self {
        self.hint = Some(s.into());
        self.hint_tabular = true;
        self
    }
    /// 危险项（删除）：字与字形着 destructive
    pub fn destructive(mut self, d: bool) -> Self {
        self.destructive = d;
        self
    }
    /// 当前选中的项（我点过的赞）：常驻 accent 实底、字加一档
    pub fn active(mut self, a: bool) -> Self {
        self.active = a;
        self
    }
    /// 行尾字形（文件夹清单里的对勾、外链箭头 Icon::ArrowUpRight）
    pub fn trailing(mut self, i: Option<Icon>) -> Self {
        self.trailing = i;
        self
    }
    /// 行尾自定义元素槽（徽章、认证章或组合控件）
    pub fn trailing_slot(mut self, el: impl IntoElement) -> Self {
        self.trailing_el = Some(el.into_any_element());
        self
    }
    /// 禁用：灰字、不接点按。
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
    /// 媒体皮的项（Menu::media 里）：白字，悬停 media-control
    pub fn media(mut self) -> Self {
        self.media = true;
        self
    }
    /// 点按：动作后菜单由宿主关。
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for MenuItem {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // ─── 色照 CellCode tree_menu::face ─────────────────
        // 字墨、字形 glyph，危险项两者都 destructive；行尾键 faint-foreground；悬停铺 accent、按下 accent-pressed
        let (fg, glyph, wash, accent, muted, faint) = if self.media {
            let white = ink(c::INVERSE, cx);
            (
                white,
                white,
                ink(c::MEDIA_CONTROL, cx),
                ink(c::MEDIA_CONTROL_HOVER, cx),
                white,
                white,
            )
        } else {
            // 禁用项照 CellCode tree_menu::disabled：字退到 faint-foreground、字形退到 glyph-off，不悬停、点了不动
            let (fg, glyph) = if self.disabled {
                (ink(c::FAINT_FOREGROUND, cx), ink(c::GLYPH_OFF, cx))
            } else if self.destructive {
                (ink(c::DESTRUCTIVE, cx), ink(c::DESTRUCTIVE, cx))
            } else {
                (ink(c::FOREGROUND, cx), ink(c::GLYPH, cx))
            };
            (
                fg,
                glyph,
                ink(c::ACCENT, cx),
                ink(c::ACCENT_PRESSED, cx),
                ink(c::MUTED_FOREGROUND, cx),
                ink(c::FAINT_FOREGROUND, cx),
            )
        };
        let look = match (self.active, self.disabled) {
            // 选中的项常驻悬停那一层底（媒体皮是 media-control-hover）
            (true, _) => Look::new().fill(if self.media { accent } else { wash }),
            (false, false) => Look::new().hover(wash).press(accent),
            (false, true) => Look::new(),
        };
        let hint_tabular = self.hint_tabular;
        row_full(tokens::space::_10)
            .id(self.id)
            .min_h_n(ROW_H)
            .pxy(tokens::space::_12, tokens::space::_8)
            .type_style(if self.active { style::LABEL_MEDIUM } else { style::LABEL })
            .text_color(fg)
            .map(|d| match (self.disabled, self.media) {
                (true, true) => d.opacity(DISABLED).cursor_not_allowed(),
                (true, false) => d.cursor_not_allowed(),
                (false, _) => d.cursor_pointer(),
            })
            .when_some(self.icon, |d, i| d.child(i.el(self.icon_size, glyph)))
            .when_some(self.face, |d, f| {
                d.gap_n(tokens::space::_10).child(div().fixed_box().child(f))
            })
            .child(match self.subtitle {
                None => div().grow().truncate().child(self.label),
                Some(sub) => grow_col()
                    .child(div().truncate().type_style(style::LABEL_MEDIUM).child(self.label))
                    .child(
                        div()
                            .truncate()
                            .type_style(style::LABEL)
                            .text_color(muted)
                            .child(sub),
                    ),
            })
            .when_some(self.hint, |d, h| {
                d.child(
                    div()
                        .fixed_box()
                        .pl_n(tokens::space::_12)
                        .type_style(if hint_tabular {
                            style::CAPTION.tabular()
                        } else {
                            style::LABEL
                        })
                        .text_color(if hint_tabular { faint } else { muted })
                        .child(h),
                )
            })
            .when_some(self.trailing_el, |d, el| d.child(div().fixed_box().child(el)))
            .when_some(self.trailing, |d, i| d.child(i.el(tokens::icon::SM, glyph)))
            .when_some(self.on_click.filter(|_| !self.disabled), |d, f| {
                d.on_click(move |e, w, cx| {
                    cx.stop_propagation();
                    f(e, w, cx)
                })
            })
            .capsule_look(look)
    }
}

/// 子菜单一项的动作（按下即生效）
pub type OnPick = Rc<dyn Fn(&mut Window, &mut App)>;

/// 子菜单的一项：选中的那项主色 medium（web SubmenuItem），按下即生效
pub struct SubItem {
    pub id: ElementId,
    pub icon: Option<Icon>,
    pub label: SharedString,
    pub active: bool,
    pub on_pick: OnPick,
}

/// 带子菜单的一行（web SubmenuRow）：字形 · 名字 · ›，悬停时子菜单经 popover 贴在行的右侧、顶对齐往下长，右侧放不下即翻到左侧；
/// 悬停态是行、子菜单与安全三角的暂缓三处之或（子菜单在行的盒外，各自报悬停），存在元素自己的键控状态里
#[derive(IntoElement)]
pub struct MenuSub {
    pub(super) id: ElementId,
    pub(super) icon: Icon,
    pub(super) label: SharedString,
    pub(super) items: Vec<SubItem>,
}

impl MenuSub {
    /// 以 id、字形与名字造一项子菜单入口。
    pub fn new(id: impl Into<ElementId>, icon: Icon, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            icon,
            label: label.into(),
            items: Vec::new(),
        }
    }
    /// 追加一项子菜单项。
    pub fn item(mut self, item: SubItem) -> Self {
        self.items.push(item);
        self
    }
}
