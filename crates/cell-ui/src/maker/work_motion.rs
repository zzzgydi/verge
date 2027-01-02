// [INPUT]: 依赖 std::collections::HashMap，std::sync::atomic::{AtomicBool, Ordering}，std::time::Instant，gpui-kit（div、AnyElement、IntoElement、ParentElement、Styled），components::paper::probe，foundation::motion::{ease, tier}，foundation::tokens::role::maker as MK，primitives::dsl::TwExt。
// [OUTPUT]: 提供 LiveSpotlights（折叠运行票内最新工具细节的顺序进退调度器：SPOTLIGHT_ENTER 0.22s / SPOTLIGHT_EXIT 0.16s）、FoldMotions（工作票抽屉与尾窗的高度平滑开合调度器：tier::PAGE 0.28s 展开 / tier::MODAL_CLOSE 0.18s 收起）、smooth_height_shell、animated_tail_item 与 animated_drawer_shell。
// [POS]: maker/ 的工作票动效编排层，照 CellCode gui_kit/work_ticket/motion.rs 1:1 移植。静止零帧，仅在有活跃切换时逐帧按实测高度合并标脏宿主行。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use gpui_kit::*;

use crate::components::paper;
use crate::foundation::motion::{bezier, ease, tier};
use crate::foundation::tokens::role::maker as MK;
use crate::primitives::dsl::TwExt;

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// LiveSpotlights：最新一条工具详情的顺序展开/收起（0.22s 进 / 0.16s 退）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

#[derive(Clone, Debug)]
struct SpotlightTrack {
    row: usize,
    active_key: Option<String>,
    leaving_key: Option<String>,
    progress: f32,
    leaving_progress: f32,
    measured_h: Rc<RefCell<f32>>,
    last_step: Instant,
}

/// 折叠运行态工作票内「最新调用聚焦灯」顺序动画调度器
#[derive(Default)]
pub struct LiveSpotlights {
    tracks: HashMap<String, SpotlightTrack>,
    frame_claimed: AtomicBool,
}

impl LiveSpotlights {
    pub fn new() -> Self {
        Self::default()
    }

    /// 抢占下一帧重绘令牌，避免同一帧重复注册 on_next_frame
    pub fn claim_next_frame(&self) -> bool {
        !self.frame_claimed.swap(true, Ordering::AcqRel)
    }

    pub fn release_next_frame(&self) {
        self.frame_claimed.store(false, Ordering::Release);
    }

    /// 更新指定工作组此刻高亮的条目标识（切到新项时旧项先退 0.16s、新项进 0.22s）
    pub fn sync_target(&mut self, group_id: &str, row: usize, target: Option<&str>, now: Instant) {
        let track = self
            .tracks
            .entry(group_id.to_string())
            .or_insert_with(|| SpotlightTrack {
                row,
                active_key: None,
                leaving_key: None,
                progress: 0.0,
                leaving_progress: 0.0,
                measured_h: Rc::new(RefCell::new(0.0)),
                last_step: now,
            });
        track.row = row;
        let next = target.map(str::to_string);
        if track.active_key != next {
            if track.active_key.is_some() && track.progress > 0.05 {
                track.leaving_key = track.active_key.take();
                track.leaving_progress = track.progress;
            }
            track.active_key = next;
            track.progress = 0.0;
            track.last_step = now;
        }
    }

    /// 读取指定条目的当前显隐进度（0..1）及共享高度探针槽
    pub fn state_for(&self, group_id: &str, item_key: &str) -> (f32, Option<Rc<RefCell<f32>>>) {
        let Some(track) = self.tracks.get(group_id) else {
            return (0.0, None);
        };
        if track.active_key.as_deref() == Some(item_key) {
            return (
                bezier(ease::MONOTONE, track.progress.clamp(0.0, 1.0)),
                Some(track.measured_h.clone()),
            );
        }
        if track.leaving_key.as_deref() == Some(item_key) {
            return (
                bezier(ease::MONOTONE, track.leaving_progress.clamp(0.0, 1.0)),
                Some(track.measured_h.clone()),
            );
        }
        (0.0, None)
    }

    /// 是否存在尚未落定的聚焦灯进退（供宿主在 render_turn 更新目标后补约下一帧）
    pub fn is_animating(&self) -> bool {
        self.tracks
            .values()
            .any(|t| t.leaving_key.is_some() || (t.active_key.is_some() && t.progress < 1.0))
    }

    /// 推进所有活跃聚焦灯：返回 (需要标脏重测的行号列表, 是否仍需下一帧)
    pub fn step_all(&mut self, now: Instant, reduced: bool) -> (Vec<usize>, bool) {
        let mut dirty = Vec::new();
        let mut any_anim = false;
        for track in self.tracks.values_mut() {
            let dt = now
                .saturating_duration_since(track.last_step)
                .as_secs_f32()
                .clamp(0.0, 0.08);
            track.last_step = now;
            let mut moved = false;

            if track.leaving_key.is_some() {
                if reduced {
                    track.leaving_progress = 0.0;
                    track.leaving_key = None;
                } else {
                    track.leaving_progress =
                        (track.leaving_progress - dt / MK::SPOTLIGHT_EXIT.max(0.02)).max(0.0);
                    if track.leaving_progress <= 0.001 {
                        track.leaving_key = None;
                    }
                }
                moved = true;
            } else if track.active_key.is_some() && track.progress < 1.0 {
                if reduced {
                    track.progress = 1.0;
                } else {
                    track.progress = (track.progress + dt / MK::SPOTLIGHT_ENTER.max(0.02)).min(1.0);
                }
                moved = true;
            }

            if moved {
                dirty.push(track.row);
                if !reduced && (track.leaving_key.is_some() || track.progress < 1.0) {
                    any_anim = true;
                }
            }
        }
        (dirty, any_anim)
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// FoldMotions：工作票抽屉平滑开合（PAGE 0.28s 展开 / MODAL_CLOSE 0.18s 收起）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

#[derive(Clone, Debug)]
struct FoldTrack {
    row: usize,
    open: bool,
    progress: f32,
    measured_h: Rc<RefCell<f32>>,
    last_step: Instant,
}

/// 工作票抽屉开合与尾窗高度平滑插值调度器
#[derive(Default)]
pub struct FoldMotions {
    tracks: HashMap<String, FoldTrack>,
    frame_claimed: AtomicBool,
}

impl FoldMotions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn claim_next_frame(&self) -> bool {
        !self.frame_claimed.swap(true, Ordering::AcqRel)
    }

    pub fn release_next_frame(&self) {
        self.frame_claimed.store(false, Ordering::Release);
    }

    /// 声明指定抽屉的目标开合态
    pub fn set_open(&mut self, key: &str, row: usize, open: bool, now: Instant) {
        let track = self
            .tracks
            .entry(key.to_string())
            .or_insert_with(|| FoldTrack {
                row,
                open,
                progress: if open { 1.0 } else { 0.0 },
                measured_h: Rc::new(RefCell::new(0.0)),
                last_step: now,
            });
        track.row = row;
        if track.open != open {
            track.open = open;
            track.last_step = now;
        }
    }

    /// 读取指定抽屉的当前进度（0..1）与测量槽
    pub fn progress_of(&self, key: &str, fallback_open: bool) -> (f32, Option<Rc<RefCell<f32>>>) {
        match self.tracks.get(key) {
            Some(t) => {
                let eased = if t.open {
                    tier::PAGE.ease_clamped(t.progress)
                } else {
                    tier::MODAL_CLOSE.ease_clamped(t.progress)
                };
                (eased, Some(t.measured_h.clone()))
            }
            None => (if fallback_open { 1.0 } else { 0.0 }, None),
        }
    }

    /// 是否存在尚未落定的抽屉开合（供宿主在 render_turn 更新开合态后补约下一帧）
    pub fn is_animating(&self) -> bool {
        self.tracks.values().any(|t| {
            let target = if t.open { 1.0 } else { 0.0 };
            (t.progress - target).abs() > 0.001
        })
    }

    /// 步进全部抽屉：返回 (需要标脏重测的行号, 是否继续请求下一帧)
    pub fn step_all(&mut self, now: Instant, reduced: bool) -> (Vec<usize>, bool) {
        let mut dirty = Vec::new();
        let mut any_anim = false;
        let open_secs = tier::PAGE.secs().max(0.02);
        let close_secs = tier::MODAL_CLOSE.secs().max(0.02);
        for track in self.tracks.values_mut() {
            let target = if track.open { 1.0 } else { 0.0 };
            if (track.progress - target).abs() <= 0.001 {
                track.progress = target;
                continue;
            }
            let dt = now
                .saturating_duration_since(track.last_step)
                .as_secs_f32()
                .clamp(0.0, 0.08);
            track.last_step = now;
            if reduced {
                track.progress = target;
            } else if track.open {
                track.progress = (track.progress + dt / open_secs).min(1.0);
            } else {
                track.progress = (track.progress - dt / close_secs).max(0.0);
            }
            dirty.push(track.row);
            if (track.progress - target).abs() > 0.001 {
                any_anim = true;
            }
        }
        (dirty, any_anim)
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 平滑高度外壳原语（smooth_height_shell · animated_tail_item · animated_drawer_shell）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 按实测内容高与进度 progress ∈ [0, 1] 裁切高度的外壳，消除展开/收起首帧跳变
pub fn smooth_height_shell(
    progress: f32,
    measured: Option<Rc<RefCell<f32>>>,
    content: impl IntoElement,
) -> AnyElement {
    let p = progress.clamp(0.0, 1.0);
    if p <= 0.002 {
        return div().w_full().h_n(0.0).into_any_element();
    }
    let inner = match measured.clone() {
        Some(slot) => div()
            .relative()
            .w_full()
            .child(content)
            .child(paper::probe(move |b| {
                let h = f32::from(b.size.height);
                if h > 0.5 {
                    *slot.borrow_mut() = h;
                }
            })),
        None => div().w_full().child(content),
    };
    if p >= 0.998 {
        return inner.into_any_element();
    }
    let known_h = measured.as_ref().map_or(0.0, |s| *s.borrow());
    let mut shell = div().w_full().overflow_hidden().opacity(p).child(inner);
    if known_h > 0.5 {
        shell = shell.h_n(known_h * p);
    }
    shell.into_any_element()
}

/// 折叠运行态票尾窗单条工具的进退外壳（微上移 + 透明度 + 高度插值）
pub fn animated_tail_item(
    progress: f32,
    measured: Option<Rc<RefCell<f32>>>,
    content: impl IntoElement,
) -> AnyElement {
    let lift = (1.0 - progress.clamp(0.0, 1.0)) * 4.0;
    let body = div().w_full().mt_n(lift).child(content);
    smooth_height_shell(progress, measured, body)
}

/// 工作票可折叠抽屉的开合外壳
pub fn animated_drawer_shell(
    progress: f32,
    measured: Option<Rc<RefCell<f32>>>,
    content: impl IntoElement,
) -> AnyElement {
    smooth_height_shell(progress, measured, content)
}
