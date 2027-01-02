use std::ops::Range;

use cell_ui::palette as c;
use cell_ui::theme::{ink, ink_alpha};
use cell_ui::tokens::{icon as I, radius, role::line, space, style as ts};
use cell_ui::{
    Badge, BadgeVariant, Button as CellButton, Icon as CellIcon, Look, Segmented, Surface,
    Switch as CellSwitch, Tone, TwExt as _, TwSurfaceExt as _, center_sq, col_full, hstack, tip,
    vstack_full,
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
        color: Some(ink(c::PRIMARY, cx)),
        background_color: Some(ink(c::SELECTION, cx)),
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

/// Wraps a Cell `Segmented` control with a `debug_selector`, applying the Liquid Glass
/// capsule track so the active thumb stays crisp against `c::MUTED` Settings cards.
pub(super) fn cell_segmented_box(debug_id: impl Into<SharedString>, seg: Segmented) -> Div {
    let debug_id = debug_id.into();
    div()
        .fixed_box()
        .debug_selector(move || debug_id.to_string())
        .child(seg.glass(true))
}

/// Dynamic progressive blur edge modes backed by `cell_bridge` (`top_frost`, `list_rims`, `icon_rims_x`).
/// Reads live `ScrollHandle` offsets immediately after child prepaint (zero idle GPU cost at edges).
#[derive(Clone, Copy)]
pub(super) enum ScrollEdgeMode {
    /// Sticky header frost (`top_frost`) at top seam + dynamic bottom `list_rims` (no duplicate top blur).
    HeaderAndBottomRim(Hsla),
    /// Dynamic top + bottom progressive blur rims (`list_rims`) for scrollable lists and dialogs.
    ListRims(Hsla),
    /// Dynamic left + right progressive blur rims (`icon_rims_x`) for horizontal scrollable strips.
    StripRimsX(Hsla),
}

/// Non-intrusive scroll overlay element mirroring `cell_ui::ScrollBody`'s post-prepaint edge reader.
pub(super) struct ScrollEdgeOverlay {
    child: AnyElement,
    handle: ScrollHandle,
    mode: ScrollEdgeMode,
}

impl ScrollEdgeOverlay {
    pub(super) fn new(
        child: impl IntoElement,
        handle: ScrollHandle,
        mode: ScrollEdgeMode,
    ) -> Self {
        Self {
            child: child.into_any_element(),
            handle,
            mode,
        }
    }
}

impl IntoElement for ScrollEdgeOverlay {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for ScrollEdgeOverlay {
    type RequestLayoutState = ();
    type PrepaintState = AnyElement;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.child.prepaint(window, cx);
        let overlay_div = match self.mode {
            ScrollEdgeMode::HeaderAndBottomRim(tone) => {
                let above = (-f32::from(self.handle.offset().y)).max(0.);
                let max = f32::from(self.handle.max_offset().y);
                let rest = (max - above).max(0.);
                div()
                    .size_full()
                    .child(crate::cell_bridge::top_frost(tone, above, cx))
                    .child(crate::cell_bridge::list_rims(tone, 0., rest, cx))
            }
            ScrollEdgeMode::ListRims(tone) => {
                let above = (-f32::from(self.handle.offset().y)).max(0.);
                let max = f32::from(self.handle.max_offset().y);
                let rest = (max - above).max(0.);
                div()
                    .size_full()
                    .child(crate::cell_bridge::list_rims(tone, above, rest, cx))
            }
            ScrollEdgeMode::StripRimsX(tone) => {
                let scrolled = (-f32::from(self.handle.offset().x)).max(0.);
                let max = f32::from(self.handle.max_offset().x);
                let rest = (max - scrolled).max(0.);
                div()
                    .size_full()
                    .child(crate::cell_bridge::icon_rims_x(tone, scrolled, rest, cx))
            }
        };
        let mut overlay = overlay_div.into_any_element();
        overlay.prepaint_as_root(
            bounds.origin,
            bounds.size.map(AvailableSpace::Definite),
            window,
            cx,
        );
        overlay
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        overlay: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        overlay.paint(window, cx);
    }
}

/// Borderless tonal monospace value chip (`c::MUTED` well + smoothstep `fade_text`, zero nested border).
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
        .max_w(px(260.))
        .pxy(space::_10, space::_4)
        .child(
            div()
                .id(text_id)
                .min_w_0()
                .child(crate::cell_bridge::fade_text(
                    text,
                    ts::LABEL.tabular(),
                    true,
                    fg,
                    cx,
                )),
        )
        .squircle_look(radius::SM, Look::new().fill(ink(c::MUTED, cx)))
}

/// Borderless tonal monospace path/URL chip preserving the right-hand tail via `fade_text_tail`.
pub(super) fn cell_mono_path_chip(
    debug_id: Option<&'static str>,
    text_id: impl Into<ElementId>,
    text: String,
    muted: bool,
    max_width_px: f32,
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
        .max_w(px(max_width_px))
        .pxy(space::_10, space::_4)
        .child(
            div()
                .id(text_id)
                .min_w_0()
                .child(crate::cell_bridge::fade_text_tail(
                    text,
                    ts::LABEL.tabular(),
                    true,
                    fg,
                    cx,
                )),
        )
        .squircle_look(radius::SM, Look::new().fill(ink(c::MUTED, cx)))
}

/// Borderless tonal status/error/warning notice surface (`radius::CARD` squircle + soft semantic wash).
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
        .squircle_look(radius::CARD, Look::new().fill(ink_alpha(tone, bg_alpha, cx)))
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
        let fg_color = ink(c::FOREGROUND, cx);
        let label_el = if self.highlight_terms.is_empty() {
            crate::cell_bridge::fade_text(self.label, ts::BASE, false, fg_color, cx)
        } else {
            div()
                .min_w_0()
                .type_style(ts::BASE)
                .text_color(fg_color)
                .child(render_highlighted_text(
                    &self.label,
                    &self.highlight_terms,
                    cx,
                ))
        };
        let label_column = v_flex()
            .flex_1()
            .min_w(px(140.))
            .gap_n(space::_4)
            .child(label_el)
            .children(self.description.map(|text| {
                if self.description_mono && self.highlight_terms.is_empty() {
                    crate::cell_bridge::fade_text_tail(text, ts::NOTE, true, description_color, cx)
                } else {
                    div()
                        .min_w_0()
                        .type_style(ts::NOTE)
                        .text_color(description_color)
                        .when(self.description_mono, |desc| desc.mono())
                        .whitespace_normal()
                        .child(render_highlighted_text(&text, &self.highlight_terms, cx))
                }
            }));

        if self.in_dialog {
            return h_flex()
                .when_some(self.debug_id, |row, id| {
                    row.debug_selector(move || id.to_string())
                })
                .w_full()
                .min_h(px(52.))
                .gap_n(space::_16)
                .py_n(space::_12)
                .items_center()
                .flex_wrap()
                .border_b_1()
                .border_color(ink(c::HAIRLINE_SUBTLE, cx))
                .when_some(self.icon, |row, glyph| {
                    row.child(center_sq(space::_20).child(glyph.el(I::XL, icon_color)))
                })
                .child(label_column)
                .child(
                    h_flex()
                        .min_w(px(160.))
                        .max_w(px(320.))
                        .flex_shrink_0()
                        .items_center()
                        .justify_end()
                        .flex_wrap()
                        .gap_n(space::_8)
                        .children(self.children),
                );
        }

        h_flex()
            .when_some(self.debug_id, |row, id| {
                row.debug_selector(move || id.to_string())
            })
            .w_full()
            .min_h(px(54.))
            .pxy(space::_20, space::_12)
            .gap_n(space::_16)
            .items_center()
            .flex_wrap()
            .when_some(self.icon, |row, glyph| {
                row.child(center_sq(space::_20).child(glyph.el(I::XL, icon_color)))
            })
            .child(label_column)
            .child(
                h_flex()
                    .min_w_0()
                    .max_w_full()
                    .flex_shrink_0()
                    .items_center()
                    .justify_end()
                    .flex_wrap()
                    .gap_n(space::_8)
                    .children(self.children),
            )
    }
}

pub(super) fn v_form() -> Div {
    v_flex().w_full()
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

        // Editorial Cell SettingsSection header (style::PROSE + optional Badge + style::NOTE subtitle)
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
                            .type_style(ts::PROSE)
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

        // Unified rounded list group (`radius::CARD`, `c::CARD`, single outer `HAIRLINE_SUBTLE`,
        // inset `mx(20px)` hairline dividers between adjacent entries — zero nested border soup).
        let mut card_body = col_full();
        for (idx, entry) in self.entries.into_iter().enumerate() {
            if idx > 0 {
                card_body = card_body.child(crate::cell_bridge::cell_list_divider(cx));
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
            radius::CARD,
            Look::new()
                .fill(ink(c::CARD, cx))
                .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx))
                .clip(),
        );

        vstack_full(space::_10)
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
