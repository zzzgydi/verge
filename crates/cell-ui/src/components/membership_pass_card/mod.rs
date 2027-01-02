// [INPUT]: 依赖 gpui-kit（div、canvas、fill、linear_gradient、linear_color_stop、px、point、App、Bounds、ElementId、Hsla、IntoElement、RenderOnce、SharedString、Window），components::{button::{ButtonVariant, OnClick}, plan_coin::PlanCoinTone}, foundation::{palette, theme::{ink, ink_alpha, is_dark, mix}, tokens::{radius, space}}, primitives::{dsl, paint, picture::Picture, surface::Look}, 同级 deck、path、stubs。
// [OUTPUT]: 提供 MembershipPassCard、MembershipPassDeck、MembershipPassBackdrop、MembershipPassDensity、MembershipPassRegisterRow 与 MembershipPassCta。
// [POS]: components 层的三联打孔编辑体会员订阅通行证原语：单条连续曲率超椭圆闭合打孔纸票，与 MembershipPassDeck 全景画布共用严格齐平的凹口水平轴。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

pub mod deck;
pub mod path;
mod stubs;

pub use deck::MembershipPassDeck;

use gpui_kit::*;

use crate::components::button::{ButtonVariant, OnClick};
use crate::components::plan_coin::PlanCoinTone;
use crate::foundation::palette as c;
use crate::foundation::theme::{ink, ink_alpha, is_dark, mix};
use crate::foundation::tokens::{radius, space};
use crate::primitives::dsl::*;
use crate::primitives::paint;
use crate::primitives::picture::Picture;
use crate::primitives::surface::Look;

use path::{PassSheetGeometry, build_pass_sheet_outline};
use stubs::{build_stub1, build_stub2, build_stub3};

/// 四档并排 Grid 密度下的固定票根高度与凹口中轴（保证四卡 01→02 与 02→03 凹口水平线毫米级齐平）
pub(crate) const GRID_STUB_1_H: f32 = 148.0;
pub(crate) const GRID_STUB_2_H: f32 = 178.0;
pub(crate) const GRID_SEAM_H: f32 = 18.0;
pub(crate) const GRID_SEAM_1_Y: f32 = GRID_STUB_1_H + GRID_SEAM_H * 0.5;
pub(crate) const GRID_SEAM_2_Y: f32 = GRID_STUB_1_H + GRID_SEAM_H + GRID_STUB_2_H + GRID_SEAM_H * 0.5;

const FEATURED_STUB_1_H: f32 = 176.0;
const FEATURED_STUB_2_H: f32 = 200.0;
const FEATURED_SEAM_H: f32 = 22.0;
const FEATURED_SEAM_1_Y: f32 = FEATURED_STUB_1_H + FEATURED_SEAM_H * 0.5;
const FEATURED_SEAM_2_Y: f32 = FEATURED_STUB_1_H + FEATURED_SEAM_H + FEATURED_STUB_2_H + FEATURED_SEAM_H * 0.5;

/// 单卡独立渲染时的四档矿物背景色域
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MembershipPassBackdrop {
    Plus,
    #[default]
    Pro,
    Super,
    Ultra,
}

/// 票面密度：Featured（单/双卡展台）| Grid（四列并排订阅卡）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MembershipPassDensity {
    #[default]
    Featured,
    Grid,
}

/// 细线 PLAN REGISTER 账表的一行真实权益
#[derive(Clone, Debug)]
pub struct MembershipPassRegisterRow {
    pub code: SharedString,
    pub capability: SharedString,
    pub tier_tag: SharedString,
}

/// 票底行动按钮描述
#[derive(Clone)]
pub struct MembershipPassCta {
    pub id: ElementId,
    pub label: SharedString,
    pub variant: ButtonVariant,
    pub disabled: bool,
    pub on_click: Option<OnClick>,
}

/// 三联打孔编辑体会员通行证（可独立渲染，或嵌入 MembershipPassDeck 全景画布）
#[derive(IntoElement)]
pub struct MembershipPassCard {
    serial: SharedString,
    tier_name: SharedString,
    tone: PlanCoinTone,
    backdrop: Option<MembershipPassBackdrop>,
    embedded: bool,
    headline_main: SharedString,
    price_usd: u32,
    strike_price_usd: Option<u32>,
    billing_label: SharedString,
    member_handle: SharedString,
    member_name: Option<SharedString>,
    member_photo: Option<Picture>,
    capacity_label: SharedString,
    capacity_filled: usize,
    capacity_total: usize,
    capacity_readout: SharedString,
    capability_tags: Vec<SharedString>,
    register_title: SharedString,
    register_note: Option<SharedString>,
    register_rows: Vec<MembershipPassRegisterRow>,
    footer_mark: SharedString,
    density: MembershipPassDensity,
    is_current: bool,
    cta: Option<MembershipPassCta>,
}

impl MembershipPassCard {
    /// 以序列号、档位名、语义色与顶标造一张通行证
    pub fn new(
        serial: impl Into<SharedString>,
        tier_name: impl Into<SharedString>,
        tone: PlanCoinTone,
        headline_main: impl Into<SharedString>,
    ) -> Self {
        let tier: SharedString = tier_name.into();
        let footer: SharedString = format!("CELL {}", tier.to_uppercase()).into();
        Self {
            serial: serial.into(),
            tier_name: tier,
            tone,
            backdrop: None,
            embedded: false,
            headline_main: headline_main.into(),
            price_usd: 0,
            strike_price_usd: None,
            billing_label: SharedString::default(),
            member_handle: "@cell".into(),
            member_name: None,
            member_photo: None,
            capacity_label: SharedString::default(),
            capacity_filled: 0,
            capacity_total: 12,
            capacity_readout: SharedString::default(),
            capability_tags: Vec::new(),
            register_title: "PLAN REGISTER".into(),
            register_note: None,
            register_rows: Vec::new(),
            footer_mark: footer,
            density: MembershipPassDensity::Featured,
            is_current: false,
            cta: None,
        }
    }

    pub fn backdrop(mut self, b: MembershipPassBackdrop) -> Self {
        self.backdrop = Some(b);
        self
    }

    pub fn embedded(mut self, e: bool) -> Self {
        self.embedded = e;
        self
    }

    pub fn density(mut self, d: MembershipPassDensity) -> Self {
        self.density = d;
        self
    }

    pub fn is_current(mut self, c: bool) -> Self {
        self.is_current = c;
        self
    }

    pub fn pricing(
        mut self,
        price_usd: u32,
        strike_price_usd: Option<u32>,
        billing_label: impl Into<SharedString>,
    ) -> Self {
        self.price_usd = price_usd;
        self.strike_price_usd = strike_price_usd;
        self.billing_label = billing_label.into();
        self
    }

    pub fn member(
        mut self,
        handle: impl Into<SharedString>,
        name: Option<SharedString>,
        photo: Option<Picture>,
    ) -> Self {
        self.member_handle = handle.into();
        self.member_name = name;
        self.member_photo = photo;
        self
    }

    pub fn capacity(
        mut self,
        label: impl Into<SharedString>,
        filled: usize,
        total: usize,
        readout: impl Into<SharedString>,
    ) -> Self {
        self.capacity_label = label.into();
        self.capacity_filled = filled;
        self.capacity_total = total.max(1);
        self.capacity_readout = readout.into();
        self
    }

    pub fn capability_tags(mut self, tags: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.capability_tags = tags.into_iter().map(Into::into).collect();
        self
    }

    pub fn register(
        mut self,
        title: impl Into<SharedString>,
        note: Option<SharedString>,
        rows: Vec<MembershipPassRegisterRow>,
    ) -> Self {
        self.register_title = title.into();
        self.register_note = note;
        self.register_rows = rows;
        self
    }

    pub fn footer_mark(mut self, mark: impl Into<SharedString>) -> Self {
        self.footer_mark = mark.into();
        self
    }

    pub fn cta(mut self, cta: MembershipPassCta) -> Self {
        self.cta = Some(cta);
        self
    }
}

fn tone_accent(tone: PlanCoinTone, cx: &App) -> Hsla {
    match tone {
        PlanCoinTone::Azure => ink(c::AZURE, cx),
        PlanCoinTone::Sol => mix(ink(c::SOL, cx), ink(c::EXCITE, cx), 0.52),
        PlanCoinTone::Neon => ink(c::NEON, cx),
    }
}

impl RenderOnce for MembershipPassCard {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let is_grid = self.density == MembershipPassDensity::Grid;
        let dark = is_dark(cx);
        let accent = tone_accent(self.tone, cx);
        let sheet_bg = if dark {
            mix(ink(c::CARD, cx), ink(c::STORY_BASE, cx), 0.05)
        } else {
            mix(ink(c::CARD, cx), ink(c::AURA_GOLD, cx), 0.03)
        };
        let sheet_shadow = ink_alpha(c::SCRIM, if dark { 0.34 } else { 0.12 }, cx);
        let sheet_edge = ink_alpha(
            if dark { c::INVERSE } else { c::SCRIM },
            if dark { 0.12 } else { 0.06 },
            cx,
        );

        let (stub1_h, stub2_h, seam_h, seam1_y, seam2_y) = if is_grid {
            (GRID_STUB_1_H, GRID_STUB_2_H, GRID_SEAM_H, GRID_SEAM_1_Y, GRID_SEAM_2_Y)
        } else {
            (FEATURED_STUB_1_H, FEATURED_STUB_2_H, FEATURED_SEAM_H, FEATURED_SEAM_1_Y, FEATURED_SEAM_2_Y)
        };
        let (outer_r, notch_r, notch_depth, notch_gap) = if is_grid {
            (14.0, 8.0, 14.0, 4.0)
        } else {
            (18.0, 11.0, 19.0, 5.0)
        };
        let pad_x = if is_grid { space::_16 } else { space::_24 };
        let pad_y = if is_grid { space::_16 } else { space::_20 };

        let sheet_canvas = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                if w <= 4.0 || h <= 4.0 {
                    return;
                }
                let outline = build_pass_sheet_outline(PassSheetGeometry {
                    width: w,
                    height: h,
                    seams: &[seam1_y, seam2_y],
                    outer_radius: outer_r,
                    notch_radius: notch_r,
                    notch_depth,
                    notch_gap,
                });
                let shadow_bounds = Bounds::new(
                    point(bounds.origin.x, bounds.origin.y + px(2.0)),
                    bounds.size,
                );
                paint::fill(window, shadow_bounds, &outline, sheet_shadow, false);
                paint::fill(window, bounds, &outline, sheet_bg, false);
                paint::stroke(window, bounds, &outline, 1.0, sheet_edge);
            },
        )
        .absolute()
        .size_full();

        let stub1 = build_stub1(
            is_grid,
            stub1_h,
            pad_x,
            pad_y,
            accent,
            self.tone,
            self.headline_main,
            self.is_current,
            &self.serial,
            self.tier_name,
            self.price_usd,
            self.strike_price_usd,
            self.billing_label,
            cx,
        );
        let stub2 = build_stub2(
            is_grid,
            stub2_h,
            pad_x,
            pad_y,
            accent,
            sheet_bg,
            self.tone,
            self.member_handle,
            self.member_name,
            self.member_photo,
            self.capacity_label,
            self.capacity_filled,
            self.capacity_total,
            self.capacity_readout,
            &self.capability_tags,
            cx,
        );
        let stub3 = build_stub3(
            is_grid,
            pad_x,
            pad_y,
            accent,
            self.register_title,
            self.register_note,
            self.register_rows,
            self.footer_mark,
            self.serial,
            self.cta,
            cx,
        );

        let sheet = grow_col()
            .relative()
            .h_full()
            .fg(cx)
            .child(sheet_canvas)
            .child(stub1)
            .child(div().h_n(seam_h).fixed_box())
            .child(stub2)
            .child(div().h_n(seam_h).fixed_box())
            .child(stub3);

        if self.embedded {
            return sheet.into_any_element();
        }

        let backdrop = self.backdrop.unwrap_or(match self.tone {
            PlanCoinTone::Neon => MembershipPassBackdrop::Ultra,
            PlanCoinTone::Sol => MembershipPassBackdrop::Super,
            PlanCoinTone::Azure => MembershipPassBackdrop::Pro,
        });
        let (top_bg, bot_bg) = deck::standalone_gradient(backdrop, cx);
        let stage_bg = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                window.paint_quad(gpui_kit::fill(
                    bounds,
                    linear_gradient(
                        172.0,
                        linear_color_stop(top_bg, 0.0),
                        linear_color_stop(bot_bg, 1.0),
                    ),
                ));
            },
        )
        .absolute()
        .size_full();

        col()
            .relative()
            .p_n(space::_24)
            .squircle_look(radius::SURFACE, Look::new().clip())
            .child(stage_bg)
            .child(sheet)
            .into_any_element()
    }
}
