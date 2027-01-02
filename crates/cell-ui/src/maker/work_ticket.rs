// [INPUT]: 依赖 std::cell::RefCell、std::rc::Rc，gpui-kit（div、AnyElement、ElementId、SharedString、IntoElement、ParentElement、Styled、ClickEvent、Window、App），components::button::OnClick，components::paper（elbow_tree · elbow_tree_shimmer · format_elapsed · probe），foundation::icons::Icon，foundation::motion（shine · spin · spring_chevron），foundation::palette（MUTED_FOREGROUND · FAINT_FOREGROUND · GLYPH · HOVER · EXCITE · EXCITE_STRONG · DESTRUCTIVE），foundation::theme::ink，foundation::tokens::{self, role::maker as MK}，maker::work_motion::animated_drawer_shell，primitives::{dsl, surface::Look}。
// [OUTPUT]: 提供 ToolKind 与 tool_icon（13 类工具语义图标映射）、WorkStepStatus（Pending · Running · Done · Failed）、WorkStep（单条工具或思考步骤数据）、StubSpec 与 stub_header（无框单色工作票头行）与 WorkTicket（独立工具卡或折叠工作组卡，带 16pt elbow_tree / elbow_tree_shimmer、最近 4 条实时尾窗、可展开抽屉、耗时读数与 ParticleDrive 工具行边界探针）。
// [POS]: maker/ 的工作票与工作组原语，照 CellCode gui_kit/work_ticket/mod.rs 与 agent/group_drawer.rs 1:1 移植。纯数据与回调，文案由调用方传入。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::button::OnClick;
use crate::components::paper;
use crate::foundation::{
    icons::Icon,
    motion, palette as c,
    theme::ink,
    tokens::{self, role::maker as MK},
};
use crate::maker::work_motion::animated_drawer_shell;
use crate::primitives::{dsl::*, surface::Look};

/// 折叠运行态工作票尾窗保留的最近步骤上限（照 CellCode RECENT_TAIL_LIMIT = 4）
pub const RECENT_TAIL_LIMIT: usize = 4;

/// 工具调用的语义分类，唯一映射到 Cell Icons
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToolKind {
    Read,
    Write,
    Edit,
    Bash,
    Search,
    List,
    WebFetch,
    WebSearch,
    Plan,
    Todo,
    Agent,
    Skill,
    Kill,
    #[default]
    Other,
}

/// 唯一工具字形映射表（照 CellCode agent/tools::glyph）
pub const fn tool_icon(kind: ToolKind) -> Icon {
    match kind {
        ToolKind::Read => Icon::Eye,
        ToolKind::Write => Icon::ToolWrite,
        ToolKind::Edit => Icon::ToolEdit,
        ToolKind::Bash => Icon::Terminal,
        ToolKind::Search => Icon::Search,
        ToolKind::List => Icon::Folder,
        ToolKind::WebFetch => Icon::Globe,
        ToolKind::WebSearch => Icon::Compass,
        ToolKind::Plan => Icon::Map,
        ToolKind::Todo => Icon::ToolPlan,
        ToolKind::Agent => Icon::Bot,
        ToolKind::Skill => Icon::MagicWand,
        ToolKind::Kill => Icon::ToolKill,
        ToolKind::Other => Icon::Command,
    }
}

/// 工作步骤的运行状态
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WorkStepStatus {
    Pending,
    #[default]
    Running,
    Done,
    Failed,
}

/// 工作组内的一条工具调用（或交错思考摘要）
pub struct WorkStep {
    pub id: SharedString,
    pub kind: ToolKind,
    pub verb: SharedString,
    pub target: Option<SharedString>,
    pub status: WorkStepStatus,
    pub elapsed_ms: Option<u64>,
    pub detail: Option<AnyElement>,
}

impl WorkStep {
    pub fn new(id: impl Into<SharedString>, kind: ToolKind, verb: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            kind,
            verb: verb.into(),
            target: None,
            status: WorkStepStatus::Done,
            elapsed_ms: None,
            detail: None,
        }
    }

    pub fn target(mut self, target: impl Into<SharedString>) -> Self {
        self.target = Some(target.into());
        self
    }

    pub fn status(mut self, status: WorkStepStatus) -> Self {
        self.status = status;
        self
    }

    pub fn elapsed_ms(mut self, ms: u64) -> Self {
        self.elapsed_ms = Some(ms);
        self
    }

    pub fn detail(mut self, detail: impl IntoElement) -> Self {
        self.detail = Some(detail.into_any_element());
        self
    }
}

/// 无框单色工作票头行规格（照 CellCode work_ticket::StubSpec）
pub struct StubSpec {
    pub id: ElementId,
    pub glyph: Option<Icon>,
    pub spinning: bool,
    pub title: AnyElement,
    pub meta: Vec<SharedString>,
    pub trailing: Option<SharedString>,
    pub chevron: Option<bool>,
    pub on_click: Option<OnClick>,
}

/// 无框单色工作票头行（照 CellCode work_ticket::stub_header）：
/// 28pt 行高、悬停铺淡 hover 圆角胶囊、90° 弹簧展开箭头、等宽耗时在右。
pub fn stub_header(spec: StubSpec, window: &mut Window, cx: &mut App) -> AnyElement {
    let glyph_color = ink(c::GLYPH, cx);
    let faint = ink(c::FAINT_FOREGROUND, cx);

    let lead = if spec.spinning {
        Some(
            motion::spin(
                Icon::Spinner.el(tokens::icon::SM, glyph_color),
                ElementId::from((spec.id.clone(), "spin")),
            )
            .into_any_element(),
        )
    } else {
        spec.glyph
            .map(|g| g.el(tokens::icon::SM, glyph_color).into_any_element())
    };

    let chev = spec.chevron.map(|open| {
        motion::spring_chevron(
            ElementId::from((spec.id.clone(), "chev")),
            open,
            tokens::icon::XS,
            faint,
            window,
            cx,
        )
    });

    let on_click = spec.on_click;
    let mut bar = row_full(tokens::space::_6)
        .id(spec.id)
        .h_n(tokens::role::row::item::HEIGHT)
        .px_n(tokens::space::_8)
        .type_style(style::CHAT)
        .children(lead)
        .child(div().grow().child(spec.title))
        .children(spec.meta.into_iter().map(|m| {
            div().fixed_box().type_style(style::CAPTION.tabular()).text_color(faint).child(m)
        }))
        .when_some(spec.trailing, |d, t| {
            d.child(div().fixed_box().type_style(style::CAPTION.tabular()).text_color(faint).child(t))
        })
        .children(chev);

    if let Some(f) = on_click {
        bar = bar
            .cursor_pointer()
            .on_click(move |ev, window, cx| f(ev, window, cx));
    }

    bar.squircle_look(tokens::radius::MD, Look::new().hover(ink(c::HOVER, cx)))
        .into_any_element()
}

/// 工作票容器（独立单步工具或聚合工作组均走它）
#[derive(IntoElement)]
pub struct WorkTicket {
    id: ElementId,
    summary: SharedString,
    glyph: Option<Icon>,
    live: bool,
    expanded: Option<bool>,
    drawer_progress: Option<(f32, Option<Rc<RefCell<f32>>>)>,
    elapsed_ms: Option<u64>,
    steps: Vec<WorkStep>,
    on_toggle: Option<OnClick>,
    on_bounds: Option<Rc<dyn Fn(Bounds<Pixels>, bool)>>,
}

impl WorkTicket {
    pub fn new(id: impl Into<ElementId>, summary: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            summary: summary.into(),
            glyph: None,
            live: false,
            expanded: None,
            drawer_progress: None,
            elapsed_ms: None,
            steps: Vec::new(),
            on_toggle: None,
            on_bounds: None,
        }
    }

    pub fn glyph(mut self, icon: Icon) -> Self {
        self.glyph = Some(icon);
        self
    }

    /// 运行态：头行文案扫光 + 转圈 + 折叠时露出最近 4 条步骤 + 折线树竖脊流光
    pub fn live(mut self, live: bool) -> Self {
        self.live = live;
        self
    }

    /// 受控展开状态；缺省时由组件内部 keyed state 管理
    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = Some(expanded);
        self
    }

    /// 接入 FoldMotions 的平滑抽屉开合进度（0..1）与实测高度槽
    pub fn drawer_progress(mut self, progress: f32, measured: Option<Rc<RefCell<f32>>>) -> Self {
        self.drawer_progress = Some((progress, measured));
        self
    }

    pub fn elapsed_ms(mut self, ms: u64) -> Self {
        self.elapsed_ms = Some(ms);
        self
    }

    pub fn steps(mut self, steps: Vec<WorkStep>) -> Self {
        self.steps = steps;
        self
    }

    pub fn step(mut self, step: WorkStep) -> Self {
        self.steps.push(step);
        self
    }

    pub fn on_toggle(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(f));
        self
    }

    /// 回报本行边界与是否活跃给 ParticleDrive::report_tool_row
    pub fn on_bounds(mut self, f: impl Fn(Bounds<Pixels>, bool) + 'static) -> Self {
        self.on_bounds = Some(Rc::new(f));
        self
    }
}

/// 渲染工作组内单条子步骤（带状态字形、动词、目标路径、耗时与可选内嵌详情）
fn render_step_row(
    parent_id: ElementId,
    step: WorkStep,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let running = step.status == WorkStepStatus::Running;
    let status_icon = match step.status {
        WorkStepStatus::Running => motion::spin(
            Icon::Spinner.el(tokens::icon::XS, ink(c::EXCITE_STRONG, cx)),
            ElementId::from((parent_id.clone(), format!("step-spin-{}", step.id))),
        )
        .into_any_element(),
        WorkStepStatus::Pending => Icon::CircleDashed
            .el(tokens::icon::XS, ink(c::FAINT_FOREGROUND, cx))
            .into_any_element(),
        WorkStepStatus::Done => tool_icon(step.kind)
            .el(tokens::icon::XS, ink(c::GLYPH, cx))
            .into_any_element(),
        WorkStepStatus::Failed => Icon::CrossCircle
            .el(tokens::icon::XS, ink(c::DESTRUCTIVE, cx))
            .into_any_element(),
    };

    let verb_el = if running {
        motion::shine(
            step.verb,
            ink(c::MUTED_FOREGROUND, cx),
            ink(c::EXCITE, cx),
            ElementId::from((parent_id.clone(), format!("step-shine-{}", step.id))),
            cx,
        )
    } else {
        let verb_color = if step.status == WorkStepStatus::Failed {
            ink(c::DESTRUCTIVE, cx)
        } else {
            ink(c::MUTED_FOREGROUND, cx)
        };
        div().text_color(verb_color).child(step.verb).into_any_element()
    };

    let has_detail = step.detail.is_some();
    let step_open_state = window.use_keyed_state(
        (parent_id.clone(), format!("step-open-{}", step.id)),
        cx,
        |_, _| false,
    );
    let step_open = *step_open_state.read(cx);

    let toggle_state = step_open_state.clone();
    let mut header = row_full(tokens::space::_6)
        .id(ElementId::from((
            parent_id.clone(),
            format!("step-row-{}", step.id),
        )))
        .h_n(tokens::role::row::item::HEIGHT)
        .px_n(tokens::space::_6)
        .type_style(style::LABEL)
        .child(status_icon)
        .child(div().fixed_box().child(verb_el))
        .when_some(step.target, |d, tgt| {
            d.child(div().grow().truncate().faint_fg(cx).child(tgt))
        })
        .when_some(step.elapsed_ms, |d, ms| {
            d.child(
                div()
                    .fixed_box()
                    .type_style(style::CAPTION.tabular())
                    .faint_fg(cx)
                    .child(paper::format_elapsed(ms)),
            )
        });

    if has_detail {
        header = header
            .cursor_pointer()
            .child(motion::spring_chevron(
                ElementId::from((parent_id, format!("step-chev-{}", step.id))),
                step_open,
                tokens::icon::XS,
                ink(c::FAINT_FOREGROUND, cx),
                window,
                cx,
            ))
            .on_click(move |_, _, cx| {
                toggle_state.update(cx, |v, cx| {
                    *v = !*v;
                    cx.notify();
                });
            });
    }

    let row_el = header.squircle_look(tokens::radius::SM, Look::new().hover(ink(c::HOVER, cx)));

    if step_open && let Some(detail) = step.detail {
        vstack_full(tokens::space::_4)
            .child(row_el)
            .child(div().w_full().pl_n(MK::ELBOW_WIDTH).child(detail))
            .into_any_element()
    } else {
        row_el.into_any_element()
    }
}

impl RenderOnce for WorkTicket {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let local_open = window.use_keyed_state((self.id.clone(), "wt-open"), cx, |_, _| false);
        let is_open = self.expanded.unwrap_or_else(|| *local_open.read(cx));
        let has_steps = !self.steps.is_empty();
        let active = self.live
            || self
                .steps
                .iter()
                .any(|s| matches!(s.status, WorkStepStatus::Running | WorkStepStatus::Pending));

        let title_el = if active {
            motion::shine(
                self.summary,
                ink(c::MUTED_FOREGROUND, cx),
                ink(c::EXCITE, cx),
                ElementId::from((self.id.clone(), "wt-title-shine")),
                cx,
            )
        } else {
            div()
                .truncate()
                .muted_fg(cx)
                .child(self.summary)
                .into_any_element()
        };

        let local_toggle = local_open.clone();
        let user_toggle = self.on_toggle.clone();
        let header = stub_header(
            StubSpec {
                id: ElementId::from((self.id.clone(), "wt-head")),
                glyph: self
                    .glyph
                    .or_else(|| self.steps.first().map(|s| tool_icon(s.kind))),
                spinning: active,
                title: title_el,
                meta: Vec::new(),
                trailing: self
                    .elapsed_ms
                    .map(|ms| SharedString::from(paper::format_elapsed(ms))),
                chevron: has_steps.then_some(is_open),
                on_click: has_steps.then(|| -> OnClick {
                    Rc::new(move |ev, window, cx| {
                        local_toggle.update(cx, |v, cx| {
                            *v = !*v;
                            cx.notify();
                        });
                        if let Some(f) = &user_toggle {
                            f(ev, window, cx);
                        }
                    })
                }),
            },
            window,
            cx,
        );

        // 展开态（含 FoldMotions 平滑开合过程）显示全量步骤并走平滑高度壳；
        // 折叠落定且处于运行态时露出最近 RECENT_TAIL_LIMIT（4）条实时步骤
        let drawer_anim = self.drawer_progress.as_ref().filter(|(p, _)| *p > 0.005);
        let show_full = is_open || drawer_anim.is_some();
        let visible_steps: Vec<WorkStep> = if show_full {
            self.steps
        } else if active && has_steps {
            let skip = self.steps.len().saturating_sub(RECENT_TAIL_LIMIT);
            self.steps.into_iter().skip(skip).collect()
        } else {
            Vec::new()
        };

        let tree = (!visible_steps.is_empty()).then(|| {
            let rows: Vec<AnyElement> = visible_steps
                .into_iter()
                .map(|step| render_step_row(self.id.clone(), step, window, cx))
                .collect();
            let inner = if active {
                paper::elbow_tree_shimmer(
                    ElementId::from((self.id.clone(), "wt-tree-shimmer")),
                    rows,
                    true,
                    window,
                    cx,
                )
            } else {
                paper::elbow_tree(rows, cx)
            };
            let padded = div().w_full().pl_n(tokens::space::_8).child(inner);
            if let Some((progress, measured)) = self.drawer_progress.filter(|_| show_full) {
                animated_drawer_shell(progress, measured, padded)
            } else {
                padded.into_any_element()
            }
        });

        vstack_full(tokens::space::_2)
            .relative()
            .child(header)
            .children(tree)
            .when_some(self.on_bounds, |d, cb| {
                d.child(paper::probe(move |b| cb(b, active)))
            })
    }
}
