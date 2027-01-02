// [INPUT]: 依赖 gpui-kit（gpui 的 canvas、Entity、Task、ContentMask、use_keyed_state、request_animation_frame，gpui_base 的 InputBaseState、InputModeKind 编辑器态），
//          components::modal 的 is_caret_occluded（顶层打开模态/全屏页时的背景光标遮挡拦截），
//          foundation::motion 的 CaretMotion、CaretViewport（四角弹簧）与 shifts（减弱动效几何通道），foundation::tokens 的 motion::caret（竖条宽、明灭半周期），foundation::theme 的 ink，foundation::palette，primitives::paint 的 polygon。
// [OUTPUT]: 对 crate 内提供 caret：挂在编辑器旁的一层，画 Zed 式的拖尾光标。
// [POS]: components 层 input 的伴生件。gpui-kit 编辑器自带的光标由 theme::sync 调成近乎透明（caret 色），光标改由这里按编辑器上一帧排出的光标矩形重画：
//        四角弹簧推出多边形、自己明灭、动着时逐帧请求重绘；每帧绘制前实时校验顶层占焦模态边界（modal::is_caret_occluded），背景输入框被模态遮挡时立即休眠隐去，不穿透压在模态之上。明灭只 notify 画它的那一份视图（keyed state 的宿主），GPUI 再重画它到根的祖先；
//        宿主把输入卡拆成自己的视图、把重的兄弟挂成缓存视图，明灭即不重画时间线与列表。动着时不起明灭计时，落定那一刻才起一只。editor 与 area 各挂一层，一切输入面因此缺省带光标动画。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::time::{Duration, Instant};

use gpui_kit::base::input::{InputBaseState, InputModeKind};
use gpui_kit::*;

use crate::foundation::motion::{self, CaretMotion, CaretViewport};
use crate::foundation::tokens::motion::caret as C;
use crate::foundation::{palette as c, theme::ink};
use crate::primitives::paint;

/// 一枚光标在元素状态里的全部：物理、明灭起点与明灭的计时
#[derive(Default)]
struct Caret {
    motion: CaretMotion,
    /// 上一帧的逻辑位置与目标：变了即从常亮重新数
    drawn: Option<((usize, usize), Bounds<Pixels>)>,
    moved_at: Option<Instant>,
    blink: Option<Task<()>>,
}

impl Caret {
    /// 从此刻起常亮半周期，其后每半周期重绘一次
    fn restart_blink(&mut self, now: Instant, cx: &mut Context<Self>) {
        self.moved_at = Some(now);
        self.blink = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs_f32(C::BLINK))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }));
    }

    fn sleep(&mut self) {
        self.motion.reset();
        self.drawn = None;
        self.moved_at = None;
        self.blink = None;
    }
}

/// 编辑器旁的光标层：零尺寸、脱离文档流，在 paint 里读编辑器态作画；disabled 与编辑器同值。
pub(crate) fn caret<M: InputModeKind>(
    state: &Entity<InputBaseState<M>>,
    disabled: bool,
) -> impl IntoElement {
    let state = state.clone();
    canvas(
        |_, _, _| (),
        move |_, _, window, cx| paint_caret(&state, disabled, window, cx),
    )
    .absolute()
    .size_0()
}

fn paint_caret<M: InputModeKind>(
    state: &Entity<InputBaseState<M>>,
    disabled: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let caret = window.use_keyed_state(("cell-caret", state.entity_id()), cx, |_, _| {
        Caret::default()
    });
    let s = state.read(cx);
    let live = !disabled
        && s.focus_handle(cx).is_focused(window)
        && window.is_window_active()
        && !crate::components::modal::is_caret_occluded(window, cx);
    let layout = s.cursor_layout();
    let (Some((bounds, line_height)), true) = (layout, live) else {
        caret.update(cx, |c, _| c.sleep());
        return;
    };
    // 编辑器存的光标矩形横向已含滚动、纵向未含：补上纵向滚动即它画的位置；宽换成令牌的竖条宽
    let scroll = s.scroll_offset();
    let mask = s.input_bounds();
    let target = window.pixel_snap_bounds(Bounds::new(
        point(bounds.origin.x, bounds.origin.y + scroll.y),
        size(px(C::WIDTH), bounds.size.height),
    ));
    let logical = (s.cursor(), s.text().len());
    let viewport = CaretViewport {
        width: mask.size.width,
        line_height,
        shift: mask.origin + scroll,
    };
    let now = Instant::now();
    let reduce = !motion::shifts(cx);

    let drawn = caret.update(cx, |c, cx| {
        // 减弱动态效果：每帧忘掉位置，直接到位、无拖尾
        if reduce {
            c.motion.reset();
        }
        let corners = c.motion.update(logical, target, viewport, now)?;
        if c.drawn != Some((logical, target)) || c.motion.active {
            // 动着时逐帧都在重绘：只记时刻、停掉明灭计时，不逐帧新建任务
            c.drawn = Some((logical, target));
            c.moved_at = Some(now);
            c.blink = None;
        }
        // 落定（或一步到位）的那一刻起明灭：从此刻常亮半周期
        if !c.motion.active && c.blink.is_none() {
            c.restart_blink(now, cx);
        }
        let since = c
            .moved_at
            .map_or(0., |t| now.duration_since(t).as_secs_f32());
        let lit = c.motion.active || (since / C::BLINK) as u32 % 2 == 0;
        Some((corners, lit, c.motion.active))
    });
    let Some((corners, lit, active)) = drawn else {
        return;
    };
    if lit {
        let color = ink(c::PRIMARY, cx);
        window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
            paint::polygon(window, &corners, color)
        });
    }
    if active {
        window.request_animation_frame();
    }
}
