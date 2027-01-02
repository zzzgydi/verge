// [INPUT]: 依赖 std::time::Instant 与 foundation::tokens::role::maker::DREAM_STREAM_CPS（180 cps 词流速）。
// [OUTPUT]: 提供 ThinkStream（突发思考块按 180 cps 逐词平滑吐出器，逐 token 流直通、不拖尾）与 preview_thinking（5 行 × 44 列 CJK 避头尾折行裁剪，返回预览片段与是否截断）。
// [POS]: maker/ 的思考流节拍与预览裁剪纯逻辑内核，照 CellCode gui_kit/dream_bubble/stream.rs 1:1 移植。零 GPUI 依赖。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::time::Instant;

use crate::foundation::tokens::role::maker as MK;

/// 思考流节拍器：突发大块文本按 DREAM_STREAM_CPS（180 cps）平滑释出，逐 token 到达时零延迟直通
#[derive(Clone, Debug)]
pub struct ThinkStream {
    shown_bytes: usize,
    last_len: usize,
    last_step: Option<Instant>,
    budget: f32,
}

impl Default for ThinkStream {
    fn default() -> Self {
        Self::new()
    }
}

impl ThinkStream {
    pub fn new() -> Self {
        Self {
            shown_bytes: 0,
            last_len: 0,
            last_step: None,
            budget: 0.0,
        }
    }

    /// 重置节拍状态（开启新一轮思考时调）
    pub fn reset(&mut self) {
        self.shown_bytes = 0;
        self.last_len = 0;
        self.last_step = None;
        self.budget = 0.0;
    }

    /// 推进一步：返回 (当前已释出的 UTF-8 切片, 是否还有未吐完的余量需要下一帧继续)
    pub fn step<'a>(&mut self, full: &'a str, now: Instant, reduced: bool) -> (&'a str, bool) {
        let len = full.len();
        if len < self.shown_bytes || !full.is_char_boundary(self.shown_bytes) {
            self.shown_bytes = 0;
            self.last_len = 0;
            self.budget = 0.0;
        }
        if reduced || len == 0 {
            self.shown_bytes = len;
            self.last_len = len;
            self.last_step = Some(now);
            return (full, false);
        }

        // 逐小 token 到达（增量 ≤ 16 字节且当前已追平）直接透出，不人为加滞后
        let delta = len.saturating_sub(self.last_len);
        self.last_len = len;
        if self.shown_bytes + delta == len && delta <= 16 {
            self.shown_bytes = len;
            self.last_step = Some(now);
            return (full, false);
        }

        let dt = self
            .last_step
            .map_or(1.0 / 60.0, |prev| now.saturating_duration_since(prev).as_secs_f32())
            .clamp(0.0, 0.1);
        self.last_step = Some(now);

        // 积压多时略微提速以防越拉越远，但基础流速锚定 DREAM_STREAM_CPS（180 cps）
        let backlog = full[self.shown_bytes..].chars().count() as f32;
        let cps = MK::DREAM_STREAM_CPS + (backlog * 0.9).min(MK::DREAM_STREAM_CPS * 2.0);
        self.budget += dt * cps;

        let mut chars_to_emit = self.budget.floor() as usize;
        if chars_to_emit > 0 {
            self.budget -= chars_to_emit as f32;
            let rest = &full[self.shown_bytes..];
            let mut advance = 0usize;
            for (idx, ch) in rest.char_indices() {
                if chars_to_emit == 0 {
                    break;
                }
                advance = idx + ch.len_utf8();
                chars_to_emit -= 1;
            }
            if chars_to_emit > 0 {
                advance = rest.len();
            }
            // 拉丁词尽量在空白处收尾，不把一个英文单词截成半截
            let mut end = (self.shown_bytes + advance).min(len);
            if end < len {
                let tail = &full[end..];
                if let Some(first) = tail.chars().next()
                    && first.is_ascii_alphanumeric()
                {
                    let mut extra = 0usize;
                    for ch in tail.chars().take(12) {
                        if !ch.is_ascii_alphanumeric() {
                            break;
                        }
                        extra += ch.len_utf8();
                    }
                    end = (end + extra).min(len);
                }
            }
            self.shown_bytes = end;
        }

        let remaining = self.shown_bytes < len;
        (&full[..self.shown_bytes], remaining)
    }
}

/// 东亚宽字符判定（占 2 列宽度）
fn is_wide_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x1100..=0x115F
            | 0x2E80..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x2FFFD
    )
}

/// 东亚行首禁则标点（避头标点，不单独落到新行行首）
fn is_kinsoku_closing(ch: char) -> bool {
    matches!(
        ch,
        '，' | '。' | '、' | '；' | '：' | '？' | '！' | '）' | '】' | '》' | '」' | '』'
            | ',' | '.' | ';' | ':' | '?' | '!' | ')' | ']' | '}'
    )
}

/// 将思考流正文折成每行至多 max_cols（默认 44）半角列的若干行，只保留末 max_lines（默认 5）行；
/// 返回 (裁剪后的多行预览文本, 是否截掉了更早的行)
pub fn preview_thinking(text: &str, max_lines: usize, max_cols: usize) -> (String, bool) {
    let max_lines = max_lines.max(1);
    let max_cols = max_cols.max(8);
    let mut wrapped: Vec<String> = Vec::new();
    for raw in text.lines() {
        let trimmed = raw.trim_end();
        if trimmed.is_empty() {
            continue;
        }
        let mut cur = String::new();
        let mut cols = 0usize;
        for ch in trimmed.chars() {
            let w = if is_wide_char(ch) { 2 } else { 1 };
            if cols + w > max_cols && !cur.is_empty() && !is_kinsoku_closing(ch) {
                wrapped.push(std::mem::take(&mut cur));
                cols = 0;
                if ch.is_whitespace() {
                    continue;
                }
            }
            cur.push(ch);
            cols += w;
        }
        if !cur.is_empty() {
            wrapped.push(cur);
        }
    }
    let clipped = wrapped.len() > max_lines;
    let start = wrapped.len().saturating_sub(max_lines);
    (wrapped[start..].join("\n"), clipped)
}
