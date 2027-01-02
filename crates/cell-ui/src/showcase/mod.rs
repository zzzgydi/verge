// [INPUT]: 依赖 GPUI、桌面画布、导航与各分区视图。
// [OUTPUT]: 提供 ShowcaseView、分区标识、状态与回调。
// [POS]: 桌面壳与开发预览共用导航、画布及滚动复位。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 桌面端内置设计系统展台（与 web `/design/` 同构）。

mod bubble_lab;
mod controls;
mod data_and_brands;
mod files;
mod foundations;
mod messages;
mod settings;

use std::rc::Rc;

use gpui_kit::*;

use crate::components::button::{Button, ButtonVariant};
use crate::components::dashboard_panel::DashboardPanel;
use crate::components::panel::Panel;
use crate::components::scroll::ScrollBody;
use crate::components::segmented::{SegmentItem, Segmented};
use crate::components::sidebar_button::SidebarButton;
use crate::components::tip::tip;
use crate::components::toast::ToastKind;
use crate::foundation::access::Access;
use crate::foundation::control::ControlSize;
use crate::foundation::icons::{Icon, app_mark};
use crate::foundation::palette as c;
use crate::foundation::theme::ink;
use crate::foundation::tokens::{icon as I, logo_size, space, width};
use crate::primitives::dsl::*;

/// 窄屏切换为顶栏水平分段导航的宽度断点（低于 width::_768 隐藏左侧栏，保证内容区不小于 DASHBOARD_MIN）
const COMPACT_BREAKPOINT: f32 = width::_768;
/// 宽屏启用 240px 侧栏与 32px 内容水平内距的宽度断点
const WIDE_BREAKPOINT: f32 = width::_1024;

type OnClose = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// 展台十二大分区的稳定标识（1:1 对齐 web DesignSectionId 顺序与 id + 桌面全景 MembershipPassDeck）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ShowcaseSection {
    #[default]
    Foundations,
    Buttons,
    Surfaces,
    Forms,
    Settings,
    Data,
    Files,
    Messages,
    BubbleLab,
    Brands,
    Feedback,
    PassDeck,
}

impl ShowcaseSection {
    pub const ALL: [Self; 12] = [
        Self::Foundations,
        Self::Buttons,
        Self::Surfaces,
        Self::Forms,
        Self::Settings,
        Self::Data,
        Self::Files,
        Self::Messages,
        Self::BubbleLab,
        Self::Brands,
        Self::Feedback,
        Self::PassDeck,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Foundations => "foundations",
            Self::Buttons => "buttons",
            Self::Surfaces => "surfaces",
            Self::Forms => "forms",
            Self::Settings => "settings",
            Self::Data => "data",
            Self::Files => "files",
            Self::Messages => "messages",
            Self::BubbleLab => "bubble-lab",
            Self::Brands => "brands",
            Self::Feedback => "feedback",
            Self::PassDeck => "pass-deck",
        }
    }

    /// 按稳定分区标识反查枚举值（供深链与水平分段导航解析）
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|sec| sec.id() == id)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Foundations => "色彩与字体",
            Self::Buttons => "奶油与发光胶囊按钮",
            Self::Surfaces => "表面 · 菜单 · 导航",
            Self::Forms => "输入与控件",
            Self::Settings => "设置页范式",
            Self::Data => "头像 · 徽标 · 数据",
            Self::Files => "文件样式",
            Self::Messages => "消息与对话",
            Self::BubbleLab => "气泡试验场",
            Self::Brands => "品牌 · Brand",
            Self::Feedback => "反馈与状态",
            Self::PassDeck => "全景通行证",
        }
    }

    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::Foundations => {
                "黑白灰纸面色阶、品牌与语义强调色、十一档文字样式与平滑超椭圆圆角。"
            }
            Self::Buttons => {
                "统一胶囊按钮原语：奶油主次危险、液态玻璃与光学发光变体、三档尺寸与 36px 正圆图标钮。"
            }
            Self::Surfaces => "无边框纯色阶面板、设置分组卡与统一大圆角表面层级。",
            Self::Forms => "3D 开关、平滑胶囊分段控件与单选选项行等生产交互表单原语。",
            Self::Settings => "大标题页首、色阶功能卡、单色同心单选组、用量指标堆叠与偏好行。",
            Self::Data => "舷窗头像、会员认证徽标、计数角标、标签与细胞单元。",
            Self::Files => "实体折角纸张文件谱系、标准与紧凑两档尺寸、传输进度态与通用回退。",
            Self::Messages => "私聊与群聊气泡、1 行与多行骑跨引用胶囊及目标气泡本体高亮范式。",
            Self::BubbleLab => "气泡轮廓形态、收发方向与连发几何参数实时对照。",
            Self::Brands => "16 枚原生社媒品牌矢量标志砖与统一视觉封装规格。",
            Self::Feedback => "四态轻提示、疏朗空态与骨架占位反馈原语。",
            Self::PassDeck => "四档会员通行证卡面、年/月计费切换与光学质感全景检视。",
        }
    }

    pub const fn icon(self) -> Icon {
        match self {
            Self::Foundations => Icon::Sparkle,
            Self::Buttons => Icon::Bolt,
            Self::Surfaces => Icon::Apps,
            Self::Forms => Icon::Pen,
            Self::Settings => Icon::Settings,
            Self::Data => Icon::Group,
            Self::Files => Icon::FileText,
            Self::Messages => Icon::Message,
            Self::BubbleLab => Icon::MagicWand,
            Self::Brands => Icon::Shield,
            Self::Feedback => Icon::Bell,
            Self::PassDeck => Icon::Upgrade,
        }
    }
}

/// 展台交互状态（宿主持有，随点击刷新）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShowcaseState {
    pub active: ShowcaseSection,
    pub switch_sm: bool,
    pub switch_md: bool,
    pub switch_lg: bool,
    pub segment: SharedString,
    pub option_idx: usize,
    pub pass_annual: bool,
    pub lit_demo: bool,
    pub settings_notifications: bool,
    pub settings_private: bool,
    pub settings_choice: usize,
    pub file_progress: usize,
    pub bubble_variant: usize,
    pub bubble_outgoing: bool,
}

impl Default for ShowcaseState {
    fn default() -> Self {
        Self {
            active: ShowcaseSection::Foundations,
            switch_sm: false,
            switch_md: true,
            switch_lg: true,
            segment: "monthly".into(),
            option_idx: 0,
            pass_annual: false,
            lit_demo: true,
            settings_notifications: true,
            settings_private: false,
            settings_choice: 0,
            file_progress: 0,
            bubble_variant: 0,
            bubble_outgoing: false,
        }
    }
}

/// 宿主注入的展台回调
#[derive(Clone)]
pub struct ShowcaseCallbacks {
    pub on_select_section: Rc<dyn Fn(ShowcaseSection, &mut Window, &mut App)>,
    pub on_update_state: Rc<dyn Fn(Box<dyn FnOnce(&mut ShowcaseState)>, &mut Window, &mut App)>,
    pub on_toast: Rc<dyn Fn(ToastKind, SharedString, &mut Window, &mut App)>,
}

/// 极简分节头：标题 + 一键复制组件名芯片（支持窄屏自动折行不裁切）
pub(super) fn section_header(
    id: &'static str,
    title: &'static str,
    copy_name: &'static str,
    on_toast: Rc<dyn Fn(ToastKind, SharedString, &mut Window, &mut App)>,
    cx: &App,
) -> Div {
    row_between_gap(space::_12)
        .flex_wrap()
        .min_w_0()
        .child(label(title, style::TITLE, cx).min_w_0())
        .child(
            div().fixed_box().child(
                Button::new(ElementId::Name(format!("copy-chip-{id}").into()))
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Small)
                    .icon(Icon::Copy)
                    .label(copy_name)
                    .on_click(move |_, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_name.to_string()));
                        on_toast(
                            ToastKind::Success,
                            format!("已复制 {copy_name}").into(),
                            window,
                            cx,
                        );
                    }),
            ),
        )
}

/// 自适应版式档位：窄屏顶栏分段 / 中屏 200px 侧栏 / 宽屏 240px 侧栏
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayoutMode {
    Compact,
    Medium,
    Wide,
}

fn layout_mode(avail_width: f32) -> LayoutMode {
    if avail_width < COMPACT_BREAKPOINT {
        LayoutMode::Compact
    } else if avail_width < WIDE_BREAKPOINT {
        LayoutMode::Medium
    } else {
        LayoutMode::Wide
    }
}

fn sidebar_width(mode: LayoutMode) -> f32 {
    match mode {
        LayoutMode::Compact => 0.0,
        LayoutMode::Medium => width::_200,
        LayoutMode::Wide => width::_240,
    }
}

fn canvas_pad_x(mode: LayoutMode) -> f32 {
    match mode {
        LayoutMode::Compact => space::_16,
        LayoutMode::Medium => space::_24,
        LayoutMode::Wide => space::_32,
    }
}

/// 展台画布滚动复位状态（跨帧存放在 window keyed state）
struct CanvasScroll {
    handle: ScrollHandle,
    last_section: ShowcaseSection,
    last_epoch: u64,
    generation: u64,
}

/// 侧栏目录滚动复位状态（仅在宿主重开模态推进 nav_epoch 时归零，切节不回弹）
struct NavScroll {
    handle: ScrollHandle,
    last_epoch: u64,
    generation: u64,
}

/// 完整桌面设计系统展台视图（宽屏 PANE 可滚导航侧栏 + 右侧 DashboardPanel 悬浮页头画布；窄屏自动退化为顶栏水平分段导航）
#[derive(IntoElement)]
pub struct ShowcaseView {
    state: ShowcaseState,
    cb: ShowcaseCallbacks,
    title: SharedString,
    on_close: Option<(SharedString, OnClose)>,
    container_width: Option<f32>,
    scroll_epoch: u64,
    nav_epoch: u64,
}

impl ShowcaseView {
    pub fn new(state: ShowcaseState, cb: ShowcaseCallbacks) -> Self {
        Self {
            state,
            cb,
            title: "设计系统".into(),
            on_close: None,
            container_width: None,
            scroll_epoch: 0,
            nav_epoch: 0,
        }
    }

    /// 展台壳标题（宿主可注入本地化 `common.designSystem` 文案）
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = title.into();
        self
    }

    /// 悬浮页头右上角关闭钮（复用 `ButtonVariant::Icon` 键焦可达 + `"{label} (Esc)"` 悬停提示）
    pub fn on_close(
        mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_close = Some((label.into(), Rc::new(f)));
        self
    }

    /// 宿主传入的展台实际容器宽（缺省取窗体视口宽），用于驱动窄/中/宽三档自适应布局
    pub fn container_width(mut self, width: f32) -> Self {
        self.container_width = Some(width);
        self
    }

    /// 画布滚动复位代际：宿主在重开模态或重复点选当前分区时递增，立即清零滚动位置与残余动量
    pub fn scroll_epoch(mut self, epoch: u64) -> Self {
        self.scroll_epoch = epoch;
        self
    }

    /// 侧栏目录滚动复位代际：宿主仅在重开模态时递增，切节时保留侧栏位置
    pub fn nav_epoch(mut self, epoch: u64) -> Self {
        self.nav_epoch = epoch;
        self
    }
}

fn page_header(
    sec: ShowcaseSection,
    compact: bool,
    on_toast: Rc<dyn Fn(ToastKind, SharedString, &mut Window, &mut App)>,
    cx: &App,
) -> Div {
    let heading_style = if compact { style::HEAD } else { style::PAGE };
    let sec_id = sec.id();
    vstack_full(space::_8)
        .pb_n(space::_8)
        .child(
            row_between_gap(space::_12)
                .flex_wrap()
                .min_w_0()
                .child(label(sec.label(), heading_style, cx).min_w_0())
                .child(
                    div().fixed_box().child(
                        Button::new(ElementId::Name(format!("ds-section-id-{sec_id}").into()))
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Small)
                            .icon(Icon::Copy)
                            .label(sec_id)
                            .on_click(move |_, window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    sec_id.to_string(),
                                ));
                                on_toast(
                                    ToastKind::Success,
                                    format!("已复制 #{sec_id}").into(),
                                    window,
                                    cx,
                                );
                            }),
                    ),
                ),
        )
        .child(muted_label(sec.subtitle(), style::BODY, cx))
}

impl RenderOnce for ShowcaseView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let active = self.state.active;
        let avail_w = self
            .container_width
            .unwrap_or_else(|| f32::from(window.viewport_size().width));
        let mode = layout_mode(avail_w);
        let is_compact = mode == LayoutMode::Compact;
        let access = Access::of(cx);
        let scroll_epoch = self.scroll_epoch;
        let nav_epoch = self.nav_epoch;

        let canvas_scroll =
            window.use_keyed_state("design-showcase-canvas-scroll", cx, |_, _| CanvasScroll {
                handle: ScrollHandle::new(),
                last_section: active,
                last_epoch: scroll_epoch,
                generation: 0,
            });
        let (scroll_handle, scroll_gen) = canvas_scroll.update(cx, |s, _| {
            if s.last_section != active || s.last_epoch != scroll_epoch {
                s.last_section = active;
                s.last_epoch = scroll_epoch;
                s.generation = s.generation.wrapping_add(1);
                s.handle = ScrollHandle::new();
            }
            (s.handle.clone(), s.generation)
        });

        let nav_scroll =
            window.use_keyed_state("design-showcase-nav-scroll", cx, |_, _| NavScroll {
                handle: ScrollHandle::new(),
                last_epoch: nav_epoch,
                generation: 0,
            });
        let (nav_handle, nav_gen) = nav_scroll.update(cx, |s, _| {
            if s.last_epoch != nav_epoch {
                s.last_epoch = nav_epoch;
                s.generation = s.generation.wrapping_add(1);
                s.handle = ScrollHandle::new();
            }
            (s.handle.clone(), s.generation)
        });

        let content: AnyElement = match active {
            ShowcaseSection::Foundations => foundations::render(&self.cb, cx).into_any_element(),
            ShowcaseSection::Buttons => controls::render_buttons(&self.cb, cx).into_any_element(),
            ShowcaseSection::Surfaces => controls::render_surfaces(&self.cb, cx).into_any_element(),
            ShowcaseSection::Forms => {
                controls::render_forms(&self.state, &self.cb, cx).into_any_element()
            }
            ShowcaseSection::Settings => {
                settings::render(&self.state, &self.cb, cx).into_any_element()
            }
            ShowcaseSection::Data => data_and_brands::render_data(&self.cb, cx).into_any_element(),
            ShowcaseSection::Files => files::render(&self.state, &self.cb, cx).into_any_element(),
            ShowcaseSection::Messages => {
                messages::render_messages(&self.state, &self.cb, cx).into_any_element()
            }
            ShowcaseSection::BubbleLab => {
                bubble_lab::render(&self.state, &self.cb, cx).into_any_element()
            }
            ShowcaseSection::Brands => {
                data_and_brands::render_brands(&self.cb, cx).into_any_element()
            }
            ShowcaseSection::Feedback => {
                data_and_brands::render_feedback(&self.cb, cx).into_any_element()
            }
            ShowcaseSection::PassDeck => {
                data_and_brands::render_pass_deck(&self.state, &self.cb, cx).into_any_element()
            }
        };

        let close_action = self.on_close.map(|(close_label, on_close)| {
            let hint: SharedString = if close_label.is_empty() {
                "Esc".into()
            } else {
                format!("{close_label} (Esc)").into()
            };
            div()
                .id("design-system-close-wrap")
                .tooltip(tip(hint))
                .child(
                    Button::new("design-system-close")
                        .variant(ButtonVariant::Icon)
                        .icon(Icon::Close)
                        .on_click(move |e, window, cx| {
                            cx.stop_propagation();
                            on_close(e, window, cx);
                        }),
                )
        });

        let top_inset = DashboardPanel::floating_header_height(is_compact) + space::_12;

        // 内层 fixed_box() 阻止 Taffy 压缩长内容列，保证各分区与窄窗下均正常溢出滚动
        let scroll_body = ScrollBody::new(ElementId::NamedInteger(
            "design-showcase-scroll".into(),
            scroll_gen & 1,
        ))
        .track_scroll(&scroll_handle)
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .min_h_0()
        .bar()
        .child(
            vstack_full(space::_24)
                .fixed_box()
                .max_w_n(width::_920)
                .mx_auto()
                .px_n(canvas_pad_x(mode))
                .ptb(top_inset, space::_40)
                .child(page_header(
                    active,
                    is_compact,
                    self.cb.on_toast.clone(),
                    cx,
                ))
                .child(content),
        );

        let mut panel = DashboardPanel::new()
            .flex_1()
            .min_w_0()
            .h_full()
            .min_h_0()
            .tone(ink(c::CARD, cx));
        if is_compact {
            let items: Vec<SegmentItem> = ShowcaseSection::ALL
                .into_iter()
                .map(|sec| SegmentItem::new(sec.id(), sec.label()).icon(sec.icon()))
                .collect();
            let on_pick = self.cb.on_select_section.clone();
            let on_reselect = self.cb.on_select_section.clone();
            let use_glass = !access.reduce_transparency && !access.increase_contrast;
            let compact_nav = Segmented::new("ds-compact-nav", items, active.id())
                .glass(use_glass)
                .tone(ink(c::CARD, cx))
                .on_change(move |id, window, cx| {
                    if let Some(sec) = ShowcaseSection::from_id(id.as_ref()) {
                        on_pick(sec, window, cx);
                    }
                })
                .on_reselect(move |id, window, cx| {
                    if let Some(sec) = ShowcaseSection::from_id(id.as_ref()) {
                        on_reselect(sec, window, cx);
                    }
                });
            panel = panel
                .leading(div().pl_n(space::_8).child(app_mark(logo_size::HEADER)))
                .title(self.title.clone())
                .sub_header(compact_nav);
        }
        if let Some(close_btn) = close_action {
            panel = panel.action(close_btn);
        }
        let panel = panel.child(scroll_body);

        if is_compact {
            return div()
                .flex()
                .flex_col()
                .size_full()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .bg_card(cx)
                .fg(cx)
                .child(panel);
        }

        let fg = ink(c::FOREGROUND, cx);
        let sidebar_items = ShowcaseSection::ALL.into_iter().map(|sec| {
            let is_active = sec == active;
            let on_select = self.cb.on_select_section.clone();
            let mut btn =
                SidebarButton::new(ElementId::Name(format!("ds-nav-{}", sec.id()).into()))
                    .icon(sec.icon())
                    .label(sec.label())
                    .active(is_active)
                    .on_click(move |_, window, cx| on_select(sec, window, cx));
            if is_active {
                // 非色彩依赖的选中标记：明暗双态与高对比度下均清晰可辨
                btn = btn.trailing(Icon::Check.el(I::XS, fg));
            }
            btn
        });

        let sidebar = col()
            .fixed_box()
            .w_n(sidebar_width(mode))
            .h_full()
            .min_h_0()
            .bg_pane(cx)
            .child(
                hstack(space::_10)
                    .fixed_box()
                    .px_n(space::_16)
                    .ptb(space::_16, space::_12)
                    .child(app_mark(logo_size::HEADER))
                    .child(
                        col()
                            .min_w_0()
                            .child(label(self.title, style::BASE_MEDIUM, cx).truncate())
                            .child(
                                div()
                                    .mono()
                                    .type_style(style::CAPTION)
                                    .muted_fg(cx)
                                    .child("Cell Desktop"),
                            ),
                    ),
            )
            .child(
                ScrollBody::new(ElementId::NamedInteger(
                    "design-showcase-nav".into(),
                    nav_gen & 1,
                ))
                .track_scroll(&nav_handle)
                .flex()
                .flex_col()
                .flex_1()
                .w_full()
                .min_h_0()
                .bar()
                .child(
                    vstack_full(space::_2)
                        .fixed_box()
                        .px_n(space::_8)
                        .pb_n(space::_16)
                        .children(sidebar_items),
                ),
            );

        div()
            .flex()
            .flex_row()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg_card(cx)
            .fg(cx)
            .child(sidebar)
            .child(Panel::rule(cx))
            .child(panel)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{
        LayoutMode, ShowcaseSection, ShowcaseState, canvas_pad_x, layout_mode, sidebar_width,
    };

    const EXPECTED_IDS: [&str; 12] = [
        "foundations",
        "buttons",
        "surfaces",
        "forms",
        "settings",
        "data",
        "files",
        "messages",
        "bubble-lab",
        "brands",
        "feedback",
        "pass-deck",
    ];

    #[test]
    fn section_ids_match_web_sections_plus_pass_deck() {
        let actual: Vec<&str> = ShowcaseSection::ALL.iter().map(|s| s.id()).collect();
        assert_eq!(actual.as_slice(), &EXPECTED_IDS);

        let unique: HashSet<&str> = actual.iter().copied().collect();
        assert_eq!(unique.len(), EXPECTED_IDS.len());
    }

    #[test]
    fn section_from_id_roundtrips_all_sections() {
        for sec in ShowcaseSection::ALL {
            assert_eq!(ShowcaseSection::from_id(sec.id()), Some(sec));
            assert!(!sec.label().is_empty());
            assert!(!sec.subtitle().is_empty());
        }
        assert_eq!(ShowcaseSection::from_id(""), None);
        assert_eq!(ShowcaseSection::from_id("unknown"), None);
    }

    #[test]
    fn default_showcase_state_has_valid_independent_fields() {
        let state = ShowcaseState::default();
        assert_eq!(state.active, ShowcaseSection::Foundations);
        assert!(!state.switch_sm);
        assert!(state.switch_md);
        assert!(state.switch_lg);
        assert_eq!(state.segment.as_ref(), "monthly");
        assert_eq!(state.option_idx, 0);
        assert!(!state.pass_annual);
        assert!(state.lit_demo);
        assert!(state.settings_notifications);
        assert!(!state.settings_private);
        assert_eq!(state.settings_choice, 0);
        assert_eq!(state.file_progress, 0);
        assert_eq!(state.bubble_variant, 0);
        assert!(!state.bubble_outgoing);
    }

    #[test]
    fn adaptive_layout_breakpoints_cover_narrow_medium_and_wide() {
        assert_eq!(layout_mode(360.0), LayoutMode::Compact);
        assert_eq!(layout_mode(767.0), LayoutMode::Compact);
        assert_eq!(layout_mode(768.0), LayoutMode::Medium);
        assert_eq!(layout_mode(1023.0), LayoutMode::Medium);
        assert_eq!(layout_mode(1024.0), LayoutMode::Wide);
        assert_eq!(layout_mode(1280.0), LayoutMode::Wide);

        assert_eq!(sidebar_width(LayoutMode::Compact), 0.0);
        assert!(sidebar_width(LayoutMode::Medium) < sidebar_width(LayoutMode::Wide));
        assert!(canvas_pad_x(LayoutMode::Compact) < canvas_pad_x(LayoutMode::Medium));
        assert!(canvas_pad_x(LayoutMode::Medium) < canvas_pad_x(LayoutMode::Wide));
    }
}
