// [INPUT]: 依赖 std::cell::RefCell，std::rc::Rc，std::time::Instant，gpui-kit（App、AnyElement、Bounds、Element、ElementId、GlobalElementId、GlyphInk、GlyphKeep、InspectorElementId、IntoElement、LayoutId、Pixels、Point、SharedString、StyledText、TextLayout、Window、div、px），foundation::motion::{bezier, ease, still}，foundation::tokens::role::maker as MK。
// [OUTPUT]: 提供 FLIGHT、LIVE_SPAN、SeedGlyph（在途字形墨迹框）、Anchor（词锚）、Frontier 与 FrontierSink（同帧播种槽）、RevealClock（流式正文到达时钟，记录新长出的字节段，旧字永不重播）与 reveal_live（GPU GlyphKeep::coalesce + TextLayout::position_cursor 弹道点阵凝聚 → 交融 → 清晰实墨流式显形元素）。
// [POS]: maker/ 的流式文本「播种成字」显形原语，照 CellCode ui/reveal.rs 与 ui/reveal/seed.rs 1:1 移植。编译期断言保证任意词从到达到清晰总耗时 ≤ 0.70s（MK::REVEAL_MAX_SECS），减弱动效或非 GPU 平台平滑退化为透明度淡入。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::*;

use crate::foundation::motion::{self, bezier, ease};
use crate::foundation::tokens::role::maker as MK;

/// 粒子从山丘飞到字位的飞行时长（秒）
pub const FLIGHT: f32 = 0.24;
const SWEEP: f32 = 0.03;
const STAGGER: f32 = 0.045;
const MAX_DEFER: f32 = 0.04;
const SETTLE: f32 = 0.35;
const LATTICE_END: f32 = 0.45;
const MELT_END: f32 = 0.62;
const LATTICE_P_MAX: f32 = 0.36;
const DIM: f32 = 0.5;
const SIGMA_DIM: f32 = 1.2;
const INK_LATIN: f32 = 0.56;
const INK_WIDE: f32 = 0.80;
const WIDE_RATIO: f32 = 0.8;

/// 流式段完整生命周期（超过此值即全部落定为静态实墨）
pub const LIVE_SPAN: f32 = MAX_DEFER + 2.0 * SWEEP + FLIGHT + SETTLE + 0.04;

/// 编译期不变量：最坏路径（积压推迟 + 跨段让位 + 词内扫 + 飞行 + 落墨）≤ 0.70s
const _: () = assert!(
    MAX_DEFER + 2.0 * SWEEP + FLIGHT <= 0.35
        && MAX_DEFER + 2.0 * SWEEP + FLIGHT + SETTLE <= MK::REVEAL_MAX_SECS
);

/// 一枚在途字形的落笔墨迹框（交给 Particles 发射精准落墨弹道）
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SeedGlyph {
    pub key: u64,
    pub x0: f32,
    pub x1: f32,
    pub base: f32,
    pub size: f32,
    pub wide: bool,
    pub land_in: f32,
}

impl SeedGlyph {
    /// 墨迹目标框 [左, 上, 右, 下]
    pub fn ink(&self) -> [f32; 4] {
        let w = (self.x1 - self.x0).max(1.0);
        let band = self.size * if self.wide { INK_WIDE } else { INK_LATIN };
        [
            self.x0 + w * 0.12,
            self.base - band,
            self.x1 - w * 0.12,
            self.base - self.size * 0.04,
        ]
    }
}

/// 一词此刻的屏幕坐标锚（供在途粒子跟随滚动位移）
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Anchor {
    pub key: u64,
    pub x: f32,
    pub y: f32,
}

/// 同帧播种槽：接收 reveal_live 在绘制阶段收集到的在途字形与词锚
#[derive(Default)]
pub struct Frontier {
    pub seeds: Vec<SeedGlyph>,
    pub anchors: Vec<Anchor>,
}

impl Frontier {
    pub fn clear(&mut self) {
        self.seeds.clear();
        self.anchors.clear();
    }
}

/// 共享给流式渲染元素的播种槽句柄
pub type FrontierSink = Rc<RefCell<Frontier>>;

/// 一批新到达文本的字节起点与到达时刻
#[derive(Clone, Copy, Debug)]
pub struct Arrival {
    pub offset: usize,
    pub at: Instant,
    pub batch_id: u64,
}

/// 流式文本到达时钟：仅记录新长出的字节段，已落定的前缀自动剪枝且永不重播
#[derive(Clone, Debug, Default)]
pub struct RevealClock {
    len: usize,
    next_batch: u64,
    arrivals: Vec<Arrival>,
}

impl RevealClock {
    pub fn new() -> Self {
        Self::default()
    }

    /// 喂入本帧最新文本总字节长度，为新增片段盖上到达戳
    pub fn grow(&mut self, text_len: usize, now: Instant) {
        if text_len < self.len {
            self.len = text_len;
            self.arrivals.clear();
            return;
        }
        if text_len > self.len {
            self.next_batch = self.next_batch.wrapping_add(1);
            self.arrivals.push(Arrival {
                offset: self.len,
                at: now,
                batch_id: self.next_batch,
            });
            self.len = text_len;
        }
        self.prune(now);
    }

    /// 丢弃超过 LIVE_SPAN 的已落定记录
    pub fn prune(&mut self, now: Instant) {
        self.arrivals
            .retain(|a| now.saturating_duration_since(a.at).as_secs_f32() <= LIVE_SPAN);
    }

    pub fn is_active(&self, now: Instant) -> bool {
        self.arrivals
            .iter()
            .any(|a| now.saturating_duration_since(a.at).as_secs_f32() < LIVE_SPAN)
    }

    pub fn arrivals(&self) -> &[Arrival] {
        &self.arrivals
    }
}

#[derive(Clone, Copy)]
struct ScheduledWord {
    start: usize,
    end: usize,
    key: u64,
    land_elapsed: f32,
}

fn word_key(batch: u64, start: usize) -> u64 {
    let mut x = batch ^ (start as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// 将新到达区间切为阅读序词（拉丁按词、CJK 逐字或两字成词），按 STAGGER / MAX_DEFER 排程
fn schedule_words(text: &str, arrivals: &[Arrival], now: Instant) -> Vec<ScheduledWord> {
    let mut out = Vec::new();
    for (idx, arr) in arrivals.iter().enumerate() {
        let seg_start = arr.offset.min(text.len());
        let seg_end = arrivals
            .get(idx + 1)
            .map_or(text.len(), |n| n.offset.min(text.len()));
        if seg_start >= seg_end
            || !text.is_char_boundary(seg_start)
            || !text.is_char_boundary(seg_end)
        {
            continue;
        }
        let elapsed = now.saturating_duration_since(arr.at).as_secs_f32();
        let slice = &text[seg_start..seg_end];
        let mut spans: Vec<(usize, usize)> = Vec::new();
        let mut word_start: Option<usize> = None;
        for (rel, ch) in slice.char_indices() {
            let abs = seg_start + rel;
            if ch.is_whitespace() {
                if let Some(ws) = word_start.take() {
                    spans.push((ws, abs));
                }
            } else if ch.len_utf8() >= 3 {
                if let Some(ws) = word_start.take() {
                    spans.push((ws, abs));
                }
                spans.push((abs, abs + ch.len_utf8()));
            } else if word_start.is_none() {
                word_start = Some(abs);
            }
        }
        if let Some(ws) = word_start {
            spans.push((ws, seg_end));
        }

        let n = spans.len().max(1);
        let step = if n > 1 {
            STAGGER.min(MAX_DEFER / (n - 1) as f32)
        } else {
            0.0
        };
        for (wi, (ws, we)) in spans.into_iter().enumerate() {
            let defer = wi as f32 * step;
            let land_elapsed = elapsed - (defer + FLIGHT);
            out.push(ScheduledWord {
                start: ws,
                end: we,
                key: word_key(arr.batch_id, ws),
                land_elapsed,
            });
        }
    }
    out
}

/// GPU 弹道点阵凝聚 → 交融 → 清晰实墨流式显形包装元素（消费 vendor 的 GlyphKeep::coalesce 与 TextLayout::position_cursor）
pub fn reveal_live(
    text: SharedString,
    styled: StyledText,
    arrivals: Vec<Arrival>,
    sink: Option<FrontierSink>,
    cx: &App,
) -> AnyElement {
    if arrivals.is_empty() || motion::still(cx) {
        return div().w_full().child(styled).into_any_element();
    }
    SeedRevealElement {
        text,
        layout: styled.layout().clone(),
        child: styled.into_any_element(),
        arrivals,
        sink,
    }
    .into_any_element()
}

struct SeedRevealElement {
    text: SharedString,
    layout: TextLayout,
    child: AnyElement,
    arrivals: Vec<Arrival>,
    sink: Option<FrontierSink>,
}

impl IntoElement for SeedRevealElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for SeedRevealElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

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
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let now = Instant::now();
        let words = schedule_words(&self.text, &self.arrivals, now);
        if words.is_empty() {
            self.child.paint(window, cx);
            return;
        }

        // 利用上游 TextLayout::position_cursor 一趟量出每个新词的首尾屏幕坐标
        let mut cursor = self.layout.position_cursor();
        let mut mapped: Vec<(Point<Pixels>, f32, ScheduledWord)> = Vec::with_capacity(words.len());
        let mut needs_frame = self
            .arrivals
            .iter()
            .any(|a| now.saturating_duration_since(a.at).as_secs_f32() <= LIVE_SPAN);
        for w in words {
            if w.land_elapsed < SETTLE + SWEEP {
                needs_frame = true;
            }
            if let Some(start_pt) = cursor.seek(w.start) {
                let end_x = cursor
                    .seek(w.end)
                    .map_or(f32::from(start_pt.x) + 12.0, |p| f32::from(p.x));
                if let Some(sink) = &self.sink {
                    sink.borrow_mut().anchors.push(Anchor {
                        key: w.key,
                        x: f32::from(start_pt.x),
                        y: f32::from(start_pt.y),
                    });
                }
                mapped.push((start_pt, end_x, w));
            }
        }
        if needs_frame {
            window.request_animation_frame();
        }

        let mapped_rc = Rc::new(mapped);
        let sink_for_veil = self.sink.clone();
        let gpu_glyph = cfg!(any(target_os = "macos", target_os = "windows"));

        let veil: GlyphVeil = Rc::new(move |_window, ink: GlyphInk| {
            let gx = f32::from(ink.origin.x);
            let gy = f32::from(ink.origin.y);
            let fsz = f32::from(ink.font_size).max(1.0);
            let gw = f32::from(ink.width).max(1.0);

            // 匹配当前字形所属的新到词（未命中即为早已落定的旧字，原样直出）
            let hit = mapped_rc.iter().find(|(pt, end_x, _)| {
                let px_y = f32::from(pt.y);
                let px_x = f32::from(pt.x);
                (gy - px_y).abs() <= fsz * 1.15 && gx >= px_x - 2.0 && gx <= *end_x + 2.0
            });
            let Some((_, _, word)) = hit else {
                return GlyphKeep::from(1.0);
            };

            // 1. 仍在飞行途中的词：隐藏原字并向 Frontier 上报在途字形，让山丘粒子发射进来
            if word.land_elapsed < 0.0 {
                if let Some(sink) = &sink_for_veil {
                    sink.borrow_mut().seeds.push(SeedGlyph {
                        key: word.key,
                        x0: gx,
                        x1: gx + gw,
                        base: gy,
                        size: fsz,
                        wide: gw >= fsz * WIDE_RATIO,
                        land_in: (-word.land_elapsed).clamp(0.08, FLIGHT),
                    });
                }
                return GlyphKeep::from(0.0);
            }

            let q = (word.land_elapsed / SETTLE).clamp(0.0, 1.0);
            if q >= 1.0 {
                return GlyphKeep::from(1.0);
            }

            if !gpu_glyph {
                return GlyphKeep::from(bezier(ease::MONOTONE, q));
            }

            // 2. Lattice 点阵凝聚段 [0, LATTICE_END)：直接消费 vendor 的 GlyphKeep::coalesce
            if q < LATTICE_END {
                let u = q / LATTICE_END;
                return GlyphKeep::coalesce(u * LATTICE_P_MAX);
            }

            // 3. Melt 交融段 [LATTICE_END, MELT_END)：点阵过渡为半亮微糊字形
            if q < MELT_END {
                let u = (q - LATTICE_END) / (MELT_END - LATTICE_END);
                return GlyphKeep {
                    keep: DIM + (0.78 - DIM) * u,
                    blur: px(SIGMA_DIM * (1.0 - u * 0.4)),
                };
            }

            // 4. Sharpen 收清段 [MELT_END, 1.0)：模糊收零、浓度拉满实墨
            let u = bezier(ease::MONOTONE, (q - MELT_END) / (1.0 - MELT_END));
            GlyphKeep {
                keep: 0.78 + 0.22 * u,
                blur: px(SIGMA_DIM * 0.6 * (1.0 - u)),
            }
        });

        window.with_glyph_veil(Some(veil), |window| {
            self.child.paint(window, cx);
        });
    }
}
