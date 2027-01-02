// [INPUT]: 依赖 gpui-kit 的 keyed state、ElementId、StatefulInteractiveElement::on_hover；依赖兄弟 spring 的 spring 与登记表 transition::CONTROL（CONTROL 范式：0.18 秒、bounce 0.12、快出初速 1.1）。
// [OUTPUT]: 提供 Control 与 control：小控件这一帧的悬停与选中两道进度（0..1），track 把悬停写回态。
// [POS]: motion 的小控件配方，CellCode ui/motion::control 的同形。行、分段、开关钮与菜单行的悬停与选中不用 GPUI 的瞬切 hover：两道进度各走登记表 control 的范式弹簧（微过冲，进度夹 0..1，故色的过冲看不见、只见快慢），宿主按进度叠底色、混字色、淡入选中的影（skin::item 是行的读者）。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::{App, ElementId, Entity, StatefulInteractiveElement, Window};

use super::{spring::spring, transition};

/// 小控件这一帧的两道进度：hover 悬停、on 选中。宿主按它们调底色、字色与影，不写 GPUI 的 hover 样式
pub struct Control {
    /// 悬停进度，0 不悬停、1 悬停
    pub hover: f32,
    /// 选中进度，0 未选、1 选中
    pub on: f32,
    hovered: Entity<bool>,
}

/// 取小控件的悬停与选中进度，两根弹簧走登记表 control；首次出现直接落在终态，减弱动效一步到位。
pub fn control(id: impl Into<ElementId>, on: bool, window: &mut Window, cx: &mut App) -> Control {
    let id = id.into();
    let hovered = window.use_keyed_state(
        ElementId::from((id.clone(), "control-hovered")),
        cx,
        |_, _| false,
    );
    let target = if *hovered.read(cx) { 1. } else { 0. };
    let hover = spring(
        ElementId::from((id.clone(), "control-hover")),
        target,
        transition::CONTROL,
        true,
        window,
        cx,
    );
    let on = spring(
        ElementId::from((id, "control-on")),
        if on { 1. } else { 0. },
        transition::CONTROL,
        true,
        window,
        cx,
    );
    Control {
        hover: hover.clamp(0., 1.),
        on: on.clamp(0., 1.),
        hovered,
    }
}

impl Control {
    /// 把悬停写回态：进出一变即通知宿主视图重画
    pub fn track<E: StatefulInteractiveElement>(&self, el: E) -> E {
        let state = self.hovered.clone();
        el.on_hover(move |hovered, _, cx| {
            state.update(cx, |s, cx| {
                if *s != *hovered {
                    *s = *hovered;
                    cx.notify();
                }
            })
        })
    }
}
