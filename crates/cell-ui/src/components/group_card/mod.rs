// [INPUT]: 依赖 gpui-kit 的 div；依赖 foundation 的 Icon、palette、theme::ink、tokens（role::group、radius::SURFACE、style、icon、space）；依赖 primitives::dsl、primitives::surface::Rounding；依赖子模块 rows。
// [OUTPUT]: 提供 GroupCard，转出 rows 的 GroupRow、GroupInfoRow、GroupPersonRow；对 crate 提供 GroupCardRow、RowPosition 与一组的唯一画法 frame（prefs::group 同取），对 rows 提供 leading、chevron。
// [POS]: components 层的资料页与设置页分组卡原语（web ui/group-card.tsx 的同形）：卡面为极简无边框 MUTED 软底 + radius::SURFACE 24px 大圆角（无外描边、无阴影），行间仅保留内缩 mx(20) 的 1px hairline 分隔线。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use crate::foundation::tokens::role::group as G;
use crate::foundation::tokens::{icon, radius, space};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::foundation::{icons::Icon, palette as c, theme::ink};
use crate::primitives::{dsl::*, surface::Rounding};

mod rows;

pub use rows::{GroupInfoRow, GroupPersonRow, GroupRow};

/// 一行在卡里的位置：定悬停与按下块的哪几个角随卡圆。
///
/// 卡的 clip 在 Metal 与 DirectX 上裁圆角，Linux 的 wgpu 只按矩形裁（vendor gpui-pre 的 with_corner_mask），
/// 所以贴着卡角的块自己画出卡的圆角；中间的行是直角，独占一卡的行四角都圆。不在卡里的行取缺省的 Middle：直角。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum RowPosition {
    /// 卡里第一行：上两角随卡圆。
    First,
    /// 卡里中间一行：直角。
    #[default]
    Middle,
    /// 卡里最后一行：下两角随卡圆。
    Last,
    /// 卡里唯一一行：四角随卡圆。
    Only,
}

impl RowPosition {
    /// 第 index 项在 count 项里的位置。
    pub fn of(index: usize, count: usize) -> Self {
        match (index == 0, index + 1 >= count) {
            (true, true) => Self::Only,
            (true, false) => Self::First,
            (false, true) => Self::Last,
            (false, false) => Self::Middle,
        }
    }

    /// 悬停与按下块的角：卡的平滑圆角只留在贴着卡角的那几角（radius::SURFACE）。
    pub fn rounding(self) -> Rounding {
        let card = Rounding::squircle(radius::SURFACE);
        match self {
            Self::First => card.only([true, true, false, false]),
            Self::Middle => Rounding::SQUARE,
            Self::Last => card.only([false, false, true, true]),
            Self::Only => card,
        }
    }
}

/// 能放进 GroupCard 的行：卡在渲染时告诉它在卡里的位置
pub(crate) trait GroupCardRow: IntoElement + 'static {
    /// 卡在渲染时告诉行它的位置；位置定悬停、按下块的角。
    fn position(self, position: RowPosition) -> Self;
}

type CardItem = Box<dyn FnOnce(RowPosition) -> AnyElement>;

/// 一组一张卡：组名（卡外、大写小字）· 卡 · 脚注，画法即 frame
#[derive(IntoElement)]
pub struct GroupCard {
    title: Option<SharedString>,
    footer: Option<SharedString>,
    rows: Vec<CardItem>,
}

impl GroupCard {
    /// 一张空卡。
    pub fn new() -> Self {
        Self {
            title: None,
            footer: None,
            rows: Vec::new(),
        }
    }
    /// 卡上方的组名。
    pub fn title(mut self, t: impl Into<SharedString>) -> Self {
        self.title = Some(t.into());
        self
    }
    /// 卡下方的脚注。
    pub fn footer(mut self, f: impl Into<SharedString>) -> Self {
        self.footer = Some(f.into());
        self
    }
    /// 一行分组行（位置由卡定）
    #[allow(private_bounds)]
    pub fn row<R: GroupCardRow>(mut self, r: R) -> Self {
        self.rows.push(Box::new(move |position| {
            r.position(position).into_any_element()
        }));
        self
    }
    /// 不是行的一块（邀请卡里的两颗钮、说明正文）：与行同样由 frame 隔一道通栏线
    pub fn child(mut self, el: impl IntoElement + 'static) -> Self {
        self.rows.push(Box::new(move |_| el.into_any_element()));
        self
    }
    /// 卡里没有行。
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

impl Default for GroupCard {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOnce for GroupCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let count = self.rows.len();
        let rows = self
            .rows
            .into_iter()
            .enumerate()
            .map(|(i, r)| r(RowPosition::of(i, count)));
        frame(self.title, rows, self.footer, cx).type_style(style::BASE)
    }
}

/// 一组的唯一画法（对齐 Figma 3034:958 / 3034:1354 无边框纯色阶分组卡）：
/// 组名在卡外（SM medium muted-foreground、px-16）→ 无边框 MUTED 底 + radius::SURFACE（24px）→ 堆叠行之间内缩发丝线（mx-20）→ 脚注（SM regular muted-foreground）
pub(crate) fn frame(
    title: Option<SharedString>,
    rows: impl IntoIterator<Item = AnyElement>,
    footer: Option<SharedString>,
    cx: &App,
) -> Div {
    vstack(space::_10)
        .when_some(title.filter(|t| !t.is_empty()), |d, t| {
            d.child(muted_label(t, style::LABEL_MEDIUM, cx).px_n(space::_16))
        })
        .child(divided_col(rows, space::_20, cx).tonal_surface(radius::SURFACE, cx))
        .when_some(footer, |d, f| {
            d.child(muted_label(f, style::NOTE, cx).px_n(space::_16))
        })
}

/// 行首字形列：边长 groupIcon
pub(super) fn leading(icon: Icon, color: Hsla) -> Div {
    center_sq(G::ICON).child(icon.el(G::ICON, color))
}

/// 行尾 ›：icon.SM、faint（比行首字形小一档）
pub(super) fn chevron(cx: &App) -> Svg {
    Icon::ChevronRight.el(icon::SM, ink(c::FAINT_FOREGROUND, cx))
}
