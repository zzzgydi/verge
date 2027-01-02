// [INPUT]: 依赖 gpui-kit（gpui 的 div、Stateful、Styled、ParentElement），foundation::theme 的 ink 与 ink_alpha，foundation::control 的 key_focus，foundation::motion 的 control，foundation::weight 的字重，foundation::icons 的 Icon，foundation::palette 与 foundation::tokens 的 style、icon、space、role::state::DISABLED，primitives::skin 的 focus_ring 与 over，primitives::surface 的 Look、Rounding、SurfaceExt，components::button 的 OnClick。
// [OUTPUT]: 提供 SidebarButton。SidebarButton 收 icon / leading（24×24 同心槽）、label、trailing / trailing_text / count、indent、active、destructive、disabled、on_click，并实现 Styled 与 ParentElement。
// [POS]: components 层全站非会话侧边栏的唯一导航行原语（web ui/sidebar-button.tsx 同形）：高 32px 无边框无阴影跑道胶囊（Rounding::capsule()），带图标/头像时左 6px + 24×24 同心图标槽（图标 16px，默认 foreground 75%，悬停/选中提亮 foreground）+ 10px 间距，纯字行左右 12px，缩进一级左 40px；默认 style::LABEL foreground，悬停铺 hover，选中铺 sidebar-selected 并切 medium，destructive 态下文字与图标在常态与悬停均着 destructive 红；trailing 右对齐 XS regular muted-foreground 等宽数字。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use crate::foundation::tokens::role::state::DISABLED;
use gpui_kit::*;

use crate::components::button::OnClick;
use crate::foundation::{
    control::key_focus,
    icons::Icon,
    motion, palette as c,
    theme::{ink, ink_alpha},
    tokens::{icon as I, space},
    };
use crate::primitives::{dsl::*, skin, surface::Look};

/// 侧边栏统一导航行：高 32px 无边胶囊，支持 24px 同心图标/头像槽、单行标题与右尾标。
#[derive(IntoElement)]
pub struct SidebarButton {
    id: ElementId,
    base: Stateful<Div>,
    icon: Option<Icon>,
    leading: Option<AnyElement>,
    label: Option<SharedString>,
    trailing: Option<AnyElement>,
    indent: bool,
    active: bool,
    destructive: bool,
    disabled: bool,
    on_click: Option<OnClick>,
}

impl SidebarButton {
    /// 以 id 造一行（32px 高横排胶囊）。
    pub fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            base: row().id(id.clone()),
            id,
            icon: None,
            leading: None,
            label: None,
            trailing: None,
            indent: false,
            active: false,
            destructive: false,
            disabled: false,
            on_click: None,
        }
    }

    /// 左侧 24×24 同心图标槽里的单色字形（16px，悬停/选中自动提亮至 foreground）
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// 左侧 24×24 同心槽里的自定义元素（如 20px Avatar）
    pub fn leading(mut self, el: impl IntoElement) -> Self {
        self.leading = Some(el.into_any_element());
        self
    }

    /// 行标题（单行截断）
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// 行尾自定义元素（徽章、图标或计数）
    pub fn trailing(mut self, el: impl IntoElement) -> Self {
        self.trailing = Some(el.into_any_element());
        self
    }

    /// 行尾文本（XS regular muted-foreground 等宽数字）
    pub fn trailing_text(mut self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        self.trailing = Some(div().fixed_box().type_style(style::CAPTION).child(text).into_any_element());
        self
    }

    /// 行尾数字计数（n == 0 时不显示；若需显示 0 请用 trailing_text）
    pub fn count(self, n: usize) -> Self {
        if n == 0 {
            self
        } else {
            self.trailing_text(n.to_string())
        }
    }

    /// 缩进一级：左距 40px，文字与带图标行左缘对齐
    pub fn indent(mut self, on: bool) -> Self {
        self.indent = on;
        self
    }

    /// 选中态：铺 sidebar-selected + weight::MEDIUM
    pub fn active(mut self, a: bool) -> Self {
        self.active = a;
        self
    }

    /// 危险动作态（如退出登录、删除）：文字与图标在常态及悬停均着 c::DESTRUCTIVE
    pub fn destructive(mut self, d: bool) -> Self {
        self.destructive = d;
        self
    }

    /// 禁用：不透明度 role::state::DISABLED、不接点按。
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }

    /// 点按。
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl Styled for SidebarButton {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl ParentElement for SidebarButton {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements)
    }
}

impl RenderOnce for SidebarButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let has_lead = self.icon.is_some() || self.leading.is_some();
        let has_structured = has_lead || self.label.is_some() || self.trailing.is_some();
        let k = motion::control(
            ElementId::from((self.id.clone(), "sidebar-btn")),
            self.active,
            window,
            cx,
        );
        let focus_key = ElementId::from((self.id.clone(), "focus"));

        let mut look = if self.active {
            Look::new()
                .fill(ink(c::SIDEBAR_SELECTED, cx))
                .border(1., skin::hairline(cx))
                .shadows(skin::selected(cx))
        } else if self.disabled {
            Look::new()
        } else {
            Look::new().hover(ink(c::HOVER, cx))
        };

        let icon_lit = (k.hover.max(k.on)).clamp(0., 1.);
        let text_color = if self.destructive {
            ink(c::DESTRUCTIVE, cx)
        } else {
            ink(c::FOREGROUND, cx)
        };
        let icon_color = if self.destructive {
            ink(c::DESTRUCTIVE, cx)
        } else {
            skin::over(
                ink_alpha(c::FOREGROUND, 0.75, cx),
                ink_alpha(c::FOREGROUND, icon_lit, cx),
            )
        };

        let mut el = self
            .base
            .fixed_box()
            .w_full()
            .h_n(space::_32)
            .type_style(style::LABEL)
            .text_color(text_color);

        if has_structured {
            el = if self.indent {
                el.pl_n(space::_40).pr_n(space::_10).gap_n(space::_8)
            } else if has_lead {
                el.pl_n(space::_6).pr_n(space::_10).gap_n(space::_10)
            } else {
                el.px_n(space::_12).gap_n(space::_8)
            };
        }

        if let Some(icon) = self.icon {
            el = el.child(center_sq(space::_24).child(icon.el(I::MD, icon_color)));
        } else if let Some(lead) = self.leading {
            el = el.child(center_sq(space::_24).child(lead));
        }

        if let Some(text) = self.label {
            let text_font = Font {
                family: crate::foundation::typeface::family(cx),
                features: crate::foundation::typeface::features(
                    style::LABEL.small,
                    style::LABEL.digits,
                ),
                weight: FontWeight(style::LABEL.weight),
                ..Default::default()
            };
            let fade_span = crate::foundation::tokens::edge::EDGE_BLUR_TEXT;
            let text_px = px(style::LABEL.size);
            let line_px = px(style::LABEL.line);
            let ghost = div()
                .whitespace_nowrap()
                .font(text_font.clone())
                .text_size(text_px)
                .line_height(line_px)
                .text_color(text_color.opacity(0.))
                .child(text.clone());
            let paint = canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    let room = f32::from(bounds.size.width);
                    if text.is_empty() || room <= 0.0 {
                        return;
                    }
                    let mk = |len: usize, col: Hsla| TextRun {
                        len,
                        font: text_font.clone(),
                        color: col,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let base = window
                        .text_system()
                        .shape_line(text.clone(), text_px, &[mk(text.len(), text_color)], None);
                    let shaped = if f32::from(base.width) <= room + 0.5 {
                        base
                    } else {
                        let span = fade_span.min(room * 0.5).max(1.);
                        let mut glyphs: Vec<(usize, f32)> = base
                            .runs
                            .iter()
                            .flat_map(|r| r.glyphs.iter().map(|g| (g.index, f32::from(g.position.x))))
                            .collect();
                        if glyphs.windows(2).any(|w| w[0].0 > w[1].0) {
                            glyphs.sort_by_key(|g| g.0);
                        }
                        glyphs.dedup_by_key(|g| g.0);
                        let len = base.text.len();
                        let mut runs: Vec<TextRun> = Vec::with_capacity(12);
                        for (i, &(at, x)) in glyphs.iter().enumerate() {
                            let (end, right) = glyphs
                                .get(i + 1)
                                .map_or((len, f32::from(base.width)), |&(next, nx)| (next, nx.max(x)));
                            let t = ((room - right) / span).clamp(0., 1.);
                            let col = text_color.opacity(t * t * (3. - 2. * t));
                            if let Some(last) = runs.last_mut()
                                && last.color == col
                            {
                                last.len += end.saturating_sub(at);
                            } else if end > at {
                                runs.push(mk(end - at, col));
                            }
                        }
                        window.text_system().shape_line(text.clone(), text_px, &runs, None)
                    };
                    let top = bounds.origin.y + (bounds.size.height - line_px) * 0.5;
                    let _ = shaped.paint(
                        point(bounds.origin.x, top),
                        line_px,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                },
            )
            .absolute()
            .inset_0();
            el = el.child(
                div()
                    .relative()
                    .grow()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .child(ghost)
                    .child(paint),
            );
        }

        if let Some(trailing) = self.trailing {
            el = el.child(
                row()
                    .fixed_box()
                    .type_style(style::CAPTION.tabular())
                    .muted_fg(cx)
                    .child(trailing),
            );
        }

        if self.disabled {
            el = el.opacity(DISABLED).cursor_not_allowed();
        } else {
            el = k.track(el.cursor_pointer());
            if let Some(f) = self.on_click {
                el = el.on_click(move |e, w, cx| f(e, w, cx));
                let (focused, ring) = key_focus(el, focus_key, window, cx);
                el = focused;
                if ring {
                    look.shadows.insert(0, skin::focus_ring(cx));
                }
            }
        }

        el.capsule_look(look)
    }
}
