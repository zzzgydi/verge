// [INPUT]: 依赖 std 的 OnceLock 与 Range，foundation 的 Tone。
// [OUTPUT]: 提供 ClockRounding、VoiceBar、PaperArt、FileLook、Rules、install_rules、duration_clock、media_clock、rate_text、voice_bars、voice_width、name_initial、badge_text、search_ranges 与 file_look。
// [POS]: foundation 向宿主的 IM 内核要规则的唯一接线座。时长与倍速的写法、波形的柱多高、语音气泡多宽、脸上的首字、角标的字、搜索词标在哪几段与一份文件长什么样都是 im-sdk rules 的规则，五端同一条；cell-ui 不认内核。
//        宿主启动时 install_rules 装一次，气泡、看图器、头像与角标只调这里的函数。没装即时刻一律写 -:--，语音画成一排圆点，首字与角标不写字，搜索词不标，文件一律是写着 FILE 的白纸。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::ops::Range;
use std::sync::OnceLock;

use super::Tone;

/// 秒的取整：Floor 走秒与进度，Nearest 四舍五入，AtLeastOne 语音总长（四舍五入且至少 1 秒）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockRounding {
    Floor,
    Nearest,
    AtLeastOne,
}

/// 波形的一根柱：多宽、最高多高，每根再矮去 trim
#[derive(Clone, Copy, Debug)]
pub struct VoiceBar {
    pub width: f32,
    pub height: f32,
    pub trim: f32,
}

/// 折角纸张上画哪一种简笔
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaperArt {
    Pdf,
    Document,
    Text,
    Sheet,
    Code,
    Film,
    Sound,
    Archive,
    /// 认得，但没有自己的画
    Plain,
    /// 认不得
    Unknown,
}

/// 一份文件在卡片与列表里的样子
#[derive(Clone, Debug)]
pub struct FileLook {
    pub art: PaperArt,
    pub badge: String,
    /// 没有自己的颜色即 None：角标不填实色
    pub accent: Option<Tone>,
}

/// 宿主装进来的规则
#[derive(Clone, Copy)]
pub struct Rules {
    /// 毫秒 → 时长
    pub duration: fn(i64, ClockRounding) -> String,
    /// 播放器的时刻：秒，可带总长
    pub media: fn(f64, Option<f64>) -> String,
    pub rate: fn(f64) -> String,
    /// 样本 → 几根柱各有多高
    pub voice_bars: fn(&[u8], u32, VoiceBar) -> Vec<f32>,
    /// 语音多长（秒），在最窄与最宽之间有多宽
    pub voice_width: fn(f32, f32, f32) -> f32,
    /// 没有照片时脸上写的那个字
    pub name_initial: fn(&str) -> String,
    /// 未读数 → 角标上的字
    pub badge_text: fn(i64) -> String,
    /// 一段字与搜索词 → 该标黄的字节区间
    pub search_ranges: fn(&str, &str) -> Vec<Range<usize>>,
    /// 文件名与 MIME → 样子；没有 MIME 即空串
    pub file_look: fn(&str, &str) -> FileLook,
}

/// 秒数不可用、或宿主没装时的字样
const UNKNOWN: &str = "-:--";

static RULES: OnceLock<Rules> = OnceLock::new();

/// 装一次；再装不生效
pub fn install_rules(rules: Rules) {
    let _ = RULES.set(rules);
}

/// 毫秒 → 时长：不足一小时 m:ss，满一小时 h:mm:ss
pub fn duration_clock(ms: i64, rounding: ClockRounding) -> String {
    RULES
        .get()
        .map_or_else(|| UNKNOWN.to_owned(), |r| (r.duration)(ms, rounding))
}

/// 播放器的时刻：位数随总长走，时刻与总长同一宽度
pub fn media_clock(seconds: f64, total: Option<f64>) -> String {
    RULES
        .get()
        .map_or_else(|| UNKNOWN.to_owned(), |r| (r.media)(seconds, total))
}

/// 倍速：1× · 1.5× · 1.25×
pub fn rate_text(rate: f32) -> String {
    RULES
        .get()
        .map_or_else(|| UNKNOWN.to_owned(), |r| (r.rate)(rate.into()))
}

/// 样本（0…31）→ count 根柱各有多高，自左往右；没有样本即一排圆点
pub fn voice_bars(samples: &[u8], count: u32, bar: VoiceBar) -> Vec<f32> {
    RULES.get().map_or_else(
        || vec![bar.width; count as usize],
        |r| (r.voice_bars)(samples, count, bar),
    )
}

/// 语音多长，波形段多宽
pub fn voice_width(seconds: f32, narrowest: f32, widest: f32) -> f32 {
    RULES
        .get()
        .map_or(narrowest, |r| (r.voice_width)(seconds, narrowest, widest))
}

/// 名字里人眼看到的第一个字；没有即空串
pub fn name_initial(name: &str) -> String {
    RULES
        .get()
        .map_or_else(String::new, |r| (r.name_initial)(name))
}

/// 角标上的字：0 是空串；宿主未装规则时默认显示数字（>99 为 "99+"），避免空心圆球
pub fn badge_text(n: u64) -> String {
    if n == 0 {
        return String::new();
    }
    let i = i64::try_from(n).unwrap_or(i64::MAX);
    RULES.get().map_or_else(
        || if n > 99 { "99+".to_owned() } else { n.to_string() },
        |r| (r.badge_text)(i),
    )
}

/// 搜索词在这段字里的字节区间，每个词各一段
pub fn search_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    RULES
        .get()
        .map_or_else(Vec::new, |r| (r.search_ranges)(text, query))
}

/// 一份文件的样子
pub fn file_look(name: &str, mime: &str) -> FileLook {
    RULES.get().map_or_else(
        || FileLook {
            art: PaperArt::Unknown,
            badge: "FILE".to_owned(),
            accent: None,
        },
        |r| (r.file_look)(name, mime),
    )
}
