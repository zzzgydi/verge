// [INPUT]: 依赖 gpui-kit 的 App、ElementId、EntityId、Global、Window 与后台定时器（Window::spawn + executor::timer）；依赖 std::collections::HashMap、std::time::{Duration, Instant} 与 motion::still。
// [OUTPUT]: 提供 paced_interval（帧率转周期 Duration）与 request_paced_frame（按帧率封顶节拍预约重绘，静止零帧、不逐 vsync 刷屏）。
// [POS]: foundation::motion 的低频节拍器，照 CellCode ui/motion/pace.rs 同形：三点波动（24fps）、条纹滚动与梦泡流式刷新统一走这里，不写循环 sleep（遵守 no-interval-rust 闸）。
//        节拍槽放进 Global 表并同步捕获 current_view，定时器到期经 window.on_next_frame(cx.notify(view)) 唤醒，避免在异步回调里调 request_animation_frame 触发 current_view 空栈 panic，同时兼容 render/prepaint/paint 全阶段调用。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::{App, ElementId, EntityId, Global, Window};

use super::still;

/// 帧率（fps）折成帧间最小间隔
pub fn paced_interval(fps: f32) -> Duration {
    Duration::from_secs_f32(1.0 / fps.max(1.0))
}

#[derive(Clone, Copy)]
struct PaceSlot {
    last: Instant,
    armed: bool,
}

#[derive(Default)]
struct PaceSlots(HashMap<(EntityId, ElementId), PaceSlot>);

impl Global for PaceSlots {}

/// 闲置清理阈值：槽数超限时移除已熄火的旧键
const MAX_SLOTS: usize = 256;

/// 按 fps 节拍预约下一次重绘：距上次已满一拍即刻约下一帧，否则挂单次定时器到期后经 on_next_frame 唤醒当前视图；
/// 减弱动效时停在静帧，不预约。同一 (view, key) 在等待期内重复调用自动合并。
pub fn request_paced_frame(key: impl Into<ElementId>, fps: f32, window: &mut Window, cx: &mut App) {
    if still(cx) {
        return;
    }
    let view = window.current_view();
    let interval = paced_interval(fps);
    let now = Instant::now();
    let slot_key = (view, key.into());

    let wait = {
        let map = &mut cx.default_global::<PaceSlots>().0;
        if map.len() > MAX_SLOTS {
            map.retain(|_, s| s.armed || now.saturating_duration_since(s.last) < Duration::from_secs(30));
        }
        let slot = map.entry(slot_key.clone()).or_insert(PaceSlot {
            last: now - interval,
            armed: false,
        });
        if slot.armed {
            None
        } else {
            let elapsed = now.saturating_duration_since(slot.last);
            if elapsed >= interval {
                slot.last = now;
                Some(Duration::ZERO)
            } else {
                slot.armed = true;
                Some(interval - elapsed)
            }
        }
    };

    match wait {
        Some(d) if d.is_zero() => window.on_next_frame(move |_, cx| cx.notify(view)),
        Some(d) => {
            window
                .spawn(cx, async move |cx| {
                    cx.background_executor().timer(d).await;
                    let _ = cx.update(|window, cx| {
                        if let Some(slot) = cx.default_global::<PaceSlots>().0.get_mut(&slot_key) {
                            slot.armed = false;
                            slot.last = Instant::now();
                        }
                        window.on_next_frame(move |_, cx| cx.notify(view));
                    });
                })
                .detach();
        }
        None => {}
    }
}
