// [INPUT]: 依赖 gpui-kit（gpui 的 div、InteractiveElement、Window 的 start_window_move 与 titlebar_double_click、WindowControlArea）。
// [OUTPUT]: 提供 drag_region 与 WindowBar。drag_region 把一块元素变成标题栏：macOS 与 Linux 上左键按住拖窗、双击照系统偏好缩放；Windows 上声明 WindowControlArea::Drag，交系统命中测试。WindowBar 是一扇窗的窗头行。
// [POS]: components 层的窗头，页头范式的第一种。主窗窗头（cell-desktop 的 shell/header.rs）与登录窗顶条（auth/chrome.rs）同取 WindowBar；TabBar 的空白同经 drag_region 拖窗。拖窗只有这一份实现，平台分支只写在 drag_region 里。
//        一行：左距 pad.left，左段 leading 一排（件距 gap）；中间 flex_1 的空白；右段 action 一排之后接 caption（Windows 窗口钮，CellCode 的窗控胶囊），同排件距 gap、左右 pad.right。整行过 drag_region；左右两段按下即截住事件且 occlude，点钮不拖窗，Windows 的命中测试停在钮上。
//        高由宿主给：主窗 role.big.shell.header，登录窗 role.big.shell.titlebar。窗控件格与钮由宿主交进来，这里不认平台的窗控件。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::primitives::dsl::*;

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 拖窗：唯一的实现
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 把一块元素变成标题栏：macOS 与 Linux 上左键按住拖窗、双击照系统偏好缩放；Windows 上声明 WindowControlArea::Drag 交系统
pub fn drag_region<E: InteractiveElement>(el: E) -> E {
    #[cfg(target_os = "windows")]
    {
        el.window_control_area(WindowControlArea::Drag)
    }
    #[cfg(not(target_os = "windows"))]
    {
        el.on_mouse_down(MouseButton::Left, |ev, window, _| {
            if ev.click_count == 2 {
                window.titlebar_double_click()
            } else {
                window.start_window_move()
            }
        })
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 窗头行
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 一扇窗的窗头行：左段 leading、中间拖窗的空白、右段 action，贴右沿接 Windows 窗口钮
#[derive(IntoElement)]
pub struct WindowBar {
    id: ElementId,
    height: f32,
    leading: Vec<AnyElement>,
    actions: Vec<AnyElement>,
    caption: Option<AnyElement>,
    pad: (f32, f32),
    gap: f32,
}

impl WindowBar {
    /// 以 id 与行高造一条窗头
    pub fn new(id: impl Into<ElementId>, height: f32) -> Self {
        Self {
            id: id.into(),
            height,
            leading: Vec::new(),
            actions: Vec::new(),
            caption: None,
            pad: (0., 0.),
            gap: 0.,
        }
    }
    /// 左段追加一件（窗控件格、导航钮）：按下不冒泡、occlude
    pub fn leading(mut self, el: impl IntoElement) -> Self {
        self.leading.push(el.into_any_element());
        self
    }
    /// 右段追加一件（问 Lucy、设置）：按下不冒泡、occlude
    pub fn action(mut self, el: impl IntoElement) -> Self {
        self.actions.push(el.into_any_element());
        self
    }
    /// Windows 的窗口钮，贴右沿；别的平台交 None
    pub fn caption(mut self, el: Option<AnyElement>) -> Self {
        self.caption = el;
        self
    }
    /// 左段离左沿 left，右段左右各留 right
    pub fn pad(mut self, left: f32, right: f32) -> Self {
        self.pad = (left, right);
        self
    }
    /// 段内件距
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }
}

/// 一段件：按下即截住事件、occlude，点钮不拖窗
fn hold(children: Vec<AnyElement>, gap: f32) -> Div {
    hstack(gap)
        .fixed_box()
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .children(children)
}

impl RenderOnce for WindowBar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (left, right) = self.pad;
        let gap = self.gap;
        let bar = row()
            .id(self.id)
            .fixed_box()
            .w_full()
            .h_n(self.height)
            .pl_n(left)
            .when(!self.leading.is_empty(), |d| {
                d.child(hold(self.leading, gap))
            })
            .child(spacer().h_full())
            // 右段：action 一排之后接 caption（CellCode 的窗控胶囊是页头行里的一件，与钮同排、同一道右距）
            .when(!self.actions.is_empty() || self.caption.is_some(), |d| {
                d.child(
                    hstack(gap)
                        .fixed_box()
                        .h_full()
                        .px_n(right)
                        .when(!self.actions.is_empty(), |d| {
                            d.child(hold(self.actions, gap))
                        })
                        .children(self.caption),
                )
            });
        drag_region(bar)
    }
}
