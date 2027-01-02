// [INPUT]: 依赖 gpui-kit 的 SharedString 与 chat::markdown 的 Mark
// [OUTPUT]: 提供 ROW_BAND_HEIGHT_PX、ProseBand、should_stripe 与 partition_prose
// [POS]: chat::striped_prose 的纯切分内核，把超长正文按 512px 预算切分为独立 ProseBand 并重映射 runs、links 与 @marks 字节偏移
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::ops::Range;

use gpui_kit::SharedString;

use super::super::markdown::Mark;

/// 单条正文分带的目标最大高度（逻辑像素）
pub const ROW_BAND_HEIGHT_PX: f32 = 512.0;

/// 单条无换行长段触发分带的最大字节数（约 20 折行，对应 <= 512px）
const MAX_BAND_BYTES: usize = 1200;

/// 估算长行折行时的保守单行字节宽（兼容中英文混排）
const EST_BYTES_PER_LINE: usize = 60;

/// 一条 <= 512px 的正文分带：所有字节区间已重映射到 [0..text.len()]
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ProseBand {
    pub text: String,
    pub runs: Vec<(Range<usize>, Mark)>,
    pub links: Vec<(Range<usize>, SharedString)>,
    pub marks: Vec<Range<usize>>,
    /// 此分带与下一分带在原文之间是否原本由一枚 `\n` 分隔（flex_col 竖排自然承担这次换行）
    #[cfg_attr(not(test), allow(dead_code))]
    pub joined_by_newline: bool,
}

fn max_lines_per_band(line_height: f32) -> usize {
    (ROW_BAND_HEIGHT_PX / line_height.max(1.0)).floor().max(1.0) as usize
}

/// 估算这段 Prose 是否超过单带 512px 预算，决定是否进入分带路径
pub(in crate::chat) fn should_stripe(text: &str, line_height: f32) -> bool {
    if text.len() > MAX_BAND_BYTES {
        return true;
    }
    let max_lines = max_lines_per_band(line_height);
    let est_lines: usize = text
        .split('\n')
        .map(|l| 1 + l.len() / EST_BYTES_PER_LINE)
        .sum();
    est_lines > max_lines
}

/// 把落在 [start..end] 的区间裁剪并重映射到 [0..(end - start)]
fn rebase_ranges<T: Clone>(
    items: &[(Range<usize>, T)],
    start: usize,
    end: usize,
) -> Vec<(Range<usize>, T)> {
    items
        .iter()
        .filter_map(|(r, v)| {
            let lo = r.start.max(start);
            let hi = r.end.min(end);
            (lo < hi).then(|| ((lo - start)..(hi - start), v.clone()))
        })
        .collect()
}

fn rebase_plain_ranges(items: &[Range<usize>], start: usize, end: usize) -> Vec<Range<usize>> {
    items
        .iter()
        .filter_map(|r| {
            let lo = r.start.max(start);
            let hi = r.end.min(end);
            (lo < hi).then(|| (lo - start)..(hi - start))
        })
        .collect()
}

/// 在 [start + 1 ..= limit] 内寻找安全 UTF-8 切分点，优先落在空白或中英文标点之后
fn find_safe_split(text: &str, start: usize, target: usize, end: usize) -> usize {
    let raw_limit = target.min(end);
    if raw_limit >= end {
        return end;
    }
    let mut limit = raw_limit;
    while limit > start && !text.is_char_boundary(limit) {
        limit -= 1;
    }
    if limit <= start {
        // 单个多字节字符宽于预算时，推进到下一个字符边界保证前进
        let mut next = start + 1;
        while next < end && !text.is_char_boundary(next) {
            next += 1;
        }
        return next;
    }
    let search_floor = limit.saturating_sub(160).max(start);
    let mut floor = search_floor;
    while floor < limit && !text.is_char_boundary(floor) {
        floor += 1;
    }
    for (rel_idx, ch) in text[floor..limit].char_indices().rev() {
        let after = floor + rel_idx + ch.len_utf8();
        if after > start
            && matches!(
                ch,
                ' ' | '\t' | '。' | '，' | '、' | '；' | '！' | '？' | '.' | ',' | ';'
            )
        {
            return after;
        }
    }
    limit
}

fn make_band(
    text: &str,
    runs: &[(Range<usize>, Mark)],
    links: &[(Range<usize>, SharedString)],
    marks: &[Range<usize>],
    start: usize,
    end: usize,
    joined_by_newline: bool,
) -> ProseBand {
    ProseBand {
        text: text[start..end].to_string(),
        runs: rebase_ranges(runs, start, end),
        links: rebase_ranges(links, start, end),
        marks: rebase_plain_ranges(marks, start, end),
        joined_by_newline,
    }
}

/// 确定性切分 Prose 为若干 <= 512px 的 ProseBand，完整保留原文、runs、links 与 @marks
pub(super) fn partition_prose(
    text: &str,
    runs: &[(Range<usize>, Mark)],
    links: &[(Range<usize>, SharedString)],
    marks: &[Range<usize>],
    line_height: f32,
) -> Vec<ProseBand> {
    if text.is_empty() || !should_stripe(text, line_height) {
        return vec![make_band(text, runs, links, marks, 0, text.len(), false)];
    }

    let max_lines = max_lines_per_band(line_height);
    let chunk_budget = MAX_BAND_BYTES
        .min(max_lines.saturating_mul(EST_BYTES_PER_LINE))
        .max(128);

    let mut bands = Vec::new();
    let mut band_start = 0usize;
    let mut cursor = 0usize;
    let mut est_lines = 0usize;
    let mut band_bytes = 0usize;

    while cursor < text.len() {
        let (line_end, has_nl) = match text[cursor..].find('\n') {
            Some(rel) => (cursor + rel, true),
            None => (text.len(), false),
        };
        let line_len = line_end - cursor;
        let line_est = 1 + line_len / EST_BYTES_PER_LINE;

        // 情形 1：单行本身超出一条分带的预算，先落掉此前累积的行，再按 UTF-8 词/字符边界拆该行
        if line_len > chunk_budget || line_est > max_lines {
            if cursor > band_start {
                bands.push(make_band(
                    text,
                    runs,
                    links,
                    marks,
                    band_start,
                    cursor - 1,
                    true,
                ));
                band_start = cursor;
            }
            let mut seg = band_start;
            while line_end - seg > chunk_budget {
                let cut = find_safe_split(text, seg, seg + chunk_budget, line_end);
                bands.push(make_band(text, runs, links, marks, seg, cut, false));
                seg = cut;
            }
            band_start = seg;
            let rem_len = line_end - seg;
            est_lines = 1 + rem_len / EST_BYTES_PER_LINE;
            band_bytes = rem_len + usize::from(has_nl);
            cursor = if has_nl { line_end + 1 } else { line_end };
            if !has_nl || cursor == text.len() {
                bands.push(make_band(
                    text,
                    runs,
                    links,
                    marks,
                    band_start,
                    text.len(),
                    false,
                ));
                return bands;
            }
            continue;
        }

        // 情形 2：并入此行会超出分带预算，在上一行尾的 `\n` 处落带（flex_col 承担这次换行）
        if cursor > band_start
            && (est_lines + line_est > max_lines || band_bytes + line_len > MAX_BAND_BYTES)
        {
            bands.push(make_band(
                text,
                runs,
                links,
                marks,
                band_start,
                cursor - 1,
                true,
            ));
            band_start = cursor;
            est_lines = 0;
            band_bytes = 0;
            continue;
        }

        // 情形 3：并入当前分带
        est_lines += line_est;
        band_bytes += line_len + usize::from(has_nl);
        cursor = if has_nl { line_end + 1 } else { line_end };
        if !has_nl || cursor == text.len() {
            bands.push(make_band(
                text,
                runs,
                links,
                marks,
                band_start,
                text.len(),
                false,
            ));
            return bands;
        }
    }

    if bands.is_empty() {
        bands.push(make_band(text, runs, links, marks, 0, text.len(), false));
    }
    bands
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reconstruct(bands: &[ProseBand]) -> String {
        let mut out = String::new();
        for band in bands {
            out.push_str(&band.text);
            if band.joined_by_newline {
                out.push('\n');
            }
        }
        out
    }

    #[::core::prelude::v1::test]
    fn tall_multiline_prose_splits_deterministically_with_exact_rebasing() {
        // 60 lines at 22px line height (~1320px > 512px -> >= 3 bands)
        let mut text = String::new();
        let mut runs = Vec::new();
        let mut links = Vec::new();
        let mut marks = Vec::new();
        for i in 0..60 {
            if i > 0 {
                text.push('\n');
            }
            let start = text.len();
            let line = format!("Line {i:02}: @alice check https://cell.im/{i:02}");
            text.push_str(&line);
            let at_pos = start + line.find("@alice").unwrap();
            marks.push(at_pos..at_pos + 6);
            let url_pos = start + line.find("https://").unwrap();
            links.push((
                url_pos..text.len(),
                SharedString::from(format!("https://cell.im/{i:02}")),
            ));
            runs.push((start..start + 7, Mark { strong: true, ..Default::default() }));
        }

        assert!(should_stripe(&text, 22.0));
        let bands = partition_prose(&text, &runs, &links, &marks, 22.0);
        assert!(
            bands.len() >= 3,
            "expected >= 3 bands for 60 lines, got {}",
            bands.len()
        );
        assert_eq!(reconstruct(&bands), text);

        // Verify every rebased run/link/mark stays in-bounds, valid UTF-8, and matches original substrings
        let mut total_marks = 0;
        let mut total_links = 0;
        let mut total_runs = 0;
        for band in &bands {
            assert!(
                band.text.lines().count() <= max_lines_per_band(22.0),
                "band exceeded 512px line budget"
            );
            for (r, _) in &band.runs {
                assert!(band.text.is_char_boundary(r.start) && band.text.is_char_boundary(r.end));
                assert!(band.text[r.clone()].starts_with("Line "));
                total_runs += 1;
            }
            for (r, url) in &band.links {
                assert_eq!(&band.text[r.clone()], url.as_ref());
                total_links += 1;
            }
            for r in &band.marks {
                assert_eq!(&band.text[r.clone()], "@alice");
                total_marks += 1;
            }
        }
        assert_eq!(total_runs, 60);
        assert_eq!(total_links, 60);
        assert_eq!(total_marks, 60);
    }

    #[::core::prelude::v1::test]
    fn long_no_newline_cjk_wall_splits_cleanly_on_utf8_boundaries() {
        // 2,700+ bytes of CJK with no newlines at all
        let unit = "这是一段没有换行的超长中文消息用于测试垂直分带切割与偏移重映射。";
        let text = unit.repeat(30);
        assert!(text.len() > 2600);
        let full_span = vec![(0..text.len(), Mark { emphasis: true, ..Default::default() })];
        let link_range = 900..1500;
        let links = vec![(link_range.clone(), SharedString::from("https://cell.im/cjk"))];

        assert!(should_stripe(&text, 22.0));
        let bands = partition_prose(&text, &full_span, &links, &[], 22.0);
        assert!(bands.len() >= 3, "expected >= 3 bands for 2700B CJK wall");
        assert_eq!(reconstruct(&bands), text);

        // Link crossing a band boundary is preserved across both bands without panic or loss
        let mut covered_link_bytes = 0;
        for band in &bands {
            assert!(!band.text.is_empty());
            for (r, _) in &band.runs {
                assert!(band.text.is_char_boundary(r.start) && band.text.is_char_boundary(r.end));
            }
            for (r, url) in &band.links {
                assert!(band.text.is_char_boundary(r.start) && band.text.is_char_boundary(r.end));
                assert_eq!(url.as_ref(), "https://cell.im/cjk");
                covered_link_bytes += r.len();
            }
        }
        assert_eq!(covered_link_bytes, link_range.len());
    }
}
