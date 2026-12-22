pub(crate) mod navigation;
use std::sync::mpsc;

use crate::domain::{
    CommandActor, CommandApproval, CommandContext, CommandRisk, ProfileId, ThemePreference,
};
use crate::ui::{Page, UiAction, UiRequestEnvelope, UiState};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _, VirtualListScrollHandle,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{EditorState, InputEvent, InputState},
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
        GoToLogs,
        GoToSettings,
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
    /// 正在等待合并结果生成的配置 id。
    pub pending_merged: Option<ProfileId>,
    /// 正在等待运行配置（runtime-config.yaml）加载。
    pub pending_runtime: bool,
    /// 当前运行配置抽屉的元信息；尚未生成或加载失败时为 `None`。
    pub runtime_meta: Option<RuntimeSheetMeta>,
    /// 运行配置文件尚未生成时的友好空态标记。
    pub runtime_missing: bool,
    pub merge_preview_dialog: bool,
}

pub struct MainView {
    pub state: UiState,
    pub optimization_panel: Entity<pages::home::optimization::Panel>,
    pub telemetry: Entity<pages::home::telemetry::Telemetry>,
    pub telemetry_kpi: Entity<pages::home::telemetry::TelemetryKpiStrip>,
    pub pipeline_beam: Entity<pages::home::pipeline_beam::PipelineBeam>,
    pub home_overlay: pages::home::HomeOverlayState,
    pub requests: mpsc::SyncSender<UiRequestEnvelope>,
    pub sheet_state: Entity<SheetState>,
    pub script_editor: Option<Entity<pages::profiles::scripts::ScriptEditor>>,
    pub details_request: Entity<Option<u64>>,
    pub profile_import: Entity<pages::profiles::ImportDialogState>,
    /// 当前设置分类。
    pub settings_category: pages::settings::SettingsCategory,
    pub tailscale_form: pages::settings::tailscale::Form,
    pub network_form: pages::settings::network::NetworkForm,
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
    /// 日志页虚拟列表滚动位置。
    pub log_scroll: VirtualListScrollHandle,
    pub log_layout: pages::logs::LogLayout,
    pub proxy_page: Entity<pages::proxies::ProxyPage>,
    pub rule_scroll: VirtualListScrollHandle,
    pub rule_layout: pages::rules::RuleLayout,
    /// 各数据页的本地筛选条件和输入框。
    pub filters: pages::filters::PageFilters,
    /// 点击“预览导入”后等待预览结果再打开确认弹窗的设置文件路径。
    pub pending_settings_import: Option<String>,
    focus_handle: FocusHandle,
    pub(crate) kubai_icons: Entity<crate::kubai_icons::KubaiIcons>,
    sidebar_collapsed: bool,
    applied_theme: Option<ThemeMode>,
    applied_theme_preference: Option<ThemePreference>,
    /// 已同步进日志缓冲输入框的值；外部变更（如导入设置）与输入框不一致时回填。
    log_limit_applied: Option<u16>,
    /// 已同步进全局快捷键输入框的值，语义同 `log_limit_applied`。
    global_hotkey_applied: Option<Option<String>>,
    /// 输入框占位文案当前使用的语言；语言切换后由 sync_form_inputs 重设。
    placeholders_lang: Option<Lang>,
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
        })
        .detach();
        cx.observe_window_activation(window, |view, window, cx| {
            let active = window.is_window_active();
            if active {
                view.resume_tailscale_login(cx);
            } else if view.home_overlay.dismiss_all() {
                cx.notify();
            }
            view.kubai_icons.update(cx, |icons, cx| {
                icons.set_window_active(active, cx);
            });
            view.pipeline_beam.update(cx, |beam, cx| {
                beam.set_window_active(active, cx);
            });
        })
        .detach();
        let actions = cx.entity().downgrade();
        let initial_window_active = window.is_window_active();
        let kubai_icons =
            cx.new(|cx| crate::kubai_icons::KubaiIcons::new(initial_window_active, cx));
        let kubai_icons_subscription = cx.observe(&kubai_icons, |_, _, cx| cx.notify());
        let telemetry = cx.new(|_| pages::home::telemetry::Telemetry::new());
        let telemetry_kpi = cx.new(|cx| {
            pages::home::telemetry::TelemetryKpiStrip::new(telemetry.clone(), actions.clone(), cx)
        });
        let pipeline_beam =
            cx.new(|_| pages::home::pipeline_beam::PipelineBeam::new(initial_window_active));
        let proxy_page = cx.new(|cx| {
            pages::proxies::ProxyPage::new(actions.clone(), kubai_icons.clone(), window, cx)
        });
        let connections_table = cx.new(|cx| {
            TableState::new(ConnectionsDelegate::new(actions), window, cx)
                .col_selectable(false)
                .col_movable(false)
        });
        let column_subscription = cx.subscribe(
            &connections_table,
            |_, table, event: &gpui_kit::component::table::TableEvent, cx| {
                if let gpui_kit::component::table::TableEvent::ColumnWidthsChanged(widths) = event {
                    table.update(cx, |table, _| table.delegate_mut().retain_widths(widths));
                }
            },
        );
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
        Self {
            state: UiState::default(),
            optimization_panel: cx.new(|_| pages::home::optimization::Panel::default()),
            telemetry,
            telemetry_kpi,
            pipeline_beam,
            home_overlay: pages::home::HomeOverlayState::default(),
            requests,
            tailscale_form: pages::settings::tailscale::Form::new(window, cx),
            network_form: pages::settings::network::NetworkForm::new(window, cx),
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
            log_scroll: VirtualListScrollHandle::new(),
            log_layout: pages::logs::LogLayout::default(),
            proxy_page,
            rule_scroll: VirtualListScrollHandle::new(),
            rule_layout: Default::default(),
            filters: pages::filters::PageFilters::new(window, cx),
            pending_settings_import: None,
            sheet_state: cx.new(|_| SheetState::default()),
            script_editor: None,
            details_request: cx.new(|_| None),
            profile_import: cx.new(|_| pages::profiles::ImportDialogState::default()),
            settings_category: pages::settings::SettingsCategory::General,
            focus_handle,
            kubai_icons,
            sidebar_collapsed: false,
            applied_theme: None,
            applied_theme_preference: None,
            log_limit_applied: None,
            global_hotkey_applied: None,
            placeholders_lang: Some(lang),
            _subscriptions: vec![
                log_limit_subscription,
                column_subscription,
                kubai_icons_subscription,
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
        let search = self.proxy_page.read(cx).search.clone();
        search.update(cx, |input, cx| {
            input.set_placeholder(tr(lang, "proxies.search"), window, cx)
        });
        let fields: [(Entity<InputState>, &'static str); 10] = [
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
            (self.filters.rule_search.clone(), "rules.search"),
            (self.filters.connection_search.clone(), "connections.search"),
            (self.filters.log_search.clone(), "logs.search"),
            (self.filters.log_exclude.clone(), "logs.exclude"),
        ];
        for (input, key) in fields {
            input.update(cx, |input, cx| {
                input.set_placeholder(tr(lang, key), window, cx)
            });
        }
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
        self.dispatch_with_context(
            action,
            CommandContext {
                actor: CommandActor::UserInterface,
                approval: Some(CommandApproval {
                    max_risk: CommandRisk::Destructive,
                }),
            },
            cx,
        );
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
        if matches!(action, UiAction::UpdateGeoData(_))
            && !self
                .state
                .daemon_capabilities
                .iter()
                .any(|c| c == crate::ipc::protocol::GEO_DATA_UPDATE)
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
        if matches!(action, UiAction::PreviewMergeConfig { .. })
            && !self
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
        );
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
        cx.notify();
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
        self.details_request.update(cx, |request, cx| {
            *request = None;
            cx.notify();
        });
        self.state
            .disconnect(tr(self.lang(), "connection.reconnecting").into());
        let sheet = self.sheet_state.read(cx);
        if sheet.pending_yaml.is_some() || sheet.pending_merge || sheet.pending_merged.is_some() {
            gpui_kit::component::WindowExt::close_sheet(window, cx);
        }
        self.sheet_state.update(cx, |state, cx| {
            *state = SheetState::default();
            cx.notify();
        });
        self.pending_settings_import = None;
        self.pending_proxy_settings = None;
        self.tailscale_form.pending = None;
        self.network_form.cancel_pending();
        self.home_overlay.dismiss_all();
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
        let lang = self.lang();
        self.connections_table.update(cx, |table, cx| {
            let filter_changed = table.delegate().filter != self.filters.connections;
            let data_changed = table
                .delegate_mut()
                .sync(snapshot, self.filters.connections.clone());
            let language_changed = table.delegate_mut().set_language(lang);
            if language_changed {
                table.refresh(cx);
            }
            if data_changed || language_changed {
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
        self.dispatch(UiAction::RefreshSettings, cx);
        if !matches!(
            self.state.page,
            Page::Home | Page::Profiles | Page::Settings
        ) {
            self.refresh_current_page(cx);
        }
    }

    /// 切换页面，并触发该页需要的首批数据加载。
    pub fn navigate(&mut self, page: Page, cx: &mut Context<Self>) {
        let changing_page = self.state.page != page;
        if page != Page::Home {
            self.home_overlay.dismiss_all();
        }
        self.pipeline_beam.update(cx, |beam, cx| {
            beam.set_on_home(page == Page::Home, cx);
        });
        self.kubai_icons.update(cx, |icons, cx| {
            if changing_page {
                icons.clear_page_hovers();
            }
            icons.trigger_play(
                crate::kubai_icons::KubaiIconSlot::SidebarNav(page),
                navigation::icon_for_page(page),
                cx,
            );
        });
        self.dispatch(UiAction::Navigate(page), cx);
        if page == Page::Connections {
            self.sync_connections(cx);
        }
        self.refresh_current_page(cx);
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
            }
            Page::Logs => self.dispatch(UiAction::RefreshLogSettings, cx),
            Page::Connections => {}
        }
    }

    /// 按设置里的主题偏好同步 GPUI Kit 主题；`System` 跟随当前窗口外观。
    pub fn sync_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let preference = self
            .state
            .application_settings
            .as_ref()
            .map_or(ThemePreference::System, |snapshot| snapshot.settings.theme);
        if let Some(previous) = self.applied_theme_preference
            && previous != preference
        {
            let next_icon = match preference {
                ThemePreference::System => crate::kubai_icons::KubaiLineIcon::Palette,
                ThemePreference::Light => crate::kubai_icons::KubaiLineIcon::Sun,
                ThemePreference::Dark => crate::kubai_icons::KubaiLineIcon::Moon,
            };
            self.kubai_icons.update(cx, |icons, cx| {
                icons.trigger_play(
                    crate::kubai_icons::KubaiIconSlot::TitlebarTheme,
                    next_icon,
                    cx,
                );
            });
        }
        if self.state.application_settings.is_some() {
            self.applied_theme_preference = Some(preference);
        }
        let mode = match preference {
            ThemePreference::Light => ThemeMode::Light,
            ThemePreference::Dark => ThemeMode::Dark,
            ThemePreference::System => ThemeMode::from(window.appearance()),
        };
        if self.applied_theme != Some(mode) {
            self.applied_theme = Some(mode);
            Theme::change(mode, Some(window), cx);
            crate::appearance::apply(mode, cx);
            self.kubai_icons.update(cx, |icons, _| icons.clear_cache());
        }
    }

    /// 侧边栏底部的主题切换按钮：System → Light → Dark 循环。
    pub(crate) fn cycle_theme(&mut self, cx: &mut Context<Self>) {
        let Some(snapshot) = self.state.application_settings.clone() else {
            return;
        };
        let mut settings = snapshot.settings;
        settings.theme = match settings.theme {
            ThemePreference::System => ThemePreference::Light,
            ThemePreference::Light => ThemePreference::Dark,
            ThemePreference::Dark => ThemePreference::System,
        };
        self.dispatch(UiAction::UpdateSettings(settings), cx);
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.kubai_icons.update(cx, |icons, cx| {
            icons.begin_frame(window, cx);
        });
        let page = self.state.page;
        let is_home = page == Page::Home;
        if page != Page::Home
            || !window.is_window_active()
            || gpui_kit::component::WindowExt::has_active_sheet(window, cx)
        {
            self.home_overlay.dismiss_all();
        } else {
            self.home_overlay.begin_frame(window, cx);
        }
        if !is_home {
            self.pipeline_beam.update(cx, |beam, cx| {
                beam.set_on_home(false, cx);
            });
        }
        let content = match page {
            Page::Home => pages::home::render(self, window, cx),
            Page::Proxies => pages::proxies::render(self, cx),
            Page::Profiles => pages::profiles::render(self, cx),
            Page::Connections => pages::connections::render(self, cx),
            Page::Rules => pages::rules::render(self, cx),
            Page::Logs => pages::logs::render(self, window, cx),
            Page::Settings => pages::settings::render(self, cx),
        };

        // Each page owns its scrollable body; shared chrome never retains page offsets.
        let content_area = v_flex()
            .id("page-content")
            .debug_selector(|| "page-content".into())
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .when(!is_home, |view| {
                view.p(px(crate::appearance::metrics::PAGE_INSET))
            })
            .when(crate::identity::AppChannel::current().is_dev(), |view| {
                view.child(
                    div()
                        .text_xs()
                        .when(is_home, |notice| {
                            notice
                                .px(px(16.))
                                .py(px(8.))
                                .border_b_1()
                                .border_color(cx.theme().border)
                        })
                        .when(!is_home, |notice| notice.pb_2())
                        .child(tr(self.lang(), "dev.notice")),
                )
            })
            .child(content);
        let error = self.state.last_error.clone();
        let window_inset = crate::appearance::metrics::WINDOW_INSET;
        let sidebar = self.sidebar(window, cx);
        let top_drag = pages::components::window_drag_region("window-top-drag", window, cx)
            .debug_selector(|| "window-top-drag".into())
            .w_full()
            .h(px(window_inset))
            .flex_shrink_0();

        h_flex()
            .id("verge-root")
            .key_context("Verge")
            .track_focus(&self.focus_handle)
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
            .on_action(cx.listener(|this, _: &GoToLogs, _, cx| this.navigate(Page::Logs, cx)))
            .on_action(
                cx.listener(|this, _: &GoToSettings, _, cx| this.navigate(Page::Settings, cx)),
            )
            .on_action(cx.listener(|this, _: &RefreshPage, _, cx| this.refresh_current_page(cx)))
            .size_full()
            .bg(cx.theme().sidebar)
            .text_size(px(crate::appearance::metrics::BODY))
            .text_color(cx.theme().foreground)
            .child(sidebar)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pr(px(window_inset))
                    .pb(px(window_inset))
                    .child(top_drag)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .debug_selector(|| "content-pane".into())
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .rounded(px(crate::appearance::metrics::CONTENT_RADIUS))
                            .shadow(crate::appearance::content_pane_shadows(cx))
                            .overflow_hidden()
                            .when_some(self.state.connection_notice.clone(), |this, message| {
                                this.child(
                                    div()
                                        .when(is_home, |banner| {
                                            banner
                                                .px(px(16.))
                                                .py(px(8.))
                                                .border_b_1()
                                                .border_color(cx.theme().border)
                                        })
                                        .when(!is_home, |banner| banner.px_4().pt_4())
                                        .child(Alert::warning("daemon-connection", message)),
                                )
                            })
                            .when_some(error, |this, error| {
                                this.child(
                                    div()
                                        .when(is_home, |banner| {
                                            banner
                                                .px(px(16.))
                                                .py(px(8.))
                                                .border_b_1()
                                                .border_color(cx.theme().border)
                                        })
                                        .when(!is_home, |banner| banner.px_4().pt_4())
                                        .child(
                                            Alert::error(
                                                "global-operation-error",
                                                error.message.clone(),
                                            )
                                            .title(i18n::fmt_alert_title(
                                                self.lang(),
                                                &format!("{:?}", error.code),
                                            ))
                                            .on_close(
                                                cx.listener(|this, _, _, cx| {
                                                    this.state.clear_error();
                                                    cx.notify();
                                                }),
                                            ),
                                        ),
                                )
                            })
                            .child(content_area),
                    ),
            )
    }
}
