use super::*;
use crate::domain::CoreNetworkSettings;

impl<C: CoreControl> ConfigCommandHandler<'_, C> {
    /// Validate before applying; any later failure restores the persisted override and runtime.
    pub fn update_network_settings(
        &mut self,
        settings: CoreNetworkSettings,
        after_apply: impl FnMut(&FileProfileStore) -> Result<(), AppError>,
    ) -> Result<(), AppError> {
        self.update_network_settings_with_lang(settings, crate::i18n::Lang::En, after_apply)
    }

    pub fn update_network_settings_with_lang(
        &mut self,
        settings: CoreNetworkSettings,
        lang: crate::i18n::Lang,
        mut after_apply: impl FnMut(&FileProfileStore) -> Result<(), AppError>,
    ) -> Result<(), AppError> {
        settings.validate()?;
        let previous = self.profiles.network_override();
        let selected = self.profiles.selected().cloned();
        if selected.is_some() {
            let current = self.profiles.network_settings()?;
            if settings.mixed_port != current.mixed_port {
                crate::mihomo::check_proxy_port_available(
                    std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                    settings.mixed_port,
                    lang,
                )?;
            }
            let next = &settings.external_controller;
            let old = &current.external_controller;
            if next.enabled && (!old.enabled || old.address != next.address) {
                let address: SocketAddr =
                    next.address.parse().expect("validated controller address");
                std::net::TcpListener::bind(address).map_err(|_| {
                    AppError::new(
                        ErrorCode::Conflict,
                        format!("监听地址 {address} 不可用，请选择其他端口"),
                    )
                })?;
            }
        }
        self.profiles.set_network_override(Some(settings))?;
        let mut applied = false;
        let mut previous_runtime = None;
        let result = (|| {
            for profile in self.profiles.list() {
                if selected.as_ref() != Some(&profile.id) {
                    self.profiles.merged_yaml(&profile.id)?;
                }
            }
            if let Some(id) = &selected {
                let source = self.profiles.yaml(id)?;
                let candidate = match &self.runtime_credentials {
                    Some(credentials) => self.profiles.prepare_runtime_candidate(
                        id,
                        &source,
                        credentials.controller,
                        &credentials.secret,
                    )?,
                    None => self.profiles.prepare_merge_candidate(id)?,
                };
                self.core.validate_candidate(candidate.path())?;
                previous_runtime = self.snapshot_runtime()?;
                let path = self.commit_validated_candidate(id, candidate)?;
                applied = true;
                self.core.apply_config(&path)?;
                self.core.health()?;
                after_apply(self.profiles)?;
            }
            Ok(())
        })();
        if let Err(cause) = result {
            let rollback = self.profiles.set_network_override(previous).and_then(|()| {
                if applied && let Some(id) = &selected {
                    let path = self.restore_runtime_path(id, previous_runtime.as_deref())?;
                    self.core.apply_config(&path)?;
                    self.core.health()?;
                }
                Ok(())
            });
            return match rollback {
                Ok(()) => Err(cause),
                Err(error) => Err(AppError::new(
                    ErrorCode::StorageFailed,
                    format!(
                        "网络设置应用失败：{}；恢复失败：{}",
                        cause.message, error.message
                    ),
                )),
            };
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Core {
        fail_health: bool,
        validated: Vec<Vec<u8>>,
        applied: Vec<Vec<u8>>,
    }
    impl CoreControl for Core {
        fn validate_candidate(&mut self, p: &Path) -> Result<(), AppError> {
            self.validated.push(fs::read(p).unwrap());
            Ok(())
        }
        fn apply_config(&mut self, p: &Path) -> Result<(), AppError> {
            self.applied.push(fs::read(p).unwrap());
            Ok(())
        }
        fn start(&mut self) -> Result<(), AppError> {
            Ok(())
        }
        fn stop(&mut self) -> Result<(), AppError> {
            Ok(())
        }
        fn health(&mut self) -> Result<(), AppError> {
            if std::mem::take(&mut self.fail_health) {
                Err(AppError::new(ErrorCode::CoreUnavailable, "unhealthy"))
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn network_update_commits_validated_bytes_and_restores_snapshot() {
        let dir = crate::config::tests::TestDir::new("network-validated-bytes");
        let mut store = FileProfileStore::open(&dir.0).unwrap();
        let id = ProfileId::parse("main").unwrap();
        store
            .import(
                Profile::new(
                    id.clone(),
                    "Main",
                    crate::domain::ProfileSource::Local,
                    crate::domain::UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mixed-port: 7897\nmode: rule\n",
            )
            .unwrap();
        store.select(&id).unwrap();
        store.set_profile_merge_yaml(&id, "version: 1\nsteps:\n  - id: r\n    name: R\n    op: js\n    with:\n      code: |\n        function main(c){c.nonce=Math.random();return c}\n").unwrap();
        let creds = RuntimeCredentials {
            controller: "127.0.0.1:19090".parse().unwrap(),
            secret: "sec".into(),
        };
        let rt = store
            .materialize_runtime(&id, creds.controller, &creds.secret)
            .unwrap();
        let initial = fs::read(&rt).unwrap();
        let mut next = store.network_settings().unwrap();
        next.allow_lan = !next.allow_lan;
        let mut core = Core {
            fail_health: true,
            ..Default::default()
        };
        assert!(
            ConfigCommandHandler::with_runtime_credentials(&mut store, &mut core, creds.clone())
                .update_network_settings(next.clone(), |_| Ok(()))
                .is_err()
        );
        assert_eq!(
            (
                &core.validated[0],
                &core.applied[1],
                &fs::read(&rt).unwrap()
            ),
            (&core.applied[0], &initial, &initial)
        );
        let mut core = Core::default();
        ConfigCommandHandler::with_runtime_credentials(&mut store, &mut core, creds)
            .update_network_settings(next, |_| Ok(()))
            .unwrap();
        assert_eq!(
            (&core.validated[0], &fs::read(&rt).unwrap()),
            (&core.applied[0], &core.applied[0])
        );
    }
}
