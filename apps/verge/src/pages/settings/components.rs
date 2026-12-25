use std::ops::Range;

use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{prelude::FluentBuilder as _, *};

#[derive(Clone, Default)]
pub(super) struct SettingsSearch {
    terms: Vec<String>,
}

fn push_normalized_char(ch: char, lowered: &mut String) {
    for lower_ch in ch.to_lowercase() {
        lowered.push(if lower_ch == 'ς' { 'σ' } else { lower_ch });
    }
}

fn normalize_text(text: &str) -> String {
    let mut lowered = String::with_capacity(text.len());
    for ch in text.chars() {
        push_normalized_char(ch, &mut lowered);
    }
    lowered
}

struct NormalizedText {
    lowered: String,
    char_bounds: Vec<(usize, usize)>,
}

impl NormalizedText {
    fn new(text: &str) -> Self {
        let mut lowered = String::with_capacity(text.len());
        let mut char_bounds: Vec<(usize, usize)> = Vec::with_capacity(text.len());
        for (byte_idx, ch) in text.char_indices() {
            let orig_end = byte_idx + ch.len_utf8();
            let start_len = lowered.len();
            push_normalized_char(ch, &mut lowered);
            for _ in start_len..lowered.len() {
                char_bounds.push((byte_idx, orig_end));
            }
        }
        Self {
            lowered,
            char_bounds,
        }
    }
}

impl SettingsSearch {
    pub fn new(raw: &str) -> Self {
        let mut terms: Vec<String> = raw
            .split_whitespace()
            .map(normalize_text)
            .filter(|term| !term.is_empty())
            .collect();
        terms.sort_unstable();
        terms.dedup();
        Self { terms }
    }

    pub fn is_active(&self) -> bool {
        !self.terms.is_empty()
    }

    pub fn terms(&self) -> &[String] {
        &self.terms
    }

    pub fn matches(&self, texts: &[&str]) -> bool {
        if self.terms.is_empty() {
            return true;
        }
        let normalized: Vec<String> = texts.iter().map(|text| normalize_text(text)).collect();
        self.terms
            .iter()
            .all(|term| normalized.iter().any(|text| text.contains(term.as_str())))
    }
}

pub(super) fn highlight_ranges(text: &str, terms: &[String]) -> Vec<Range<usize>> {
    if text.is_empty() || terms.is_empty() {
        return Vec::new();
    }
    let normalized = NormalizedText::new(text);
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for term in terms {
        let normalized_term = normalize_text(term);
        if normalized_term.is_empty() {
            continue;
        }
        let mut offset = 0;
        while let Some(found) = normalized.lowered[offset..].find(normalized_term.as_str()) {
            let match_start = offset + found;
            let match_end = match_start + normalized_term.len();
            if let (Some(&(orig_start, _)), Some(&(_, orig_end))) = (
                normalized.char_bounds.get(match_start),
                normalized.char_bounds.get(match_end - 1),
            ) && orig_start < orig_end
                && text.is_char_boundary(orig_start)
                && text.is_char_boundary(orig_end)
            {
                ranges.push(orig_start..orig_end);
            }
            offset = match_end;
        }
    }
    if ranges.is_empty() {
        return ranges;
    }
    ranges.sort_unstable_by_key(|range| (range.start, range.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        if let Some(last) = merged.last_mut()
            && range.start <= last.end
        {
            if range.end > last.end {
                last.end = range.end;
            }
        } else {
            merged.push(range);
        }
    }
    merged
}

fn render_highlighted_text(text: &SharedString, terms: &[String], cx: &App) -> AnyElement {
    if terms.is_empty() {
        return text.clone().into_any_element();
    }
    let ranges = highlight_ranges(text.as_ref(), terms);
    if ranges.is_empty() {
        return text.clone().into_any_element();
    }
    let style = HighlightStyle {
        color: Some(cx.theme().primary),
        background_color: Some(cx.theme().primary.opacity(if cx.theme().is_dark() {
            0.24
        } else {
            0.14
        })),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };
    div()
        .debug_selector(|| "settings-highlight-match".into())
        .child(
            StyledText::new(text.clone())
                .with_highlights(ranges.into_iter().map(move |range| (range, style))),
        )
        .into_any_element()
}

/// Softer secondary gray for row descriptions and section subtitles so titles
/// separate cleanly from supporting copy in both Light and Dark themes.
pub(super) fn secondary_text_color(cx: &App) -> Hsla {
    let dark = cx.theme().is_dark();
    cx.theme()
        .muted_foreground
        .opacity(if dark { 0.72 } else { 0.74 })
}

/// A settings row owns presentation only; input state stays in retained entities.
#[derive(IntoElement, Default)]
pub(super) struct SettingRow {
    debug_id: Option<SharedString>,
    label: SharedString,
    description: Option<SharedString>,
    description_mono: bool,
    keywords: Vec<&'static str>,
    children: Vec<AnyElement>,
    in_dialog: bool,
    highlight_terms: Vec<String>,
    keep_when_filtered: bool,
}

pub(super) fn field() -> SettingRow {
    SettingRow {
        in_dialog: true,
        ..Default::default()
    }
}

impl SettingRow {
    pub fn debug_id(mut self, id: impl Into<SharedString>) -> Self {
        self.debug_id = Some(id.into());
        self
    }
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }
    pub fn description_mono(mut self, mono: bool) -> Self {
        self.description_mono = mono;
        self
    }
    pub fn keywords(mut self, keywords: &[&'static str]) -> Self {
        self.keywords.extend_from_slice(keywords);
        self
    }
    pub fn keep_when_filtered(mut self, keep: bool) -> Self {
        self.keep_when_filtered = keep;
        self
    }
    pub(super) fn matches_search(
        &self,
        search: &SettingsSearch,
        category_label: &str,
        section_title: &str,
    ) -> bool {
        let mut texts: Vec<&str> = Vec::with_capacity(4 + self.keywords.len());
        texts.push(category_label);
        texts.push(section_title);
        texts.push(self.label.as_ref());
        if let Some(description) = self.description.as_deref() {
            texts.push(description);
        }
        texts.extend(self.keywords.iter().copied());
        search.matches(&texts)
    }
    fn with_highlight_terms(mut self, terms: Vec<String>) -> Self {
        self.highlight_terms = terms;
        self
    }
}
impl ParentElement for SettingRow {
    fn extend(&mut self, children: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(children);
    }
}
impl RenderOnce for SettingRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let description_color = secondary_text_color(cx);
        let label_column = v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(3.))
            .child(
                div()
                    .text_sm()
                    .line_height(px(20.))
                    .font_semibold()
                    .text_color(cx.theme().foreground)
                    .child(render_highlighted_text(
                        &self.label,
                        &self.highlight_terms,
                        cx,
                    )),
            )
            .children(self.description.map(|text| {
                div()
                    .text_xs()
                    .line_height(px(17.))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(description_color)
                    .when(self.description_mono, |desc| {
                        desc.font_family(cx.theme().mono_font_family.clone())
                    })
                    .child(render_highlighted_text(&text, &self.highlight_terms, cx))
            }));

        if self.in_dialog {
            return h_flex()
                .when_some(self.debug_id, |row, id| {
                    row.debug_selector(move || id.to_string())
                })
                .w_full()
                .gap_4()
                .py_3()
                .items_center()
                .border_b_1()
                .border_color(cx.theme().border.opacity(0.5))
                .child(label_column)
                .child(
                    h_flex()
                        .min_w(px(220.))
                        .max_w(px(310.))
                        .flex_shrink_0()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .children(self.children),
                );
        }

        h_flex()
            .when_some(self.debug_id, |row, id| {
                row.debug_selector(move || id.to_string())
            })
            .w_full()
            .pl(px(24.))
            .pr(px(38.))
            .py(px(12.))
            .gap_4()
            .items_center()
            .bg(cx.theme().background)
            .border_b_1()
            .border_color(cx.theme().border.opacity(0.65))
            .child(label_column)
            .child(
                h_flex()
                    .min_w(px(220.))
                    .max_w(px(360.))
                    .flex_shrink_0()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .children(self.children),
            )
    }
}

pub(super) fn v_form() -> Div {
    v_flex().w_full()
}

pub(super) fn segmented_group(cx: &App) -> Div {
    h_flex()
        .h(px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT))
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(7.))
        .bg(cx.theme().muted)
        .border_1()
        .border_color(cx.theme().border)
}

pub(super) fn segmented_option(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    cx: &App,
) -> gpui_kit::component::button::Button {
    use gpui_kit::component::{
        Selectable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
    };
    Button::new(id)
        .ghost()
        .xsmall()
        .h_full()
        .px_2p5()
        .rounded(px(5.))
        .border_1()
        .border_color(gpui_kit::transparent_black())
        .label(label)
        .selected(active)
        .when(!active, |button| {
            button.text_color(cx.theme().muted_foreground)
        })
        .when(active, |button| {
            button
                .bg(cx.theme().group_box)
                .text_color(cx.theme().accent_foreground)
                .border_color(cx.theme().list_active_border.opacity(0.75))
                .shadow(crate::appearance::elevated_pill_shadows(cx))
                .font_medium()
        })
}

enum SectionEntry {
    Row(SettingRow),
    Notice {
        element: AnyElement,
        keep_with_matches: bool,
    },
}

#[derive(IntoElement, Default)]
pub(super) struct SettingsSection {
    id: Option<SharedString>,
    category_label: Option<SharedString>,
    title: SharedString,
    subtitle: Option<SharedString>,
    entries: Vec<SectionEntry>,
    show_category_badge: bool,
    highlight_terms: Vec<String>,
}
impl SettingsSection {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn id(mut self, id: impl Into<SharedString>) -> Self {
        self.id = Some(id.into());
        self
    }
    pub fn category(mut self, label: impl Into<SharedString>) -> Self {
        self.category_label = Some(label.into());
        self
    }
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = title.into();
        self
    }
    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }
    pub fn row(mut self, mut row: SettingRow) -> Self {
        row.in_dialog = false;
        self.entries.push(SectionEntry::Row(row));
        self
    }
    pub fn rows(mut self, rows: impl IntoIterator<Item = SettingRow>) -> Self {
        for row in rows {
            self = self.row(row);
        }
        self
    }
    pub fn when_row(self, condition: bool, build: impl FnOnce() -> SettingRow) -> Self {
        if condition { self.row(build()) } else { self }
    }
    pub fn when_some_row<T>(self, option: Option<T>, build: impl FnOnce(T) -> SettingRow) -> Self {
        if let Some(value) = option {
            self.row(build(value))
        } else {
            self
        }
    }
    pub fn notice(mut self, element: impl IntoElement) -> Self {
        self.entries.push(SectionEntry::Notice {
            element: element.into_any_element(),
            keep_with_matches: false,
        });
        self
    }
    pub fn persistent_notice(mut self, element: impl IntoElement) -> Self {
        self.entries.push(SectionEntry::Notice {
            element: element.into_any_element(),
            keep_with_matches: true,
        });
        self
    }
    pub fn into_filtered_element(mut self, search: &SettingsSearch) -> Option<AnyElement> {
        if !search.is_active() {
            return Some(self.into_any_element());
        }
        let cat = self.category_label.as_deref().unwrap_or("");
        let title = self.title.as_ref();
        let sub = self.subtitle.as_deref().unwrap_or("");
        let section_matches = search.matches(&[cat, title, sub]);
        let terms = search.terms().to_vec();
        let mut filtered_entries: Vec<SectionEntry> = Vec::new();
        let mut notices: Vec<SectionEntry> = Vec::new();
        let mut has_matched_row = false;
        for entry in std::mem::take(&mut self.entries) {
            match entry {
                SectionEntry::Row(row) => {
                    let matched = row.matches_search(search, cat, title);
                    if matched {
                        has_matched_row = true;
                    }
                    if matched || row.keep_when_filtered {
                        filtered_entries
                            .push(SectionEntry::Row(row.with_highlight_terms(terms.clone())));
                    }
                }
                SectionEntry::Notice {
                    element,
                    keep_with_matches,
                } => {
                    if keep_with_matches {
                        filtered_entries.push(SectionEntry::Notice {
                            element,
                            keep_with_matches,
                        });
                    } else {
                        notices.push(SectionEntry::Notice {
                            element,
                            keep_with_matches,
                        });
                    }
                }
            }
        }
        if !has_matched_row {
            let fallback_notices: Vec<SectionEntry> = filtered_entries
                .into_iter()
                .filter(|entry| matches!(entry, SectionEntry::Notice { .. }))
                .chain(notices)
                .collect();
            if section_matches && !fallback_notices.is_empty() {
                self.entries = fallback_notices;
            } else {
                return None;
            }
        } else {
            self.entries = filtered_entries;
        }
        self.highlight_terms = terms;
        self.show_category_badge = true;
        Some(self.into_any_element())
    }
}
impl RenderOnce for SettingsSection {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let border = cx.theme().border;
        let row_border = border.opacity(0.65);
        let section_id = self.id.unwrap_or_else(|| "settings-section".into());
        let section_debug_id = section_id.clone();
        let badge_debug_id: SharedString = format!("{section_id}-category-badge").into();
        v_flex()
            .w_full()
            .id(section_id)
            .debug_selector(move || section_debug_id.to_string())
            .child(
                v_flex()
                    .w_full()
                    .pl(px(24.))
                    .pr(px(38.))
                    .py(px(14.))
                    .gap(px(3.))
                    .bg(cx.theme().table_head)
                    .border_b_1()
                    .border_color(border)
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .line_height(px(22.))
                                    .font_semibold()
                                    .text_color(cx.theme().foreground)
                                    .child(render_highlighted_text(
                                        &self.title,
                                        &self.highlight_terms,
                                        cx,
                                    )),
                            )
                            .when(self.show_category_badge, |header| {
                                header.when_some(self.category_label.clone(), |header, label| {
                                    let badge_debug_id = badge_debug_id.clone();
                                    header.child(
                                        crate::pages::components::tag_pill(label, false, cx)
                                            .bg(cx.theme().background)
                                            .border_color(border)
                                            .debug_selector(move || badge_debug_id.to_string()),
                                    )
                                })
                            }),
                    )
                    .when_some(self.subtitle, |header, subtitle| {
                        let subtitle_color = secondary_text_color(cx);
                        header.child(
                            div()
                                .text_xs()
                                .line_height(px(17.))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(subtitle_color)
                                .child(render_highlighted_text(
                                    &subtitle,
                                    &self.highlight_terms,
                                    cx,
                                )),
                        )
                    }),
            )
            .child(
                v_flex()
                    .w_full()
                    .children(self.entries.into_iter().map(|entry| {
                        match entry {
                            SectionEntry::Row(row) => row.into_any_element(),
                            SectionEntry::Notice { element, .. } => div()
                                .w_full()
                                .pl(px(24.))
                                .pr(px(38.))
                                .py(px(12.))
                                .border_b_1()
                                .border_color(row_border)
                                .child(element)
                                .into_any_element(),
                        }
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{SettingsSearch, field, highlight_ranges};

    #[test]
    fn row_search_ignores_section_subtitle_for_merged_network_rows() {
        let search = SettingsSearch::new("系统代理");
        let system_proxy_row = field()
            .label("开启系统代理")
            .description("将系统 HTTP/SOCKS 流量转发至内核")
            .keywords(&["system proxy", "proxy", "系统代理"]);
        let dns_row = field()
            .label("DNS 覆写")
            .description("关闭后使用订阅配置")
            .keywords(&["dns", "override", "解析"]);
        let tun_row = field()
            .label("TUN 模式")
            .description("创建虚拟网卡接管系统流量")
            .keywords(&["tun", "helper", "vpn", "虚拟网卡"]);

        assert!(system_proxy_row.matches_search(&search, "网络", "网络"));
        assert!(!dns_row.matches_search(&search, "网络", "网络"));
        assert!(!tun_row.matches_search(&search, "网络", "网络"));
    }

    #[test]
    fn search_matches_multi_term_across_case_and_cjk() {
        let search = SettingsSearch::new("代理 端口");
        assert!(search.is_active());
        assert!(search.matches(&["网络", "代理端口", "HTTP 与 SOCKS 共用端口"]));
        assert!(!search.matches(&["网络", "DNS 覆写", "关闭后使用订阅配置"]));
    }

    #[test]
    fn highlight_ranges_merge_overlaps_and_respect_utf8_boundaries() {
        let terms = vec!["proxy".into(), "oxy".into(), "代理".into()];
        let text = "System Proxy 系统代理";
        let ranges = highlight_ranges(text, &terms);
        assert_eq!(ranges.len(), 2);
        assert_eq!(&text[ranges[0].clone()], "Proxy");
        assert_eq!(&text[ranges[1].clone()], "代理");
    }

    #[test]
    fn search_and_highlight_share_unicode_normalization() {
        let maci_search = SettingsSearch::new("maci");
        assert!(maci_search.matches(&["Macİ"]));
        let maci_ranges = highlight_ranges("Macİ", maci_search.terms());
        assert_eq!(maci_ranges.len(), 1);
        assert_eq!(&"Macİ"[maci_ranges[0].clone()], "Macİ");

        for query in ["ΟΣ", "ος", "οσ"] {
            let greek_search = SettingsSearch::new(query);
            assert!(greek_search.matches(&["ΟΣ"]));
            let ranges = highlight_ranges("ΟΣ", greek_search.terms());
            assert_eq!(ranges.len(), 1);
            assert_eq!(&"ΟΣ"[ranges[0].clone()], "ΟΣ");
        }

        let direct_ranges = highlight_ranges("ΟΣ", &["ΟΣ".into()]);
        assert_eq!(direct_ranges.len(), 1);
        assert_eq!(&"ΟΣ"[direct_ranges[0].clone()], "ΟΣ");
    }
}
