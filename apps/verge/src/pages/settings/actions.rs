use crate::{
    domain::{AppError, ErrorCode, HelperStatus, SettingsScope},
    i18n::{self, tr},
    ui::UiAction,
    view::MainView,
};
use gpui_kit::component::{
    WindowExt as _,
    dialog::DialogButtonProps,
    form::{field, v_form},
    notification::Notification,
    v_flex,
};
use gpui_kit::*;

impl MainView {
    /// 切换 TUN 模式：开启前若 Helper 未安装或不兼容，先弹窗说明具体原因并引导安装/修复，
    /// 取消或拒绝授权时保留当前普通代理；兼容的旧版本 Helper 不阻塞 TUN 开启。
    pub fn request_tun_toggle(
        &mut self,
        enable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if enable
            && !crate::identity::AppChannel::current().is_dev()
            && self
                .state
                .helper_status
                .as_ref()
                .is_some_and(HelperStatus::needs_install_or_repair)
        {
            self.confirm_helper_before_tun(window, cx);
            return;
        }
        if let Some(mut settings) = self.state.network_settings.clone() {
            settings.tun_enabled = enable;
            self.dispatch(UiAction::UpdateNetworkSettings(settings), cx);
        }
    }

    /// 开启 TUN 前的 Helper 安装/修复引导弹窗（保留普通代理作为取消选项）。
    pub fn confirm_helper_before_tun(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang();
        if crate::platform::helper_managed_by_nixos() {
            let notice = Notification::info(i18n::helper_platform_desc(lang));
            window.push_notification(notice, cx);
            return;
        }
        let (title, description, ok_label) = match self.state.helper_status.as_ref() {
            Some(HelperStatus::Incompatible {
                reason, message, ..
            }) => (
                tr(lang, "dialog.helper_before_tun.repair.title").to_owned(),
                i18n::fmt_helper_repair_before_tun(lang, *reason, message),
                tr(lang, "settings.network.tun.repair_helper"),
            ),
            _ => (
                tr(lang, "dialog.helper_before_tun.install.title").to_owned(),
                tr(lang, "dialog.helper_before_tun.install.desc").to_owned(),
                tr(lang, "settings.network.tun.install_helper"),
            ),
        };
        let view = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            alert
                .confirm()
                .title(title.clone())
                .description(description.clone())
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(ok_label)
                        .cancel_text(tr(lang, "dialog.helper_before_tun.keep_proxy"))
                        .show_cancel(true),
                )
                .on_ok(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.dispatch(UiAction::InstallHelper, cx);
                    });
                    true
                })
        });
    }

    /// 卸载特权 Helper 的确认弹窗（移除系统级特权服务与二进制，TUN 将不可用）。
    pub fn confirm_uninstall_helper(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang();
        let view = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            alert
                .confirm()
                .title(tr(lang, "dialog.uninstall_helper.title"))
                .description(tr(lang, "dialog.uninstall_helper.desc"))
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(tr(lang, "settings.system.helper.uninstall"))
                        .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                        .cancel_text(tr(lang, "common.cancel"))
                        .show_cancel(true),
                )
                .on_ok(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.dispatch_confirmed(UiAction::UninstallHelper, cx);
                    });
                    true
                })
        });
    }

    /// 重启应用的确认弹窗（守护进程与 GUI 都退出，新实例接管）。
    pub fn confirm_restart_application(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang();
        let view = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            alert
                .confirm()
                .title(tr(lang, "dialog.restart.title"))
                .description(tr(lang, "dialog.restart.desc"))
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(tr(lang, "dialog.restart.ok"))
                        .cancel_text(tr(lang, "common.cancel"))
                        .show_cancel(true),
                )
                .on_ok(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.dispatch_confirmed(UiAction::RestartApplication, cx);
                    });
                    true
                })
        });
    }

    /// 恢复默认值的确认弹窗：只重置指定作用域，不动配置和其它设置。
    pub fn confirm_reset_scope(
        &mut self,
        scope: SettingsScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang();
        let scope_label = tr(
            lang,
            match scope {
                SettingsScope::Appearance => "settings.scope.appearance",
                SettingsScope::Network => "settings.scope.network",
                SettingsScope::System => "settings.scope.system",
            },
        );
        let view = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            alert
                .confirm()
                .title(i18n::fmt_reset_scope_title(lang, scope_label))
                .description(tr(lang, "dialog.reset_scope.desc"))
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(tr(lang, "dialog.reset_scope.ok"))
                        .cancel_text(tr(lang, "common.cancel"))
                        .show_cancel(true),
                )
                .on_ok(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.dispatch(UiAction::ResetSettingsScope(scope), cx);
                    });
                    true
                })
        });
    }

    /// 直接按选定路径发起设置导入预览（供原生文件选择器调用，不做 `.trim()` 以保留含尾随空格的文件名）。
    pub fn preview_settings_import_path(
        &mut self,
        source: String,
        cx: &mut Context<Self>,
    ) -> Result<(), AppError> {
        if source.is_empty() {
            let error = AppError::new(
                ErrorCode::InvalidInput,
                tr(self.lang(), "settings_import.empty_path"),
            );
            self.state.set_error(error.clone());
            cx.notify();
            return Err(error);
        }
        self.state.settings_import_preview = None;
        self.pending_settings_import = Some(source.clone());
        self.dispatch(UiAction::PreviewSettingsImport { source }, cx);
        Ok(())
    }

    /// 预览加载失败时丢弃待处理的确认弹窗（错误由全局提示展示）。
    pub fn fail_import_preview(&mut self) {
        self.pending_settings_import = None;
    }

    /// 预览结果到达后打开确认弹窗：先展示逐字段差异，用户确认后才真正导入。
    pub fn maybe_open_import_preview_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.pending_settings_import.clone() else {
            return;
        };
        let Some(preview) = self.state.settings_import_preview.clone() else {
            return;
        };
        self.pending_settings_import = None;
        let lang = self.lang();
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, window, _| {
            let view = view.clone();
            let source = source.clone();
            let mut changes = v_flex().gap_1();
            if preview.changes.is_empty() {
                changes = changes.child(
                    div()
                        .text_sm()
                        .child(tr(lang, "dialog.import_settings.no_changes")),
                );
            } else {
                for change in &preview.changes {
                    changes = changes.child(div().text_sm().child(i18n::fmt_field_change(
                        lang,
                        &change.field,
                        &change.old,
                        &change.new,
                    )));
                }
            }
            dialog
                .title(tr(lang, "dialog.import_settings.title"))
                .width(rems(30.).to_pixels(window.rem_size()))
                .child(
                    v_form().child(
                        field()
                            .label(tr(lang, "dialog.import_settings.field_diff"))
                            .child(changes),
                    ),
                )
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(tr(lang, "dialog.import_settings.ok"))
                        .cancel_text(tr(lang, "common.cancel"))
                        .show_cancel(true),
                )
                .on_ok(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.dispatch(
                            UiAction::ImportApplicationSettings {
                                source: source.clone(),
                            },
                            cx,
                        );
                    });
                    true
                })
        });
    }
}
