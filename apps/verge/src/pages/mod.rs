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

use gpui_kit::component::{skeleton::Skeleton, text::TextView};
use gpui_kit::{ElementId, IntoElement, ParentElement as _, SharedString, Styled};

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
