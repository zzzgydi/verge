// [INPUT]: 依赖 gpui-kit（div、App、Div、ElementId、IntoElement、ParentElement、Styled），components::{badge::{Badge, BadgeVariant}, button::ButtonVariant, empty::{Empty, EmptySize}, message_row::MessageRowSkeleton, settings::SettingsCard, skeleton::SkeletonText, tip::tip, toast::ToastKind}, foundation::{icons::Icon, motion::{self, MotionExt}, palette, theme::ink, tokens::{icon, radius, space, width}}, primitives::dsl，父模块 super::toast_button 与祖父模块 super::super::{ShowcaseCallbacks, section_header}。
// [OUTPUT]: 提供 render_feedback（四态实时 HUD Toast 触发、tip 浮层说明、MessageRowSkeleton/SkeletonText/spinner/breathe/shine 载入态、紧凑与标准 Empty 可操作空态及 SettingsCard 异常/离线恢复反馈）。
// [POS]: showcase/data_and_brands 的反馈、加载与异常恢复陈列切片，由 data_and_brands.rs 转出。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::components::badge::{Badge, BadgeVariant};
use crate::components::button::ButtonVariant;
use crate::components::empty::{Empty, EmptySize};
use crate::components::message_row::MessageRowSkeleton;
use crate::components::settings::SettingsCard;
use crate::components::skeleton::SkeletonText;
use crate::components::tip::tip;
use crate::components::toast::ToastKind;
use crate::foundation::icons::Icon;
use crate::foundation::motion::{self, MotionExt};
use crate::foundation::palette as c;
use crate::foundation::theme::ink;
use crate::foundation::tokens::{icon, radius, space, width};
use crate::primitives::dsl::*;

use super::super::{ShowcaseCallbacks, section_header};
use super::toast_button;

pub(crate) fn render_feedback(cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let toasts = [
        (
            "info",
            "信息提示",
            "细胞已就绪",
            ButtonVariant::Secondary,
            Icon::Info,
            ToastKind::Info,
        ),
        (
            "success",
            "成功提示",
            "设置已保存",
            ButtonVariant::Secondary,
            Icon::Check,
            ToastKind::Success,
        ),
        (
            "warning",
            "警告提示",
            "当前处于离线缓存模式",
            ButtonVariant::Muted,
            Icon::Alert,
            ToastKind::Warning,
        ),
        (
            "error",
            "错误提示",
            "连接超时，请稍后重试",
            ButtonVariant::Danger,
            Icon::CrossCircle,
            ToastKind::Error,
        ),
    ];

    let toast_block = vstack_full(space::_16)
        .p_n(space::_20)
        .child(muted_label(
            "点击触发真实居中 1:1 磨砂玻璃 HUD（由窗口 toast_layer 实时渲染）",
            style::CAPTION_MEDIUM,
            cx,
        ))
        .child(
            wrap_row(space::_10).children(toasts.into_iter().map(
                |(id, text, msg, variant, ic, kind)| {
                    toast_button(
                        ElementId::Name(format!("ds-toast-{id}").into()),
                        variant,
                        Some(ic),
                        text,
                        kind,
                        msg,
                        cb,
                    )
                },
            )),
        )
        .child(hrule_subtle(cx))
        .child(muted_label(
            "悬停浮层提示（tip）",
            style::CAPTION_MEDIUM,
            cx,
        ))
        .child(
            wrap_row(space::_12)
                .child(
                    div()
                        .id("ds-tip-std")
                        .tooltip(tip("Cell 统一墨色轻提示浮层（tip）"))
                        .child(toast_button(
                            "ds-tip-std-btn",
                            ButtonVariant::Secondary,
                            Some(Icon::Info),
                            "悬停查看提示",
                            ToastKind::Info,
                            "悬停即可呼出 tip 墨色浮层",
                            cb,
                        )),
                )
                .child(
                    div()
                        .id("ds-tip-glass")
                        .tooltip(tip("快捷键 ⌘K 打开全局命令与搜索"))
                        .child(toast_button(
                            "ds-tip-glass-btn",
                            ButtonVariant::Glass,
                            Some(Icon::Search),
                            "玻璃按钮提示",
                            ToastKind::Info,
                            "触发搜索提示示例",
                            cb,
                        )),
                ),
        )
        .tonal_surface(radius::SURFACE, cx);

    let loading_block = vstack_full(space::_16)
        .child(
            wrap_row(space::_16)
                .items_stretch()
                .child(
                    vstack(space::_8)
                        .flex_1()
                        .min_w_n(width::_240)
                        .p_n(space::_16)
                        .child(muted_label(
                            "列表行骨架 · MessageRowSkeleton（会话 + 紧凑）",
                            style::CAPTION_MEDIUM,
                            cx,
                        ))
                        .child(MessageRowSkeleton::new(1).chat(true))
                        .child(MessageRowSkeleton::new(2).chat(true))
                        .child(MessageRowSkeleton::new(3).small(true))
                        .hairline_card(radius::SURFACE, c::CARD, cx),
                )
                .child(
                    vstack(space::_12)
                        .flex_1()
                        .min_w_n(width::_240)
                        .p_n(space::_20)
                        .child(muted_label(
                            "段落骨架 · SkeletonText（余弦呼吸波）",
                            style::CAPTION_MEDIUM,
                            cx,
                        ))
                        .child(SkeletonText::new(1).lines(4))
                        .child(hrule_subtle(cx))
                        .child(SkeletonText::new(2).lines(2))
                        .hairline_card(radius::SURFACE, c::CARD, cx),
                ),
        )
        .child(
            wrap_row(space::_20)
                .p_n(space::_20)
                .child(
                    hstack(space::_8)
                        .child(motion::spinner(
                            "ds-spin-sm",
                            icon::SM,
                            ink(c::FOREGROUND, cx),
                        ))
                        .child(faint_label("Small · 14", style::CAPTION.tabular(), cx).mono()),
                )
                .child(
                    hstack(space::_8)
                        .child(motion::spinner("ds-spin-md", icon::LG, ink(c::AZURE, cx)))
                        .child(faint_label("Medium · 18", style::CAPTION.tabular(), cx).mono()),
                )
                .child(
                    hstack(space::_8)
                        .child(motion::spinner(
                            "ds-spin-lg",
                            icon::_2XL,
                            ink(c::NEON_TYPE, cx),
                        ))
                        .child(faint_label("Large · 24", style::CAPTION.tabular(), cx).mono()),
                )
                .child(
                    hstack(space::_8)
                        .child(
                            div()
                                .child(div().sq(space::_8).circle_surface(c::NEON, cx))
                                .breathe("ds-pulse-dot"),
                        )
                        .child(
                            div()
                                .type_style(style::LABEL)
                                .muted_fg(cx)
                                .child("Lucy 正在后台思考…")
                                .breathe("ds-pulse-text"),
                        ),
                )
                .child(div().type_style(style::LABEL_MEDIUM).child(motion::shine(
                    "正在同步端到端加密消息…",
                    ink(c::FAINT_FOREGROUND, cx),
                    ink(c::FOREGROUND, cx),
                    "ds-fb-shine",
                    cx,
                )))
                .tonal_surface(radius::SURFACE, cx),
        );

    let empty_block = wrap_row(space::_16)
        .items_stretch()
        .child(
            vstack(space::_12)
                .flex_1()
                .min_w_n(width::_240)
                .items_center()
                .p_n(space::_20)
                .child(muted_label(
                    "EmptySize::Small · 紧凑列表缺省",
                    style::CAPTION_MEDIUM,
                    cx,
                ))
                .child(
                    Empty::new("暂无未读会话")
                        .size(EmptySize::Small)
                        .icon(Icon::Inbox)
                        .description("创建新会话或收到提醒后将显示在此处"),
                )
                .child(toast_button(
                    "ds-empty-new-chat",
                    ButtonVariant::Secondary,
                    Some(Icon::Plus),
                    "发起新会话",
                    ToastKind::Info,
                    "已进入新建会话流程",
                    cb,
                ))
                .hairline_card(radius::SURFACE, c::CARD, cx),
        )
        .child(
            vstack(space::_12)
                .flex_1()
                .min_w_n(width::_240)
                .items_center()
                .p_n(space::_20)
                .child(muted_label(
                    "EmptySize::Medium · 页面级缺省",
                    style::CAPTION_MEDIUM,
                    cx,
                ))
                .child(
                    Empty::new("还没有已保存的细胞")
                        .size(EmptySize::Medium)
                        .icon(Icon::Sparkle)
                        .description("向 Lucy 描述你的需求，或从官方细胞目录一键启用"),
                )
                .child(toast_button(
                    "ds-empty-explore",
                    ButtonVariant::Primary,
                    Some(Icon::Apps),
                    "浏览官方细胞",
                    ToastKind::Success,
                    "已切换到官方细胞目录",
                    cb,
                ))
                .hairline_card(radius::SURFACE, c::CARD, cx),
        );

    let error_block = vstack_full(space::_12)
        .child(
            SettingsCard::new("ds-err-sync")
                .icon_element(Icon::CrossCircle.el(icon::_2XL, ink(c::DESTRUCTIVE, cx)))
                .title("消息同步暂时失败")
                .description("网关握手超时（CELL-NET/1.0），本地消息已安全缓存，可随时重试。")
                .control(
                    Badge::new("连接超时")
                        .variant(BadgeVariant::Danger)
                        .icon(Icon::Alert),
                )
                .footer(
                    wrap_row(space::_8)
                        .child(toast_button(
                            "ds-err-log",
                            ButtonVariant::Ghost,
                            None,
                            "查看诊断",
                            ToastKind::Info,
                            "已记录连接诊断摘要",
                            cb,
                        ))
                        .child(toast_button(
                            "ds-err-retry",
                            ButtonVariant::Primary,
                            Some(Icon::Replay),
                            "立即重试",
                            ToastKind::Success,
                            "已重新发起网关握手",
                            cb,
                        )),
                ),
        )
        .child(
            SettingsCard::new("ds-warn-offline")
                .icon_element(Icon::Alert.el(icon::_2XL, ink(c::WARNING, cx)))
                .title("当前处于离线缓存模式")
                .description("已保留最近加密记录与待发草稿，网络恢复后将自动补齐增量。")
                .control(Badge::new("离线只读").variant(BadgeVariant::Outline))
                .footer(toast_button(
                    "ds-warn-recheck",
                    ButtonVariant::Secondary,
                    Some(Icon::Replay),
                    "重新检测网络",
                    ToastKind::Warning,
                    "正在重新检测网络连通性…",
                    cb,
                )),
        );

    vstack_full(space::_24)
        .child(section_header(
            "fb-toast",
            "居中磨砂轻提示与浮层说明（ToastKind · tip）",
            "ToastKind",
            cb.on_toast.clone(),
            cx,
        ))
        .child(toast_block)
        .child(section_header(
            "fb-loading",
            "加载态 · 骨架占位 · 旋转与呼吸（Skeleton · Spinner · Shine）",
            "SkeletonText",
            cb.on_toast.clone(),
            cx,
        ))
        .child(loading_block)
        .child(section_header(
            "fb-empty",
            "可操作空态 · 紧凑与标准档（Empty）",
            "Empty",
            cb.on_toast.clone(),
            cx,
        ))
        .child(empty_block)
        .child(section_header(
            "fb-error",
            "异常与降级恢复反馈（Error · Offline）",
            "SettingsCard",
            cb.on_toast.clone(),
            cx,
        ))
        .child(error_block)
}
