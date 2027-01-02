use std::ops::Range;

use cell_ui::palette as c;
use cell_ui::theme::{ink, ink_alpha};
use cell_ui::tokens::{icon as I, radius, role::line, space, style as ts};
use cell_ui::{
    Badge, BadgeVariant, Button as CellButton, Icon as CellIcon, Look, Segmented,
    SettingsDivider, Surface, Switch as CellSwitch, Tone, TwExt as _, TwSurfaceExt as _, center_sq,
    col_full, hstack, tip, vstack_full,
};
use gpui_kit::component::{h_flex, v_flex};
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
        color: Some(ink(c::NEON_TYPE, cx)),
        background_color: Some(ink(c::SELECTION, cx)),
        font_weight: Some(FontWeight::MEDIUM),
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

/// Cell secondary ink for row descriptions and section subtitles in both Light and Dark themes.
pub(super) fn secondary_text_color(cx: &App) -> Hsla {
    ink(c::MUTED_FOREGROUND, cx)
}

/// Wraps a Cell `Button` with a `debug_selector` while preserving tight bounds.
pub(super) fn cell_button_box(debug_id: impl Into<SharedString>, btn: CellButton) -> Div {
    let debug_id = debug_id.into();
    div()
        .fixed_box()
        .debug_selector(move || debug_id.to_string())
        .child(btn)
}

/// Wraps a Cell `Button` with a Cell `tip(...)` tooltip and optional `debug_selector`.
pub(super) fn cell_button_tip(
    id: impl Into<ElementId>,
    debug_id: Option<&'static str>,
    tooltip: impl Into<SharedString>,
    btn: CellButton,
) -> Stateful<Div> {
    div()
        .id(id)
        .fixed_box()
        .when_some(debug_id, |d, dbg| d.debug_selector(move || dbg.into()))
        .tooltip(tip(tooltip))
        .child(btn)
}

/// Wraps a Cell 3D CNC `Switch` with a `debug_selector`.
pub(super) fn cell_switch_box(debug_id: impl Into<SharedString>, switch: CellSwitch) -> Div {
    let debug_id = debug_id.into();
    div()
        .fixed_box()
        .debug_selector(move || debug_id.to_string())
        .child(switch)
}

/// Wraps a Cell `Segmented` control with a `debug_selector`.
pub(super) fn cell_segmented_box(debug_id: impl Into<SharedString>, seg: Segmented) -> Div {
    let debug_id = debug_id.into();
    div()
        .fixed_box()
        .debug_selector(move || debug_id.to_string())
        .child(seg)
}

/// Cell squircle monospace value chip (`c::CARD` fill + `c::HAIRLINE` border + tabular `Google Sans Code`).
pub(super) fn cell_mono_chip(
    debug_id: Option<&'static str>,
    text_id: impl Into<ElementId>,
    text: String,
    muted: bool,
    cx: &App,
) -> Surface<Div> {
    let fg = if muted {
        ink(c::MUTED_FOREGROUND, cx)
    } else {
        ink(c::FOREGROUND, cx)
    };
    div()
        .when_some(debug_id, |d, dbg| d.debug_selector(move || dbg.into()))
        .min_w_0()
        .pxy(space::_10, space::_4)
        .child(
            crate::pages::selectable_text(text_id, text)
                .type_style(ts::LABEL.tabular())
                .mono()
                .text_color(fg),
        )
        .squircle_look(
            radius::CONTROL,
            Look::new()
                .fill(ink(c::CARD, cx))
                .border(line::HAIRLINE, ink(c::HAIRLINE, cx)),
        )
}

/// Cell tonal status/error/warning notice surface (`radius::CARD` squircle + soft semantic wash).
pub(super) fn cell_notice_banner(
    debug_id: &'static str,
    tone: Tone,
    icon: Option<CellIcon>,
    text: impl Into<SharedString>,
    cx: &App,
) -> Surface<Div> {
    let tone_color = ink(tone, cx);
    let bg_alpha = if cell_ui::theme::is_dark(cx) {
        0.14
    } else {
        0.09
    };
    let border_alpha = if cell_ui::theme::is_dark(cx) {
        0.34
    } else {
        0.26
    };
    hstack(space::_8)
        .debug_selector(move || debug_id.into())
        .w_full()
        .pxy(space::_12, space::_10)
        .when_some(icon, |row, glyph| {
            row.child(glyph.el(I::SM, tone_color))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .type_style(ts::NOTE)
                .fg(cx)
                .whitespace_normal()
                .child(text.into()),
        )
        .squircle_look(
            radius::CARD,
            Look::new()
                .fill(ink_alpha(tone, bg_alpha, cx))
                .border(line::HAIRLINE, ink_alpha(tone, border_alpha, cx)),
        )
}

/// A settings row owns presentation only; input state stays in retained entities.
#[derive(IntoElement, Default)]
pub(super) struct SettingRow {
    debug_id: Option<SharedString>,
    icon: Option<CellIcon>,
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
    pub fn icon(mut self, icon: CellIcon) -> Self {
        self.icon = Some(icon);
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
        let icon_color = ink(c::FOREGROUND, cx);
        let label_column = v_flex()
            .flex_1()
            .min_w_0()
            .gap_n(space::_4)
            .child(
                div()
                    .type_style(ts::BASE_MEDIUM)
                    .fg(cx)
                    .child(render_highlighted_text(
                        &self.label,
                        &self.highlight_terms,
                        cx,
                    )),
            )
            .children(self.description.map(|text| {
                div()
                    .type_style(ts::NOTE)
                    .text_color(description_color)
                    .when(self.description_mono, |desc| desc.mono())
                    .child(render_highlighted_text(&text, &self.highlight_terms, cx))
            }));

        if self.in_dialog {
            return h_flex()
                .when_some(self.debug_id, |row, id| {
                    row.debug_selector(move || id.to_string())
                })
                .w_full()
                .min_h_n(space::_48)
                .gap_n(space::_16)
                .py_n(space::_10)
                .items_center()
                .border_b_1()
                .border_color(ink(c::HAIRLINE, cx))
                .when_some(self.icon, |row, glyph| {
                    row.child(center_sq(space::_20).child(glyph.el(I::XL, icon_color)))
                })
                .child(label_column)
                .child(
                    h_flex()
                        .min_w(px(200.))
                        .max_w(px(320.))
                        .flex_shrink_0()
                        .items_center()
                        .justify_end()
                        .gap_n(space::_8)
                        .children(self.children),
                );
        }

        h_flex()
            .when_some(self.debug_id, |row, id| {
                row.debug_selector(move || id.to_string())
            })
            .w_full()
            .min_h_n(space::_48)
            .pxy(space::_20, space::_14)
            .gap_n(space::_16)
            .items_center()
            .when_some(self.icon, |row, glyph| {
                row.child(center_sq(space::_20).child(glyph.el(I::XL, icon_color)))
            })
            .child(label_column)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_end()
                    .gap_n(space::_8)
                    .children(self.children),
            )
    }
}

pub(super) fn v_form() -> Div {
    v_flex().w_full()
}

/// Cell-styled segmented container (used where individual options need per-option debug selectors,
/// e.g. accent color picker tabs). General settings controls prefer `cell_ui::Segmented` directly.
pub(super) fn segmented_group(cx: &App) -> Surface<Div> {
    h_flex()
        .h_n(space::_32)
        .p_n(space::_2)
        .gap_n(space::_2)
        .squircle_look(
            radius::CONTROL,
            Look::new()
                .fill(ink(c::MUTED, cx))
                .border(line::HAIRLINE, ink(c::HAIRLINE, cx)),
        )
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
        .px_n(space::_10)
        .rounded(px(radius::MD))
        .border_1()
        .border_color(gpui_kit::transparent_black())
        .type_style(if active { ts::LABEL_MEDIUM } else { ts::LABEL })
        .label(label)
        .selected(active)
        .when(!active, |button| {
            button.text_color(ink(c::MUTED_FOREGROUND, cx))
        })
        .when(active, |button| {
            button
                .bg(ink(c::CARD, cx))
                .text_color(ink(c::FOREGROUND, cx))
                .border_color(ink(c::HAIRLINE_STRONG, cx))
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
        let section_id = self.id.unwrap_or_else(|| "settings-section".into());
        let section_debug_id = section_id.clone();
        let badge_debug_id: SharedString = format!("{section_id}-category-badge").into();

        // Editorial Cell SettingsSection header (style::TITLE + optional Badge + style::NOTE subtitle)
        let header = v_flex()
            .w_full()
            .px_n(space::_4)
            .gap_n(space::_4)
            .child(
                h_flex()
                    .items_center()
                    .gap_n(space::_8)
                    .child(
                        div()
                            .type_style(ts::TITLE)
                            .fg(cx)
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
                                div()
                                    .fixed_box()
                                    .debug_selector(move || badge_debug_id.to_string())
                                    .child(Badge::new(label).variant(BadgeVariant::Secondary)),
                            )
                        })
                    }),
            )
            .when_some(self.subtitle, |header, subtitle| {
                header.child(
                    div()
                        .type_style(ts::NOTE)
                        .muted_fg(cx)
                        .child(render_highlighted_text(
                            &subtitle,
                            &self.highlight_terms,
                            cx,
                        )),
                )
            });

        // Cell tonal squircle card (c::MUTED + radius::SURFACE + SettingsDivider::inset between entries)
        let mut card_body = col_full();
        for (idx, entry) in self.entries.into_iter().enumerate() {
            if idx > 0 {
                card_body = card_body.child(SettingsDivider::inset(cx));
            }
            match entry {
                SectionEntry::Row(row) => {
                    card_body = card_body.child(row);
                }
                SectionEntry::Notice { element, .. } => {
                    card_body = card_body.child(
                        div()
                            .w_full()
                            .pxy(space::_20, space::_12)
                            .child(element),
                    );
                }
            }
        }
        let card = card_body.squircle_look(
            radius::SURFACE,
            Look::new()
                .fill(ink(c::MUTED, cx))
                .border(line::HAIRLINE, ink(c::HAIRLINE, cx))
                .clip(),
        );

        vstack_full(space::_12)
            .id(section_id)
            .debug_selector(move || section_debug_id.to_string())
            .child(header)
            .child(card)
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
