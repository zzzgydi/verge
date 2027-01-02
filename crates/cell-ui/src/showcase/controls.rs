// [INPUT]: 依赖按钮、导航、玻璃材质与展台回调。
// [OUTPUT]: 提供按钮、表面与表单入口以及共用交互。
// [POS]: 控件分区展示尺寸、形态和反馈。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

mod forms;
mod surfaces;

pub(super) use forms::render_forms;
pub(super) use surfaces::render_surfaces;

use gpui_kit::*;

use crate::components::button::{Button, ButtonVariant};
use crate::components::glass_tile::{GlassTile, GlassTileRow};
use crate::components::nav_rail::{NavRailButton, UpdateButton};
use crate::components::tab_bar::TabBar;
use crate::components::toast::ToastKind;
use crate::foundation::control::ControlSize;
use crate::foundation::icons::Icon;
use crate::foundation::palette as c;
use crate::foundation::theme::ink;
use crate::foundation::tokens::{radius, space, width};
use crate::primitives::dsl::*;
use crate::primitives::skin;
use crate::primitives::surface::{Look, Surface};

use super::{ShowcaseCallbacks, section_header};

struct VariantSpec {
    id: &'static str,
    label: &'static str,
    variant: ButtonVariant,
    symbol: &'static str,
    lead: Option<Icon>,
}

const VARIANTS: [VariantSpec; 9] = [
    VariantSpec {
        id: "primary",
        label: "Primary",
        variant: ButtonVariant::Primary,
        symbol: "ButtonVariant::Primary",
        lead: None,
    },
    VariantSpec {
        id: "secondary",
        label: "Secondary",
        variant: ButtonVariant::Secondary,
        symbol: "ButtonVariant::Secondary",
        lead: None,
    },
    VariantSpec {
        id: "danger",
        label: "Danger",
        variant: ButtonVariant::Danger,
        symbol: "ButtonVariant::Danger",
        lead: Some(Icon::Trash),
    },
    VariantSpec {
        id: "photon",
        label: "Photon",
        variant: ButtonVariant::Photon,
        symbol: "ButtonVariant::Photon",
        lead: Some(Icon::Sparkle),
    },
    VariantSpec {
        id: "glass",
        label: "Glass",
        variant: ButtonVariant::Glass,
        symbol: "ButtonVariant::Glass",
        lead: None,
    },
    VariantSpec {
        id: "muted",
        label: "Muted",
        variant: ButtonVariant::Muted,
        symbol: "ButtonVariant::Muted",
        lead: None,
    },
    VariantSpec {
        id: "ghost",
        label: "Ghost",
        variant: ButtonVariant::Ghost,
        symbol: "ButtonVariant::Ghost",
        lead: None,
    },
    VariantSpec {
        id: "selected",
        label: "Selected",
        variant: ButtonVariant::Selected,
        symbol: "ButtonVariant::Selected",
        lead: None,
    },
    VariantSpec {
        id: "dashed",
        label: "Dashed",
        variant: ButtonVariant::Dashed,
        symbol: "ButtonVariant::Dashed",
        lead: Some(Icon::Plus),
    },
];

const SIZES: [(&str, &str, ControlSize, Icon, &str); 3] = [
    (
        "sm",
        "Small 36",
        ControlSize::Small,
        Icon::Plus,
        "ControlSize::Small",
    ),
    (
        "md",
        "Medium 40",
        ControlSize::Medium,
        Icon::Sparkle,
        "ControlSize::Medium",
    ),
    (
        "lg",
        "Large 48",
        ControlSize::Large,
        Icon::Bolt,
        "ControlSize::Large",
    ),
];

const ROUNDS: [(&str, ButtonVariant, ControlSize, Icon, &str); 3] = [
    (
        "sm",
        ButtonVariant::Primary,
        ControlSize::Small,
        Icon::Plus,
        "Button::round",
    ),
    (
        "md",
        ButtonVariant::Secondary,
        ControlSize::Medium,
        Icon::Search,
        "Button::round",
    ),
    (
        "lg",
        ButtonVariant::Photon,
        ControlSize::Large,
        Icon::Mic,
        "ButtonVariant::Photon",
    ),
];

const GLASS_BTNS: [(&str, ControlSize, Option<Icon>, &str); 3] = [
    ("sm", ControlSize::Small, None, "Glass 36"),
    ("md", ControlSize::Medium, Some(Icon::Sparkle), "Glass 40"),
    ("lg", ControlSize::Large, Some(Icon::Download), "Glass 48"),
];

const RAIL_ITEMS: [(Icon, &str, u64); 3] = [
    (Icon::Home, "消息", 0),
    (Icon::Apps, "细胞", 3),
    (Icon::Settings, "设置", 0),
];

const GLASS_TOKENS: [&str; 4] = ["LIQUID GLASS", "REFRACTION", "SPECULAR RIM", "CELL-UI GPUI"];

fn copy_click(
    cb: &ShowcaseCallbacks,
    symbol: &'static str,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let on_toast = cb.on_toast.clone();
    move |_, w, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(symbol.to_string()));
        on_toast(ToastKind::Success, format!("已复制 {symbol}").into(), w, cx);
    }
}

fn info_click(
    cb: &ShowcaseCallbacks,
    msg: &'static str,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let on_toast = cb.on_toast.clone();
    move |_, w, cx| on_toast(ToastKind::Info, msg.into(), w, cx)
}

fn surface_tray(cx: &App) -> Surface<Div> {
    vstack_full(space::_14)
        .min_w_0()
        .p_n(space::_20)
        .squircle_look(radius::SURFACE, Look::new().fill(ink(c::MUTED, cx)))
}

fn glass_stage(cx: &App) -> Surface<Div> {
    let spot = |tone, alpha| {
        div()
            .absolute()
            .wh(width::_200, width::_160)
            .bg_tone_alpha(tone, alpha, cx)
            .round_full()
    };
    let backdrop = div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .child(spot(c::AURA_SKY, 0.34).top_0().left_0())
        .child(spot(c::AURA_MINT, 0.24).top_0().right_0())
        .child(spot(c::AURA_PINK, 0.28).bottom_0().right_0())
        .child(
            wrap_row(space::_16).p_n(space::_16).opacity(0.32).children(
                GLASS_TOKENS
                    .into_iter()
                    .map(|t| faint_label(t, style::CAPTION, cx).mono()),
            ),
        );

    div()
        .relative()
        .w_full()
        .min_w_0()
        .p_n(space::_20)
        .child(backdrop)
        .squircle_look(
            radius::SURFACE,
            Look::new()
                .fill(ink(c::WINDOW, cx))
                .border(1.0, skin::hairline(cx))
                .clip(),
        )
}

#[derive(IntoElement)]
struct LiveGlassButtons {
    cb: ShowcaseCallbacks,
}

impl RenderOnce for LiveGlassButtons {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pinned = window.use_keyed_state("ds-btn-pin-toggle", cx, |_, _| true);
        let muted = window.use_keyed_state("ds-glass-tile-mute", cx, |_, _| true);
        let rail = window.use_keyed_state("ds-nav-rail-active", cx, |_, _| 0usize);
        let (is_pinned, is_muted, active_rail) =
            (*pinned.read(cx), *muted.read(cx), *rail.read(cx));

        let (pin_state, on_pin_toast) = (pinned.clone(), self.cb.on_toast.clone());
        let (mute_state, on_mute_toast) = (muted.clone(), self.cb.on_toast.clone());

        let rail_row = hstack(space::_8).children(RAIL_ITEMS.into_iter().enumerate().map(
            |(i, (glyph, text, count))| {
                let (rail_state, on_toast) = (rail.clone(), self.cb.on_toast.clone());
                NavRailButton::new(("ds-btn-rail", i), glyph, text)
                    .active(active_rail == i)
                    .count(count)
                    .on_click(move |_, w, cx| {
                        rail_state.update(cx, |v, cx| {
                            *v = i;
                            cx.notify();
                        });
                        on_toast(
                            ToastKind::Info,
                            format!("NavRailButton · {text}").into(),
                            w,
                            cx,
                        );
                    })
            },
        ));

        let glass_row = wrap_row(space::_12)
            .children(GLASS_BTNS.into_iter().map(|(id, sz, lead, text)| {
                let mut btn = Button::new(ElementId::Name(format!("ds-glass-{id}").into()))
                    .variant(ButtonVariant::Glass)
                    .size(sz)
                    .label(text)
                    .on_click(copy_click(&self.cb, "ButtonVariant::Glass"));
                if let Some(i) = lead {
                    btn = btn.leading(i);
                }
                btn
            }))
            .child(
                Button::new("ds-glass-round")
                    .variant(ButtonVariant::Glass)
                    .size(ControlSize::Medium)
                    .round()
                    .icon(Icon::ArrowUp)
                    .on_click(copy_click(&self.cb, "Button::round")),
            )
            .child(
                Button::new("ds-glass-dis")
                    .variant(ButtonVariant::Glass)
                    .size(ControlSize::Small)
                    .label("禁用")
                    .disabled(true),
            )
            .child(TabBar::glass_button(
                "ds-tb-glass-search",
                Icon::Search,
                copy_click(&self.cb, "TabBar::glass_button"),
                cx,
            ))
            .child(
                TabBar::toggle(
                    "ds-tb-toggle-pin",
                    Icon::Pin,
                    if is_pinned { "已置顶" } else { "置顶" },
                    is_pinned,
                )
                .on_click(move |_, w, cx| {
                    let next = pin_state.update(cx, |v, cx| {
                        *v = !*v;
                        cx.notify();
                        *v
                    });
                    let msg = if next {
                        "TabBar::toggle · 开"
                    } else {
                        "TabBar::toggle · 关"
                    };
                    on_pin_toast(ToastKind::Info, msg.into(), w, cx);
                }),
            )
            .child(
                UpdateButton::new("ds-btn-update", "更新重启")
                    .tooltip_text("点击复制 UpdateButton")
                    .on_click(copy_click(&self.cb, "UpdateButton")),
            );

        let tiles = GlassTileRow::new()
            .justify_start()
            .child(
                GlassTile::new("ds-gt-msg", Icon::Message, "发消息")
                    .on_click(copy_click(&self.cb, "GlassTile")),
            )
            .child(
                GlassTile::new("ds-gt-mute", Icon::BellOff, "静音")
                    .selected(is_muted)
                    .on_click(move |_, w, cx| {
                        let next = mute_state.update(cx, |v, cx| {
                            *v = !*v;
                            cx.notify();
                            *v
                        });
                        let msg = if next {
                            "静音已开启"
                        } else {
                            "静音已关闭"
                        };
                        on_mute_toast(ToastKind::Info, msg.into(), w, cx);
                    }),
            )
            .child(
                GlassTile::new("ds-gt-share", Icon::Share, "分享")
                    .subtitle("12")
                    .on_click(info_click(&self.cb, "分享操作")),
            )
            .child(GlassTile::new("ds-gt-lock", Icon::Lock, "锁定").disabled(true));

        glass_stage(cx).child(
            vstack_full(space::_16).relative().child(glass_row).child(
                row_between_gap(space::_16)
                    .flex_wrap()
                    .child(div().flex_1().min_w_n(width::_240).child(tiles))
                    .child(rail_row),
            ),
        )
    }
}

pub(super) fn render_buttons(cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let media_bar = wrap_row(space::_10)
        .pxy(space::_16, space::_12)
        .squircle_look(radius::CARD, Look::new().fill(ink(c::MEDIA_STAGE, cx)))
        .child(
            Button::new("ds-btn-media-play")
                .variant(ButtonVariant::Media)
                .icon(Icon::PlayFill)
                .on_click(copy_click(cb, "ButtonVariant::Media")),
        )
        .child(
            Button::new("ds-btn-media-pause")
                .variant(ButtonVariant::Media)
                .icon(Icon::PauseFill)
                .pressed(true)
                .on_click(info_click(cb, "Media · pressed")),
        )
        .child(
            Button::new("ds-btn-media-rate")
                .variant(ButtonVariant::Media)
                .label("1.25x")
                .on_click(info_click(cb, "Media · 1.25x")),
        )
        .child(
            Button::new("ds-btn-media-dis")
                .variant(ButtonVariant::Media)
                .icon(Icon::Fullscreen)
                .disabled(true),
        );

    let variant_row = wrap_row(space::_10).children(VARIANTS.into_iter().map(|spec| {
        let mut btn = Button::new(ElementId::Name(format!("ds-btn-{}", spec.id).into()))
            .variant(spec.variant)
            .size(ControlSize::Medium)
            .label(spec.label)
            .on_click(copy_click(cb, spec.symbol));
        if let Some(i) = spec.lead {
            btn = btn.leading(i);
        }
        btn
    }));

    let icon_and_media = wrap_row(space::_12)
        .child(
            Button::new("ds-btn-icon-var")
                .variant(ButtonVariant::Icon)
                .icon(Icon::Plus)
                .on_click(copy_click(cb, "ButtonVariant::Icon")),
        )
        .child(
            TabBar::button("ds-btn-tb-search", Icon::Search)
                .on_click(copy_click(cb, "TabBar::button")),
        )
        .child(
            TabBar::button("ds-btn-tb-more", Icon::More)
                .pressed(true)
                .on_click(info_click(cb, "Icon · pressed")),
        )
        .child(media_bar);

    let size_row = wrap_row(space::_10)
        .children(SIZES.into_iter().map(|(id, text, sz, glyph, sym)| {
            Button::new(ElementId::Name(format!("ds-btn-{id}").into()))
                .variant(ButtonVariant::Primary)
                .size(sz)
                .leading(glyph)
                .label(text)
                .on_click(copy_click(cb, sym))
        }))
        .child(
            Button::new("ds-btn-dis-pri")
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Medium)
                .label("禁用")
                .disabled(true),
        )
        .child(
            Button::new("ds-btn-dis-sec")
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Medium)
                .label("次禁用")
                .disabled(true),
        );

    let round_row = wrap_row(space::_10)
        .children(ROUNDS.into_iter().map(|(id, var, sz, glyph, sym)| {
            Button::new(ElementId::Name(format!("ds-btn-round-{id}").into()))
                .variant(var)
                .size(sz)
                .round()
                .icon(glyph)
                .on_click(copy_click(cb, sym))
        }))
        .child(
            Button::new("ds-btn-sq")
                .variant(ButtonVariant::Secondary)
                .square()
                .icon(Icon::Settings)
                .on_click(copy_click(cb, "Button::square")),
        );

    vstack_full(space::_24)
        .child(section_header(
            "btn-variants",
            "胶囊按钮变体（11 变体）",
            "ButtonVariant",
            cb.on_toast.clone(),
            cx,
        ))
        .child(surface_tray(cx).child(variant_row).child(icon_and_media))
        .child(section_header(
            "btn-sizes",
            "尺寸档 · 正圆 · 禁用态",
            "ControlSize",
            cb.on_toast.clone(),
            cx,
        ))
        .child(surface_tray(cx).child(size_row).child(round_row))
        .child(section_header(
            "btn-glass",
            "液态玻璃与导航钮",
            "GlassTile",
            cb.on_toast.clone(),
            cx,
        ))
        .child(LiveGlassButtons { cb: cb.clone() })
}
