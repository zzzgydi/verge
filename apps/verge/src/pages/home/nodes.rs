use super::*;
use crate::appearance;
use crate::domain::{
    ProxySnapshot, TailscaleOutboundMode, TailscaleSettings, tailscale_outbound_mode,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};

const PILLAR_HALO_WIDTH: f32 = 18.0;
const PILLAR_IDLE_WIDTH: f32 = 12.0;
const PILLAR_ACTIVE_WIDTH: f32 = 14.0;
const PILLAR_OUTER_INSET: f32 = 2.0;
const PILLAR_SEGMENT_JOINT_RADIUS: f32 = 1.0;
const GRADIENT_BAR_HEIGHT: f32 = 10.0;
const TIER_TRACK_HEIGHT: f32 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PillarGeometry {
    pub(crate) halo_width: f32,
    pub(crate) halo_radius: f32,
    pub(crate) capsule_width: f32,
    pub(crate) capsule_radius: f32,
    pub(crate) inner_width: f32,
    pub(crate) inner_radius: f32,
}

pub(crate) fn pillar_geometry(highlight_t: f32) -> PillarGeometry {
    let t = highlight_t.clamp(0.0, 1.0);
    let capsule_width = PILLAR_IDLE_WIDTH + (PILLAR_ACTIVE_WIDTH - PILLAR_IDLE_WIDTH) * t;
    let inner_width = capsule_width - PILLAR_OUTER_INSET * 2.0;
    PillarGeometry {
        halo_width: PILLAR_HALO_WIDTH,
        halo_radius: PILLAR_HALO_WIDTH / 2.0,
        capsule_width,
        capsule_radius: capsule_width / 2.0,
        inner_width,
        inner_radius: inner_width / 2.0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SegmentRadii {
    pub(crate) start: f32,
    pub(crate) end: f32,
    pub(crate) min_extent: f32,
}

pub(crate) fn vertical_segment_radii(
    index: usize,
    count: usize,
    inner_radius: f32,
) -> SegmentRadii {
    let is_first = index == 0;
    let is_last = index + 1 == count;
    let joint = PILLAR_SEGMENT_JOINT_RADIUS.min(inner_radius);
    let endcap_min = inner_radius * 2.0;
    match (is_first, is_last) {
        (true, true) => SegmentRadii {
            start: inner_radius,
            end: inner_radius,
            min_extent: endcap_min,
        },
        (true, false) => SegmentRadii {
            start: inner_radius,
            end: joint,
            min_extent: endcap_min,
        },
        (false, true) => SegmentRadii {
            start: joint,
            end: inner_radius,
            min_extent: endcap_min,
        },
        (false, false) => SegmentRadii {
            start: joint,
            end: joint,
            min_extent: 4.0,
        },
    }
}

pub(crate) fn horizontal_segment_radii(
    index: usize,
    count: usize,
    bar_radius: f32,
) -> SegmentRadii {
    let is_first = index == 0;
    let is_last = index + 1 == count;
    let joint = PILLAR_SEGMENT_JOINT_RADIUS.min(bar_radius);
    let endcap_min = bar_radius * 2.0;
    match (is_first, is_last) {
        (true, true) => SegmentRadii {
            start: bar_radius,
            end: bar_radius,
            min_extent: endcap_min,
        },
        (true, false) => SegmentRadii {
            start: bar_radius,
            end: joint,
            min_extent: endcap_min,
        },
        (false, true) => SegmentRadii {
            start: joint,
            end: bar_radius,
            min_extent: endcap_min,
        },
        (false, false) => SegmentRadii {
            start: joint,
            end: joint,
            min_extent: 6.0,
        },
    }
}

pub(crate) fn lerp_hsla(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    let a = from.to_rgb();
    let b = to.to_rgb();
    Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
    .into()
}

pub(crate) fn scale_shadows(shadows: Vec<BoxShadow>, factor: f32) -> Vec<BoxShadow> {
    let factor = factor.clamp(0.0, 1.0);
    shadows
        .into_iter()
        .map(|mut shadow| {
            shadow.color = shadow.color.opacity(factor);
            shadow
        })
        .collect()
}

struct CachedNodeSummary {
    snapshot: Weak<ProxySnapshot>,
    proxy_revision: u64,
    delays: usize,
    errors: usize,
    tailscale_has_exit: Option<bool>,
    summary: NodeSummary,
}

#[derive(Default)]
pub(super) struct NodeSummaryCache(RefCell<Option<CachedNodeSummary>>);

impl NodeSummaryCache {
    pub(super) fn get(&self, state: &crate::ui::UiState) -> NodeSummary {
        let tailscale = state.tailscale_settings();
        let tailscale_has_exit = tailscale
            .filter(|s| s.enabled)
            .map(|s| s.exit_node.is_some());
        // Probe results bump proxy_revision. Starting a retry can also clear an error.
        if let Some(cached) = self.0.borrow().as_ref()
            && cached.snapshot.as_ptr() == Arc::as_ptr(&state.proxies)
            && cached.proxy_revision == state.proxy_revision
            && cached.delays == state.delays.len()
            && cached.errors == state.delay_errors.len()
            && cached.tailscale_has_exit == tailscale_has_exit
        {
            return cached.summary;
        }
        let summary = NodeSummary::from_snapshot(
            &state.proxies,
            &state.delays,
            &state.delay_errors,
            tailscale,
        );
        self.0.replace(Some(CachedNodeSummary {
            snapshot: Arc::downgrade(&state.proxies),
            proxy_revision: state.proxy_revision,
            delays: state.delays.len(),
            errors: state.delay_errors.len(),
            tailscale_has_exit,
            summary,
        }));
        summary
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NodeSummary {
    pub(crate) low: usize,
    pub(crate) slow: usize,
    pub(crate) high: usize,
    pub(crate) failed: usize,
    pub(crate) untested: usize,
}

fn is_non_node_kind(kind: &str) -> bool {
    [
        "direct",
        "reject",
        "rejectdrop",
        "pass",
        "dns",
        "compatible",
        "selector",
        "urltest",
        "fallback",
        "loadbalance",
        "relay",
    ]
    .iter()
    .any(|non_node| kind.eq_ignore_ascii_case(non_node))
}

pub(crate) fn testable_node_names(
    snapshot: &ProxySnapshot,
    tailscale: Option<&TailscaleSettings>,
) -> Vec<String> {
    let groups: HashSet<_> = snapshot.groups.iter().map(|group| &group.name).collect();
    snapshot
        .proxies
        .iter()
        .filter(|(name, node)| {
            !node.hidden
                && !groups.contains(name)
                && !is_non_node_kind(&node.kind)
                && tailscale_outbound_mode(name, node, tailscale)
                    != TailscaleOutboundMode::TailnetOnly
        })
        .map(|(name, _)| name.clone())
        .collect()
}

impl NodeSummary {
    fn record(&mut self, delay: Option<u32>) {
        use appearance::DelayTier;
        match delay.map(appearance::delay_tier) {
            Some(DelayTier::Failed) => self.failed += 1,
            Some(DelayTier::Low) => self.low += 1,
            Some(DelayTier::Slow) => self.slow += 1,
            Some(DelayTier::High) => self.high += 1,
            None => self.untested += 1,
        }
    }

    pub(crate) fn tiers(&self, cx: &App) -> [(&'static str, usize, Hsla); 5] {
        [
            ("home.nodes_low", self.low, ink(c::SUCCESS, cx)),
            ("home.nodes_slow", self.slow, ink(c::WARNING, cx)),
            ("home.nodes_high", self.high, ink(c::PRIMARY, cx)),
            ("home.nodes_failed", self.failed, ink(c::DESTRUCTIVE, cx)),
            ("home.nodes_untested", self.untested, ink(c::GLYPH_OFF, cx)),
        ]
    }

    pub(super) fn from_snapshot(
        snapshot: &ProxySnapshot,
        delays: &HashMap<String, u32>,
        errors: &HashMap<String, crate::domain::AppError>,
        tailscale: Option<&TailscaleSettings>,
    ) -> Self {
        let groups: HashSet<_> = snapshot.groups.iter().map(|group| &group.name).collect();
        let mut summary = Self::default();
        for (name, node) in &snapshot.proxies {
            if node.hidden
                || groups.contains(name)
                || is_non_node_kind(&node.kind)
                || tailscale_outbound_mode(name, node, tailscale)
                    == TailscaleOutboundMode::TailnetOnly
            {
                continue;
            }
            let delay = if errors.contains_key(name) {
                Some(0)
            } else {
                delays.get(name).copied().or(node.delay)
            };
            summary.record(delay);
        }
        summary
    }

    pub(crate) fn from_group(
        snapshot: &ProxySnapshot,
        group_index: usize,
        delays: &HashMap<String, u32>,
        errors: &HashMap<String, crate::domain::AppError>,
        tailscale: Option<&TailscaleSettings>,
    ) -> Self {
        let Some(entry) = snapshot.groups.get(group_index) else {
            return Self::default();
        };
        let groups: HashSet<&str> = snapshot.groups.iter().map(|g| g.name.as_str()).collect();
        let mut seen: HashSet<&str> = HashSet::with_capacity(entry.members.len());
        let mut summary = Self::default();
        for member in &entry.members {
            if !seen.insert(member.as_str()) {
                continue;
            }
            let Some(node) = snapshot.proxies.get(member) else {
                continue;
            };
            if node.hidden
                || groups.contains(member.as_str())
                || is_non_node_kind(&node.kind)
                || tailscale_outbound_mode(member, node, tailscale)
                    == TailscaleOutboundMode::TailnetOnly
            {
                continue;
            }
            let delay = if errors.contains_key(member) {
                Some(0)
            } else {
                delays.get(member).copied().or(node.delay)
            };
            summary.record(delay);
        }
        summary
    }

    pub(crate) fn total(&self) -> usize {
        self.low + self.slow + self.high + self.failed + self.untested
    }

    pub(crate) fn percent(&self, count: usize) -> usize {
        let total = self.total();
        (count * 100 + total / 2).checked_div(total).unwrap_or(0)
    }
}

pub(super) fn render_pillar(
    view: &MainView,
    summary: &NodeSummary,
    batch_state: &BatchTestState,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let lang = view.lang();
    let total = summary.total();
    let pinned = view.home_overlay.is_pinned(HomePopoverKind::Latency);
    let highlight_t = view.home_overlay.pillar_highlight();
    let popover_frame = view.home_overlay.popover_frame(HomePopoverKind::Latency);
    let geom = pillar_geometry(highlight_t);
    let active_segments: Vec<_> = summary
        .tiers(cx)
        .into_iter()
        .filter(|(_, count, _)| *count > 0)
        .map(|(_, count, color)| (count, color))
        .collect();
    let seg_count = active_segments.len();
    let idle_border = ink(c::HAIRLINE_SUBTLE, cx);
    let active_border = ink_alpha(c::PRIMARY, if is_dark(cx) { 0.46 } else { 0.44 }, cx);

    let bounds_cell = view.home_overlay.trigger_bounds(HomePopoverKind::Latency);
    let bounds_tracker = canvas(
        |_, _, _| (),
        move |bounds, _, _, _| {
            bounds_cell.set(Some(bounds));
        },
    )
    .absolute()
    .size_full();

    let capsule =
        v_flex()
            .debug_selector(|| "home-latency-capsule".into())
            .w(px(geom.capsule_width))
            .h_full()
            .p_n(space::_2)
            .rounded(px(geom.capsule_radius))
            .bg_muted(cx)
            .border_1()
            .border_color(lerp_hsla(idle_border, active_border, highlight_t))
            .gap_n(space::_2)
            .when(total > 0 && seg_count > 0, |bar| {
                bar.children(active_segments.into_iter().enumerate().map(
                    |(index, (count, color))| {
                        let radii = vertical_segment_radii(index, seg_count, geom.inner_radius);
                        div()
                            .when(index == 0, |seg| {
                                seg.debug_selector(|| "home-latency-segment-first".into())
                            })
                            .when(index + 1 == seg_count && index > 0, |seg| {
                                seg.debug_selector(|| "home-latency-segment-last".into())
                            })
                            .w_full()
                            .flex_grow(count as f32)
                            .min_h(px(radii.min_extent))
                            .rounded_t(px(radii.start))
                            .rounded_b(px(radii.end))
                            .bg(color)
                    },
                ))
            });

    let halo_base = div()
        .w(px(geom.halo_width))
        .h_full()
        .p_n(space::_2)
        .flex()
        .items_center()
        .justify_center()
        .child(capsule);
    let halo = if highlight_t > 0.001 {
        halo_base
            .squircle_look(
                geom.halo_radius,
                Look::new()
                    .fill(ink_alpha(c::ACCENT, highlight_t, cx))
                    .shadows(skin::shadows_at(skin::raised(cx), highlight_t)),
            )
            .into_any_element()
    } else {
        halo_base.into_any_element()
    };

    div()
        .id("home-latency-pillar")
        .debug_selector(|| "home-latency-pillar".into())
        .relative()
        .flex()
        .flex_1()
        .min_h(px(72.))
        .w_full()
        .py_n(space::_2)
        .items_center()
        .justify_center()
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(tr(lang, "home.latency_gradient"))
        .on_hover(cx.listener(|this, hovered, window, cx| {
            if window.is_window_active() {
                this.home_overlay
                    .set_trigger_hovered(HomePopoverKind::Latency, *hovered, cx);
            }
        }))
        .on_click(cx.listener(|this, _, _, cx| {
            this.home_overlay.toggle_pin(HomePopoverKind::Latency, cx);
        }))
        .child(bounds_tracker)
        .child(halo)
        .when(popover_frame.mounted, |slot| {
            slot.child(
                div().absolute().top_0().left_0().size_0().child(
                    deferred(
                        anchored()
                            .anchor(Anchor::TopRight)
                            .offset(point(px(4.), px(0.)))
                            .snap_to_window_with_margin(Edges::all(px(12.)))
                            .child(render_popover(
                                view,
                                summary,
                                batch_state,
                                pinned,
                                popover_frame,
                                cx,
                            )),
                    )
                    .with_priority(view.home_overlay.popover_priority(HomePopoverKind::Latency)),
                ),
            )
        })
}

fn render_popover(
    view: &MainView,
    summary: &NodeSummary,
    batch_state: &BatchTestState,
    pinned: bool,
    popover_frame: PopoverFrame,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let lang = view.lang();
    let dark = is_dark(cx);
    let total = summary.total();
    let tiers = summary.tiers(cx);

    let active_tiers: Vec<(usize, Hsla)> = tiers
        .iter()
        .filter(|(_, count, _)| *count > 0)
        .map(|(_, count, color)| (*count, *color))
        .collect();
    let active_tier_count = active_tiers.len();
    let bar_radius = GRADIENT_BAR_HEIGHT / 2.0;
    let gradient_bar = h_flex()
        .debug_selector(|| "home-latency-gradient-bar".into())
        .w_full()
        .h(px(GRADIENT_BAR_HEIGHT))
        .rounded(px(bar_radius))
        .bg_muted(cx)
        .gap_n(space::_2)
        .when(total > 0 && active_tier_count > 0, |bar| {
            bar.children(
                active_tiers
                    .into_iter()
                    .enumerate()
                    .map(|(index, (count, color))| {
                        let radii = horizontal_segment_radii(index, active_tier_count, bar_radius);
                        let fill = linear_gradient(
                            90.,
                            linear_color_stop(color, 0.),
                            linear_color_stop(color.opacity(if dark { 0.82 } else { 0.78 }), 1.),
                        );
                        div()
                            .h_full()
                            .flex_grow(count as f32)
                            .min_w(px(radii.min_extent))
                            .rounded_l(px(radii.start))
                            .rounded_r(px(radii.end))
                            .bg(fill)
                    }),
            )
        });

    let tier_rows =
        v_flex()
            .gap_n(space::_8)
            .children(tiers.into_iter().map(|(label_key, count, color)| {
                let pct = summary.percent(count);
                let fraction = if total == 0 {
                    0.0
                } else {
                    count as f32 / total as f32
                };
                v_flex()
                    .gap_n(space::_4)
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap_n(space::_8)
                            .type_style(style::LABEL)
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .items_center()
                                    .gap_n(space::_6)
                                    .child(
                                        div()
                                            .size(px(7.))
                                            .flex_shrink_0()
                                            .rounded(px(3.5))
                                            .bg(color),
                                    )
                                    .child(cell_bridge::fade_text(
                                        tr(lang, label_key),
                                        style::LABEL,
                                        false,
                                        ink(c::MUTED_FOREGROUND, cx),
                                        cx,
                                    )),
                            )
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap_n(space::_8)
                                    .child(
                                        div()
                                            .type_style(style::LABEL.tabular())
                                            .fg(cx)
                                            .child(count.to_string()),
                                    )
                                    .child(
                                        div()
                                            .w_n(32.)
                                            .text_right()
                                            .type_style(style::LABEL.tabular())
                                            .muted_fg(cx)
                                            .child(format!("{pct}%")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(TIER_TRACK_HEIGHT))
                            .rounded(px(TIER_TRACK_HEIGHT / 2.0))
                            .bg_muted(cx)
                            .when(count > 0, |track| {
                                track.child(
                                    div()
                                        .h_full()
                                        .w(relative(fraction))
                                        .min_w(px(TIER_TRACK_HEIGHT))
                                        .rounded(px(TIER_TRACK_HEIGHT / 2.0))
                                        .bg(color),
                                )
                            }),
                    )
            }));

    let test_all_button = render_popover_test_all_button(view, batch_state, cx);
    let trigger_bounds = view.home_overlay.trigger_bounds(HomePopoverKind::Latency);
    let allows_hover = view
        .home_overlay
        .allows_popover_hover(HomePopoverKind::Latency);
    let glyph_fg = ink(c::GLYPH, cx);
    let fg_ink = ink(c::FOREGROUND, cx);
    let muted_fg = ink(c::MUTED_FOREGROUND, cx);
    let card_tone = ink(c::CARD, cx);
    let view_nodes_btn = click_row("home-view-nodes", space::_4)
        .debug_selector(|| "home-view-nodes".into())
        .h_n(24.)
        .px_n(space::_6)
        .type_style(style::LABEL)
        .muted_fg(cx)
        .aria_label(tr(lang, "proxies.title"))
        .tooltip(tip(tr(lang, "proxies.title")))
        .child(cell_bridge::fade_text(
            tr(lang, "home.all_proxies"),
            style::LABEL,
            false,
            muted_fg,
            cx,
        ))
        .child(Icon::ChevronRight.el(I::XS, glyph_fg))
        .on_click(cx.listener(|this, _, _, cx| {
            this.home_overlay.dismiss_all();
            this.navigate(Page::Proxies, cx);
        }))
        .capsule_look(
            Look::new()
                .hover(ink(c::ACCENT, cx))
                .press(ink(c::ACCENT_PRESSED, cx)),
        );
    let close_view = cx.entity().downgrade();

    // Transparent right hover bridge overlaps the rail edge so moving the pointer
    // from the vertical pillar onto the popover never triggers an accidental leave.
    div()
        .id("home-latency-popover-bridge")
        .pr_n(space::_12)
        .when(allows_hover, |bridge| {
            bridge.on_hover(cx.listener(|this, hovered, window, cx| {
                if window.is_window_active() {
                    this.home_overlay
                        .set_popover_hovered(HomePopoverKind::Latency, *hovered, cx);
                }
            }))
        })
        .on_mouse_down_out(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
            if this.home_overlay.active() == Some(HomePopoverKind::Latency)
                && !trigger_bounds
                    .get()
                    .is_some_and(|bounds| bounds.contains(&event.position))
                && this.home_overlay.close_animated(cx)
            {
                cx.notify();
            }
        }))
        .child(
            v_flex()
                .id("home-latency-popover")
                .debug_selector(|| "home-latency-popover".into())
                .relative()
                .left(px(popover_frame.slide_x_px))
                .opacity(popover_frame.opacity)
                .w_n(308.)
                .px_n(0.)
                .py_n(space::_14)
                .gap_n(space::_10)
                .squircle_look(radius::CARD, skin::floating(cx))
                .child(
                    h_flex()
                        .px_n(space::_14)
                        .items_center()
                        .justify_between()
                        .gap_n(space::_8)
                        .child(
                            h_flex()
                                .min_w_0()
                                .items_center()
                                .gap_n(space::_6)
                                .child(cell_bridge::fade_text(
                                    tr(lang, "home.latency_gradient"),
                                    style::BASE,
                                    false,
                                    fg_ink,
                                    cx,
                                ))
                                .child(
                                    Badge::new(total.to_string()).variant(BadgeVariant::Secondary),
                                ),
                        )
                        .child(view_nodes_btn),
                )
                .child(div().w_full().px_n(space::_14).child(gradient_bar))
                .child(
                    div()
                        .relative()
                        .w_full()
                        .min_h_0()
                        .overflow_hidden()
                        .child(super::ScrollEdgeOverlay::list_rims(
                            tier_rows
                                .id("home-latency-tiers")
                                .w_full()
                                .max_h(px(240.))
                                .overflow_y_scroll()
                                .track_scroll(&view.home_overlay.latency_scroll)
                                .px_n(space::_14),
                            view.home_overlay.latency_scroll.clone(),
                            card_tone,
                        )),
                )
                .child(cell_bridge::cell_list_divider(cx))
                .child(
                    h_flex()
                        .px_n(space::_14)
                        .items_center()
                        .justify_between()
                        .gap_n(space::_8)
                        .child(test_all_button)
                        .when(pinned, |row| {
                            row.child(
                                div()
                                    .debug_selector(|| "home-latency-close".into())
                                    .child(
                                        Button::new("home-latency-close")
                                            .variant(ButtonVariant::Ghost)
                                            .size(ControlSize::Small)
                                            .label(tr(lang, "home.collapse"))
                                            .on_click(move |_, _, cx| {
                                                if let Some(view) = close_view.upgrade() {
                                                    view.update(cx, |this, cx| {
                                                        this.home_overlay.close_animated(cx);
                                                        cx.notify();
                                                    });
                                                }
                                            }),
                                    ),
                            )
                        })
                        .when(!pinned, |row| {
                            row.child(cell_bridge::fade_text(
                                tr(lang, "home.pillar_pin_hint"),
                                style::CAPTION,
                                false,
                                muted_fg,
                                cx,
                            ))
                        }),
                ),
        )
}

fn render_popover_test_all_button(
    view: &MainView,
    batch_state: &BatchTestState,
    cx: &mut Context<MainView>,
) -> impl IntoElement + use<> {
    let lang = view.lang();
    let weak = cx.entity().downgrade();
    match batch_state {
        BatchTestState::RunningCancellable { done, total } => {
            let label = crate::i18n::fmt(
                lang,
                "proxies.testing_progress",
                &[("done", &done.to_string()), ("total", &total.to_string())],
            );
            div()
                .debug_selector(|| "home-popover-test-all".into())
                .child(
                    Button::new("home-popover-test-all")
                        .variant(ButtonVariant::Danger)
                        .size(ControlSize::Small)
                        .leading(Icon::ToolKill)
                        .label(label)
                        .on_click(move |_, _, cx| {
                            if let Some(view) = weak.upgrade() {
                                view.update(cx, |this, cx| this.cancel_all_node_tests(cx));
                            }
                        }),
                )
        }
        BatchTestState::RunningFinishing { done, total } => {
            let label = crate::i18n::fmt(
                lang,
                "home.testing_finishing",
                &[("done", &done.to_string()), ("total", &total.to_string())],
            );
            div()
                .debug_selector(|| "home-popover-test-all".into())
                .child(
                    Button::new("home-popover-test-all")
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Small)
                        .icon_slot(cell_ui::motion::spinner(
                            "home-popover-test-spin",
                            I::SM,
                            ink(c::GLYPH, cx),
                        ))
                        .label(label)
                        .disabled(true),
                )
        }
        BatchTestState::Disabled { reason } => div().child(
            div()
                .id("home-popover-test-all-wrap")
                .debug_selector(|| "home-popover-test-all".into())
                .tooltip(tip(tr(lang, reason)))
                .child(
                    Button::new("home-popover-test-all")
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Small)
                        .leading(Icon::Bolt)
                        .label(tr(lang, "home.test_all_nodes"))
                        .disabled(true),
                ),
        ),
        BatchTestState::Idle => div()
            .debug_selector(|| "home-popover-test-all".into())
            .child(
                Button::new("home-popover-test-all")
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Small)
                    .leading(Icon::Bolt)
                    .label(tr(lang, "home.test_all_nodes"))
                    .on_click(move |_, _, cx| {
                        if let Some(view) = weak.upgrade() {
                            view.update(cx, |this, cx| this.test_all_nodes(cx));
                        }
                    }),
            ),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        NodeSummary, horizontal_segment_radii, pillar_geometry, testable_node_names,
        vertical_segment_radii,
    };
    use crate::domain::{
        ProxyDetails, ProxyGroup, ProxySnapshot, TAILSCALE_PROXY, TailscaleSettings,
    };
    use std::collections::HashMap;

    #[test]
    fn pillar_and_segment_radii_stay_concentric_and_within_half_extent() {
        for t in [0.0_f32, 0.25, 0.5, 0.75, 1.0] {
            let geom = pillar_geometry(t);
            assert!((geom.halo_radius - geom.halo_width / 2.0).abs() < 1e-4);
            assert!((geom.capsule_radius - geom.capsule_width / 2.0).abs() < 1e-4);
            assert!((geom.inner_radius - geom.inner_width / 2.0).abs() < 1e-4);
            assert!(
                (geom.capsule_radius - geom.inner_radius - 2.0).abs() < 1e-4,
                "inner radius must stay strictly concentric with outer border+padding inset"
            );
            assert!(geom.capsule_width >= 12.0 && geom.capsule_width <= 14.0);
            assert!(geom.inner_width >= 8.0 && geom.inner_width <= 10.0);

            for count in 1..=5 {
                for index in 0..count {
                    let seg = vertical_segment_radii(index, count, geom.inner_radius);
                    assert!(seg.start <= geom.inner_radius);
                    assert!(seg.end <= geom.inner_radius);
                    assert!(
                        seg.start <= seg.min_extent / 2.0 && seg.end <= seg.min_extent / 2.0,
                        "segment radius must not exceed min_extent / 2.0 so GPUI never clamps endcaps down"
                    );
                    if index == 0 {
                        assert_eq!(seg.start, geom.inner_radius);
                    }
                    if index + 1 == count {
                        assert_eq!(seg.end, geom.inner_radius);
                    }
                }
            }
        }

        let bar_radius = 5.0;
        for count in 1..=5 {
            for index in 0..count {
                let seg = horizontal_segment_radii(index, count, bar_radius);
                assert!(seg.start <= bar_radius && seg.end <= bar_radius);
                assert!(seg.start <= seg.min_extent / 2.0 && seg.end <= seg.min_extent / 2.0);
                if index == 0 {
                    assert_eq!(seg.start, bar_radius);
                }
                if index + 1 == count {
                    assert_eq!(seg.end, bar_radius);
                }
            }
        }
    }

    #[test]
    fn summary_cache_tracks_snapshot_replacement_and_same_size_delay_updates() {
        let mut state = crate::ui::UiState::default();
        let cache = super::NodeSummaryCache::default();
        assert_eq!(cache.get(&state).total(), 0);
        let mut snapshot = ProxySnapshot::default();
        snapshot.proxies.insert(
            "A".into(),
            ProxyDetails {
                kind: "Trojan".into(),
                ..Default::default()
            },
        );
        state.proxies = std::sync::Arc::new(snapshot);
        assert_eq!(cache.get(&state).untested, 1);
        state.delays.insert("A".into(), 40);
        assert_eq!(cache.get(&state).low, 1);
        state.delays.insert("A".into(), 300);
        state.proxy_revision += 1;
        assert_eq!(cache.get(&state).slow, 1);
    }

    #[test]
    fn latency_summary_counts_unique_nodes_and_keeps_unknown_separate() {
        let mut snapshot = ProxySnapshot::default();
        for (name, kind, delay, hidden) in [
            ("fast", "Shadowsocks", Some(199), false),
            ("slow", "Vless", Some(200), false),
            ("upper", "Vless", Some(799), false),
            ("high", "Vless", Some(800), false),
            ("failed", "Trojan", Some(0), false),
            ("unknown", "WireGuard", None, false),
            ("DIRECT", "Direct", Some(1), false),
            ("REJECT", "Reject", Some(0), false),
            ("hidden", "Trojan", Some(1), true),
            ("group", "Selector", Some(1), false),
        ] {
            snapshot.proxies.insert(
                name.into(),
                ProxyDetails {
                    kind: kind.into(),
                    delay,
                    hidden,
                    ..Default::default()
                },
            );
        }
        snapshot.groups.push(ProxyGroup {
            name: "group".into(),
            kind: "Selector".into(),
            selected: Some("fast".into()),
            members: vec!["fast".into(), "fast".into()],
        });
        let summary = NodeSummary::from_snapshot(&snapshot, &HashMap::new(), &HashMap::new(), None);
        assert_eq!(
            summary,
            NodeSummary {
                low: 1,
                slow: 2,
                high: 1,
                failed: 1,
                untested: 1
            }
        );
        assert_eq!(summary.total(), 6);
        let summary = NodeSummary::from_snapshot(
            &snapshot,
            &HashMap::from([("fast".into(), 0)]),
            &HashMap::new(),
            None,
        );
        assert_eq!(summary.low, 0);
        assert_eq!(summary.failed, 2);
        assert_eq!(
            NodeSummary::from_snapshot(
                &ProxySnapshot::default(),
                &HashMap::new(),
                &HashMap::new(),
                None,
            )
            .total(),
            0
        );
        let errors = HashMap::from([(
            "fast".into(),
            crate::domain::AppError::new(crate::domain::ErrorCode::RequestTimeout, "test failed"),
        )]);
        let summary = NodeSummary::from_snapshot(
            &snapshot,
            &HashMap::from([("fast".into(), 38)]),
            &errors,
            None,
        );
        assert_eq!(
            summary.low, 0,
            "a recent failure supersedes an older successful delay"
        );
        assert_eq!(summary.failed, 2);
    }

    #[test]
    fn tailscale_nodes_are_excluded_without_exit_node_and_included_with_exit_node() {
        let mut snapshot = ProxySnapshot::default();
        snapshot.proxies.insert(
            "HK-01".into(),
            ProxyDetails {
                kind: "Shadowsocks".into(),
                delay: Some(42),
                ..Default::default()
            },
        );
        snapshot.proxies.insert(
            TAILSCALE_PROXY.into(),
            ProxyDetails {
                kind: "Tailscale".into(),
                delay: Some(0),
                tailscale_exit_node: Some(false),
                ..Default::default()
            },
        );
        snapshot.proxies.insert(
            "Custom-Tailnet".into(),
            ProxyDetails {
                kind: "tailscale".into(),
                delay: Some(0),
                tailscale_exit_node: Some(false),
                ..Default::default()
            },
        );
        snapshot.proxies.insert(
            "Custom-Exit".into(),
            ProxyDetails {
                kind: "Tailscale".into(),
                delay: Some(120),
                tailscale_exit_node: Some(true),
                ..Default::default()
            },
        );

        let no_exit = TailscaleSettings::from_inputs("verge", "", "").unwrap();
        let mut testable = testable_node_names(&snapshot, Some(&no_exit));
        testable.sort();
        assert_eq!(testable, vec!["Custom-Exit", "HK-01"]);

        let errors = HashMap::from([(
            TAILSCALE_PROXY.into(),
            crate::domain::AppError::new(crate::domain::ErrorCode::ProxyDelayFailed, "503"),
        )]);
        let summary =
            NodeSummary::from_snapshot(&snapshot, &HashMap::new(), &errors, Some(&no_exit));
        assert_eq!(
            summary,
            NodeSummary {
                low: 2,
                slow: 0,
                high: 0,
                failed: 0,
                untested: 0,
            }
        );

        let with_exit = TailscaleSettings::from_inputs("verge", "", "100.64.1.1").unwrap();
        let mut testable_with_exit = testable_node_names(&snapshot, Some(&with_exit));
        testable_with_exit.sort();
        assert_eq!(
            testable_with_exit,
            vec!["Custom-Exit", "HK-01", TAILSCALE_PROXY]
        );
        let summary_with_exit =
            NodeSummary::from_snapshot(&snapshot, &HashMap::new(), &errors, Some(&with_exit));
        assert_eq!(
            summary_with_exit,
            NodeSummary {
                low: 2,
                slow: 0,
                high: 0,
                failed: 1,
                untested: 0,
            }
        );
    }
}
