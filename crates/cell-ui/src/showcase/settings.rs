// [INPUT]: 依赖桌面设置页、偏好行、单选组与用量指标。
// [OUTPUT]: 提供设置分区与状态回调。
// [POS]: 展台复用设置页的控件与页面结构。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::components::badge::{Badge, BadgeVariant};
use crate::components::button::{Button, ButtonVariant};
use crate::components::prefs;
use crate::components::segmented::{SegmentItem, Segmented};
use crate::components::select::{Select, SelectItem, SelectVariant};
use crate::components::settings::{
    SettingsCard, SettingsDivider, SettingsMetricCard, SettingsMetricSegment, SettingsMetricStack,
    SettingsPage, SettingsPageHeader, SettingsRadioGroup, SettingsRadioOption,
    SettingsRadioVariant, SettingsRow, SettingsSection, SettingsTone,
};
use crate::components::switch::{Switch, SwitchSize};
use crate::components::toast::ToastKind;
use crate::foundation::control::ControlSize;
use crate::foundation::icons::Icon;
use crate::foundation::palette as c;
use crate::foundation::theme::ink;
use crate::foundation::tokens::{icon as I, radius, space, width};
use crate::primitives::dsl::*;
use crate::primitives::skin;
use crate::primitives::surface::{Look, Surface};

use super::{ShowcaseCallbacks, ShowcaseState, section_header};

struct ModeSpec {
    id: &'static str,
    title: &'static str,
    short: &'static str,
    description: &'static str,
    usage_pct: f32,
}

const CHOICE_MODES: [ModeSpec; 3] = [
    ModeSpec {
        id: "auto",
        title: "让 Lucy 决定",
        short: "自动",
        description: "为每项任务选用最合适的运行环境，兼顾本机与云端能力。",
        usage_pct: 34.0,
    },
    ModeSpec {
        id: "local",
        title: "本地优先",
        short: "本地",
        description: "优先使用当前设备执行；不可用时自动回退到远程环境。",
        usage_pct: 62.0,
    },
    ModeSpec {
        id: "remote",
        title: "仅限远程",
        short: "远程",
        description: "即使离开当前设备或处于离线状态，也保持任务持续运行。",
        usage_pct: 86.0,
    },
];

fn clamp_choice(idx: usize) -> usize {
    if idx < CHOICE_MODES.len() { idx } else { 0 }
}

fn choice_index_of(value: &str) -> usize {
    CHOICE_MODES.iter().position(|m| m.id == value).unwrap_or(0)
}

fn platform_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS · GPUI"
    } else if cfg!(target_os = "windows") {
        "Windows · GPUI"
    } else {
        "Linux · GPUI"
    }
}

/// 宽窗并排双列、窄窗自动折行单列的响应式容器
fn responsive_pair(left: impl IntoElement, right: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_stretch()
        .w_full()
        .gap_n(space::_16)
        .child(col().flex_1().min_w_n(width::_280).max_w_full().child(left))
        .child(
            col()
                .flex_1()
                .min_w_n(width::_280)
                .max_w_full()
                .child(right),
        )
}

/// 语义卡片托盘（CARD 底 + 1px 发丝边，自动适配浅色与暗夜主题）
fn card_stage(cx: &App) -> Surface<Div> {
    vstack_full(space::_16).p_n(space::_20).squircle_look(
        radius::SURFACE,
        Look::new()
            .fill(ink(c::CARD, cx))
            .border(1.0, skin::hairline(cx)),
    )
}

fn render_headers(
    state: &ShowcaseState,
    mode: &ModeSpec,
    choice_idx: usize,
    cb: &ShowcaseCallbacks,
    cx: &App,
) -> Div {
    let upd_cycle = cb.on_update_state.clone();
    let next_idx = (choice_idx + 1) % CHOICE_MODES.len();
    let toast_back = cb.on_toast.clone();

    let primary_header = card_stage(cx)
        .child(muted_label("编辑式主标题 · badge + actions + meta", style::CAPTION_MEDIUM, cx))
        .child(
            SettingsPageHeader::new("用量限额")
                .badge("ULTRA")
                .description("方案的用量限额决定你在一段时间内可享用的 Lucy 用量。高级模型和功能会消耗更多额度。")
                .meta(format!("当前执行模式：{} · 刚刚更新", mode.title))
                .action(
                    Button::new("ds-set-hdr-cycle")
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Small)
                        .icon(Icon::Filter)
                        .label(mode.short)
                        .on_click(move |_, w, cx| {
                            upd_cycle(Box::new(move |s| s.settings_choice = next_idx), w, cx);
                        }),
                ),
        );

    let subpage_header = card_stage(cx)
        .child(muted_label(
            "子页页首 · leading 导钮 + badge_element",
            style::CAPTION_MEDIUM,
            cx,
        ))
        .child(
            SettingsPageHeader::new("隐私与通知")
                .leading(
                    Button::new("ds-set-hdr-back")
                        .variant(ButtonVariant::Icon)
                        .icon(Icon::Back)
                        .on_click(move |_, w, cx| {
                            toast_back(
                                ToastKind::Info,
                                "触发 SettingsPageHeader::leading 回调".into(),
                                w,
                                cx,
                            );
                        }),
                )
                .badge_element(
                    Badge::new(if state.settings_private {
                        "仅自己可见"
                    } else {
                        "公开默认"
                    })
                    .variant(if state.settings_private {
                        BadgeVariant::Primary
                    } else {
                        BadgeVariant::Secondary
                    }),
                )
                .description(
                    "支持 leading 左导钮与自定义语义徽章槽，明暗双态由全局语义色自动反相。",
                )
                .meta(if state.settings_notifications {
                    "通知提醒已开启"
                } else {
                    "通知提醒已静音"
                }),
        );

    vstack_full(space::_16)
        .child(section_header(
            "settings-header",
            "大标题页首（SettingsPageHeader）",
            "SettingsPageHeader",
            cb.on_toast.clone(),
            cx,
        ))
        .child(responsive_pair(primary_header, subpage_header))
}

fn render_cards(state: &ShowcaseState, mode: &ModeSpec, cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let upd_notify = cb.on_update_state.clone();
    let upd_private = cb.on_update_state.clone();
    let upd_select = cb.on_update_state.clone();
    let upd_reset = cb.on_update_state.clone();
    let toast_reset = cb.on_toast.clone();
    let upd_row_notify = cb.on_update_state.clone();
    let upd_footer_priv = cb.on_update_state.clone();
    let toast_nav = cb.on_toast.clone();

    let select_items: Vec<SelectItem> = CHOICE_MODES
        .iter()
        .map(|m| SelectItem::new(m.id, m.short))
        .collect();

    let editorial_page = SettingsPage::new().pb_n(space::_4).child(
        SettingsSection::new()
            .title("通知与隐私偏好")
            .description("无边框 MUTED 色阶面 + radius::SURFACE，含开关卡、复合行与整卡导航")
            .child(
                SettingsCard::new("ds-set-card-notify")
                    .icon(Icon::Bell)
                    .title("通知提醒")
                    .description(
                        "收到新消息或任务状态变更时推送提醒，并与页首及 prefs 开关实时联动。",
                    )
                    .control(
                        Switch::new("ds-set-sw-notify", state.settings_notifications)
                            .size(SwitchSize::Medium)
                            .on_change(move |v, w, cx| {
                                upd_notify(Box::new(move |s| s.settings_notifications = v), w, cx);
                            }),
                    ),
            )
            .child(
                SettingsCard::new("ds-set-card-privacy")
                    .icon(Icon::Lock)
                    .title("新细胞默认仅自己可见")
                    .description(
                        "开启后新建细胞默认保持私密，仅本人可打开与编辑；关闭后按公开默认创建。",
                    )
                    .control(
                        Switch::new("ds-set-sw-private", state.settings_private)
                            .size(SwitchSize::Medium)
                            .on_change(move |v, w, cx| {
                                upd_private(Box::new(move |s| s.settings_private = v), w, cx);
                            }),
                    )
                    .child(SettingsDivider::new(cx))
                    .child(
                        SettingsRow::new("ds-set-row-mode", "执行模式")
                            .icon(Icon::Globe)
                            .description("Pill 形态下拉选择器，与下方单选组共享同一状态。")
                            .align_start(true)
                            .control(
                                Select::new("ds-set-select-mode", select_items, mode.id)
                                    .variant(SelectVariant::Pill)
                                    .size(ControlSize::Small)
                                    .width(width::_160)
                                    .on_change(move |val, w, cx| {
                                        let next = choice_index_of(val.as_ref());
                                        upd_select(
                                            Box::new(move |s| s.settings_choice = next),
                                            w,
                                            cx,
                                        );
                                    }),
                            ),
                    )
                    .child(SettingsDivider::new(cx))
                    .child(
                        SettingsRow::new("ds-set-row-reset", "恢复推荐配置")
                            .icon(Icon::Undo)
                            .description(
                                "演示危险语义行与重置动作：开启通知、关闭私密默认并切回自动模式。",
                            )
                            .align_start(true)
                            .destructive(true)
                            .control(
                                Button::new("ds-set-btn-reset")
                                    .variant(ButtonVariant::Danger)
                                    .size(ControlSize::Small)
                                    .icon(Icon::Undo)
                                    .label("重置")
                                    .on_click(move |_, w, cx| {
                                        upd_reset(
                                            Box::new(|s| {
                                                s.settings_notifications = true;
                                                s.settings_private = false;
                                                s.settings_choice = 0;
                                            }),
                                            w,
                                            cx,
                                        );
                                        toast_reset(
                                            ToastKind::Success,
                                            "已恢复推荐配置（通知开启 · 自动模式）".into(),
                                            w,
                                            cx,
                                        );
                                    }),
                            ),
                    ),
            )
            .child(
                SettingsCard::new("ds-set-card-nav")
                    .icon(Icon::Dashboard)
                    .title("整卡导航（无嵌套控件）")
                    .description("绑定 on_click 且无右侧控件时自动呈现右向尖角与整卡悬停按压反馈。")
                    .on_click(move |_, w, cx| {
                        toast_nav(
                            ToastKind::Info,
                            "触发 SettingsCard::on_click 整卡导航回调".into(),
                            w,
                            cx,
                        );
                    }),
            ),
    );

    let next_notify = !state.settings_notifications;
    let next_private = !state.settings_private;
    let card_tone_stage = vstack_full(space::_12)
        .p_n(space::_20)
        .squircle_look(
            radius::SURFACE,
            Look::new().fill(ink(c::WINDOW, cx)).border(1.0, skin::hairline(cx)),
        )
        .child(
            SettingsSection::new()
                .title("Card 色阶底与底角操作（SettingsTone::Card）")
                .footer("置于 WINDOW 画布上时选用 SettingsTone::Card，保持纯单色阶层次。")
                .child(responsive_pair(
                    SettingsCard::new("ds-set-card-footer")
                        .tone(SettingsTone::Card)
                        .icon(Icon::Lock)
                        .title("底角操作卡（footer 槽）")
                        .description("操作钮收于右下角 footer 槽，避免与整卡点击冲突；点击即时切换私密默认策略。")
                        .footer(
                            Button::new("ds-set-card-priv-btn")
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .label(if state.settings_private { "切为公开默认" } else { "切为仅自己可见" })
                                .on_click(move |_, w, cx| {
                                    upd_footer_priv(Box::new(move |s| s.settings_private = next_private), w, cx);
                                }),
                        ),
                    SettingsCard::new("ds-set-card-rows")
                        .tone(SettingsTone::Card)
                        .child(
                            SettingsRow::new("ds-set-row-toggle", "点击行切换通知状态")
                                .icon(Icon::Bell)
                                .value(if state.settings_notifications { "已开启" } else { "已关闭" })
                                .on_click(move |_, w, cx| {
                                    upd_row_notify(Box::new(move |s| s.settings_notifications = next_notify), w, cx);
                                }),
                        )
                        .child(SettingsDivider::inset(cx))
                        .child(SettingsRow::new("ds-set-row-minor", "当前生效模式").icon(Icon::Info).value(mode.title).minor(true))
                        .child(SettingsDivider::inset(cx))
                        .child(
                            SettingsRow::new("ds-set-row-disabled", "触感反馈")
                                .icon(Icon::Devices)
                                .description("桌面端不可用时的禁用态行样式")
                                .control(Switch::new("ds-set-sw-disabled", false).size(SwitchSize::Medium).disabled(true))
                                .disabled(true),
                        ),
                )),
        );

    vstack_full(space::_16)
        .child(section_header(
            "settings-cards",
            "编辑式色阶功能卡（SettingsPage · SettingsCard · SettingsRow）",
            "SettingsCard",
            cb.on_toast.clone(),
            cx,
        ))
        .child(card_stage(cx).child(editorial_page))
        .child(card_tone_stage)
}

fn render_radios(mode: &ModeSpec, cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let upd_plain = cb.on_update_state.clone();
    let upd_card = cb.on_update_state.clone();

    let mut plain_group = SettingsRadioGroup::new("ds-set-radio-plain", mode.id)
        .variant(SettingsRadioVariant::Plain)
        .on_change(move |val, w, cx| {
            let next = choice_index_of(val.as_ref());
            upd_plain(Box::new(move |s| s.settings_choice = next), w, cx);
        });
    for spec in &CHOICE_MODES {
        plain_group = plain_group
            .option(SettingsRadioOption::new(spec.id, spec.title).description(spec.description));
    }
    plain_group = plain_group.option(
        SettingsRadioOption::new("offline", "离线隔离沙盒（禁用态）")
            .description("演示不可选单选项的透明度与禁用光标。")
            .disabled(true),
    );

    let mut card_group = SettingsRadioGroup::new("ds-set-radio-card", mode.id)
        .variant(SettingsRadioVariant::Card)
        .on_change(move |val, w, cx| {
            let next = choice_index_of(val.as_ref());
            upd_card(Box::new(move |s| s.settings_choice = next), w, cx);
        });
    for spec in &CHOICE_MODES {
        card_group = card_group.option(
            SettingsRadioOption::new(spec.id, spec.title)
                .description(spec.description)
                .trailing(
                    Badge::new(format!("{}%", spec.usage_pct as u32))
                        .variant(BadgeVariant::Outline),
                ),
        );
    }

    let plain_box = card_stage(cx).child(
        SettingsSection::new()
            .title("开放画布单选（Plain）")
            .description("20px 外环 + 10px 选中实心圆点，纯黑白灰单色无色偏")
            .child(plain_group),
    );
    let card_box = card_stage(cx).child(
        SettingsSection::new()
            .title("色阶分组单选（Card）")
            .description("MUTED 色阶卡 + 20px 内缩发丝线 + trailing 徽章槽")
            .child(card_group),
    );

    vstack_full(space::_16)
        .child(section_header(
            "settings-radio",
            "单色同心单选组（SettingsRadioGroup）",
            "SettingsRadioGroup",
            cb.on_toast.clone(),
            cx,
        ))
        .child(responsive_pair(plain_box, card_box))
}

fn render_metrics(state: &ShowcaseState, mode: &ModeSpec, cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let upd_seg = cb.on_update_state.clone();
    let storage_parts = [
        ("图片", "184 MB", 0.43_f32, c::AZURE),
        ("视频", "126 MB", 0.29_f32, c::SUCCESS),
        ("语音", "68 MB", 0.16_f32, c::WARNING),
        ("文件", "50 MB", 0.12_f32, c::NEON),
    ];
    let segments: Vec<SettingsMetricSegment> = storage_parts
        .iter()
        .map(|&(_, _, ratio, tone)| SettingsMetricSegment::new(ratio, ink(tone, cx)))
        .collect();
    let legend =
        wrap_row(space::_12).children(storage_parts.iter().map(|&(name, size, _, tone)| {
            hstack(space::_6)
                .type_style(style::LABEL.tabular())
                .muted_fg(cx)
                .child(div().sq(space::_8).circle_surface(tone, cx))
                .child(name)
                .child(label(size, style::LABEL_MEDIUM.tabular(), cx))
        }));

    let controls = wrap_row(space::_12)
        .justify_between()
        .child(muted_label(
            "切换执行模式联动用量进度与单选状态：",
            style::LABEL,
            cx,
        ))
        .child(
            Segmented::new(
                "ds-set-metric-seg",
                CHOICE_MODES
                    .iter()
                    .map(|m| {
                        SegmentItem::new(m.id, format!("{}% · {}", m.usage_pct as u32, m.short))
                    })
                    .collect(),
                mode.id,
            )
            .on_change(move |val, w, cx| {
                let next = choice_index_of(val.as_ref());
                upd_seg(Box::new(move |s| s.settings_choice = next), w, cx);
            }),
        );

    let stack = SettingsMetricStack::new()
        .card(
            SettingsMetricCard::new("当前周期用量")
                .info(Icon::Info.el(I::SM, ink(c::MUTED_FOREGROUND, cx)))
                .value(format!("已使用 {}%", mode.usage_pct as u32))
                .progress(mode.usage_pct)
                .footer_text(format!("当前模式：{} · 重置时间 15:04", mode.title)),
        )
        .card(
            SettingsMetricCard::new("本地存储占用")
                .value("428 MB")
                .segments(segments)
                .footer(legend),
        )
        .card(
            SettingsMetricCard::new("每周限额")
                .subtitle("重置时间：周日 24:00")
                .value(if state.settings_private {
                    "私密策略 · 12%"
                } else {
                    "标准策略 · 12%"
                }),
        );

    vstack_full(space::_16)
        .child(section_header(
            "settings-metrics",
            "分段圆角指标堆叠（SettingsMetricStack）",
            "SettingsMetricStack",
            cb.on_toast.clone(),
            cx,
        ))
        .child(controls)
        .child(card_stage(cx).child(stack))
}

fn render_prefs(state: &ShowcaseState, mode: &ModeSpec, cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let upd_notify = cb.on_update_state.clone();
    let upd_private = cb.on_update_state.clone();
    let upd_choice = cb.on_update_state.clone();
    let items: Vec<SegmentItem> = CHOICE_MODES
        .iter()
        .map(|m| SegmentItem::new(m.id, m.short))
        .collect();

    let rows = vec![
        prefs::row(
            "系统通知提醒",
            "收到新消息或任务完成时弹出系统通知",
            Switch::new("ds-pref-sw-notify", state.settings_notifications)
                .size(SwitchSize::Medium)
                .on_change(move |v, w, cx| {
                    upd_notify(Box::new(move |s| s.settings_notifications = v), w, cx)
                }),
            cx,
        ),
        prefs::row(
            "新细胞默认私密",
            "与 SettingsCard 隐私开关共享状态",
            Switch::new("ds-pref-sw-private", state.settings_private)
                .size(SwitchSize::Medium)
                .on_change(move |v, w, cx| {
                    upd_private(Box::new(move |s| s.settings_private = v), w, cx)
                }),
            cx,
        ),
        prefs::block(
            "执行模式（prefs::block + prefs::choice）",
            "宽控件折行排布，窄窗宽下保持完整可读",
            prefs::choice("ds-pref-choice", items, mode.id, move |val, w, cx| {
                let next = choice_index_of(val.as_ref());
                upd_choice(Box::new(move |s| s.settings_choice = next), w, cx);
            }),
            cx,
        ),
        prefs::row(
            "设备安全校验",
            "",
            Badge::new("已验证").variant(BadgeVariant::Secondary),
            cx,
        ),
        prefs::minor(
            "运行环境",
            "次要只读信息行（prefs::minor + prefs::value）",
            prefs::value(platform_label(), cx),
            cx,
        ),
    ];

    vstack_full(space::_16)
        .child(section_header(
            "settings-prefs",
            "偏好分组原语（prefs::group · prefs::row）",
            "prefs::group",
            cb.on_toast.clone(),
            cx,
        ))
        .child(
            card_stage(cx)
                .child(prefs::group("通知与运行偏好", rows, cx))
                .child(prefs::note(
                    "独立脚注原语（prefs::note），与 group 组卡保持同源边距与字色。",
                    cx,
                )),
        )
}

pub(super) fn render(state: &ShowcaseState, cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let choice_idx = clamp_choice(state.settings_choice);
    let mode = &CHOICE_MODES[choice_idx];

    vstack_full(space::_24)
        .child(render_headers(state, mode, choice_idx, cb, cx))
        .child(render_cards(state, mode, cb, cx))
        .child(render_radios(mode, cb, cx))
        .child(render_metrics(state, mode, cb, cx))
        .child(render_prefs(state, mode, cb, cx))
}
