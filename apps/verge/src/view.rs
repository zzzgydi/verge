pub(crate) mod navigation;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::mpsc,
};

use crate::domain::{
    AccentColor, CommandActor, CommandApproval, CommandContext, CommandRisk, ProfileId,
    ThemePreference,
};
use crate::ui::{Page, UiAction, UiRequestEnvelope, UiState};
use crate::cell_bridge;
use cell_ui::{
    Icon as CellIcon, Look, Rounding, SurfaceExt as _, TwExt as _, TwSurfaceExt as _,
    palette as c,
    theme::{ink, ink_alpha, mix},
    tokens::{icon as cell_icon, radius as cell_radius, role::line, space, style},
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, StyledExt as _, TitleBar,
    VirtualListScrollHandle,
    button::{Button, ButtonVariants as _},
    color_picker::{ColorPickerEvent, ColorPickerState},
    h_flex,
    input::{EditorState, InputEvent, InputState},
    scroll::ScrollableElement as _,
    table::TableState,
    theme::{Theme, ThemeMode},
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::{
    i18n::{self, Lang, tr},
    pages::{self, connections::ConnectionsDelegate},
};

actions!(
    verge,
    [
        GoToHome,
        GoToProxies,
        GoToProfiles,
        GoToConnections,
        GoToRules,
        GoToTest,
        GoToMitm,
        GoToLogs,
        GoToSettings,
        GoToDesignSystem,
        RefreshPage
    ]
);

#[derive(Clone, Debug, Default)]
pub struct RuntimeSheetMeta {
    pub path: String,
    pub modified_at: Option<i64>,
    pub profile_name: Option<String>,
    pub core_running: bool,
    pub secret_redacted: bool,
}

/// Sheet 加载状态：独立于 MainView 的实体。
///
/// GPUI Kit 的 sheet builder 在 Root 渲染浮层时执行；builder 直接 `view.read()` 读
/// MainView 会 double-lease panic。因此这些状态放进独立实体，builder 只读它。
#[derive(Default)]
pub struct SheetState {
    /// 唯一一次编辑器加载/预览请求；共享缓存不能代表本次请求已完成。
    pub request_id: Option<u64>,
    /// 正在等待 YAML 加载的配置 id。
    pub pending_yaml: Option<ProfileId>,
    /// 正在等待 Merge 配置加载。
    pub pending_merge: bool,
    /// 正在等待单配置覆写（Profile Merge）加载的配置 id。
    pub pending_profile_merge: Option<ProfileId>,
    /// 正在等待合并结果生成的配置 id。
    pub pending_merged: Option<ProfileId>,
    /// 正在等待运行配置（runtime-config.yaml）加载。
    pub pending_runtime: bool,
    /// 当前运行配置抽屉的元信息；尚未生成或加载失败时为 `None`。
    pub runtime_meta: Option<RuntimeSheetMeta>,
    /// 运行配置文件尚未生成时的友好空态标记。
    pub runtime_missing: bool,
    pub merge_preview_dialog: bool,
    pub merge_preview_while_disabled: bool,
}

pub struct MainView {
    pub state: UiState,
    pub optimization_panel: Entity<pages::home::optimization::Panel>,
    pub optimization_overlay: pages::home::optimization::OverlayState,
    pub telemetry: Entity<pages::home::telemetry::Telemetry>,
    pub traffic_chart: Entity<pages::home::telemetry::TrafficChartView>,
    pub telemetry_kpi: Entity<pages::home::telemetry::TelemetryKpiStrip>,
    pub sidebar_traffic: Entity<navigation::SidebarTrafficStrip>,
    pub pipeline_beam: Entity<pages::home::pipeline_beam::PipelineBeam>,
    pub home_overlay: pages::home::HomeOverlayState,
    pub requests: mpsc::SyncSender<UiRequestEnvelope>,
    pub sheet_state: Entity<SheetState>,
    pub script_editor: Option<Entity<pages::profiles::scripts::ScriptEditor>>,
    pub details_request: Entity<Option<u64>>,
    pub profile_import: Entity<pages::profiles::ImportDialogState>,
    pub profiles_page: pages::profiles::ProfilesPageState,
    /// 当前设置分类。
    pub settings_category: pages::settings::SettingsCategory,
    /// 设置页顶栏跨分类搜索输入框。
    pub settings_search: Entity<InputState>,
    /// 离开设置页或深链直达特定分类时待清空搜索框的标记。
    pending_clear_settings_search: bool,
    pub tailscale_form: pages::settings::tailscale::Form,
    pub network_form: pages::settings::network::NetworkForm,
    pub mcp_form: pages::settings::mcp::McpForm,
    pub profile_id: Entity<InputState>,
    pub profile_name: Entity<InputState>,
    pub profile_url: Entity<InputState>,
    pub profile_interval: Entity<InputState>,
    /// 订阅请求的自定义 User-Agent（可选）。
    pub profile_user_agent: Entity<InputState>,
    /// 设置页的设置导入路径输入框。
    pub settings_import_path: Entity<InputState>,
    /// 设置页的日志缓冲条数输入框。
    pub log_limit: Entity<InputState>,
    pub pending_proxy_settings: Option<(u64, FocusHandle)>,
    /// 设置页的全局快捷键输入框。
    pub global_hotkey: Entity<InputState>,
    /// 设置页的自定义主题色选择器（支持色板、HSLA 滑块与六位 HEX 输入）。
    pub accent_color_picker: Entity<ColorPickerState>,
    /// 导入对话框的 YAML 表单。
    pub profile_yaml: Entity<EditorState>,
    /// YAML 抽屉的编辑器，与导入表单分开，互不覆盖草稿。
    pub yaml_editor: Entity<EditorState>,
    /// Merge 配置抽屉的编辑器。
    pub merge_editor: Entity<EditorState>,
    /// 合并结果抽屉的只读编辑器。
    pub merged_editor: Entity<EditorState>,
    /// 实际运行配置（runtime-config.yaml）抽屉的只读编辑器。
    pub runtime_editor: Entity<EditorState>,
    pub connections_table: Entity<TableState<ConnectionsDelegate>>,
    pub connections_scroll: VirtualListScrollHandle,
    pub connections_inspector: pages::connections::InspectorPanelState,
    pending_close_connections: VecDeque<String>,
    pending_close_set: HashSet<String>,
    in_flight_group_close: HashMap<u64, String>,
    pending_provider_updates: VecDeque<(crate::domain::ProviderKind, String)>,
    pending_provider_update_set: HashSet<(crate::domain::ProviderKind, String)>,
    in_flight_provider_updates: HashMap<u64, (crate::domain::ProviderKind, String)>,
    /// 日志页虚拟列表滚动位置。
    pub log_scroll: VirtualListScrollHandle,
    pub log_layout: pages::logs::LogLayout,
    pub log_drawer: pages::logs::LogDrawerState,
    pub log_source: pages::logs::LogSource,
    #[cfg(any(target_os = "linux", test))]
    tun_dns_task: Option<Task<()>>,
    #[cfg(any(target_os = "linux", test))]
    tun_dns_warning: Option<crate::platform::tun_dns::DnsWarning>,
    tap_logs_poll_task: Option<Task<()>>,
    tap_diagnosis_poll_task: Option<Task<()>>,
    pub proxy_page: Entity<pages::proxies::ProxyPage>,
    pub test_page: Entity<pages::test::TestPageState>,
    pub mitm_page: Entity<pages::mitm::MitmPageState>,
    pub design_system: pages::design_system::DesignSystemState,
    pub rule_scroll: VirtualListScrollHandle,
    pub rule_layout: pages::rules::RuleLayout,
    /// 各数据页的本地筛选条件和输入框。
    pub filters: pages::filters::PageFilters,
    /// 点击“预览导入”后等待预览结果再打开确认弹窗的设置文件路径。
    pub pending_settings_import: Option<String>,
    /// Set when `RealtimeEvent::NetworkChanged` arrives while neither Home nor Test is visible,
    /// so returning to Home or Test refreshes the local network interface snapshot immediately.
    pub(crate) pending_local_network_refresh: bool,
    focus_handle: FocusHandle,
    sidebar_collapsed: bool,
    applied_theme: Option<(ThemeMode, Option<AccentColor>)>,
    /// 已同步进主题色选择器的 `(accent_color, effective_mode)`；外部重置或导入时回填。
    accent_picker_applied: Option<(Option<AccentColor>, ThemeMode)>,
    accent_save_task: Option<Task<()>>,
    pub(crate) automatic_checks: HashMap<crate::domain::UpdateTarget, u64>,
    update_check_task: Option<Task<()>>,
    /// 已同步进日志缓冲输入框的值；外部变更（如导入设置）与输入框不一致时回填。
    log_limit_applied: Option<u16>,
    /// 已同步进全局快捷键输入框的值，语义同 `log_limit_applied`。
    global_hotkey_applied: Option<Option<String>>,
    /// 输入框占位文案当前使用的语言；语言切换后由 sync_form_inputs 重设。
    placeholders_lang: Option<Lang>,
    /// Tracks active notification entity IDs seen on prior renders so an error already surfaced
    /// as a GPUI notification toast does not also pop up the duplicate bottom-right error overlay.
    seen_notification_ids: HashSet<EntityId>,
    /// Error whose floating `global-operation-error-overlay` is suppressed because a toast
    /// notification already displayed it (stays suppressed after the user closes the toast).
    suppressed_error_overlay: Option<crate::domain::AppError>,
    _subscriptions: Vec<Subscription>,
    next_request_id: u64,
    next_operation_id: u64,
}

impl MainView {
    /// 当前界面语言：从设置快照取；设置未加载时回退英文（与 domain 默认值一致）。
    pub fn lang(&self) -> Lang {
        Lang::from_code(
            self.state
                .application_settings
                .as_ref()
                .map_or("en", |snapshot| snapshot.settings.language.as_str()),
        )
    }

    pub(crate) fn sidebar_collapsed(&self) -> bool {
        self.sidebar_collapsed
    }

    pub fn new(
        requests: mpsc::SyncSender<UiRequestEnvelope>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_window_appearance(window, |view, window, cx| {
            view.sync_theme(window, cx);
            view.sync_form_inputs(window, cx);
        })
        .detach();
        cx.observe_window_activation(window, |view, window, cx| {
            let active = window.is_window_active();
            #[cfg(any(target_os = "linux", test))]
            view.sync_tun_dns_check(active, cx);
            if active {
                view.resume_tailscale_login(cx);
                view.sync_tap_logs_polling(window, cx);
                view.sync_tap_diagnosis_polling(window, cx);
            } else {
                view.tap_logs_poll_task = None;
                view.tap_diagnosis_poll_task = None;
                let mut dismissed = view.home_overlay.dismiss_all();
                if view.proxy_page.read(cx).has_active_overlay() {
                    dismissed |= view.proxy_page.update(cx, |page, _| page.dismiss_overlay());
                }
                dismissed |= view.connections_inspector.settle_to_target();
                dismissed |= view.log_drawer.settle_inactive();
                dismissed |= view.optimization_overlay.settle_to_target();
                if dismissed {
                    cx.notify();
                }
            }
            view.pipeline_beam.update(cx, |beam, cx| {
                beam.set_window_active(active, cx);
            });
            view.telemetry_kpi.update(cx, |kpi, cx| {
                kpi.set_window_active(active, cx);
            });
        })
        .detach();
        let actions = cx.entity().downgrade();
        let initial_window_active = window.is_window_active();
        let telemetry = cx.new(|_| pages::home::telemetry::Telemetry::new());
        let traffic_chart =
            cx.new(|cx| pages::home::telemetry::TrafficChartView::new(telemetry.clone(), cx));
        let telemetry_kpi = cx.new(|cx| {
            pages::home::telemetry::TelemetryKpiStrip::new(
                telemetry.clone(),
                actions.clone(),
                cx,
            )
        });
        let sidebar_traffic =
            cx.new(|cx| navigation::SidebarTrafficStrip::new(telemetry.clone(), cx));
        let optimization_overlay = pages::home::optimization::OverlayState::new(cx);
        let pipeline_beam =
            cx.new(|_| pages::home::pipeline_beam::PipelineBeam::new(initial_window_active));
        let proxy_page = cx.new(|cx| {
            pages::proxies::ProxyPage::new(actions.clone(), window, cx)
        });
        let test_page = cx.new(|cx| pages::test::TestPageState::new(window, cx));
        let test_page_subscription = cx.observe(&test_page, |_, _, cx| cx.notify());
        let test_probe_input = test_page.read(cx).probe_input.clone();
        let test_probe_subscription = cx.subscribe_in(
            &test_probe_input,
            window,
            |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.run_test_page_route_probe(cx);
                }
            },
        );
        let mitm_page = cx.new(|cx| pages::mitm::MitmPageState::new(window, cx));
        let mitm_page_subscription = cx.observe(&mitm_page, |this, _, cx| {
            if this.state.page == Page::Mitm {
                cx.notify();
            }
        });
        let mitm_search_input = mitm_page.read(cx).flow_search.clone();
        let mitm_search_subscription =
            cx.subscribe(&mitm_search_input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
        let connections_table = cx.new(|cx| {
            TableState::new(ConnectionsDelegate::new(actions), window, cx)
                .col_selectable(false)
                .col_movable(false)
        });
        let column_subscription = cx.subscribe_in(
            &connections_table,
            window,
            |this, table, event: &gpui_kit::component::table::TableEvent, window, cx| match event {
                gpui_kit::component::table::TableEvent::ColumnWidthsChanged(widths) => {
                    table.update(cx, |table, _| table.delegate_mut().retain_widths(widths));
                }
                gpui_kit::component::table::TableEvent::SelectRow(row_ix) => {
                    let changed = table.update(cx, |table, cx| {
                        let changed = table.delegate_mut().select_table_row(*row_ix);
                        if changed {
                            cx.notify();
                        }
                        changed
                    });
                    if changed {
                        cx.notify();
                    }
                }
                gpui_kit::component::table::TableEvent::DoubleClickedRow(row_ix) => {
                    let details = table.update(cx, |table, cx| {
                        let delegate = table.delegate_mut();
                        delegate.select_table_row(*row_ix);
                        cx.notify();
                        delegate.table_row_connection(*row_ix)
                    });
                    if let Some((conn, is_active, closed_at)) = details {
                        this.open_connection_details_with_status(
                            conn, is_active, closed_at, window, cx,
                        );
                    }
                }
                _ => {}
            },
        );
        let sheet_state = cx.new(|_| SheetState::default());
        let sheet_subscription = cx.observe(&sheet_state, |_, _, cx| cx.notify());
        let focus_handle = cx.focus_handle();
        // 窗口级键盘路径（页面切换、刷新）挂在这个焦点上。
        focus_handle.focus(window, cx);
        let log_limit = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("100 – 5000")
                .min(100.)
                .max(5000.)
                .step(50.)
        });
        // Commit only on blur/Enter; partial input must never shrink the buffer.
        let log_limit_subscription = cx.subscribe_in(
            &log_limit,
            window,
            |this, state, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    return;
                }
                let Some(snapshot) = this.state.application_settings.clone() else {
                    return;
                };
                let limit = state
                    .read(cx)
                    .value()
                    .parse::<u16>()
                    .ok()
                    .filter(|v| (100..=5000).contains(v));
                let Some(limit) = limit else {
                    state.update(cx, |input, cx| {
                        input.set_value(snapshot.settings.log_limit.to_string(), window, cx)
                    });
                    gpui_kit::component::WindowExt::push_notification(
                        window,
                        gpui_kit::component::notification::Notification::error(tr(
                            this.lang(),
                            "settings.log_limit.invalid",
                        )),
                        cx,
                    );
                    return;
                };
                if snapshot.settings.log_limit != limit {
                    let mut settings = snapshot.settings;
                    settings.log_limit = limit;
                    this.dispatch(UiAction::UpdateSettings(settings), cx);
                }
            },
        );
        // 创建时设置尚未到达，占位文案先用英文；sync_form_inputs 会按实际语言重设。
        let lang = Lang::En;
        let settings_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr(lang, "settings.search")));
        let settings_search_subscription =
            cx.subscribe(&settings_search, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
        let accent_color_picker = cx.new(|cx| {
            ColorPickerState::new(window, cx).default_value(crate::appearance::default_accent_hsla(
                ThemeMode::from(window.appearance()),
            ))
        });
        accent_color_picker
            .read(cx)
            .hex_input()
            .clone()
            .update(cx, |input, cx| {
                input.set_validator(|text, _| text.len() <= 7, cx);
            });
        let accent_color_subscription = cx.subscribe_in(
            &accent_color_picker,
            window,
            |this, picker, event: &ColorPickerEvent, window, cx| {
                let ColorPickerEvent::Change(Some(color)) = event else {
                    return;
                };
                let accent = crate::appearance::hsla_to_accent(*color);
                let persist_now = !picker.read(cx).is_open();
                this.handle_accent_picker_change(accent, persist_now, window, cx);
            },
        );
        let mcp_form = pages::settings::mcp::McpForm::new(window, cx);
        let mcp_port_subscription = cx.subscribe_in(
            &mcp_form.port,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit_mcp_port(window, cx);
                }
            },
        );
        Self {
            state: UiState::default(),
            optimization_panel: cx.new(|_| pages::home::optimization::Panel::default()),
            optimization_overlay,
            telemetry,
            traffic_chart,
            telemetry_kpi,
            sidebar_traffic,
            pipeline_beam,
            home_overlay: pages::home::HomeOverlayState::default(),
            requests,
            tailscale_form: pages::settings::tailscale::Form::new(window, cx),
            network_form: pages::settings::network::NetworkForm::new(window, cx),
            mcp_form,
            profile_id: cx.new(|cx| {
                InputState::new(window, cx).placeholder(tr(lang, "placeholder.profile_id"))
            }),
            profile_name: cx.new(|cx| {
                InputState::new(window, cx).placeholder(tr(lang, "placeholder.profile_name"))
            }),
            profile_url: cx.new(|cx| {
                InputState::new(window, cx).placeholder("https://example.com/profile.yaml")
            }),
            profile_interval: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(tr(lang, "placeholder.profile_interval"))
                    .default_value("3600")
            }),
            profile_user_agent: cx.new(|cx| {
                InputState::new(window, cx).placeholder(tr(lang, "placeholder.profile_user_agent"))
            }),
            settings_import_path: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(tr(lang, "placeholder.settings_import_path"))
            }),
            log_limit,
            pending_proxy_settings: None,
            global_hotkey: cx.new(|cx| {
                InputState::new(window, cx).placeholder(tr(lang, "placeholder.global_hotkey"))
            }),
            accent_color_picker,
            profile_yaml: cx.new(|cx| {
                EditorState::new(window, cx).language("yaml").default_value(
                    "mode: rule\nmixed-port: 7890\nproxies: []\nproxy-groups: []\nrules: []\n",
                )
            }),
            yaml_editor: cx.new(|cx| EditorState::new(window, cx).language("yaml")),
            merge_editor: cx.new(|cx| EditorState::new(window, cx).language("yaml")),
            merged_editor: cx.new(|cx| EditorState::new(window, cx).language("yaml")),
            runtime_editor: cx.new(|cx| EditorState::new(window, cx).language("yaml")),
            connections_table,
            connections_scroll: VirtualListScrollHandle::new(),
            connections_inspector: pages::connections::InspectorPanelState::default(),
            pending_close_connections: VecDeque::new(),
            pending_close_set: HashSet::new(),
            in_flight_group_close: HashMap::new(),
            pending_provider_updates: VecDeque::new(),
            pending_provider_update_set: HashSet::new(),
            in_flight_provider_updates: HashMap::new(),
            log_scroll: VirtualListScrollHandle::new(),
            log_layout: pages::logs::LogLayout::default(),
            log_drawer: pages::logs::LogDrawerState::default(),
            log_source: pages::logs::LogSource::Mihomo,
            #[cfg(any(target_os = "linux", test))]
            tun_dns_task: None,
            #[cfg(any(target_os = "linux", test))]
            tun_dns_warning: None,
            tap_logs_poll_task: None,
            tap_diagnosis_poll_task: None,
            proxy_page,
            test_page,
            mitm_page,
            design_system: pages::design_system::DesignSystemState::default(),
            rule_scroll: VirtualListScrollHandle::new(),
            rule_layout: Default::default(),
            filters: pages::filters::PageFilters::new(window, cx),
            pending_settings_import: None,
            pending_local_network_refresh: false,
            sheet_state,
            script_editor: None,
            details_request: cx.new(|_| None),
            profile_import: cx.new(|_| pages::profiles::ImportDialogState::default()),
            profiles_page: pages::profiles::ProfilesPageState::default(),
            settings_category: pages::settings::SettingsCategory::General,
            settings_search,
            pending_clear_settings_search: false,
            focus_handle,
            sidebar_collapsed: false,
            applied_theme: None,
            accent_picker_applied: None,
            accent_save_task: None,
            automatic_checks: HashMap::new(),
            update_check_task: None,
            log_limit_applied: None,
            global_hotkey_applied: None,
            placeholders_lang: Some(lang),
            seen_notification_ids: HashSet::new(),
            suppressed_error_overlay: None,
            _subscriptions: vec![
                log_limit_subscription,
                settings_search_subscription,
                accent_color_subscription,
                mcp_port_subscription,
                test_page_subscription,
                test_probe_subscription,
                mitm_page_subscription,
                mitm_search_subscription,
                column_subscription,
                sheet_subscription,
            ],
            next_request_id: 1,
            next_operation_id: 1,
        }
    }

    /// 输入框占位文案随语言切换更新（InputState 只在创建时带占位，语言变了要显式重设）。
    fn sync_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang();
        if self.placeholders_lang == Some(lang) {
            return;
        }
        self.placeholders_lang = Some(lang);
        let locale = lang.code();
        gpui_kit::component::set_locale(locale);
        cell_ui::theme::set_language(locale, cx);
        let search = self.proxy_page.read(cx).search.clone();
        search.update(cx, |input, cx| {
            input.set_placeholder(tr(lang, "proxies.search_global"), window, cx)
        });
        let fields: [(Entity<InputState>, &'static str); 12] = [
            (self.profile_id.clone(), "placeholder.profile_id"),
            (self.profile_name.clone(), "placeholder.profile_name"),
            (
                self.profile_interval.clone(),
                "placeholder.profile_interval",
            ),
            (
                self.profile_user_agent.clone(),
                "placeholder.profile_user_agent",
            ),
            (
                self.settings_import_path.clone(),
                "placeholder.settings_import_path",
            ),
            (self.global_hotkey.clone(), "placeholder.global_hotkey"),
            (self.settings_search.clone(), "settings.search"),
            (self.filters.rule_search.clone(), "rules.search"),
            (self.filters.connection_search.clone(), "connections.search"),
            (self.filters.log_search.clone(), "logs.search"),
            (self.filters.log_exclude.clone(), "logs.exclude"),
            (
                self.test_page.read(cx).probe_input.clone(),
                "test.probe.placeholder",
            ),
        ];
        for (input, key) in fields {
            input.update(cx, |input, cx| {
                input.set_placeholder(tr(lang, key), window, cx)
            });
        }
        self.sync_mitm_placeholders(window, cx);
    }

    /// Only the matching save response may close the originating, still-focused dialog.
    pub(crate) fn settings_dialog_response(
        &mut self,
        envelope: &crate::ui::UiResponseEnvelope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::{domain::AppCommand, ui::UiResponse};
        let UiResponse::Profile { request, result } = &envelope.response else {
            return;
        };
        self.tailscale_response(envelope, cx);
        let pending = match request {
            AppCommand::UpdateCoreNetworkSettings { .. } => &mut self.network_form.pending_dialog,
            AppCommand::UpdateSystemProxySettings { .. } => &mut self.pending_proxy_settings,
            _ => return,
        };
        if pending
            .as_ref()
            .is_some_and(|(id, _)| Some(*id) == envelope.request_id)
        {
            let (_, focus) = pending.take().unwrap();
            // A different modal may have taken focus while this request was in flight.
            if result.is_ok() && focus.contains_focused(window, cx) {
                gpui_kit::component::WindowExt::close_dialog(window, cx);
            }
        }
    }

    /// Keep focused drafts intact when new settings arrive.
    pub fn sync_form_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang();
        self.telemetry
            .update(cx, |telemetry, cx| telemetry.set_language(lang, cx));
        self.sync_placeholders(window, cx);
        let optimization_pending = self.is_pending(&["optimization_write"]);
        self.optimization_panel.update(cx, |panel, cx| {
            panel.sync(
                self.state.optimization.clone(),
                lang,
                self.state.connection_notice.is_some(),
                optimization_pending,
                cx,
            );
        });
        if let Some(settings) = &self.state.core_network_settings {
            self.tailscale_form.sync(&settings.tailscale, window, cx);
        }
        self.network_form.sync(
            self.state.core_network_settings.as_ref(),
            self.state.core_network_revision,
            window,
            cx,
        );
        self.mcp_form.sync(
            self.state
                .mcp_snapshot
                .as_ref()
                .map(|snapshot| &snapshot.settings),
            window,
            cx,
        );
        self.sync_mitm_page(window, cx);
        let Some(snapshot) = self.state.application_settings.clone() else {
            return;
        };
        let current = snapshot.settings.log_limit;
        if self.log_limit_applied != Some(current)
            && !self.log_limit.read(cx).focus_handle(cx).is_focused(window)
        {
            self.log_limit.update(cx, |input, cx| {
                input.set_value(current.to_string(), window, cx)
            });
            self.log_limit_applied = Some(current);
        }

        let hotkey = snapshot.settings.global_hotkey.clone();
        if self.global_hotkey_applied != Some(hotkey.clone())
            && !self
                .global_hotkey
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        {
            self.global_hotkey.update(cx, |input, cx| {
                input.set_value(hotkey.clone().unwrap_or_default(), window, cx)
            });
            self.global_hotkey_applied = Some(hotkey);
        }

        let effective_mode = self.effective_theme_mode(window);
        let accent = snapshot.settings.accent_color;
        let picker_state = (accent, effective_mode);
        if self.accent_picker_applied != Some(picker_state)
            && !self.accent_color_picker.read(cx).is_open()
        {
            let displayed = accent.map_or_else(
                || crate::appearance::default_accent_hsla(effective_mode),
                crate::appearance::accent_to_hsla,
            );
            self.accent_color_picker
                .update(cx, |picker, cx| picker.set_value(displayed, window, cx));
            self.accent_picker_applied = Some(picker_state);
        }
    }

    pub fn dispatch(&mut self, action: UiAction, cx: &mut Context<Self>) {
        self.dispatch_with_context(
            action,
            CommandContext {
                actor: CommandActor::UserInterface,
                approval: None,
            },
            cx,
        );
    }

    /// Sheet 的读取和预览各只发送一个请求，保留其 ID 以匹配响应。
    pub(crate) fn dispatch_sheet_request(
        &mut self,
        action: UiAction,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let request_id = self.next_request_id;
        self.dispatch_with_context(
            action,
            CommandContext {
                actor: CommandActor::UserInterface,
                approval: None,
            },
            cx,
        )
        .then_some(request_id)
    }

    pub fn dispatch_confirmed(&mut self, action: UiAction, cx: &mut Context<Self>) {
        self.dispatch_confirmed_request(action, cx);
    }

    pub(crate) fn dispatch_confirmed_request(
        &mut self,
        action: UiAction,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let id = self.next_request_id;
        self.dispatch_with_context(
            action,
            CommandContext {
                actor: CommandActor::UserInterface,
                approval: Some(CommandApproval {
                    max_risk: CommandRisk::Destructive,
                }),
            },
            cx,
        )
        .then_some(id)
    }

    fn dispatch_with_context(
        &mut self,
        action: UiAction,
        context: CommandContext,
        cx: &mut Context<Self>,
    ) -> bool {
        if let UiAction::Navigate(page) = action {
            self.state.navigate(page);
            cx.notify();
            return false;
        }
        if matches!(action, UiAction::Optimization(_))
            && !self
                .state
                .daemon_capabilities
                .iter()
                .any(|c| c == crate::optimization::CAPABILITY)
        {
            self.state.set_error(crate::domain::AppError::new(
                crate::domain::ErrorCode::Conflict,
                tr(self.lang(), "optimization.restart"),
            ));
            cx.notify();
            return false;
        }
        if matches!(
            action,
            UiAction::Optimization(
                crate::optimization::Command::ConfigureFailover { .. }
                    | crate::optimization::Command::RevertFailover { .. }
            ) | UiAction::UpdateNetworkScenes(_)
        ) && !self
            .state
            .daemon_capabilities
            .iter()
            .any(|c| c == crate::ipc::protocol::AUTOMATION_V1)
        {
            self.state.set_error(crate::domain::AppError::new(
                crate::domain::ErrorCode::Conflict,
                tr(self.lang(), "connection.incompatible"),
            ));
            cx.notify();
            return false;
        }
        if self.state.connection_notice.is_some() {
            self.state.set_error(crate::domain::AppError::new(
                crate::domain::ErrorCode::CoreUnavailable,
                tr(self.lang(), "connection.action_unavailable"),
            ));
            cx.notify();
            return false;
        }
        if matches!(
            action,
            UiAction::ProfileScript(_) | UiAction::UpdateProfileDetails { .. }
        ) && !self
            .state
            .daemon_capabilities
            .iter()
            .any(|c| c == crate::script::CAPABILITY)
        {
            self.state.set_error(crate::domain::AppError::new(
                crate::domain::ErrorCode::Conflict,
                tr(self.lang(), "connection.incompatible"),
            ));
            cx.notify();
            return false;
        }
        if matches!(action, UiAction::CloseAllConnections)
            && !self
                .state
                .daemon_capabilities
                .iter()
                .any(|c| c == crate::ipc::protocol::CLOSE_ALL_CONNECTIONS)
        {
            self.state.set_error(crate::domain::AppError::new(
                crate::domain::ErrorCode::Conflict,
                tr(self.lang(), "connection.incompatible"),
            ));
            cx.notify();
            return false;
        }
        let geo_capability = match action {
            UiAction::UpdateGeoData(_) => Some(crate::ipc::protocol::GEO_DATA_UPDATE),
            UiAction::ImportGeoData(_) => Some(crate::ipc::protocol::GEO_DATA_IMPORT),
            _ => None,
        };
        if let Some(required) = geo_capability
            && !self.state.daemon_capabilities.iter().any(|c| c == required)
        {
            self.state.set_error(crate::domain::AppError::new(
                crate::domain::ErrorCode::Conflict,
                tr(self.lang(), "connection.incompatible"),
            ));
            cx.notify();
            return false;
        }
        if matches!(action, UiAction::MoveProfile { .. })
            && !self
                .state
                .daemon_capabilities
                .iter()
                .any(|c| c == crate::ipc::protocol::PROFILE_ORDER)
        {
            self.state.set_error(crate::domain::AppError::new(
                crate::domain::ErrorCode::Conflict,
                tr(self.lang(), "connection.incompatible"),
            ));
            cx.notify();
            return false;
        }
        if matches!(
            action,
            UiAction::PreviewMergeConfig { .. } | UiAction::PreviewProfileMergeConfig { .. }
        ) && !self
            .state
            .daemon_capabilities
            .iter()
            .any(|c| c == crate::ipc::protocol::MERGE_PREVIEW)
        {
            self.state.set_error(crate::domain::AppError::new(
                crate::domain::ErrorCode::Conflict,
                tr(self.lang(), "connection.incompatible"),
            ));
            cx.notify();
            return false;
        }
        if matches!(
            action,
            UiAction::PinConnectionRule(_) | UiAction::UndoLastPinnedRule
        ) && !self
            .state
            .daemon_capabilities
            .iter()
            .any(|c| c == crate::ipc::protocol::PIN_ROUTE)
        {
            self.state.set_error(crate::domain::AppError::new(
                crate::domain::ErrorCode::Conflict,
                tr(self.lang(), "connection.incompatible"),
            ));
            cx.notify();
            return false;
        }
        let empty_refresh = self.state.selected_profile.is_none()
            && matches!(
                action,
                UiAction::RefreshHome
                    | UiAction::RefreshSettings
                    | UiAction::RefreshProxies
                    | UiAction::RefreshRules
                    | UiAction::UpdateCoreNetworkSettings(_)
                    | UiAction::UpdateSystemProxySettings(_)
            );
        let coalesce_refresh = matches!(
            action,
            UiAction::RefreshHome
                | UiAction::RefreshProxies
                | UiAction::RefreshRules
                | UiAction::RefreshProfiles
                | UiAction::RefreshSettings
                | UiAction::RefreshLogSettings
                | UiAction::RefreshTapStatus
                | UiAction::LoadMcpSnapshot
        );
        let tap_log_poll = matches!(action, UiAction::RefreshTapLogs);
        let requests: Vec<_> = action
            .requests()
            .into_iter()
            .filter(|request| !coalesce_refresh || !self.state.has_pending_refresh(request))
            .filter(|request| {
                // Before a profile is selected, Overview is an onboarding state.
                // Avoid core reads that can only return "no active profile".
                !empty_refresh
                    || !matches!(
                        request,
                        crate::ui::UiRequest::Profile(
                            crate::domain::AppCommand::GetRuntimeSettings
                        ) | crate::ui::UiRequest::Runtime(
                            crate::domain::RuntimeCommand::GetMode
                                | crate::domain::RuntimeCommand::GetNetworkSettings
                                | crate::domain::RuntimeCommand::ListProxyGroups
                                | crate::domain::RuntimeCommand::ListRules
                                | crate::domain::RuntimeCommand::ListProviders
                                | crate::domain::RuntimeCommand::StartRealtime { .. }
                        )
                    )
            })
            .collect();
        // Bound requests retained by the transport and pending UI state together.
        if self.state.pending_request_count() + requests.len() > 32 {
            self.state.set_error(crate::domain::AppError::new(
                crate::domain::ErrorCode::Conflict,
                tr(self.lang(), "connection.busy"),
            ));
            cx.notify();
            return false;
        }
        let operation_id = self.next_operation_id;
        self.next_operation_id = self.next_operation_id.wrapping_add(1).max(1);
        let operation_len = requests.len();
        let mut accepted = false;
        for (operation_index, request) in requests.into_iter().enumerate() {
            let envelope = UiRequestEnvelope {
                request_id: self.next_request_id,
                operation_id,
                operation_index,
                operation_len,
                context,
                request,
            };
            self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
            match self.requests.try_send(envelope.clone()) {
                Ok(()) => {
                    self.state.begin_envelope(&envelope);
                    if self.state.last_error.is_none() {
                        self.suppressed_error_overlay = None;
                    }
                    accepted = true;
                }
                Err(mpsc::TrySendError::Full(_)) => {
                    self.state.set_error(crate::domain::AppError::new(
                        crate::domain::ErrorCode::Conflict,
                        tr(self.lang(), "connection.busy"),
                    ));
                    break;
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    self.state
                        .disconnect(tr(self.lang(), "connection.reconnecting").into());
                    break;
                }
            }
        }
        self.sync_proxies(cx);
        // GetLogs only changes request bookkeeping on acceptance. Rejections remain visible.
        if !tap_log_poll || !accepted {
            cx.notify();
        }
        accepted
    }

    pub(crate) fn daemon_disconnected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let message = tr(self.lang(), "connection.reconnecting");
        self.profile_import.update(cx, |state, cx| {
            if state.pending.take().is_some() {
                state.error = Some(message.into());
                cx.notify();
            }
        });
        self.script_disconnected(cx);
        self.profiles_page.node_pool.clear_delay_batch();
        self.details_request.update(cx, |request, cx| {
            *request = None;
            cx.notify();
        });
        self.state
            .disconnect(tr(self.lang(), "connection.reconnecting").into());
        let sheet = self.sheet_state.read(cx);
        if sheet.pending_yaml.is_some()
            || sheet.pending_merge
            || sheet.pending_profile_merge.is_some()
            || sheet.pending_merged.is_some()
        {
            gpui_kit::component::WindowExt::close_sheet(window, cx);
        }
        self.sheet_state.update(cx, |state, cx| {
            *state = SheetState::default();
            cx.notify();
        });
        self.accent_save_task = None;
        self.automatic_checks.clear();
        self.update_check_task = None;
        self.state.update_checks.clear();
        self.pending_settings_import = None;
        self.pending_proxy_settings = None;
        self.tailscale_form.pending = None;
        self.network_form.cancel_pending();
        self.home_overlay.dismiss_all();
        if self.proxy_page.read(cx).has_active_overlay() {
            self.proxy_page.update(cx, |page, _| page.dismiss_overlay());
        }
        self.connections_inspector.settle_to_target();
        self.log_drawer.reset_closed();
        self.tap_logs_poll_task = None;
        self.tap_diagnosis_poll_task = None;
        self.mitm_page.update(cx, |page, cx| {
            page.cancel_pending_rules_request();
            page.stop_stream(cx);
        });
        self.clear_pending_close_connections();
        self.clear_pending_provider_updates();
        self.sync_proxies(cx);
        let lang = self.lang();
        self.optimization_panel.update(cx, |panel, cx| {
            panel.sync(self.state.optimization.clone(), lang, true, false, cx);
        });
        cx.notify();
    }

    /// Update retained table state on data arrival, never from render.
    pub fn sync_connections(&self, cx: &mut Context<Self>) {
        let snapshot = self.state.connections.clone();
        let proxies = self.state.proxies.clone();
        let lang = self.lang();
        self.connections_table.update(cx, |table, cx| {
            let filter_changed = table.delegate().filter != self.filters.connections;
            let data_changed =
                table
                    .delegate_mut()
                    .sync(snapshot, proxies, self.filters.connections.clone());
            let language_changed = table.delegate_mut().set_language(lang);
            if language_changed {
                table.refresh(cx);
            }
            if data_changed || language_changed {
                pages::connections::sync_table_selected_row(table, cx);
                cx.notify();
            }
            if filter_changed {
                table.scroll_to_row(0, cx);
                self.connections_scroll
                    .scroll_to_item(0, ScrollStrategy::Top);
            }
        });
    }

    pub fn sync_proxies(&self, cx: &mut Context<Self>) {
        self.proxy_page
            .update(cx, |page, cx| page.sync(&self.state, self.lang(), cx));
        let proxies_changed = !std::sync::Arc::ptr_eq(
            &self.connections_table.read(cx).delegate().proxies,
            &self.state.proxies,
        );
        if proxies_changed {
            self.sync_connections(cx);
        }
        self.sync_test_page(cx);
    }

    /// 应用实时事件批，并在 AI 成功执行写操作时弹出温和轻提示。
    pub fn apply_realtime_batch(
        &mut self,
        events: Vec<crate::domain::RealtimeEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.telemetry
            .update(cx, |telemetry, cx| telemetry.apply(&events, cx));
        let was_offline = self.state.core_status == crate::ui::CoreStatus::Offline;
        let had_error = self.state.last_error.is_some();
        let mut redraw = false;
        let mut connections_updated = false;
        let mut reconnecting = false;
        struct NodeProbeFailedToast;
        let mut mcp_toasts = Vec::new();
        let mut hotkey_toasts: Vec<gpui_kit::component::notification::Notification> = Vec::new();
        let mut probe_failure_toasts: Vec<gpui_kit::component::notification::Notification> =
            Vec::new();
        let mut clear_probe_failure_toast = false;
        let mut pending_mcp_auths = Vec::new();
        let mut refresh_tap_status = false;
        let mut node_probe_completed = false;
        let mut node_delay_completed = false;
        let mut network_changed = false;
        let lang = self.lang();
        for event in events {
            redraw |= match &event {
                crate::domain::RealtimeEvent::Log(log) => {
                    self.state.page == Page::Logs && self.log_source == log.source
                }
                crate::domain::RealtimeEvent::Connections(_) => {
                    connections_updated = true;
                    self.state.page == Page::Connections
                }
                crate::domain::RealtimeEvent::Reconnecting { .. } => {
                    reconnecting = true;
                    true
                }
                crate::domain::RealtimeEvent::McpActivity(entry) => {
                    if entry.write_action && entry.ok {
                        mcp_toasts
                            .push(pages::settings::mcp::format_mcp_activity_toast(lang, entry));
                        if entry.target.starts_with("tap_") {
                            refresh_tap_status = true;
                        }
                    }
                    true
                }
                crate::domain::RealtimeEvent::McpAuthPending(request) => {
                    pending_mcp_auths.push(request.clone());
                    true
                }
                crate::domain::RealtimeEvent::McpClientsUpdated(_) => true,
                crate::domain::RealtimeEvent::TunFailureAlert(_) => true,
                crate::domain::RealtimeEvent::GlobalHotkeyStatus(status) => {
                    let prev = &self.state.global_hotkey_status;
                    if prev != status {
                        use crate::domain::{GlobalHotkeyBackendKind, GlobalHotkeyState};
                        match status.state {
                            GlobalHotkeyState::PermissionDenied => {
                                hotkey_toasts.push(
                                    gpui_kit::component::notification::Notification::warning(tr(
                                        lang,
                                        "settings.global_hotkey.status.denied",
                                    )),
                                );
                            }
                            GlobalHotkeyState::Unsupported => {
                                hotkey_toasts.push(
                                    gpui_kit::component::notification::Notification::warning(tr(
                                        lang,
                                        "settings.global_hotkey.status.unsupported",
                                    )),
                                );
                            }
                            GlobalHotkeyState::Failed => {
                                let msg = status.detail.as_deref().map_or_else(
                                    || tr(lang, "settings.global_hotkey.status.failed").to_owned(),
                                    |err| {
                                        crate::i18n::fmt(
                                            lang,
                                            "settings.global_hotkey.status.failed_detail",
                                            &[("error", err)],
                                        )
                                    },
                                );
                                hotkey_toasts.push(
                                    gpui_kit::component::notification::Notification::error(msg),
                                );
                            }
                            GlobalHotkeyState::Active
                                if status.backend == GlobalHotkeyBackendKind::WaylandPortal
                                    && prev.state == GlobalHotkeyState::PendingAuthorization =>
                            {
                                if let Some(trigger) = status.active_trigger.as_deref() {
                                    hotkey_toasts.push(
                                        gpui_kit::component::notification::Notification::success(
                                            crate::i18n::fmt(
                                                lang,
                                                "settings.global_hotkey.status.active_portal",
                                                &[("trigger", trigger)],
                                            ),
                                        ),
                                    );
                                }
                            }
                            _ => {}
                        }
                    }
                    true
                }
                crate::domain::RealtimeEvent::NodeRoutesCompared(_) => {
                    node_probe_completed = true;
                    true
                }
                crate::domain::RealtimeEvent::NodeProbeCompleted { items, .. } => {
                    node_probe_completed = true;
                    let live_items: Vec<_> = items
                        .iter()
                        .filter(|item| !self.state.is_deleted_manual_node_ref(&item.node_ref))
                        .collect();
                    if !live_items.is_empty()
                        && live_items
                            .iter()
                            .all(|item| item.ipv4.is_none() && item.ipv6.is_none())
                    {
                        let count = live_items.len().to_string();
                        let base = i18n::fmt(
                            lang,
                            "profiles.nodepool.probe_all_failed",
                            &[("count", &count)],
                        );
                        let reason = live_items.iter().find_map(|item| {
                            crate::ui::sanitize_node_probe_error(
                                item.ipv4_error.as_deref(),
                                item.ipv6_error.as_deref(),
                            )
                        });
                        let message = match reason {
                            Some(reason) => format!("{base} ({reason})"),
                            None => base,
                        };
                        clear_probe_failure_toast = false;
                        probe_failure_toasts.push(
                            gpui_kit::component::notification::Notification::warning(message)
                                .id::<NodeProbeFailedToast>(),
                        );
                    } else if !live_items.is_empty() {
                        clear_probe_failure_toast = true;
                        probe_failure_toasts.clear();
                    }
                    true
                }
                crate::domain::RealtimeEvent::NodeDelayCompleted { .. } => {
                    node_delay_completed = true;
                    true
                }
                crate::domain::RealtimeEvent::NetworkChanged => {
                    network_changed = true;
                    false
                }
                _ => false,
            };
            self.state.apply_realtime(event);
        }
        for message in mcp_toasts {
            gpui_kit::component::WindowExt::push_notification(
                window,
                gpui_kit::component::notification::Notification::info(message),
                cx,
            );
        }
        for toast in hotkey_toasts {
            gpui_kit::component::WindowExt::push_notification(window, toast, cx);
        }
        if clear_probe_failure_toast
            && window
                .root::<gpui_kit::component::Root>()
                .flatten()
                .is_some()
        {
            gpui_kit::component::WindowExt::remove_notification::<NodeProbeFailedToast>(window, cx);
        }
        for toast in probe_failure_toasts {
            gpui_kit::component::WindowExt::push_notification(window, toast, cx);
        }
        if !pending_mcp_auths.is_empty() {
            #[cfg(not(test))]
            crate::gui::foreground_window(window, cx);
            for request in pending_mcp_auths {
                self.open_mcp_auth_dialog(request, window, cx);
            }
        }
        let recovered = was_offline && self.state.core_status == crate::ui::CoreStatus::Running;
        if recovered || (had_error && self.state.last_error.is_none()) {
            redraw = true;
        }
        if connections_updated && self.state.page == Page::Connections {
            self.sync_connections(cx);
        }
        if reconnecting || recovered {
            self.sync_proxies(cx);
        }
        if refresh_tap_status {
            self.dispatch(UiAction::RefreshTapStatus, cx);
        }
        if node_delay_completed {
            self.pump_node_delay_batch(cx);
        }
        if node_probe_completed {
            self.dispatch(
                UiAction::ListNodes {
                    source: "all".into(),
                    include_hidden: self.state.nodes_include_hidden,
                    profile_id: None,
                },
                cx,
            );
        }
        if network_changed {
            if matches!(self.state.page, Page::Test | Page::Home) {
                self.refresh_local_network_interfaces(cx);
            } else {
                self.pending_local_network_refresh = true;
            }
        }
        if redraw {
            cx.notify();
        }
    }

    pub(crate) fn refresh_local_network_interfaces(&mut self, cx: &mut Context<Self>) {
        self.pending_local_network_refresh = false;
        self.test_page
            .update(cx, |page, cx| page.start_local_network_probe(cx));
    }

    /// Enqueue a group of active connection IDs for bounded, backpressure-aware closure so
    /// large groups (> 32 connections) never hit `MAX_PENDING` or drop close requests.
    pub fn close_connection_group(&mut self, ids: &[String], cx: &mut Context<Self>) {
        const MAX_PENDING_CLOSE_QUEUE: usize = 512;
        if self.state.connection_notice.is_some() {
            return;
        }
        for id in ids {
            if id.is_empty() {
                continue;
            }
            if self.pending_close_connections.len() >= MAX_PENDING_CLOSE_QUEUE {
                break;
            }
            if self.pending_close_set.insert(id.clone()) {
                self.pending_close_connections.push_back(id.clone());
            }
        }
        self.pump_close_connections(cx);
    }

    pub(crate) fn pump_close_connections(&mut self, cx: &mut Context<Self>) {
        const MAX_IN_FLIGHT_GROUP_CLOSE: usize = 8;
        const GROUP_CLOSE_PENDING_HEADROOM: usize = 24;
        if self.state.connection_notice.is_some() {
            self.clear_pending_close_connections();
            return;
        }
        while self.in_flight_group_close.len() < MAX_IN_FLIGHT_GROUP_CLOSE
            && self.state.pending_request_count() < GROUP_CLOSE_PENDING_HEADROOM
        {
            let Some(id) = self.pending_close_connections.pop_front() else {
                break;
            };
            if let Some(request_id) =
                self.dispatch_sheet_request(UiAction::CloseConnection(id.clone()), cx)
            {
                self.in_flight_group_close.insert(request_id, id);
            } else if self.state.connection_notice.is_some() {
                self.clear_pending_close_connections();
                break;
            } else {
                self.pending_close_connections.push_front(id);
                break;
            }
        }
    }

    pub(crate) fn pump_close_connections_after_response(
        &mut self,
        request_id: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        if let Some(req_id) = request_id
            && let Some(id) = self.in_flight_group_close.remove(&req_id)
        {
            self.pending_close_set.remove(&id);
        }
        if !self.pending_close_connections.is_empty() {
            self.pump_close_connections(cx);
        } else if self.in_flight_group_close.is_empty() {
            self.pending_close_set.clear();
        }
    }

    pub(crate) fn clear_pending_close_connections(&mut self) {
        self.pending_close_connections.clear();
        self.pending_close_set.clear();
        self.in_flight_group_close.clear();
    }

    pub fn has_pending_provider_updates(&self) -> bool {
        !self.pending_provider_updates.is_empty() || !self.in_flight_provider_updates.is_empty()
    }

    /// Enqueue all known providers for bounded, backpressure-aware updates so batches never
    /// silently drop trailing providers against `MAX_PENDING` or run while the core is offline.
    pub fn update_all_providers(&mut self, cx: &mut Context<Self>) {
        const MAX_PENDING_PROVIDER_UPDATES: usize = 256;
        if self.state.connection_notice.is_some()
            || self.state.core_status != crate::ui::CoreStatus::Running
        {
            return;
        }
        let targets: Vec<(crate::domain::ProviderKind, String)> = self
            .state
            .providers
            .iter()
            .filter(|provider| provider.is_updatable())
            .map(|provider| (provider.kind, provider.name.clone()))
            .collect();
        for target in targets {
            if self.pending_provider_updates.len() >= MAX_PENDING_PROVIDER_UPDATES {
                break;
            }
            if self.pending_provider_update_set.insert(target.clone()) {
                self.pending_provider_updates.push_back(target);
            }
        }
        self.pump_provider_updates(cx);
    }

    pub(crate) fn pump_provider_updates(&mut self, cx: &mut Context<Self>) {
        const MAX_IN_FLIGHT_PROVIDER_UPDATES: usize = 4;
        const PROVIDER_UPDATE_PENDING_HEADROOM: usize = 24;
        if self.state.connection_notice.is_some()
            || self.state.core_status != crate::ui::CoreStatus::Running
        {
            self.clear_pending_provider_updates();
            return;
        }
        while self.in_flight_provider_updates.len() < MAX_IN_FLIGHT_PROVIDER_UPDATES
            && self.state.pending_request_count() + 2 <= PROVIDER_UPDATE_PENDING_HEADROOM
        {
            let Some((kind, name)) = self.pending_provider_updates.pop_front() else {
                break;
            };
            if let Some(request_id) = self.dispatch_sheet_request(
                UiAction::UpdateProvider {
                    kind,
                    name: name.clone(),
                },
                cx,
            ) {
                self.in_flight_provider_updates
                    .insert(request_id, (kind, name));
            } else if self.state.connection_notice.is_some()
                || self.state.core_status != crate::ui::CoreStatus::Running
            {
                self.clear_pending_provider_updates();
                break;
            } else {
                self.pending_provider_updates.push_front((kind, name));
                break;
            }
        }
    }

    pub(crate) fn pump_provider_updates_after_response(
        &mut self,
        request_id: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        if let Some(req_id) = request_id
            && let Some(target) = self.in_flight_provider_updates.remove(&req_id)
        {
            self.pending_provider_update_set.remove(&target);
        }
        if !self.pending_provider_updates.is_empty() {
            self.pump_provider_updates(cx);
        } else if self.in_flight_provider_updates.is_empty() {
            self.pending_provider_update_set.clear();
        }
    }

    pub(crate) fn clear_pending_provider_updates(&mut self) {
        self.pending_provider_updates.clear();
        self.pending_provider_update_set.clear();
        self.in_flight_provider_updates.clear();
    }

    pub fn test_all_nodes(&mut self, cx: &mut Context<Self>) {
        if self.state.connection_notice.is_some()
            || self.state.core_status == crate::ui::CoreStatus::Offline
        {
            return;
        }
        self.sync_proxies(cx);
        self.proxy_page
            .update(cx, |page, cx| page.test_all_nodes(cx));
        cx.notify();
    }

    pub fn cancel_all_node_tests(&mut self, cx: &mut Context<Self>) {
        self.proxy_page
            .update(cx, |page, cx| page.cancel_all_tests(cx));
        cx.notify();
    }

    /// 任一请求仍在途时返回 true，用于刷新按钮的加载态（防重复提交）。
    pub fn is_pending(&self, keys: &[&'static str]) -> bool {
        keys.iter().any(|key| self.state.pending.contains(key))
    }

    /// Welcome already carries profiles; overlapping page reads share pending requests.
    pub(crate) fn refresh_after_connect(&mut self, cx: &mut Context<Self>) {
        self.state.begin_connect_refresh();
        self.dispatch(UiAction::RefreshHome, cx);
        if self
            .state
            .daemon_capabilities
            .iter()
            .any(|c| c == crate::optimization::CAPABILITY)
        {
            self.state.optimization = Default::default();
            self.dispatch(
                UiAction::Optimization(crate::optimization::Command::GetState),
                cx,
            );
        }
        if self
            .state
            .daemon_capabilities
            .iter()
            .any(|c| c == crate::ipc::protocol::TAP_MITM_V1)
        {
            self.dispatch(UiAction::RefreshTapStatus, cx);
        }
        self.dispatch(UiAction::RefreshSettings, cx);
        self.dispatch(UiAction::RefreshProfiles, cx);
        if !matches!(
            self.state.page,
            Page::Home | Page::Profiles | Page::Settings
        ) {
            self.refresh_current_page(cx);
        }
        self.state.end_connect_refresh();
        self.check_enabled_updates(cx);
        self.update_check_task = Some(cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(24 * 60 * 60))
                    .await;
                if view
                    .update(cx, |view, cx| view.check_enabled_updates(cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    /// 用守护进程握手快照填充领域态，让首帧即具备完整流量曲线与已关闭连接历史。
    pub fn apply_initial_snapshot(
        &mut self,
        initial: crate::ipc::InitialSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.daemon_capabilities = initial.capabilities;
        self.state.last_pinned_rule = None;
        self.state.last_pinned_profile = None;
        pages::connections::pin::clear_pinned_rule_notification(window, cx);
        self.state.authoritative_profile_merge.clear();
        self.state.profile_merge_externally_changed.clear();
        self.script_reconnected(cx);
        self.state.profiles = initial.profiles;
        self.state.set_selected_profile(initial.selected_profile);
        self.state.application_settings = Some(initial.application_settings);
        self.state.runtime_settings = initial.runtime_settings;
        self.state.tun_failure_alert = initial.tun_failure_alert;
        self.state.startup_config_quarantine = initial.startup_config_quarantine;
        self.state.desktop_capabilities = initial.desktop_capabilities;
        self.state.global_hotkey_status = initial.global_hotkey_status;
        self.state.mihomo_version = initial.mihomo_version;
        self.state.network_test_sites = initial.network_test_sites;
        self.state.ip_provider_settings = initial.ip_provider_settings;
        self.state.network_test_config_revision =
            self.state.network_test_config_revision.wrapping_add(1);
        if let Some(enabled) = initial.global_script_enabled {
            self.profiles_page.script_enabled.insert(None, enabled);
        }
        if let Some(id) = self.state.selected_profile.clone()
            && let Some(enabled) = initial.active_profile_script_enabled
        {
            self.profiles_page.script_enabled.insert(Some(id), enabled);
        }
        if let Some(enabled) = initial.global_merge_enabled {
            self.state.merge_config_enabled = Some(enabled);
        }
        if let Some(enabled_ids) = initial.profile_merges_enabled {
            self.state.profile_merge_enabled.clear();
            for profile in &self.state.profiles {
                let enabled = enabled_ids.contains(&profile.id);
                self.state
                    .profile_merge_enabled
                    .insert(profile.id.clone(), enabled);
            }
        } else if let Some(id) = self.state.selected_profile.clone()
            && let Some(enabled) = initial.active_profile_merge_enabled
        {
            self.state.profile_merge_enabled.insert(id, enabled);
        }
        self.state.seed_recent_logs(initial.recent_logs);
        self.state.closed_connections = initial.closed_connections;
        if !self.state.closed_connections.is_empty() {
            let closed = self.state.closed_connections.clone();
            self.connections_table.update(cx, |table, cx| {
                if table.delegate_mut().seed_closed(&closed) {
                    pages::connections::sync_table_selected_row(table, cx);
                    cx.notify();
                }
            });
        }
        if !initial.traffic_history.is_empty()
            || initial.traffic_peak_up > 0
            || initial.traffic_peak_down > 0
            || initial.traffic_total_up > 0
            || initial.traffic_total_down > 0
        {
            if let Some(last) = initial.traffic_history.last() {
                self.state.traffic = Some(last.clone());
            }
            self.telemetry.update(cx, |telemetry, cx| {
                telemetry.seed_initial(
                    &initial.traffic_history,
                    initial.traffic_peak_up,
                    initial.traffic_peak_down,
                    initial.traffic_total_up,
                    initial.traffic_total_down,
                    cx,
                );
            });
        }
        self.sync_theme(window, cx);
        self.sync_form_inputs(window, cx);
        self.sync_connections(cx);
        self.sync_proxies(cx);
    }

    /// 切换页面，并触发该页需要的首批数据加载。
    pub fn navigate(&mut self, page: Page, cx: &mut Context<Self>) {
        let changing_page = self.state.page != page;
        if page != Page::Settings {
            self.pending_clear_settings_search = true;
        }
        if page != Page::Home {
            self.home_overlay.dismiss_all();
        }
        if page != Page::Proxies && self.proxy_page.read(cx).has_active_overlay() {
            self.proxy_page.update(cx, |page, _| page.dismiss_overlay());
        }
        if page != Page::Connections {
            self.connections_inspector.settle_to_target();
        }
        if page != Page::Logs {
            self.log_drawer.reset_closed();
            self.tap_logs_poll_task = None;
        }
        if !matches!(page, Page::Mitm | Page::Settings) {
            self.tap_diagnosis_poll_task = None;
        }
        self.optimization_overlay.close(cx.reduce_motion());
        self.pipeline_beam.update(cx, |beam, cx| {
            beam.set_on_home(page == Page::Home, cx);
        });
        self.traffic_chart.update(cx, |chart, cx| {
            chart.set_on_home(page == Page::Home, cx);
        });
        self.telemetry_kpi.update(cx, |kpi, cx| {
            kpi.set_on_home(page == Page::Home, cx);
        });
        self.sidebar_traffic.update(cx, |strip, cx| {
            strip.set_visible(page != Page::Home, cx);
        });
        let _ = changing_page;
        self.dispatch(UiAction::Navigate(page), cx);
        if page == Page::Connections {
            self.sync_connections(cx);
        }
        let prev_local_network_gen = self.test_page.read(cx).local_network_gen();
        if page == Page::Test {
            if self.state.rules.is_empty() {
                self.dispatch(UiAction::RefreshRules, cx);
            }
            if self.state.proxies.groups.is_empty() {
                self.dispatch(UiAction::RefreshProxies, cx);
            }
            self.sync_test_page(cx);
            if self.test_page.read(cx).should_auto_probe_on_enter() {
                self.trigger_test_page_full_probe(cx);
            }
        }
        if self.pending_local_network_refresh && matches!(page, Page::Home | Page::Test) {
            if self.test_page.read(cx).local_network_gen() != prev_local_network_gen {
                self.pending_local_network_refresh = false;
            } else {
                self.refresh_local_network_interfaces(cx);
            }
        }
        self.refresh_current_page(cx);
    }

    /// 清空设置页搜索框与待清理标记。
    pub fn clear_settings_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_clear_settings_search = false;
        if !self.settings_search.read(cx).value().is_empty() {
            self.settings_search
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    /// 深链直达设置页特定分类，同时清空旧搜索词以避免被上次搜索过滤遮挡。
    pub fn navigate_to_settings_category(
        &mut self,
        category: pages::settings::SettingsCategory,
        cx: &mut Context<Self>,
    ) {
        self.settings_category = category;
        self.pending_clear_settings_search = true;
        self.navigate(Page::Settings, cx);
    }

    /// 深链直达「设置 → 抓包」。
    pub fn open_mitm_settings(&mut self, cx: &mut Context<Self>) {
        self.navigate_to_settings_category(pages::settings::SettingsCategory::Mitm, cx);
    }

    /// 复核当前 MitM 实例 ID 一致后跳转到指定流量，禁止跨实例/跨库定位。
    pub(crate) fn locate_mitm_flow(
        &mut self,
        expected_instance_id: &str,
        flow_id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if flow_id <= 0
            || !pages::settings::mcp::matches_current_tap_instance(
                &self.state.tap_status,
                expected_instance_id,
            )
        {
            gpui_kit::component::WindowExt::push_notification(
                window,
                gpui_kit::component::notification::Notification::warning(tr(
                    self.lang(),
                    "mcp.audit.instance_mismatch",
                )),
                cx,
            );
            return false;
        }
        self.navigate(Page::Mitm, cx);
        self.sync_mitm_page(window, cx);
        self.mitm_page.update(cx, |page, cx| {
            page.locate_flow(flow_id, window, cx);
        });
        cx.notify();
        true
    }

    /// 复核当前 MitM 实例 ID 一致后停止抓包会话，避免误停已切换的新实例。
    pub(crate) fn stop_mitm_for_instance(
        &mut self,
        expected_instance_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !pages::settings::mcp::matches_current_tap_instance(
            &self.state.tap_status,
            expected_instance_id,
        ) {
            gpui_kit::component::WindowExt::push_notification(
                window,
                gpui_kit::component::notification::Notification::warning(tr(
                    self.lang(),
                    "mcp.audit.instance_mismatch",
                )),
                cx,
            );
            return false;
        }
        self.dispatch(
            UiAction::StopTapInstance(expected_instance_id.to_owned()),
            cx,
        );
        true
    }

    pub(crate) fn restore_root_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
    }

    pub(crate) fn tun_dns_notice(&self) -> Option<&'static str> {
        #[cfg(any(target_os = "linux", test))]
        if self
            .state
            .network_settings
            .as_ref()
            .is_some_and(|s| s.tun_enabled)
            && let Some(warning) = self.tun_dns_warning
        {
            return Some(tr(self.lang(), warning.label()));
        }
        None
    }

    #[cfg(any(target_os = "linux", test))]
    fn sync_tun_dns_check(&mut self, active: bool, cx: &mut Context<Self>) {
        if !cfg!(all(target_os = "linux", not(test)))
            || !self
                .state
                .network_settings
                .as_ref()
                .is_some_and(|s| s.tun_enabled)
        {
            self.tun_dns_task = None;
            self.tun_dns_warning = None;
            return;
        }
        if !active || !matches!(self.state.page, Page::Home | Page::Settings) {
            self.tun_dns_task = None;
            return;
        }
        if self.tun_dns_task.is_some() {
            return;
        }
        self.tun_dns_task = Some(cx.spawn(async move |view, cx| {
            loop {
                let status = cx
                    .background_executor()
                    .spawn(async { crate::platform::tun_dns::check() })
                    .await;
                if view
                    .update(cx, |this, cx| {
                        if this.tun_dns_warning != status {
                            this.tun_dns_warning = status;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(30))
                    .await;
            }
        }));
    }

    fn sync_tap_logs_polling(&mut self, window: &Window, cx: &mut Context<Self>) {
        let should_poll = self.state.page == Page::Logs
            && self.log_source == pages::logs::LogSource::Tap
            && self.state.tap_status.running
            && window.is_window_active();
        if !should_poll {
            self.tap_logs_poll_task = None;
            return;
        }
        if self.tap_logs_poll_task.is_some() {
            return;
        }
        self.tap_logs_poll_task = Some(cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let keep_going = view
                    .update(cx, |this, cx| {
                        let active = this.state.page == Page::Logs
                            && this.log_source == pages::logs::LogSource::Tap
                            && this.state.tap_status.running;
                        if active {
                            this.dispatch(UiAction::RefreshTapLogs, cx);
                        } else {
                            this.tap_logs_poll_task = None;
                        }
                        active
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    #[cfg(test)]
    pub(crate) fn has_tap_logs_poll_task(&self) -> bool {
        self.tap_logs_poll_task.is_some()
    }

    fn sync_tap_diagnosis_polling(&mut self, window: &Window, cx: &mut Context<Self>) {
        let should_poll = matches!(self.state.page, Page::Mitm | Page::Settings)
            && self.state.tap_status.running
            && self
                .state
                .tap_status
                .diagnosis
                .as_ref()
                .is_some_and(|d| !d.taken_over)
            && window.is_window_active();
        if !should_poll {
            self.tap_diagnosis_poll_task = None;
            return;
        }
        if self.tap_diagnosis_poll_task.is_some() {
            return;
        }
        self.tap_diagnosis_poll_task = Some(cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(5))
                    .await;
                let keep_going = view
                    .update(cx, |this, cx| {
                        let active = matches!(this.state.page, Page::Mitm | Page::Settings)
                            && this.state.tap_status.running
                            && this
                                .state
                                .tap_status
                                .diagnosis
                                .as_ref()
                                .is_some_and(|d| !d.taken_over);
                        if active {
                            this.dispatch(UiAction::RefreshTapStatus, cx);
                        } else {
                            this.tap_diagnosis_poll_task = None;
                        }
                        active
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    /// 刷新当前页；连接与日志内容走实时推送，日志页另刷新最低日志等级。
    pub(crate) fn refresh_current_page(&mut self, cx: &mut Context<Self>) {
        match self.state.page {
            Page::Home => self.dispatch(UiAction::RefreshHome, cx),
            Page::Proxies => self.dispatch(UiAction::RefreshProxies, cx),
            Page::Profiles => self.dispatch(UiAction::RefreshProfiles, cx),
            Page::Rules => self.dispatch(UiAction::RefreshRules, cx),
            Page::Settings => {
                self.dispatch(UiAction::RefreshSettings, cx);
                if matches!(
                    self.settings_category,
                    pages::settings::SettingsCategory::Mitm
                        | pages::settings::SettingsCategory::Core
                        | pages::settings::SettingsCategory::Mcp
                ) {
                    self.dispatch(UiAction::RefreshTapStatus, cx);
                }
            }
            Page::Logs => {
                self.dispatch(UiAction::RefreshLogSettings, cx);
                if self.log_source == pages::logs::LogSource::Tap {
                    self.dispatch(UiAction::RefreshTapStatus, cx);
                    self.dispatch(UiAction::RefreshTapLogs, cx);
                }
            }
            Page::Connections => {}
            Page::Test => {}
            Page::DesignSystem => {}
            Page::Mitm => {
                self.dispatch(UiAction::RefreshTapStatus, cx);
                let should_load_rules = {
                    let page = self.mitm_page.read(cx);
                    page.active_tab == pages::mitm::MitmTab::Rules
                        && (!page.rules_loaded || !page.is_rules_dirty(cx))
                        && !page.has_pending_rules_request()
                };
                if should_load_rules {
                    self.load_mitm_rules(cx);
                }
            }
        }
    }

    pub(crate) fn effective_theme_mode(&self, window: &Window) -> ThemeMode {
        let preference = self
            .state
            .application_settings
            .as_ref()
            .map_or(ThemePreference::System, |snapshot| snapshot.settings.theme);
        match preference {
            ThemePreference::Light => ThemeMode::Light,
            ThemePreference::Dark => ThemeMode::Dark,
            ThemePreference::System => ThemeMode::from(window.appearance()),
        }
    }

    /// 立即应用并持久化主题主色；传 `None` 恢复 A 版品牌默认配色。
    pub fn set_accent_color(
        &mut self,
        accent: Option<AccentColor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pending_preview = self.accent_save_task.take().is_some();
        if self.accent_color_picker.read(cx).is_open() {
            self.accent_color_picker
                .update(cx, |picker, cx| picker.set_open(false, cx));
        }
        let Some(snapshot) = self.state.application_settings.as_mut() else {
            return;
        };
        if !pending_preview && snapshot.settings.accent_color == accent {
            return;
        }
        snapshot.settings.accent_color = accent;
        let updated = snapshot.settings.clone();
        self.sync_theme(window, cx);
        self.sync_form_inputs(window, cx);
        self.dispatch(UiAction::UpdateSettings(updated), cx);
        cx.notify();
    }

    fn handle_accent_picker_change(
        &mut self,
        accent: AccentColor,
        persist_now: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if persist_now {
            self.set_accent_color(Some(accent), window, cx);
            return;
        }
        let Some(snapshot) = self.state.application_settings.as_mut() else {
            return;
        };
        if snapshot.settings.accent_color == Some(accent) {
            return;
        }
        snapshot.settings.accent_color = Some(accent);
        self.sync_theme(window, cx);
        cx.notify();
        self.accent_save_task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(200))
                .await;
            let _ = view.update(cx, |this, cx| {
                this.accent_save_task = None;
                // A settings refresh during the drag may have returned the previous
                // color. Preserve the final slider value together with other edits.
                if let Some(snapshot) = &this.state.application_settings {
                    let mut settings = snapshot.settings.clone();
                    settings.accent_color = Some(accent);
                    this.dispatch(UiAction::UpdateSettings(settings), cx);
                }
            });
        }));
    }

    /// 按设置里的主题偏好与主题主色同步 GPUI Kit 主题；`System` 跟随当前窗口外观。
    pub fn sync_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mode = self.effective_theme_mode(window);
        let accent = self
            .state
            .application_settings
            .as_ref()
            .and_then(|snapshot| snapshot.settings.accent_color);
        let next = (mode, accent);
        if self.applied_theme != Some(next) {
            self.applied_theme = Some(next);
            Theme::change(mode, Some(window), cx);
            crate::appearance::apply_with_accent(mode, accent, cx);
            crate::gui::configure_windows_window_chrome(window, mode.is_dark());
            cx.refresh_windows();
        }
    }
}

const MAX_VISIBLE_QUARANTINE_FILES: usize = 3;

pub(crate) fn format_quarantined_files_summary(lang: Lang, files: &[String]) -> Option<String> {
    if files.is_empty() {
        return None;
    }
    let sep = if lang == Lang::ZhCn { "、" } else { ", " };
    let display = if files.len() <= MAX_VISIBLE_QUARANTINE_FILES {
        files.join(sep)
    } else {
        let head = files[..MAX_VISIBLE_QUARANTINE_FILES].join(sep);
        let more = (files.len() - MAX_VISIBLE_QUARANTINE_FILES).to_string();
        i18n::fmt(
            lang,
            "startup.quarantine.files_more",
            &[("files", &head), ("more", &more)],
        )
    };
    Some(i18n::fmt(
        lang,
        "startup.quarantine.files",
        &[("files", &display)],
    ))
}

pub(crate) fn format_tun_alert_summary(
    lang: Lang,
    alert: &crate::domain::TunFailureAlert,
) -> String {
    let reason = tr(lang, alert.reason.label_key());
    if alert.reason == crate::domain::TunFailureReason::RecoveryInterrupted {
        return reason.to_owned();
    }
    let attempts = alert.attempts.to_string();
    i18n::fmt(
        lang,
        "tun.alert.summary",
        &[("reason", reason), ("attempts", &attempts)],
    )
}

const MAX_TUN_ALERT_DETAIL_CHARS: usize = 180;
const MAX_OPERATION_ERROR_CHARS: usize = 280;

fn compact_overlay_text(raw: &str, max_chars: usize) -> Option<String> {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let mut chars = collapsed.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        let shortened: String = prefix.chars().take(max_chars.saturating_sub(1)).collect();
        Some(format!("{shortened}…"))
    } else {
        Some(prefix)
    }
}

/// Calm single-layer opaque tonal banner surface (zero double borders, soft semantic wash).
fn calm_banner_surface<E: Element + Styled>(
    content: E,
    accent: cell_ui::Tone,
    wash_amount: f32,
    cx: &App,
) -> impl IntoElement {
    let fill = mix(ink(c::CARD, cx), ink(accent, cx), wash_amount);
    let border = ink_alpha(accent, 0.20, cx);
    content.squircle_look(
        cell_radius::CARD,
        Look::new()
            .fill(fill)
            .border(line::HAIRLINE, border)
            .shadows(cell_ui::skin::card(cx))
            .clip(),
    )
}

impl MainView {
    /// Floating bottom-right runtime notices (Linux Helper auth, Daemon disconnected, TUN failure)
    /// rendered inside `floating-bottom-right-overlays` with zero layout shift.
    fn render_runtime_notices(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut notices = Vec::new();
        let fg = ink(c::FOREGROUND, cx);
        #[cfg(target_os = "linux")]
        if self.is_pending(&["helper_write"]) {
            let notice = h_flex()
                .id("helper-authorization")
                .debug_selector(|| "helper-authorization-notice".into())
                .block_mouse_except_scroll()
                .w_full()
                .items_center()
                .gap(px(space::_10))
                .px(px(space::_14))
                .py(px(space::_12))
                .child(CellIcon::Info.el(cell_icon::MD, ink(c::INFO, cx)))
                .child(
                    cell_bridge::fade_text(
                        tr(self.lang(), "settings.system.helper.wait_linux"),
                        style::NOTE,
                        false,
                        fg,
                        cx,
                    )
                    .flex_1(),
                );
            notices.push(calm_banner_surface(notice, c::INFO, 0.08, cx).into_any_element());
        }
        if let Some(message) = &self.state.connection_notice {
            let notice = h_flex()
                .id("daemon-connection")
                .debug_selector(|| "daemon-connection-notice".into())
                .block_mouse_except_scroll()
                .w_full()
                .items_center()
                .gap(px(space::_10))
                .px(px(space::_14))
                .py(px(space::_12))
                .child(CellIcon::TriangleAlert.el(cell_icon::MD, ink(c::WARNING, cx)))
                .child(
                    cell_bridge::fade_text(message.clone(), style::NOTE, false, fg, cx).flex_1(),
                );
            notices.push(calm_banner_surface(notice, c::WARNING, 0.08, cx).into_any_element());
        }
        if let Some(alert) = &self.state.tun_failure_alert {
            notices.push(self.render_tun_failure_banner(alert, cx).into_any_element());
        }
        notices
    }

    /// Floating bottom-right toast for startup config quarantine (zero layout shift).
    fn render_startup_config_quarantine_toast(
        &self,
        notice: &crate::domain::StartupConfigQuarantineNotice,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let lang = self.lang();
        let fg = ink(c::FOREGROUND, cx);
        let muted_fg = ink(c::MUTED_FOREGROUND, cx);
        let warning = ink(c::WARNING, cx);
        let backup_dir = notice.backup_dir.clone();
        let files_text = format_quarantined_files_summary(lang, &notice.files);

        let inner = v_flex()
            .id("startup-config-quarantine-toast")
            .debug_selector(|| "startup-config-quarantine-toast".into())
            .block_mouse_except_scroll()
            .w_full()
            .px(px(space::_14))
            .py(px(space::_12))
            .gap(px(space::_8))
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(space::_8))
                    .child(
                        h_flex()
                            .items_start()
                            .gap(px(space::_10))
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .mt(px(space::_2))
                                    .child(CellIcon::TriangleAlert.el(cell_icon::MD, warning)),
                            )
                            .child(
                                v_flex()
                                    .gap(px(space::_4))
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        cell_bridge::fade_text(
                                            tr(lang, "startup.quarantine.banner"),
                                            style::BASE,
                                            false,
                                            fg,
                                            cx,
                                        )
                                        .w_full(),
                                    )
                                    .when_some(files_text, |col, text| {
                                        col.child(
                                            cell_bridge::fade_text(
                                                text,
                                                style::NOTE,
                                                false,
                                                muted_fg,
                                                cx,
                                            )
                                            .w_full(),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        Button::new("startup-quarantine-dismiss")
                            .debug_selector(|| "startup-quarantine-dismiss".into())
                            .accessibility_label(tr(lang, "startup.quarantine.dismiss"))
                            .tooltip(tr(lang, "startup.quarantine.dismiss"))
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
                            .flex_shrink_0()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.startup_config_quarantine = None;
                                this.dispatch(UiAction::DismissStartupConfigQuarantine, cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .justify_end()
                    .gap(px(space::_8))
                    .child(
                        Button::new("startup-quarantine-open-backup")
                            .debug_selector(|| "startup-quarantine-open-backup".into())
                            .icon(IconName::ExternalLink)
                            .label(tr(lang, "startup.quarantine.open_backup"))
                            .xsmall()
                            .ghost()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let data_dir = this
                                    .state
                                    .application_settings
                                    .as_ref()
                                    .map(|s| s.data_directory.as_str())
                                    .filter(|s| !s.is_empty())
                                    .map(std::path::PathBuf::from)
                                    .or_else(|| crate::daemon::data_directory().ok());
                                let result = match data_dir {
                                    Some(dir) => crate::gui::open_quarantine_backup_directory(
                                        &dir,
                                        std::path::Path::new(&backup_dir),
                                    ),
                                    None => Err("data directory unavailable".into()),
                                };
                                if let Err(error) = result {
                                    let message = i18n::fmt(
                                        this.lang(),
                                        "startup.quarantine.open_failed",
                                        &[("error", &error)],
                                    );
                                    gpui_kit::component::WindowExt::push_notification(
                                        window,
                                        gpui_kit::component::notification::Notification::error(
                                            message,
                                        ),
                                        cx,
                                    );
                                }
                            })),
                    ),
            );
        calm_banner_surface(inner, c::WARNING, 0.08, cx)
    }

    /// Floating bottom-right card for persistent TUN failure (zero layout shift).
    fn render_tun_failure_banner(
        &self,
        alert: &crate::domain::TunFailureAlert,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let lang = self.lang();
        let fg = ink(c::FOREGROUND, cx);
        let muted_fg = ink(c::MUTED_FOREGROUND, cx);
        let danger = ink(c::DESTRUCTIVE, cx);
        let danger_text = ink(c::DESTRUCTIVE_TEXT, cx);
        let summary = format_tun_alert_summary(lang, alert);
        let suggestion = tr(lang, alert.reason.suggestion_key()).to_owned();
        let detail = compact_overlay_text(&alert.last_error, MAX_TUN_ALERT_DETAIL_CHARS)
            .map(|error| i18n::fmt(lang, "tun.alert.detail", &[("error", &error)]));
        let diagnostics = alert.diagnostics.clone();
        let tun_busy = self.is_pending(&["network_settings_write"]);
        let can_retry_directly = !crate::identity::AppChannel::current().is_dev()
            && self.state.network_settings.is_some()
            && !matches!(
                self.state.helper_status,
                Some(
                    crate::domain::HelperStatus::NotInstalled
                        | crate::domain::HelperStatus::Incompatible { .. }
                )
            );

        let inner = v_flex()
            .id("tun-failure-banner")
            .debug_selector(|| "tun-failure-banner".into())
            .block_mouse_except_scroll()
            .w_full()
            .px(px(space::_14))
            .py(px(space::_12))
            .gap(px(space::_8))
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(space::_8))
                    .child(
                        h_flex()
                            .items_start()
                            .gap(px(space::_10))
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .mt(px(space::_2))
                                    .child(CellIcon::TriangleAlert.el(cell_icon::MD, danger)),
                            )
                            .child(
                                v_flex()
                                    .gap(px(space::_4))
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        cell_bridge::fade_text(
                                            tr(lang, "tun.alert.title"),
                                            style::BASE,
                                            false,
                                            danger_text,
                                            cx,
                                        )
                                        .w_full(),
                                    )
                                    .child(
                                        cell_bridge::fade_text(
                                            summary,
                                            style::NOTE,
                                            false,
                                            fg,
                                            cx,
                                        )
                                        .w_full(),
                                    )
                                    .when_some(detail, |col, detail| {
                                        col.child(
                                            div()
                                                .type_style(style::NOTE)
                                                .text_color(muted_fg)
                                                .child(detail),
                                        )
                                    })
                                    .child(
                                        div()
                                            .type_style(style::NOTE)
                                            .text_color(muted_fg)
                                            .child(suggestion),
                                    ),
                            ),
                    )
                    .child(
                        Button::new("tun-alert-dismiss")
                            .debug_selector(|| "tun-alert-dismiss".into())
                            .accessibility_label(tr(lang, "tun.alert.action.dismiss"))
                            .tooltip(tr(lang, "tun.alert.action.dismiss"))
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
                            .flex_shrink_0()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.tun_failure_alert = None;
                                this.dispatch(UiAction::DismissTunFailureAlert, cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(px(space::_6))
                    .child(
                        Button::new("tun-alert-copy-diagnostics")
                            .debug_selector(|| "tun-alert-copy-diagnostics".into())
                            .icon(IconName::Copy)
                            .label(tr(lang, "tun.alert.action.copy_diagnostics"))
                            .xsmall()
                            .ghost()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    diagnostics.clone(),
                                ));
                                gpui_kit::component::WindowExt::push_notification(
                                    window,
                                    gpui_kit::component::notification::Notification::info(
                                        tr(this.lang(), "tun.alert.diagnostics_copied"),
                                    ),
                                    cx,
                                );
                            })),
                    )
                    .when(can_retry_directly, |row| {
                        row.child(
                            Button::new("tun-alert-retry")
                                .debug_selector(|| "tun-alert-retry".into())
                                .icon(IconName::RotateCw)
                                .label(tr(lang, "tun.alert.action.retry"))
                                .xsmall()
                                .ghost()
                                .loading(tun_busy)
                                .disabled(tun_busy)
                                .when(!tun_busy, |b| b.cursor_pointer())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(mut settings) =
                                        this.state.network_settings.clone()
                                    {
                                        settings.tun_enabled = true;
                                        this.dispatch(
                                            UiAction::UpdateNetworkSettings(settings),
                                            cx,
                                        );
                                    }
                                })),
                        )
                    })
                    .child(
                        Button::new("tun-alert-open-settings")
                            .debug_selector(|| "tun-alert-open-settings".into())
                            .label(tr(lang, "tun.alert.action.open_settings"))
                            .xsmall()
                            .ghost()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate_to_settings_category(
                                    pages::settings::SettingsCategory::Network,
                                    cx,
                                );
                            })),
                    ),
            );
        calm_banner_surface(inner, c::DESTRUCTIVE, 0.07, cx)
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A reviewed application update will close the GUI. Keep the draft
        // state unchanged while the daemon verifies and prepares the package.
        if self.is_pending(&["app_update_write"]) {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(cx.theme().foreground)
                .child(tr(self.lang(), "updates.installing"))
                .into_any_element();
        }
        self.optimization_overlay.begin_frame(window, cx);
        let optimization_open = self.optimization_overlay.is_open();
        let page = self.state.page;
        let is_home = page == Page::Home;
        if page != Page::Home
            || !window.is_window_active()
            || optimization_open
            || gpui_kit::component::WindowExt::has_active_sheet(window, cx)
        {
            self.home_overlay.dismiss_all();
        } else {
            self.home_overlay.begin_frame(window, cx);
        }
        if page != Page::Connections || !window.is_window_active() {
            self.connections_inspector.settle_to_target();
        } else {
            let narrow = pages::connections::available_content_width(self, window)
                < crate::appearance::metrics::CONNECTIONS_NARROW_BREAKPOINT;
            self.connections_inspector
                .sync_viewport(narrow, cx.reduce_motion());
            self.connections_inspector.begin_frame(window, cx);
        }
        if self.proxy_page.read(cx).has_active_overlay()
            && (page != Page::Proxies
                || !window.is_window_active()
                || optimization_open
                || gpui_kit::component::WindowExt::has_active_sheet(window, cx))
        {
            self.proxy_page.update(cx, |page, _| page.dismiss_overlay());
        }
        if page != Page::Logs {
            self.log_drawer.reset_closed();
        } else {
            self.log_drawer.begin_frame(window, cx);
        }
        #[cfg(any(target_os = "linux", test))]
        self.sync_tun_dns_check(window.is_window_active(), cx);
        self.sync_tap_logs_polling(window, cx);
        self.sync_tap_diagnosis_polling(window, cx);
        if page != Page::Settings || self.pending_clear_settings_search {
            self.clear_settings_search(window, cx);
        }
        if !is_home {
            self.pipeline_beam.update(cx, |beam, cx| {
                beam.set_on_home(false, cx);
            });
            self.traffic_chart.update(cx, |chart, cx| {
                chart.set_on_home(false, cx);
            });
            self.telemetry_kpi.update(cx, |kpi, cx| {
                kpi.set_on_home(false, cx);
            });
        }
        let content = match page {
            Page::Home => pages::home::render(self, window, cx),
            Page::Proxies => pages::proxies::render(self, cx),
            Page::Profiles => pages::profiles::render(self, window, cx),
            Page::Connections => pages::connections::render(self, window, cx),
            Page::Rules => pages::rules::render(self, cx),
            Page::Test => pages::test::render(self, window, cx),
            Page::Mitm => pages::mitm::render(self, window, cx),
            Page::Logs => pages::logs::render(self, window, cx),
            Page::Settings => pages::settings::render(self, window, cx),
            Page::DesignSystem => pages::design_system::render(self, window, cx),
        };

        // Each page owns its scrollable body; shared chrome never retains page offsets.
        let content_area = v_flex()
            .id("page-content")
            .debug_selector(|| "page-content".into())
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(content);
        let mut has_new_notification = false;
        if window
            .root::<gpui_kit::component::Root>()
            .flatten()
            .is_some()
        {
            let active_notifications = gpui_kit::component::WindowExt::notifications(window, cx);
            let mut current_notification_ids = HashSet::with_capacity(active_notifications.len());
            for note in active_notifications.iter() {
                let id = note.entity_id();
                if !self.seen_notification_ids.contains(&id) {
                    has_new_notification = true;
                }
                current_notification_ids.insert(id);
            }
            self.seen_notification_ids = current_notification_ids;
        }
        let error = match self.state.last_error.clone() {
            Some(err) => {
                if has_new_notification {
                    self.suppressed_error_overlay = Some(err);
                    None
                } else if self.suppressed_error_overlay.as_ref() == Some(&err) {
                    None
                } else {
                    self.suppressed_error_overlay = None;
                    Some(err)
                }
            }
            None => {
                self.suppressed_error_overlay = None;
                None
            }
        };
        let window_inset = crate::appearance::metrics::WINDOW_INSET;
        let desktop_titlebar = uses_desktop_titlebar(window);
        #[cfg(target_os = "linux")]
        let corner_radii = gpui_kit::component::window_corner_radii(window, cx);
        let sidebar = self.sidebar(window, cx);
        let runtime_notices = self.render_runtime_notices(cx);
        let top_drag = (!desktop_titlebar).then(|| {
            pages::components::window_drag_region("window-top-drag", window, cx)
                .debug_selector(|| "window-top-drag".into())
                .w_full()
                .h(px(window_inset))
                .flex_shrink_0()
        });
        let cell_window_bg = ink(c::WINDOW, cx);
        let cell_content_bg = ink(c::BACKGROUND, cx);
        let cell_hairline = ink(c::HAIRLINE, cx);
        let cell_fg = ink(c::FOREGROUND, cx);
        let content_pane_look = Look::new()
            .fill(cell_content_bg)
            .border(line::HAIRLINE, cell_hairline)
            .clip();
        let content_column = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .pr(px(window_inset))
            .pb(px(window_inset))
            .when_some(top_drag, |this, drag| this.child(drag))
            .child(
                cell_ui::SurfaceExt::surface(
                    v_flex()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .debug_selector(|| "content-pane".into())
                        .child(content_area)
                        .when(
                            !runtime_notices.is_empty()
                                || self.state.startup_config_quarantine.is_some()
                                || error.is_some(),
                            |this| {
                                let overlay_max_h =
                                    (window.viewport_size().height - px(96.)).max(px(220.));
                                this.child(
                                    div()
                                        .debug_selector(|| "floating-bottom-right-overlays".into())
                                        .absolute()
                                        .bottom(px(16.))
                                        .right(px(16.))
                                        .w(px(420.))
                                        .max_w(px(420.))
                                        .max_h(overlay_max_h)
                                        .flex()
                                        .flex_col()
                                        .min_h_0()
                                        .child(
                                            v_flex()
                                                .id("floating-bottom-right-overlays-scroll")
                                                .w_full()
                                                .h_auto()
                                                .max_h(overlay_max_h)
                                                .min_h_0()
                                                .overflow_y_scrollbar()
                                                .child(
                                                    v_flex()
                                                        .w_full()
                                                        .gap(px(8.))
                                                        .children(runtime_notices)
                                                        .when_some(
                                                            self.state
                                                                .startup_config_quarantine
                                                                .as_ref(),
                                                            |stack, notice| {
                                                                stack.child(
                                                                    self.render_startup_config_quarantine_toast(
                                                                        notice, cx,
                                                                    ),
                                                                )
                                                            },
                                                        )
                                                        .when_some(error, |stack, error| {
                                                            let detail = i18n::operation_error_message(self.lang(), &error);
                                                            let message = compact_overlay_text(
                                                                detail,
                                                                MAX_OPERATION_ERROR_CHARS,
                                                            )
                                                            .unwrap_or_else(|| detail.to_owned());
                                                            let title = i18n::fmt_alert_title(
                                                                self.lang(),
                                                                &format!("{:?}", error.code),
                                                            );
                                                            let inner = v_flex()
                                                                .id("global-operation-error")
                                                                .debug_selector(|| {
                                                                    "global-operation-error-overlay"
                                                                        .into()
                                                                })
                                                                .block_mouse_except_scroll()
                                                                .w_full()
                                                                .px(px(space::_14))
                                                                .py(px(space::_12))
                                                                .gap(px(space::_6))
                                                                .child(
                                                                    h_flex()
                                                                        .items_start()
                                                                        .justify_between()
                                                                        .gap(px(space::_8))
                                                                        .child(
                                                                            h_flex()
                                                                                .items_start()
                                                                                .gap(px(space::_10))
                                                                                .min_w_0()
                                                                                .flex_1()
                                                                                .child(
                                                                                    div()
                                                                                        .flex_shrink_0()
                                                                                        .mt(px(space::_2))
                                                                                        .child(
                                                                                            CellIcon::CrossCircle.el(
                                                                                                cell_icon::MD,
                                                                                                ink(c::DESTRUCTIVE, cx),
                                                                                            ),
                                                                                        ),
                                                                                )
                                                                                .child(
                                                                                    cell_bridge::fade_text(
                                                                                        title,
                                                                                        style::BASE,
                                                                                        false,
                                                                                        ink(c::DESTRUCTIVE_TEXT, cx),
                                                                                        cx,
                                                                                    )
                                                                                    .flex_1(),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            Button::new("global-operation-error-close")
                                                                                .icon(IconName::Close)
                                                                                .xsmall()
                                                                                .ghost()
                                                                                .flex_shrink_0()
                                                                                .cursor_pointer()
                                                                                .on_click(cx.listener(
                                                                                    |this, _, _, cx| {
                                                                                        this.state
                                                                                            .clear_error();
                                                                                        this.suppressed_error_overlay = None;
                                                                                        cx.notify();
                                                                                    },
                                                                                )),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .pl(px(cell_icon::MD + space::_10))
                                                                        .type_style(style::NOTE)
                                                                        .text_color(ink(c::FOREGROUND, cx))
                                                                        .child(message),
                                                                );
                                                            stack.child(calm_banner_surface(
                                                                inner,
                                                                c::DESTRUCTIVE,
                                                                0.07,
                                                                cx,
                                                            ))
                                                        }),
                                                ),
                                        ),
                                )
                            },
                        )
                        .child(pages::components::content_pane_corner_mask(
                            cell_window_bg,
                            px(crate::appearance::metrics::CONTENT_RADIUS),
                        )),
                    Rounding::squircle(cell_radius::SURFACE),
                    content_pane_look,
                ),
            );

        let cell_toast = cell_ui::toast_layer(window, cx);
        let root_font = cell_ui::typeface::ui(cx);

        v_flex()
            .id("verge-root")
            .relative()
            .key_context("Verge")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && this.optimization_overlay.is_open() {
                    this.close_optimization(window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(|_: &crate::gui::CloseWindow, window, _| window.remove_window())
            .on_action(cx.listener(|this, _: &GoToHome, _, cx| this.navigate(Page::Home, cx)))
            .on_action(cx.listener(|this, _: &GoToProxies, _, cx| this.navigate(Page::Proxies, cx)))
            .on_action(
                cx.listener(|this, _: &GoToProfiles, _, cx| this.navigate(Page::Profiles, cx)),
            )
            .on_action(
                cx.listener(|this, _: &GoToConnections, _, cx| {
                    this.navigate(Page::Connections, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &GoToRules, _, cx| this.navigate(Page::Rules, cx)))
            .on_action(cx.listener(|this, _: &GoToTest, _, cx| this.navigate(Page::Test, cx)))
            .on_action(cx.listener(|this, _: &GoToMitm, _, cx| this.navigate(Page::Mitm, cx)))
            .on_action(cx.listener(|this, _: &GoToLogs, _, cx| this.navigate(Page::Logs, cx)))
            .on_action(
                cx.listener(|this, _: &GoToSettings, _, cx| this.navigate(Page::Settings, cx)),
            )
            .on_action(cx.listener(|this, _: &GoToDesignSystem, _, cx| {
                this.navigate(Page::DesignSystem, cx)
            }))
            .on_action(cx.listener(|this, _: &RefreshPage, _, cx| {
                if this.state.page == Page::Test {
                    this.trigger_test_page_full_probe(cx);
                } else {
                    this.refresh_current_page(cx);
                }
            }))
            .size_full()
            .font(root_font)
            .bg(cell_window_bg)
            .when(cfg!(target_os = "linux"), |this| {
                #[cfg(target_os = "linux")]
                {
                    this.rounded_tl(corner_radii.top_left)
                        .rounded_tr(corner_radii.top_right)
                        .rounded_bl(corner_radii.bottom_left)
                        .rounded_br(corner_radii.bottom_right)
                }
                #[cfg(not(target_os = "linux"))]
                {
                    this
                }
            })
            .type_style(style::BASE)
            .text_color(cell_fg)
            .when(desktop_titlebar, |this| {
                this.child(
                    div()
                        .debug_selector(|| "desktop-window-titlebar".into())
                        .w_full()
                        .flex_shrink_0()
                        .child(
                            TitleBar::new()
                                .h(px(crate::appearance::metrics::DESKTOP_TITLEBAR_HEIGHT))
                                .bg(cell_window_bg)
                                .border_b_0(),
                        ),
                )
            })
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(sidebar)
                    .child(content_column),
            )
            .when(self.optimization_overlay.is_mounted(), |root| {
                root.child(pages::home::optimization::render_overlay(self, window, cx))
            })
            .when_some(cell_toast, |root, toast| root.child(toast))
            .into_any_element()
    }
}

/// Whether the window renders Verge's seamless top desktop title bar with
/// platform minimize/maximize/close controls (Windows always; Linux under
/// client-side decorations; never macOS or server-decorated Linux windows).
pub(crate) fn uses_desktop_titlebar(window: &Window) -> bool {
    uses_desktop_titlebar_for(std::env::consts::OS, window.window_decorations())
}

fn uses_desktop_titlebar_for(os: &str, decorations: Decorations) -> bool {
    match os {
        "windows" => true,
        "linux" => matches!(decorations, Decorations::Client { .. }),
        _ => false,
    }
}

#[cfg(test)]
mod desktop_titlebar_tests {
    use super::uses_desktop_titlebar_for;
    use gpui_kit::{Decorations, Tiling};

    #[test]
    fn desktop_titlebar_matches_platform_and_linux_csd_state() {
        let client = Decorations::Client {
            tiling: Tiling::default(),
        };
        assert!(uses_desktop_titlebar_for("windows", Decorations::Server));
        assert!(uses_desktop_titlebar_for("windows", client));
        assert!(uses_desktop_titlebar_for("linux", client));
        assert!(!uses_desktop_titlebar_for("linux", Decorations::Server));
        assert!(!uses_desktop_titlebar_for("macos", Decorations::Server));
        assert!(!uses_desktop_titlebar_for("macos", client));
    }
}
