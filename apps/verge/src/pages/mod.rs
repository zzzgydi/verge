pub mod components;
pub mod connections;
pub mod design_system;
pub mod filters;
pub mod home;
pub mod logs;
pub mod mitm;
pub mod profiles;
pub mod proxies;
pub mod rules;
pub mod settings;
pub mod test;

use cell_ui::tokens::space;
use cell_ui::{Empty, EmptySize, Icon as CellIcon, TwExt as _, style, vstack_full};
use gpui_kit::component::{IconName, skeleton::Skeleton, text::TextView};
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled, Window, div, prelude::FluentBuilder as _,
};

use crate::view::MainView;

/// 次要说明文字样式（Cell `style::NOTE` + `MUTED_FOREGROUND`）。
pub fn muted(text: impl Into<SharedString>, cx: &Context<MainView>) -> Div {
    div()
        .type_style(style::NOTE)
        .muted_fg(cx)
        .child(text.into())
}

/// 可选中复制的展示文字；ElementId 用域 ID（节点名、配置 id 等），不用列表索引。
pub fn selectable_text(id: impl Into<ElementId>, text: impl Into<SharedString>) -> TextView {
    let text = text.into();
    TextView::html(id, literal_html(&text))
        .selectable(true)
        .selection_format(gpui_kit::component::text::SelectionFormat::Plain)
}

// The locked TextView has no plain-text constructor, and Markdown folds or trims
// inline spaces even after entity decoding. Wrapping escaped HTML in `<textarea>`
// bypasses html5minify's whitespace collapsing while rendering as a plain paragraph
// that keeps punctuation, newlines, and leading/trailing/repeated spaces literal.
// Copy uses the rendered text, never this escaped source.
fn literal_html(text: &str) -> String {
    let mut source = String::with_capacity(text.len() + 22);
    source.push_str("<textarea>");
    if text.starts_with('\n') {
        // HTML5 ignores a single LF immediately following `<textarea>`.
        source.push('\n');
    }
    for ch in text.chars() {
        match ch {
            '&' => source.push_str("&amp;"),
            '<' => source.push_str("&lt;"),
            '>' => source.push_str("&gt;"),
            _ => source.push(ch),
        }
    }
    source.push_str("</textarea>");
    source
}

/// 数据加载中的占位骨架行。
pub fn skeleton_rows(rows: usize) -> impl IntoElement {
    gpui_kit::component::v_flex()
        .gap_2()
        .children((0..rows).map(|_| Skeleton::new().h_8().w_full()))
}

/// Map legacy `gpui_kit::component::IconName` onto Cell Hugeicons Stroke Rounded `cell_ui::Icon`.
fn icon_name_to_cell_icon(icon: IconName) -> CellIcon {
    match icon {
        IconName::ArrowDown => CellIcon::ArrowDown,
        IconName::ArrowLeft => CellIcon::ArrowLeft,
        IconName::ArrowRight => CellIcon::ArrowRight,
        IconName::ArrowUp => CellIcon::ArrowUp,
        IconName::Ban => CellIcon::Ban,
        IconName::BookOpen => CellIcon::BookOpen,
        IconName::Bot => CellIcon::Bot,
        IconName::Calendar => CellIcon::Calendar,
        IconName::Check => CellIcon::Check,
        IconName::ChevronDown => CellIcon::ChevronDown,
        IconName::ChevronLeft => CellIcon::Back,
        IconName::ChevronRight => CellIcon::ChevronRight,
        IconName::ChevronUp => CellIcon::ChevronUp,
        IconName::ChevronsUpDown => CellIcon::ChevronsUpDown,
        IconName::CircleCheck => CellIcon::CheckOk,
        IconName::CircleX => CellIcon::CrossCircle,
        IconName::Close => CellIcon::Close,
        IconName::Copy => CellIcon::Copy,
        IconName::Ellipsis => CellIcon::More,
        IconName::ExternalLink => CellIcon::ArrowUpRight,
        IconName::Eye => CellIcon::Eye,
        IconName::EyeOff => CellIcon::EyeOff,
        IconName::File => CellIcon::File,
        IconName::FileText => CellIcon::FileText,
        IconName::Github => CellIcon::Github,
        IconName::Globe => CellIcon::Globe,
        IconName::Inbox => CellIcon::Inbox,
        IconName::Info => CellIcon::Info,
        IconName::Inspector => CellIcon::Inspect,
        IconName::LayoutDashboard => CellIcon::Dashboard,
        IconName::Loader | IconName::LoaderCircle => CellIcon::Spinner,
        IconName::Maximize => CellIcon::Fullscreen,
        IconName::Minimize => CellIcon::Minimize,
        IconName::Minus => CellIcon::Minus,
        IconName::Moon => CellIcon::Moon,
        IconName::Network => CellIcon::Network,
        IconName::Palette => CellIcon::Palette,
        IconName::PanelLeft | IconName::PanelLeftOpen => CellIcon::SidebarOpen,
        IconName::PanelLeftClose => CellIcon::SidebarClose,
        IconName::PanelRight | IconName::PanelRightOpen => CellIcon::SidebarRightOpen,
        IconName::PanelRightClose => CellIcon::SidebarRightClose,
        IconName::Pause => CellIcon::Pause,
        IconName::Play => CellIcon::Play,
        IconName::Plus => CellIcon::Plus,
        IconName::Redo => CellIcon::Redo,
        IconName::RefreshCw | IconName::RotateCw => CellIcon::RotateCw,
        IconName::Search => CellIcon::Search,
        IconName::Settings => CellIcon::Settings,
        IconName::Settings2 => CellIcon::Sliders,
        IconName::SortAscending | IconName::SortDescending => CellIcon::ArrowUpDown,
        IconName::SquareTerminal => CellIcon::SquareTerminal,
        IconName::Star | IconName::StarFill => CellIcon::Star,
        IconName::Sun => CellIcon::Sun,
        IconName::TriangleAlert => CellIcon::TriangleAlert,
        IconName::Undo2 => CellIcon::Undo,
        IconName::User => CellIcon::User,
        _ => CellIcon::Inbox,
    }
}

/// 统一空态：委托给 Cell `cell_ui::Empty` + Hugeicons `cell_ui::Icon` + 可选的下一步动作。
#[derive(IntoElement)]
pub struct EmptyState {
    icon: CellIcon,
    title: SharedString,
    description: SharedString,
    action: Option<AnyElement>,
}

impl EmptyState {
    pub fn new(
        icon: IconName,
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
    ) -> Self {
        Self::with_cell_icon(icon_name_to_cell_icon(icon), title, description)
    }

    #[allow(dead_code)]
    pub fn with_cell_icon(
        icon: CellIcon,
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
    ) -> Self {
        Self {
            icon,
            title: title.into(),
            description: description.into(),
            action: None,
        }
    }

    /// 空态的下一步动作按钮。
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let empty = Empty::new(self.title)
            .size(EmptySize::Medium)
            .icon(self.icon)
            .description(self.description);
        vstack_full(space::_8)
            .items_center()
            .justify_center()
            .child(empty)
            .when_some(self.action, |this, action| this.child(action))
    }
}

#[cfg(test)]
mod tests {
    use super::literal_html;
    use gpui_kit::component::text::{SelectionFormat, TextViewState};
    use gpui_kit::{AppContext as _, TestAppContext};

    #[gpui_kit::test]
    fn selectable_values_preserve_literal_text_and_plain_copy(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for value in [
            "**process**_name_ [host](https://example.test) `payload`",
            r"C:\Users\[name]\a_b &amp; <tag> ![image](https://example.test/x)",
            "www.example.test user@example.test https://example.test/a?q=1&b=2",
            "  中文路径 /应用程序/测试.app  ",
            "# heading\n    indented\n- item\n| a | b |",
            "</textarea><b>raw</b>   a\tb  ",
            "\nleading-newline",
        ] {
            let source = literal_html(value);
            // Validate the actual locked TextView parser and clipboard format,
            // not merely the escape function's output.
            let state = cx.new(|cx| {
                TextViewState::html(&source, cx).selection_format(SelectionFormat::Plain)
            });
            cx.run_until_parked();
            state.update(cx, |state, cx| {
                // TextView includes one paragraph terminator in plain select-all.
                let expected = format!("{value}\n");
                assert_eq!(state.rendered_text().as_str(), expected);
                state.select_all(cx);
                assert_eq!(state.selected_text(), expected);
            });
        }
    }
}
