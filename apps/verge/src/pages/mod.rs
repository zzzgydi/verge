pub mod components;
pub mod connections;
pub mod filters;
pub mod home;
pub mod logs;
pub mod mitm;
pub mod profiles;
pub mod proxies;
pub mod rules;
pub mod settings;
pub mod test;

use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, StyledExt as _, skeleton::Skeleton, text::TextView,
};
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, Styled, Window, div, prelude::FluentBuilder as _,
    px,
};

use crate::view::MainView;

/// 次要说明文字样式。
pub fn muted(text: impl Into<SharedString>, cx: &Context<MainView>) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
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

/// 统一空态：图标 + 标题 + 一句说明 + 可选的下一步动作。
#[derive(IntoElement)]
pub struct EmptyState {
    icon: IconName,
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
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let dark = cx.theme().is_dark();
        gpui_kit::component::v_flex()
            .w_full()
            .items_center()
            .justify_center()
            .gap_3()
            .py_12()
            .child(
                div()
                    .debug_selector(|| "empty-state-icon".into())
                    .size(px(52.))
                    .rounded(px(14.))
                    .bg(crate::appearance::emblem_surface(cx))
                    .border_1()
                    .border_color(cx.theme().list_active_border.opacity(if dark {
                        0.4
                    } else {
                        0.55
                    }))
                    .shadow(crate::appearance::panel_shadows(cx))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Icon::new(self.icon).size_6().text_color(cx.theme().primary)),
            )
            .child(div().text_base().font_semibold().child(self.title))
            .child(
                div()
                    .debug_selector(|| "empty-state-description".into())
                    .max_w(px(360.))
                    .text_sm()
                    .text_center()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.description),
            )
            .when_some(self.action, |this, action| {
                this.child(div().pt_2().child(action))
            })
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
