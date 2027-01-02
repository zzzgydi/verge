// [INPUT]: 依赖 gpui-kit（div、canvas、PathBuilder、paint_path、Bounds、Hsla、AnyElement），foundation::motion（elapsed_secs · request_paced_frame · still），foundation::palette（SCRIM · HIGHLIGHT · EXCITE · DESTRUCTIVE · MUTED_FOREGROUND · FAINT_FOREGROUND · FOREGROUND），foundation::theme（ink · ink_alpha · is_dark · mix），foundation::tokens（role::line · role::maker · role::pass_card · radius · space · style），foundation::weight，primitives::skin（hairline · hairline_strong · over · well），primitives::surface（Look · Rounding · Surface · SurfaceExt · paint_look）。
// [OUTPUT]: 提供 rim（压在撕线之下的 1px 超椭圆外框）、tear_over（两端剜出外底色半圆孔的虚线撕线）、dashes（横向虚线）、double_rule（票脚双发丝线）、inset_well（WorkTicket 内嵌凹面）、ledger_row（键-值账本行）、elbow（单节 16pt 折线）、elbow_tree 与 elbow_tree_shimmer（工作票 16pt 折线树与运行期竖脊流光）、etched（三层物理蚀刻压印）、probe（零布局几何探针）与 compact_count / format_elapsed（等宽数字格式化）。
// [POS]: components 层的纸票与折线原语集，照 CellCode gui_kit/paper（mod.rs · elbow_list.rs · typography.rs）1:1 同形移植；PassCard、WorkTicket、TicketHand 与 TurnFilesCard 共用它。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::{
    motion, palette as c,
    theme::{ink, ink_alpha, is_dark, mix},
    tokens::{self, role::line as L, role::maker as MK, role::pass_card as PC},
};
use crate::primitives::{
    dsl::*,
    skin,
    surface::{Look, Rounding, Surface, paint_look},
};

/// 沿卡的平滑角描一道 1px 发丝外框，作卡的第一个子元素压在撕线与色带之下，让票孔可以干净剜断边线
pub fn rim(radius: f32, edge: Hsla) -> impl IntoElement {
    let look = Look::new().border(L::FRAME, edge);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            paint_look(window, bounds, Rounding::squircle(radius), &look, cx)
        },
    )
    .absolute()
    .inset_0()
}

/// 撕线（照 CellCode paper::tear_over）：两端各剜一枚半径 notch 的半圆票孔并填入 outer_face（卡外宿主的底色），
/// 描一道发丝切口弧，其间铺虚线（dash 实、dash_gap 空）。
/// PassCard 嵌在展开的 Ticket 内时 outer_face 取 Ticket::face。
pub fn tear_over(
    outer_face: Hsla,
    inner_face: Hsla,
    notch: f32,
    dash: f32,
    dash_gap: f32,
    perf_h: f32,
    cx: &App,
) -> impl IntoElement {
    let cut = skin::hairline(cx);
    let dash_color = skin::over(inner_face, skin::hairline_strong(cx));
    let paint = canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            paint_tear_over(
                b, outer_face, cut, dash_color, notch, dash, dash_gap, window,
            )
        },
    )
    .absolute()
    .inset_0();
    div().relative().fixed_box().h_n(perf_h).child(paint)
}

#[allow(clippy::too_many_arguments)]
fn paint_tear_over(
    b: Bounds<Pixels>,
    hole: Hsla,
    cut: Hsla,
    dash_color: Hsla,
    notch: f32,
    dash: f32,
    dash_gap: f32,
    window: &mut Window,
) {
    let cy = (f32::from(b.top()) + f32::from(b.size.height) * 0.5).floor() + 0.5;
    let (l, r) = (f32::from(b.left()), f32::from(b.right()));
    let radii = point(px(notch), px(notch));
    let arcs = |pb: &mut PathBuilder, close: bool| {
        for (x, dir, sweep) in [(l, 1.0, true), (r, -1.0, false)] {
            pb.move_to(point(px(x), px(cy - notch)));
            pb.arc_to(
                radii,
                px(0.0),
                false,
                sweep,
                point(px(x + dir * notch), px(cy)),
            );
            pb.arc_to(radii, px(0.0), false, sweep, point(px(x), px(cy + notch)));
            if close {
                pb.close();
            }
        }
    };
    let mut holes = PathBuilder::fill();
    arcs(&mut holes, true);
    if let Ok(path) = holes.build() {
        window.paint_path(path, hole);
    }
    let mut edge = PathBuilder::stroke(px(L::FRAME));
    arcs(&mut edge, false);
    if let Ok(path) = edge.build() {
        window.paint_path(path, cut);
    }
    let inset = notch + tokens::space::_4;
    if r - l > inset * 2.0 {
        let mut line = PathBuilder::stroke(px(L::FRAME)).dash_array(&[px(dash), px(dash_gap)]);
        line.move_to(point(px(l + inset), px(cy)));
        line.line_to(point(px(r - inset), px(cy)));
        if let Ok(path) = line.build() {
            window.paint_path(path, dash_color);
        }
    }
}

/// 一道横向虚线（TicketHand 内部与工具细节分隔）
pub fn dashes(color: Hsla, dash: f32, gap: f32) -> impl IntoElement {
    let paint = canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let cy = (f32::from(b.top()) + f32::from(b.size.height) * 0.5).floor() + 0.5;
            let mut line = PathBuilder::stroke(px(L::HAIRLINE)).dash_array(&[px(dash), px(gap)]);
            line.move_to(point(b.left(), px(cy)));
            line.line_to(point(b.right(), px(cy)));
            if let Ok(path) = line.build() {
                window.paint_path(path, color);
            }
        },
    )
    .absolute()
    .inset_0();
    div()
        .relative()
        .w_full()
        .fixed_box()
        .h_n(tokens::space::_4)
        .child(paint)
}

/// 票脚双发丝线（TicketHand 票据收尾用）：两条 1px 平行发丝，间隔 2px
pub fn double_rule(color: Hsla) -> impl IntoElement {
    vstack_full(tokens::space::_2)
        .child(div().w_full().h_n(L::HAIRLINE).bg(color))
        .child(div().w_full().h_n(L::HAIRLINE).bg(color))
}

/// 三层物理蚀刻压印（PassCard 底部六格蜂槽与票头共用）：上落凹槽内影、下落受光唇、中落主墨
pub fn etched(cx: &App, layer: impl Fn(Hsla) -> AnyElement) -> Div {
    let dark = is_dark(cx);
    let etch = ink_alpha(c::MUTED_FOREGROUND, if dark { 0.42 } else { 0.48 }, cx);
    let groove = ink_alpha(c::SCRIM, if dark { 0.65 } else { 0.14 }, cx);
    let lip = Hsla {
        a: if dark { 0.08 } else { 0.88 },
        ..ink(c::HIGHLIGHT, cx)
    };
    center()
        .relative()
        .child(div().absolute().top(px(-0.5)).left_0().child(layer(groove)))
        .child(
            div()
                .absolute()
                .top(px(1.0))
                .left(px(0.4))
                .child(layer(lip)),
        )
        .child(div().relative().child(layer(etch)))
}

/// 工具详情内嵌凹面（照 CellCode paper::inset_well）：常态 muted 底 + hairline 边；失败态换 destructive 极淡洗底与边
pub fn inset_well(failed: bool, cx: &App) -> Surface<Div> {
    let look = if failed {
        Look::new()
            .fill(ink_alpha(c::DESTRUCTIVE, 0.06, cx))
            .border(L::HAIRLINE, ink_alpha(c::DESTRUCTIVE, 0.28, cx))
    } else {
        skin::well(cx)
    };
    vstack_full(tokens::space::_6)
        .p_n(tokens::space::_10)
        .type_style(style::CHAT)
        .squircle_look(tokens::radius::MD, look)
}

/// 账本键-值行（照 CellCode paper::line）：左淡字键名、右常规等宽值，不折行
pub fn ledger_row(label: impl Into<SharedString>, value: impl IntoElement, cx: &App) -> Div {
    div()
        .w_full()
        .flex()
        .items_baseline()
        .gap_n(tokens::space::_8)
        .type_style(style::LABEL)
        .child(div().fixed_box().faint_fg(cx).child(label.into()))
        .child(div().grow().type_style(style::LABEL.tabular()).muted_fg(cx).child(value))
}

/// 单节 16pt 树形折线（T 形或末项 L 形），落半像素不虚
pub fn elbow(last: bool, color: Hsla) -> impl IntoElement {
    let paint = canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let x = (f32::from(b.left()) + MK::ELBOW_WIDTH * 0.42).floor() + 0.5;
            let mid_y = (f32::from(b.top()) + f32::from(b.size.height) * 0.5).floor() + 0.5;
            let r = tokens::space::_4;
            let mut pb = PathBuilder::stroke(px(L::HAIRLINE));
            pb.move_to(point(px(x), b.top()));
            if last {
                pb.line_to(point(px(x), px((mid_y - r).max(f32::from(b.top())))));
                pb.curve_to(point(px(x + r), px(mid_y)), point(px(x), px(mid_y)));
                pb.line_to(point(b.right() - px(tokens::space::_2), px(mid_y)));
            } else {
                pb.line_to(point(px(x), b.bottom()));
                pb.move_to(point(px(x), px(mid_y)));
                pb.line_to(point(b.right() - px(tokens::space::_2), px(mid_y)));
            }
            if let Ok(path) = pb.build() {
                window.paint_path(path, color);
            }
        },
    )
    .absolute()
    .inset_0();
    div()
        .relative()
        .fixed_box()
        .w_n(MK::ELBOW_WIDTH)
        .self_stretch()
        .child(paint)
}

/// 工作票 16pt 折线树（静态版）：每一行左挂 16pt T/L 折线
pub fn elbow_tree(rows: Vec<AnyElement>, cx: &App) -> Div {
    let total = rows.len();
    let stroke = skin::hairline_strong(cx);
    col_full().children(rows.into_iter().enumerate().map(|(i, item)| {
        div()
            .w_full()
            .flex()
            .items_stretch()
            .child(elbow(i + 1 == total, stroke))
            .child(div().grow().child(item))
    }))
}

/// 工作票 16pt 折线树（运行态流光版，照 CellCode elbow_tree_shimmer）：
/// active 为真时在竖脊上自上而下扫过一道蜂蜜流光（24fps 节拍），静止或减弱动效退回发丝色。
pub fn elbow_tree_shimmer(
    id: impl Into<ElementId>,
    rows: Vec<AnyElement>,
    active: bool,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let id = id.into();
    let total = rows.len().max(1);
    let base = skin::hairline_strong(cx);
    let lit = ink(c::EXCITE, cx);
    let phase = if active && !motion::still(cx) {
        motion::request_paced_frame(id, MK::DREAM_DOTS_FPS, window, cx);
        (motion::elapsed_secs() / MK::SHINE_PERIOD).fract()
    } else {
        -1.0
    };
    col_full().children(rows.into_iter().enumerate().map(|(i, item)| {
        let color = if phase >= 0.0 {
            let u = (i as f32 + 0.5) / total as f32;
            let dist = ((u - phase).abs()).min(1.0 - (u - phase).abs());
            let w = (1.0 - dist / MK::SHINE_BAND).clamp(0.0, 1.0);
            mix(base, lit, w * w * 0.75)
        } else {
            base
        };
        div()
            .w_full()
            .flex()
            .items_stretch()
            .child(elbow(i + 1 == total, color))
            .child(div().grow().child(item))
    }))
}

/// 零布局几何探针：在 prepaint 时汇报自身屏幕边界，不占高、不截事件
pub fn probe(on_bounds: impl Fn(Bounds<Pixels>) + 'static) -> impl IntoElement {
    canvas(move |bounds, _, _| on_bounds(bounds), |_, _, _, _| {})
        .absolute()
        .inset_0()
}

/// 紧凑整数读数（通行证卡迭代数 / 使用次数）：0..999 原值，1K+ 一位小数，1M+ 一位小数
pub fn compact_count(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 10_000 {
        format!("{}K", n / 1_000)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// 毫秒耗时转紧凑人读字样（WorkTicket 与 DreamBubble 共用）
pub fn format_elapsed(ms: u64) -> String {
    let secs = ms / 1000;
    if secs < 1 {
        format!("{ms}ms")
    } else if secs < 60 {
        format!("{secs}s")
    } else {
        format!("{}m {:02}s", secs / 60, secs % 60)
    }
}

/// 通行证卡内撕线（默认使用 pass_card 令牌几何）
pub fn pass_tear(outer_face: Hsla, inner_face: Hsla, cx: &App) -> impl IntoElement {
    tear_over(
        outer_face,
        inner_face,
        PC::NOTCH,
        PC::DASH,
        PC::DASH_GAP,
        PC::PERF,
        cx,
    )
}
