// [INPUT]: 依赖 gpui-kit（gpui 的 div、Stateful、Styled、ParentElement、use_keyed_state，component 的 InputState），components::button 的 OnClick，components::page 的 PageContent，components::search 的 SearchField，foundation::control 的 key_focus，foundation::icons 的 Icon，foundation::palette（foreground、faint-foreground、hover），foundation::theme 的 ink、ink_alpha，foundation::tokens 的 style、icon、radius、space，primitives::dsl，primitives::skin 的 focus_ring，primitives::surface 的 Look。
// [OUTPUT]: 提供 DirectoryPage、DirectorySection、DirectoryItem。DirectoryPage 基于 PageContent 居中定宽列（gap-32），顶栏左主标题+副说明、右 230px 搜索框+可选 header_action；DirectorySection 支持可折叠分组（空分组默认自动折叠且箭头向右 ChevronRight，展开向下 ChevronDown，空→非空自动展开）与双列/单列布局及全宽空态槽；DirectoryItem 是 min-h-76 rounded-3xl 紧凑条目行（左 44×44 图标槽 + 中单行 foreground 标题与最多 2 行 faint-foreground 简介 + 右侧不冒泡动作槽）。
// [POS]: components 层的通用目录列表页板式原语（对齐 Figma 3034:2006 与 web ui/directory-page.tsx）：严守三档墨梯与两档字重，供细胞目录、技能库、连接器目录、个人 IP 定位、自动化与文档模板库复用。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::{button::OnClick, page::PageContent, search::SearchField};
use crate::foundation::{
    control::key_focus,
    icons::Icon,
    palette as c,
    theme::{ink, ink_alpha},
    tokens::{icon as I, radius, space},
};
use crate::primitives::{dsl::*, skin::focus_ring, surface::Look};

/// 目录页头右侧胶囊搜索框定宽（对齐 web sm:w-230）
const DIRECTORY_SEARCH_WIDTH: f32 = 230.0;
/// 目录条目行最矮高（对齐 web min-h-76）
const DIRECTORY_ITEM_MIN_H: f32 = 76.0;

/// 通用目录页（对齐 Figma 3034:2006 与 web DirectoryPage）：
/// 居中定宽列（gap-32），顶栏左「24px regular 主标题 + 15px faint 副说明」、右「230px SearchField + 可选 header_action」，下排分组列表
#[derive(IntoElement)]
pub struct DirectoryPage {
    id: ElementId,
    title: SharedString,
    description: Option<SharedString>,
    search: Option<Entity<InputState>>,
    on_search_clear: Option<OnClick>,
    header_action: Option<AnyElement>,
    top_inset: f32,
    children: Vec<AnyElement>,
}

impl DirectoryPage {
    /// 以 id 与主标题造一张目录页。
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            description: None,
            search: None,
            on_search_clear: None,
            header_action: None,
            top_inset: 0.,
            children: Vec::new(),
        }
    }

    /// 标题下方的浅墨副说明（FAINT_FOREGROUND）
    pub fn description(mut self, desc: impl Into<SharedString>) -> Self {
        self.description = Some(desc.into());
        self
    }

    /// 右侧 230px 极简胶囊搜索框（不调则隐藏搜索框）
    pub fn search(mut self, state: &Entity<InputState>) -> Self {
        self.search = Some(state.clone());
        self
    }

    /// 搜索框点击清空钮时的附加回调
    pub fn on_search_clear(
        mut self,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_search_clear = Some(Rc::new(f));
        self
    }

    /// 搜索框旁可选补充动作（如「+ 新建细胞」「创建 ▾」）
    pub fn header_action(mut self, el: impl IntoElement) -> Self {
        self.header_action = Some(el.into_any_element());
        self
    }

    /// 顶部额外净空（当外层挂透明悬浮页头时传 Ticket::HEAD）
    pub fn top_inset(mut self, inset: f32) -> Self {
        self.top_inset = inset;
        self
    }

    /// 追加内容块（通常为一个或多个 DirectorySection）
    pub fn child(mut self, el: impl IntoElement) -> Self {
        self.children.push(el.into_any_element());
        self
    }
}

impl ParentElement for DirectoryPage {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for DirectoryPage {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let on_clear = self.on_search_clear;

        let search_el = self.search.map(|state| {
            let mut field = SearchField::new(&state);
            if let Some(f) = on_clear {
                field = field.on_clear(move |e, w, cx| f(e, w, cx));
            }
            div().w_n(DIRECTORY_SEARCH_WIDTH).fixed_box().child(field)
        });

        let has_right = search_el.is_some() || self.header_action.is_some();
        let header = div()
            .flex()
            .fixed_box()
            .w_full()
            .items_start()
            .justify_between()
            .gap_n(space::_16)
            .px_n(space::_16)
            .child(
                grow_col_gap(space::_4)
                    .child(label(self.title, style::HEAD, cx))
                    .when_some(self.description, |d, desc| {
                        d.child(faint_label(desc, style::BODY, cx))
                    }),
            )
            .when(has_right, |d| {
                d.child(
                    hstack(space::_8)
                        .fixed_box()
                        .pt_n(space::_2)
                        .children(search_el)
                        .children(self.header_action),
                )
            });

        let sections = vstack_full(space::_24).children(self.children);

        PageContent::new(self.id)
            .top_inset(self.top_inset)
            .gap(space::_32)
            .child(header)
            .child(sections)
    }
}

/// 非受控折叠态：记录当前是否展开及上一帧是否有项（空→非空时自动展开）
#[derive(Clone, Copy)]
struct FoldState {
    open: bool,
    had_items: bool,
}

type OnToggle = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// 可折叠目录分组（对齐 Figma 3034:2006 与 web DirectorySection）：
/// 空分组默认自动折叠且箭头向右（ChevronRight），展开向下（ChevronDown）；空分组一旦有了新项自动展开
#[derive(IntoElement)]
pub struct DirectorySection {
    id: ElementId,
    title: SharedString,
    collapsible: bool,
    default_open: Option<bool>,
    controlled: Option<(bool, OnToggle)>,
    on_title_click: Option<OnClick>,
    show_chevron: bool,
    columns: usize,
    empty: Option<AnyElement>,
    items: Vec<AnyElement>,
}

impl DirectorySection {
    /// 以 id 与分类小标题造一段目录分组（缺省可折叠、双列网格、显示方向箭头）。
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            collapsible: true,
            default_open: None,
            controlled: None,
            on_title_click: None,
            show_chevron: true,
            columns: 2,
            empty: None,
            items: Vec::new(),
        }
    }

    /// 是否可点击标题折叠/展开（缺省 true）
    pub fn collapsible(mut self, on: bool) -> Self {
        self.collapsible = on;
        self
    }

    /// 显式指定初始展开态；不传则自动跟随是否有内容（空分组自动折叠，非空默认展开）
    pub fn default_open(mut self, open: bool) -> Self {
        self.default_open = Some(open);
        self
    }

    /// 受控展开态与切换回调（若宿主自持开合布尔）
    pub fn open(
        mut self,
        open: bool,
        on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.controlled = Some((open, Rc::new(on_toggle)));
        self
    }

    /// 点击分类小标题的额外回调
    pub fn on_title_click(
        mut self,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_title_click = Some(Rc::new(f));
        self
    }

    /// 是否在分类名右侧显示方向箭头（缺省 true）
    pub fn show_chevron(mut self, show: bool) -> Self {
        self.show_chevron = show;
        self
    }

    /// 网格列数：1 或 2（缺省双列）
    pub fn columns(mut self, cols: usize) -> Self {
        self.columns = cols.clamp(1, 2);
        self
    }

    /// 分组为空时的满宽缺省节点（通常传 Empty::new(...).size(EmptySize::Small)，自动横跨整段）
    pub fn empty(mut self, el: impl IntoElement) -> Self {
        self.empty = Some(el.into_any_element());
        self
    }

    /// 追加一条目录项
    pub fn item(mut self, el: impl IntoElement) -> Self {
        self.items.push(el.into_any_element());
        self
    }

    /// 批量追加目录项
    pub fn items(mut self, iter: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.items
            .extend(iter.into_iter().map(IntoElement::into_any_element));
        self
    }
}

impl ParentElement for DirectorySection {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.items.extend(elements);
    }
}

impl RenderOnce for DirectorySection {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let is_empty = self.items.is_empty();
        let has_items = !is_empty;
        let default_open = self.default_open;

        // 非受控折叠态：空分组默认折叠，有项默认展开；空→非空时自动展开
        let state_entity = window.use_keyed_state(
            ElementId::from((self.id.clone(), "dir-fold")),
            cx,
            |_, _| FoldState {
                open: default_open.unwrap_or(has_items),
                had_items: has_items,
            },
        );
        if self.controlled.is_none() {
            let cur = *state_entity.read(cx);
            if cur.had_items != has_items {
                state_entity.update(cx, |s, _| {
                    if has_items && default_open.is_none() {
                        s.open = true;
                    }
                    s.had_items = has_items;
                });
            }
        }

        let is_open = if !self.collapsible {
            true
        } else if let Some((open, _)) = &self.controlled {
            *open
        } else {
            state_entity.read(cx).open
        };

        let faint = ink(c::FAINT_FOREGROUND, cx);
        let fg = ink(c::FOREGROUND, cx);
        // 折叠箭头向右（ChevronRight 0°），展开向下（ChevronDown 90°）
        let chevron_icon = if self.collapsible {
            if is_open {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            }
        } else if self.on_title_click.is_some() {
            Icon::ChevronRight
        } else {
            Icon::ChevronDown
        };

        let on_title_click = self.on_title_click;
        let controlled = self.controlled;
        let collapsible = self.collapsible;
        let toggle_entity = state_entity.clone();
        let clickable = collapsible || on_title_click.is_some();

        let title_btn = hstack(space::_4)
            .id(ElementId::from((self.id.clone(), "dir-trigger")))
            .py_n(space::_2)
            .type_style(style::TITLE)
            .text_color(faint)
            .when(clickable, |d| {
                d.cursor_pointer().hover(move |s| s.text_color(fg))
            })
            .child(self.title)
            .when(self.show_chevron, |d| d.child(chevron_icon.el(I::MD, faint)))
            .when(clickable, |d| {
                d.on_click(move |ev, window, cx| {
                    if collapsible {
                        if let Some((open, on_toggle)) = &controlled {
                            on_toggle(!*open, window, cx);
                        } else {
                            toggle_entity.update(cx, |s, cx| {
                                s.open = !s.open;
                                cx.notify();
                            });
                        }
                    }
                    if let Some(f) = &on_title_click {
                        f(ev, window, cx);
                    }
                })
            });

        let header = row().px_n(space::_16).child(title_btn);

        let body = is_open.then(|| {
            if is_empty {
                div()
                    .w_full()
                    .pt_n(space::_8)
                    .children(self.empty)
                    .into_any_element()
            } else if self.columns == 2 {
                let mut rows: Vec<AnyElement> = Vec::new();
                let mut iter = self.items.into_iter();
                while let Some(left) = iter.next() {
                    let right = iter.next();
                    let pair_row = div()
                        .flex()
                        .w_full()
                        .gap_n(space::_12)
                        .child(div().grow().child(left))
                        .child(match right {
                            Some(r) => div().grow().child(r),
                            None => div().grow(),
                        })
                        .into_any_element();
                    rows.push(pair_row);
                }
                vstack_full(space::_12)
                    .pt_n(space::_12)
                    .children(rows)
                    .into_any_element()
            } else {
                vstack_full(space::_12)
                    .pt_n(space::_12)
                    .children(self.items)
                    .into_any_element()
            }
        });

        col_full().id(self.id).child(header).children(body)
    }
}

/// 紧凑目录条目行（对齐 Figma 3034:2006 与 web DirectoryItem）：
/// min-h-76 rounded-3xl px-16 py-12 gap-12；左 44×44 图标槽 + 中单行 foreground 标题与最多 2 行 faint-foreground 简介 + 右侧不冒泡动作槽
#[derive(IntoElement)]
pub struct DirectoryItem {
    id: ElementId,
    icon: Option<AnyElement>,
    title: SharedString,
    badge: Option<AnyElement>,
    description: Option<SharedString>,
    action: Option<AnyElement>,
    on_click: Option<OnClick>,
}

impl DirectoryItem {
    /// 以 id 与外部条目名造一条目录项。
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            icon: None,
            title: title.into(),
            badge: None,
            description: None,
            action: None,
            on_click: None,
        }
    }

    /// 左侧 44×44 图标槽（CellUnit / BrandTile / 圆形 muted 图标）
    pub fn icon(mut self, el: impl IntoElement) -> Self {
        self.icon = Some(el.into_any_element());
        self
    }

    /// 标题右侧可选状态徽标（如官方细胞 7×24 运行标志）
    pub fn badge(mut self, el: impl IntoElement) -> Self {
        self.badge = Some(el.into_any_element());
        self
    }

    /// 简介（最多 2 行，超出省略，浅墨 FAINT_FOREGROUND）
    pub fn description(mut self, desc: impl Into<SharedString>) -> Self {
        self.description = Some(desc.into());
        self
    }

    /// 右侧动作槽（如「启动」「连接」「+」「…」，点击不冒泡触发整行）
    pub fn action(mut self, el: impl IntoElement) -> Self {
        self.action = Some(el.into_any_element());
        self
    }

    /// 点击整行回调
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for DirectoryItem {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus_key = ElementId::from((self.id.clone(), "focus"));
        let clickable = self.on_click.is_some();

        let title_row = hstack(space::_6)
            .w_full()
            .min_w_0()
            .child(label(self.title, style::TITLE, cx).min_w_0().truncate())
            .when_some(self.badge, |d, b| d.child(row().fixed_box().child(b)));

        let text_col = grow_col_gap(space::_2)
            .justify_center()
            .child(title_row)
            .when_some(self.description, |d, desc| {
                d.child(
                    faint_label(desc, style::NOTE, cx)
                        .w_full()
                        .min_w_0()
                        .line_clamp(2),
                )
            });

        let action_id = ElementId::from((self.id.clone(), "action"));
        let action_slot = self.action.map(|a| {
            div()
                .id(action_id)
                .fixed_box()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(a)
        });

        let mut item_row = row_full(space::_12)
            .id(self.id)
            .relative()
            .min_h_n(DIRECTORY_ITEM_MIN_H)
            .pxy(space::_16, space::_12)
            .when_some(self.icon, |d, icon| d.child(div().fixed_box().child(icon)))
            .child(text_col)
            .children(action_slot);

        let mut look = if clickable {
            Look::new().hover(ink_alpha(c::HOVER, 0.6, cx))
        } else {
            Look::new()
        };

        if let Some(f) = self.on_click {
            item_row = item_row.cursor_pointer().on_click(move |e, w, cx| f(e, w, cx));
            let (focused, ring) = key_focus(item_row, focus_key, window, cx);
            item_row = focused;
            if ring {
                look.shadows.insert(0, focus_ring(cx));
            }
        }

        item_row.squircle_look(radius::SURFACE, look)
    }
}
