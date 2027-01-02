// [INPUT]: 依赖 gpui-kit 的 div，foundation::motion 的 spring 与转场登记表 transition::CONTROL（拇指换位的弹簧），primitives::skin 的 switch_track · switch_thumb（3D 拟物凹轨 + 陶瓷滑块 + --neon 光晕），primitives::surface 的 Look、Rounding、SurfaceExt，foundation::theme 的 ink、ink_alpha、mix，foundation::palette（neon、inverse、scrim），foundation::tokens 的 role::state::DISABLED 与 role::switch（轨宽/高、拇指、内距）。
// [OUTPUT]: 提供 Switch、SwitchSize（Small 36×20 · Medium 44×24 · Large 52×28）。Switch 含 id、checked、size、disabled、on_change。
// [POS]: components 层的微拟物 3D 硬件开关，web ui/switch.tsx + switch.css 的同形：CNC 铣槽凹轨 + 凸面陶瓷拨钮 + 微凹指肚点 + 品牌霓虹粉 --neon 光学点亮态与柔和光晕 + control 弹簧滑动。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use crate::foundation::tokens::role::state::DISABLED;
use crate::foundation::tokens::role::switch as sw;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::foundation::{
    motion::{self, transition},
    palette as c,
    theme::{ink, ink_alpha, mix},
};
use crate::primitives::{
    dsl::*,
    skin::{switch_thumb, switch_track},
    surface::Look,
};

/// 轨道内距（tokens::role::switch::INSET = 4px；Surface 布局已占 1px 描边，内距须扣去 1px 描边）
const TRACK_INSET: f32 = sw::INSET;
const BORDER_WIDTH: f32 = 1.0;
const INNER_PAD: f32 = TRACK_INSET - BORDER_WIDTH;

/// 三档尺寸（与 web ui/switch.tsx 同档）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SwitchSize {
    /// 轨 36 × 20、拇指 12、行程 16
    Small,
    /// 轨 44 × 24、拇指 16、行程 20
    #[default]
    Medium,
    /// 轨 52 × 28、拇指 20、行程 24
    Large,
}

impl SwitchSize {
    /// (轨道宽, 轨道高, 拇指边长)
    fn geometry(self) -> (f32, f32, f32) {
        match self {
            SwitchSize::Small => (sw::small::W, sw::small::H, sw::small::KNOB),
            SwitchSize::Medium => (sw::medium::W, sw::medium::H, sw::medium::KNOB),
            SwitchSize::Large => (sw::large::W, sw::large::H, sw::large::KNOB),
        }
    }
}

type OnChange = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// 微拟物 3D 硬件开关：web ui/switch.tsx 的桌面同形。
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    checked: bool,
    size: SwitchSize,
    disabled: bool,
    on_change: Option<OnChange>,
}

impl Switch {
    /// 以 id 与开关态造一个开关。
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self {
            id: id.into(),
            checked,
            size: SwitchSize::default(),
            disabled: false,
            on_change: None,
        }
    }

    /// 档：Small 36×20 / Medium 44×24 / Large 52×28。
    pub fn size(mut self, s: SwitchSize) -> Self {
        self.size = s;
        self
    }

    /// 禁用：不透明度 role::state::DISABLED、不接点按。
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }

    /// 切换：交出新值。
    pub fn on_change(mut self, f: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (w, h, thumb) = self.size.geometry();
        let travel = w - 2. * TRACK_INSET - thumb;
        let on = self.checked;
        let x = motion::spring(
            (self.id.clone(), "knob"),
            if on { 1. } else { 0. },
            transition::CONTROL,
            true,
            window,
            cx,
        )
        .clamp(0., 1.);

        // 微凹陶瓷指肚点：取偶数直径确保偶数拨钮内严格整数居中（6/12、8/16、10/20），零半像素偏移
        let dimple_size = match self.size {
            SwitchSize::Small => 6.0,
            SwitchSize::Medium => 8.0,
            SwitchSize::Large => 10.0,
        };
        let dimple_fill = if on {
            mix(ink(c::INVERSE, cx), cx.theme().primary, 0.48)
        } else {
            ink_alpha(c::SCRIM, 0.10, cx)
        };
        let dimple = div()
            .size(px(dimple_size))
            .capsule_look(Look::new().fill(dimple_fill));

        let knob = center()
            .absolute()
            .top(px(INNER_PAD))
            .left(px(INNER_PAD + travel * x))
            .size(px(thumb))
            .child(dimple)
            .capsule_look(switch_thumb(cx));

        let on_change = self.on_change.filter(|_| !self.disabled);
        div()
            .id(self.id)
            .relative()
            .fixed_box()
            .wh(w, h)
            .map(|d| {
                if self.disabled {
                    d.opacity(DISABLED).cursor_not_allowed()
                } else {
                    d.cursor_pointer()
                }
            })
            .child(knob)
            .when_some(on_change, |d, f| {
                d.on_click(move |_, w, cx| {
                    cx.stop_propagation();
                    f(!on, w, cx)
                })
            })
            .capsule_look(switch_track(on, cx))
    }
}
