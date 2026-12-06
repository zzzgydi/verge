//! The only dashboard entity invalidated by traffic samples. History is bounded.
mod chart;
use crate::appearance;
use crate::pages::components::{inset_well, panel};
use crate::{
    domain::{MemoryEvent, RealtimeEvent, TrafficEvent},
    format,
    i18n::{self, Lang, tr},
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, StyledExt as _, h_flex, v_flex};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::collections::VecDeque;

const HISTORY_SAMPLES: usize = 40;

pub struct Telemetry {
    history: VecDeque<TrafficEvent>,
    memory: Option<MemoryEvent>,
    connections: Option<usize>,
    totals: Option<(u64, u64)>,
    language: Lang,
}

impl Telemetry {
    pub fn new() -> Self {
        Self {
            history: VecDeque::new(),
            memory: None,
            connections: None,
            totals: None,
            language: Lang::En,
        }
    }

    pub fn set_language(&mut self, language: Lang, cx: &mut Context<Self>) {
        if self.language != language {
            self.language = language;
            cx.notify();
        }
    }

    pub fn apply(&mut self, events: &[RealtimeEvent], cx: &mut Context<Self>) {
        let mut changed = false;
        for event in events {
            match event {
                RealtimeEvent::Traffic(traffic) => {
                    if self.history.len() == HISTORY_SAMPLES {
                        self.history.pop_front();
                    }
                    self.history.push_back(traffic.clone());
                    changed = true;
                }
                RealtimeEvent::Memory(memory) => {
                    changed |= self.memory.as_ref() != Some(memory);
                    self.memory = Some(memory.clone());
                }
                RealtimeEvent::Connections(snapshot) => {
                    let totals = (snapshot.download_total, snapshot.upload_total);
                    changed |= self.connections != Some(snapshot.connection_count);
                    changed |= self.totals != Some(totals);
                    self.connections = Some(snapshot.connection_count);
                    self.totals = Some(totals);
                }
                _ => {}
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn chart_summary(&self, axis: &chart::Axis) -> String {
        let lang = self.language;
        if self.history.is_empty() {
            return tr(lang, "home.chart_empty").into();
        }
        let mut summary = i18n::fmt(
            lang,
            "home.chart_summary",
            &[
                ("count", &self.history.len().to_string()),
                ("maximum", &axis.label(1.)),
                ("unit", axis.unit),
            ],
        );
        for upload in [false, true] {
            let values: Vec<_> = self
                .history
                .iter()
                .map(|s| if upload { s.up } else { s.down })
                .collect();
            let (peak_index, peak) = values
                .iter()
                .enumerate()
                .max_by_key(|(_, value)| *value)
                .unwrap();
            summary.push(' ');
            summary.push_str(&i18n::fmt(
                lang,
                "home.chart_series",
                &[
                    (
                        "series",
                        tr(
                            lang,
                            if upload {
                                "home.upload"
                            } else {
                                "home.download"
                            },
                        ),
                    ),
                    ("first", &format::rate(values[0])),
                    ("last", &format::rate(*values.last().unwrap())),
                    ("peak", &format::rate(*peak)),
                    ("index", &(peak_index + 1).to_string()),
                ],
            ));
        }
        summary
    }
}

impl Render for Telemetry {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.language;
        let up = self
            .history
            .back()
            .map_or_else(|| "—".into(), |t| format::rate(t.up));
        let down = self
            .history
            .back()
            .map_or_else(|| "—".into(), |t| format::rate(t.down));
        let download_peak = self.history.iter().map(|sample| sample.down).max();
        let upload_peak = self.history.iter().map(|sample| sample.up).max();
        let axis = chart::Axis::new(
            self.history
                .iter()
                .map(|t| t.up.max(t.down))
                .max()
                .unwrap_or(0),
        );
        let ticks = [1., 0.5, 0.].map(|fraction| axis.label(fraction));
        let tick_width = ticks.iter().fold(px(28.), |width, label| {
            let run = TextRun {
                len: label.len(),
                font: window.text_style().font(),
                ..Default::default()
            };
            width.max(
                window
                    .text_system()
                    .shape_line(label.clone().into(), px(12.), &[run], None)
                    .width()
                    .ceil()
                    + px(2.),
            )
        });
        let maximum = axis.maximum;
        let samples = self.history.clone();
        let colors = [cx.theme().chart_1, cx.theme().chart_2];
        let dark = cx.theme().is_dark();
        let grid_color = cx.theme().border.opacity(if dark { 0.45 } else { 0.65 });
        let dot_ring_bg = cx.theme().group_box;
        let chart = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let bounds = chart::plot_bounds(bounds);
                // Minimal Linear/Activity-Monitor horizontal guides only (top, mid, baseline).
                for row in 0..=2 {
                    let y = bounds.top() + bounds.size.height * (row as f32 / 2.);
                    let mut guide = if row == 2 {
                        PathBuilder::stroke(px(1.))
                    } else {
                        PathBuilder::stroke(px(1.)).dash_array(&[px(3.), px(4.)])
                    };
                    guide.move_to(point(bounds.left(), y));
                    guide.line_to(point(bounds.right(), y));
                    if let Ok(path) = guide.build() {
                        window.paint_path(path, grid_color);
                    }
                }
                if samples.len() < 2 {
                    return;
                }
                let series: [Vec<f64>; 2] = [
                    samples.iter().map(|sample| sample.down as f64).collect(),
                    samples.iter().map(|sample| sample.up as f64).collect(),
                ];
                // Paint translucent gradient fills before strokes so neither series obscures the other.
                for (values, color) in series.iter().zip(colors) {
                    let mut area = PathBuilder::fill();
                    chart::curve(&mut area, values, bounds, maximum, HISTORY_SAMPLES, true);
                    if let Ok(path) = area.build() {
                        let fill = linear_gradient(
                            180.,
                            linear_color_stop(color.opacity(if dark { 0.22 } else { 0.14 }), 0.),
                            linear_color_stop(color.opacity(0.0), 1.),
                        );
                        window.paint_path(path, fill);
                    }
                }
                for (index, (values, color)) in series.iter().zip(colors).enumerate() {
                    let mut line = chart::series_stroke(index == 1);
                    chart::curve(&mut line, values, bounds, maximum, HISTORY_SAMPLES, false);
                    if let Ok(path) = line.build() {
                        window.paint_path(path, color);
                    }
                    if let Some(end) = chart::last_point(values, bounds, maximum, HISTORY_SAMPLES) {
                        let halo = Bounds::new(end - point(px(5.), px(5.)), size(px(10.), px(10.)));
                        window.paint_quad(
                            gpui_kit::fill(halo, color.opacity(0.24)).corner_radii(px(5.)),
                        );
                        let dot = Bounds::new(end - point(px(3.), px(3.)), size(px(6.), px(6.)));
                        window.paint_quad(
                            gpui_kit::fill(dot, color)
                                .corner_radii(px(3.))
                                .border_widths(px(1.))
                                .border_color(dot_ring_bg),
                        );
                    }
                }
            },
        )
        .size_full();
        panel(cx)
            .debug_selector(|| "home-telemetry-panel".into())
            .min_w_0()
            .flex_1()
            .gap_3()
            .child(
                h_flex()
                    .h(px(28.))
                    .pb_2()
                    .border_b_1()
                    .border_color(cx.theme().border.opacity(0.8))
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .child(tr(lang, "home.traffic")),
                    )
                    .child(
                        div()
                            .px_2()
                            .py(px(1.))
                            .rounded(px(5.))
                            .bg(cx.theme().muted)
                            .text_size(px(11.))
                            .font_medium()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr(lang, "home.samples")),
                    ),
            )
            .child(
                h_flex()
                    .justify_between()
                    .gap_2()
                    .text_xs()
                    .line_height(px(16.))
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        div()
                            .id("traffic-scale")
                            .child(axis.unit)
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(tr(
                                    lang,
                                    "home.chart_scale",
                                ))
                                .build(window, cx)
                            }),
                    )
                    .child(h_flex().gap_3().children([false, true].map(|upload| {
                        let color = colors[usize::from(upload)];
                        h_flex()
                            .gap_1()
                            .text_color(color)
                            .child(
                                canvas(
                                    |_, _, _| (),
                                    move |bounds, _, window, _| {
                                        let mut line = chart::series_stroke(upload);
                                        line.move_to(point(bounds.left(), bounds.center().y));
                                        line.line_to(point(bounds.right(), bounds.center().y));
                                        if let Ok(path) = line.build() {
                                            window.paint_path(path, color);
                                        }
                                    },
                                )
                                .w(px(24.))
                                .h(px(12.)),
                            )
                            .child(tr(
                                lang,
                                if upload {
                                    "home.upload"
                                } else {
                                    "home.download"
                                },
                            ))
                    }))),
            )
            .child(
                h_flex()
                    .id("traffic-chart")
                    .role(Role::Image)
                    .aria_label(self.chart_summary(&axis))
                    .debug_selector(|| "home-traffic-chart".into())
                    .flex_1()
                    .min_h(px(168.))
                    .gap_2()
                    .items_stretch()
                    .child(
                        v_flex()
                            .w(tick_width)
                            .flex_shrink_0()
                            .justify_between()
                            .text_xs()
                            .line_height(px(12.))
                            .text_right()
                            .font_features(appearance::tabular_nums())
                            .text_color(cx.theme().muted_foreground)
                            .children(ticks.into_iter().enumerate().map(|(index, label)| {
                                div()
                                    .debug_selector(move || format!("home-traffic-tick-{index}"))
                                    .whitespace_nowrap()
                                    .child(label)
                            })),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(chart)
                            .when(self.history.is_empty(), |this| {
                                this.child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "home.traffic_waiting")),
                                )
                            }),
                    )
                    .test_support(),
            )
            .child(
                h_flex()
                    .pl(tick_width + px(8.))
                    .justify_between()
                    .text_xs()
                    .line_height(px(16.))
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(lang, "home.recent"))
                    .child(tr(lang, "home.now")),
            )
            .child(
                h_flex()
                    .debug_selector(|| "home-traffic-metrics".into())
                    .gap_4()
                    .items_start()
                    .child(traffic_metric(
                        tr(lang, "home.tile.download"),
                        down,
                        self.totals.map(|(down, _)| down),
                        download_peak,
                        (colors[0], IconName::ArrowDown),
                        lang,
                        cx,
                    ))
                    .child(traffic_metric(
                        tr(lang, "home.tile.upload"),
                        up,
                        self.totals.map(|(_, up)| up),
                        upload_peak,
                        (colors[1], IconName::ArrowUp),
                        lang,
                        cx,
                    )),
            )
            .child(
                h_flex()
                    .debug_selector(|| "home-traffic-footer".into())
                    .gap_4()
                    .justify_between()
                    .text_xs()
                    .line_height(px(16.))
                    .text_color(cx.theme().muted_foreground)
                    .pt_2()
                    .border_t_1()
                    .border_color(cx.theme().border.opacity(0.8))
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(tr(lang, "home.core_memory"))
                            .child(
                                div()
                                    .font_medium()
                                    .font_features(appearance::tabular_nums())
                                    .text_color(cx.theme().foreground)
                                    .child(
                                        self.memory
                                            .as_ref()
                                            .map_or_else(|| "—".into(), |m| format::bytes(m.inuse)),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(tr(lang, "home.tile.connections"))
                            .child(
                                div()
                                    .font_medium()
                                    .font_features(appearance::tabular_nums())
                                    .text_color(cx.theme().foreground)
                                    .child(
                                        self.connections
                                            .map_or_else(|| "—".into(), |n| n.to_string()),
                                    ),
                            ),
                    ),
            )
    }
}

fn traffic_metric(
    label: &'static str,
    value: String,
    total: Option<u64>,
    peak: Option<u64>,
    style: (Hsla, IconName),
    lang: Lang,
    cx: &App,
) -> impl IntoElement {
    let (color, icon) = style;
    let dark = cx.theme().is_dark();
    let detail = |label: &'static str, value: String| {
        h_flex()
            .justify_between()
            .gap_2()
            .text_xs()
            .line_height(px(16.))
            .text_color(cx.theme().muted_foreground)
            .child(label)
            .child(
                div()
                    .font_medium()
                    .font_features(appearance::tabular_nums())
                    .text_color(cx.theme().foreground.opacity(0.88))
                    .child(value),
            )
    };
    inset_well(cx)
        .flex_1()
        .min_w_0()
        .px_3()
        .py_2p5()
        .gap_1p5()
        .child(
            h_flex()
                .gap_2()
                .text_xs()
                .font_medium()
                .line_height(px(16.))
                .text_color(color)
                .child(
                    div()
                        .size(px(22.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .bg(color.opacity(if dark { 0.16 } else { 0.1 }))
                        .border_1()
                        .border_color(color.opacity(if dark { 0.3 } else { 0.2 }))
                        .child(Icon::new(icon).size(px(13.))),
                )
                .child(label),
        )
        .child(
            div()
                .debug_selector(move || format!("traffic-rate-{label}"))
                .text_2xl()
                .font_semibold()
                .font_features(appearance::tabular_nums())
                .line_height(px(32.))
                .text_color(color)
                .child(value),
        )
        .child(
            v_flex()
                .gap_1()
                .pt_2()
                .border_t_1()
                .border_color(cx.theme().border.opacity(0.7))
                .child(detail(
                    tr(lang, "home.core_total"),
                    total.map_or_else(|| "—".into(), format::bytes),
                ))
                .child(detail(
                    tr(lang, "home.sample_peak"),
                    peak.map_or_else(|| "—".into(), format::rate),
                )),
        )
}

#[cfg(test)]
mod tests {
    use super::{HISTORY_SAMPLES, Telemetry};
    use crate::domain::{ConnectionSnapshot, RealtimeEvent, TrafficEvent};
    use gpui_kit::{AppContext as _, TestAppContext};

    #[gpui_kit::test]
    fn chart_summary_describes_actual_samples_in_both_languages(cx: &mut TestAppContext) {
        use crate::i18n::{Lang, tr};
        let telemetry = cx.new(|_| Telemetry::new());
        for lang in [Lang::En, Lang::ZhCn] {
            telemetry.update(cx, |t, cx| {
                t.language = lang;
                t.history.clear();
                let axis = super::chart::Axis::new(4096);
                assert_eq!(t.chart_summary(&axis), tr(lang, "home.chart_empty"));
                t.apply(
                    &[RealtimeEvent::Traffic(TrafficEvent { down: 1024, up: 0 })],
                    cx,
                );
                let single = t.chart_summary(&axis);
                assert!(single.contains("1.0 KB/s"));
                assert!(single.contains("0 B/s"));
                t.apply(
                    &[
                        RealtimeEvent::Traffic(TrafficEvent { down: 4096, up: 0 }),
                        RealtimeEvent::Traffic(TrafficEvent {
                            down: 1024,
                            up: 2048,
                        }),
                    ],
                    cx,
                );
                let summary = t.chart_summary(&axis);
                assert!(summary.contains("4.0 KB/s"));
                assert!(summary.contains("2.0 KB/s"));
                assert!(summary.contains(if lang == Lang::En {
                    "at sample 2"
                } else {
                    "第 2 个采样"
                }));
                assert!(summary.contains(if lang == Lang::En {
                    "upload is dashed"
                } else {
                    "上传为虚线"
                }));
            });
        }
    }

    #[gpui_kit::test]
    fn chart_exposes_its_summary_as_an_image_name(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|window, cx| {
            let telemetry = cx.new(|_| Telemetry::new());
            gpui_kit::component::Root::new(telemetry, window, cx)
        });
        cx.run_until_parked();
        cx.update(|window, _| {
            let snapshots = gpui_kit::base::test_support::snapshots(window);
            let chart = snapshots
                .iter()
                .find(|s| {
                    s.path()
                        .contains(&gpui_kit::ElementId::from("traffic-chart"))
                })
                .unwrap();
            assert_eq!(chart.role(), Some(gpui_kit::Role::Image));
            assert_eq!(
                chart.label(),
                Some(crate::i18n::tr(crate::i18n::Lang::En, "home.chart_empty"))
            );
        });
    }

    #[gpui_kit::test]
    fn long_running_traffic_keeps_only_recent_samples(cx: &mut TestAppContext) {
        let telemetry = cx.new(|_| Telemetry::new());
        telemetry.update(cx, |telemetry, cx| {
            for up in 0..10_000 {
                telemetry.apply(&[RealtimeEvent::Traffic(TrafficEvent { up, down: 0 })], cx);
            }
            assert_eq!(telemetry.history.len(), HISTORY_SAMPLES);
            assert_eq!(telemetry.history.front().unwrap().up, 9_960);
            assert_eq!(telemetry.history.back().unwrap().up, 9_999);
        });
    }

    #[gpui_kit::test]
    fn traffic_totals_update_while_connection_count_stays_the_same(cx: &mut TestAppContext) {
        use std::{cell::Cell, rc::Rc};

        let telemetry = cx.new(|_| Telemetry::new());
        let notifications = Rc::new(Cell::new(0));
        let observed = notifications.clone();
        let _subscription =
            cx.update(|cx| cx.observe(&telemetry, move |_, _| observed.set(observed.get() + 1)));
        for (index, (download_total, upload_total)) in [(1_024, 512), (8_192, 2_048), (0, 0)]
            .into_iter()
            .enumerate()
        {
            telemetry.update(cx, |telemetry, cx| {
                telemetry.apply(
                    &[RealtimeEvent::Connections(ConnectionSnapshot {
                        connection_count: 2,
                        connections: Vec::new(),
                        download_total,
                        upload_total,
                    })],
                    cx,
                );
                assert_eq!(telemetry.connections, Some(2));
                assert_eq!(telemetry.totals, Some((download_total, upload_total)));
            });
            cx.run_until_parked();
            assert_eq!(notifications.get(), index + 1);
        }
        telemetry.update(cx, |telemetry, cx| {
            telemetry.apply(
                &[RealtimeEvent::Connections(ConnectionSnapshot {
                    connection_count: 2,
                    connections: Vec::new(),
                    download_total: 0,
                    upload_total: 0,
                })],
                cx,
            );
        });
        cx.run_until_parked();
        assert_eq!(notifications.get(), 3, "unchanged counters need no redraw");
    }
}
