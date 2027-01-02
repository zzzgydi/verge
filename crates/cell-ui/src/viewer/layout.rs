// [INPUT]: 依赖 foundation::tokens 的 media_viewer，foundation::rules 的 media_clock（宿主内核的规则）。
// [OUTPUT]: 提供 bar_rect、compact、clock、remaining。
// [POS]: viewer 控制卡的盒与时间字样，都是纯函数，不碰 GPUI。画面摆在哪、放多大由宿主算好交来。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use crate::foundation::rules::media_clock;
use crate::foundation::tokens::media_viewer as V;

use super::Rect;

/// 控制卡的高：上下内距 + 进度行热区 + 按钮行（两行之间不另留缝，进度行的热区就是间距）
const BAR_HEIGHT: f32 = V::BAR_PADDING * 2. + V::SCRUB_ROW + V::BAR_BUTTON;
/// 剩余时间的前缀：U+2212 减号，与数字同宽
const MINUS: char = '\u{2212}';
const UNKNOWN: &str = "-:--";

/// 控制卡：舞台里左右下各内缩 barInset，宽不小于 barMinWidth（极窄窗口宁可越出舞台也不压扁）。
pub fn bar_rect(stage: Rect) -> Rect {
    let w = (stage[2] - 2. * V::BAR_INSET).max(V::BAR_MIN_WIDTH);
    [
        stage[0] + (stage[2] - w) / 2.,
        stage[1] + stage[3] - V::BAR_INSET - BAR_HEIGHT,
        w,
        BAR_HEIGHT,
    ]
}

/// 窄卡：音量条不再展开、时间只显已播
pub fn compact(bar: Rect) -> bool {
    bar[2] < V::BAR_COMPACT_WIDTH
}

fn known(total: f64) -> bool {
    total.is_finite() && total > 0.
}

/// 秒 → 字样：位数跟总长走，播放中宽度不跳；秒数不可用是 -:--
pub fn clock(seconds: f64, total: f64) -> String {
    media_clock(seconds, known(total).then_some(total))
}

/// 剩余：「−0:33」；总长未知时 -:--
pub fn remaining(seconds: f64, total: f64) -> String {
    if known(total) {
        format!("{MINUS}{}", clock((total - seconds).max(0.), total))
    } else {
        UNKNOWN.into()
    }
}
