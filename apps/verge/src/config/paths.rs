use std::{
    fs, io,
    path::{Path, PathBuf},
};

const BACKUPS_DIR: &str = "backups";
const CONFIG_DIR: &str = "config";
const PROFILES_DIR: &str = "profiles";
const RUNTIME_DIR: &str = "runtime";
const RUNTIME_CONFIG_FILENAME: &str = "runtime-config.yaml";

/// Centralized `<data_dir>` subpath resolver for the v0.2.0 three-top-level layout
/// (`config/`, `profiles/`, `runtime/`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DataPaths {
    root: PathBuf,
}

impl DataPaths {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            root: data_dir.into(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    // -------------------------------------------------------------------------
    // Top-level directories
    // -------------------------------------------------------------------------

    pub fn config_dir(&self) -> PathBuf {
        self.root.join(CONFIG_DIR)
    }

    pub fn profiles_dir(&self) -> PathBuf {
        self.root.join(PROFILES_DIR)
    }

    pub fn runtime_dir(&self) -> PathBuf {
        self.root.join(RUNTIME_DIR)
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.root.join(BACKUPS_DIR)
    }

    /// Create `runtime/` and enforce `0700` on Unix before spawning Mihomo.
    ///
    /// Mihomo calls `chmod 0666` on `external-controller-unix` (`runtime/mihomo.sock`),
    /// so the parent `runtime/` directory must stay `0700` to prevent local privilege
    /// escalation or cross-user access to the control socket.
    pub fn ensure_private_runtime_dir(&self) -> io::Result<()> {
        Self::ensure_private_dir(&self.runtime_dir())
    }

    pub(crate) fn ensure_private_dir(dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    // -------------------------------------------------------------------------
    // config/ — application & policy configuration
    // -------------------------------------------------------------------------

    pub fn settings_file(&self) -> PathBuf {
        self.config_dir().join("settings.json")
    }

    pub fn network_settings_file(&self) -> PathBuf {
        self.config_dir().join("settings-network.json")
    }

    pub fn network_test_sites_file(&self) -> PathBuf {
        self.config_dir().join("test-sites.json")
    }

    pub fn ip_provider_file(&self) -> PathBuf {
        self.config_dir().join("ip-providers.json")
    }

    pub fn automation_file(&self) -> PathBuf {
        self.config_dir().join("automation.json")
    }

    pub fn tap_config_dir(&self) -> PathBuf {
        self.config_dir().join("tap")
    }

    pub fn tap_rules_file(&self) -> PathBuf {
        self.tap_config_dir().join("rules.json")
    }

    pub fn tap_mock_dir(&self) -> PathBuf {
        self.tap_config_dir().join("mock")
    }

    // -------------------------------------------------------------------------
    // profiles/ — proxy configuration core assets
    // -------------------------------------------------------------------------

    pub fn profiles_manifest_file(&self) -> PathBuf {
        self.profiles_dir().join("profiles.json")
    }

    pub fn global_pipeline_file(&self) -> PathBuf {
        self.profiles_dir().join("global-pipeline.yaml")
    }

    pub fn global_script_file(&self) -> PathBuf {
        self.profiles_dir().join("global-script.js")
    }

    pub fn global_script_draft_file(&self) -> PathBuf {
        self.profiles_dir().join("global-script.draft.js")
    }

    pub fn nodes_file(&self) -> PathBuf {
        self.profiles_dir().join("nodes.json")
    }

    pub fn node_metrics_file(&self) -> PathBuf {
        self.profiles_dir().join("node-metrics.json")
    }

    pub fn profile_dir(&self, id: &str) -> PathBuf {
        self.profiles_dir().join(id)
    }

    pub fn profile_source_file(&self, id: &str) -> PathBuf {
        self.profile_dir(id).join("source.yaml")
    }

    pub fn profile_composed_file(&self, id: &str) -> PathBuf {
        self.profile_dir(id).join("composed.yaml")
    }

    pub fn profile_previous_file(&self, id: &str) -> PathBuf {
        self.profile_dir(id).join("previous.yaml")
    }

    pub fn profile_lock_file(&self, id: &str) -> PathBuf {
        self.profile_dir(id).join("lock.json")
    }

    pub fn profile_pipeline_file(&self, id: &str) -> PathBuf {
        self.profile_dir(id).join("pipeline.yaml")
    }

    pub fn profile_script_file(&self, id: &str) -> PathBuf {
        self.profile_dir(id).join("script.js")
    }

    pub fn profile_script_draft_file(&self, id: &str) -> PathBuf {
        self.profile_dir(id).join("script.draft.js")
    }

    // -------------------------------------------------------------------------
    // runtime/ — core sandbox, compiled artifacts, and runtime state
    // -------------------------------------------------------------------------

    pub fn runtime_config_yaml(&self) -> PathBuf {
        self.runtime_dir().join(RUNTIME_CONFIG_FILENAME)
    }

    pub fn compiled_dir(&self) -> PathBuf {
        self.runtime_dir().join("compiled")
    }

    pub fn compiled_profile_dir(&self, id: &str) -> PathBuf {
        self.compiled_dir().join(id)
    }

    pub fn mihomo_work_dir(&self) -> PathBuf {
        self.runtime_dir().join("mihomo")
    }

    pub fn tap_runtime_dir(&self) -> PathBuf {
        self.runtime_dir().join("tap")
    }

    pub fn tap_runtime_rules_file(&self) -> PathBuf {
        self.tap_runtime_dir().join("rules.json")
    }

    pub fn tap_runtime_mock_dir(&self) -> PathBuf {
        self.tap_runtime_dir().join("mock")
    }

    pub fn bin_dir(&self) -> PathBuf {
        self.runtime_dir().join("bin")
    }

    pub fn updates_dir(&self) -> PathBuf {
        self.runtime_dir().join("updates")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.runtime_dir().join("logs")
    }

    pub fn mcp_state_file(&self) -> PathBuf {
        self.runtime_dir().join("mcp-state.json")
    }

    pub fn doctor_history_file(&self) -> PathBuf {
        self.runtime_dir().join("doctor-history.json")
    }

    pub fn optimization_intent_file(&self) -> PathBuf {
        self.runtime_dir().join("optimization-intent.json")
    }

    pub fn system_proxy_recovery_file(&self) -> PathBuf {
        self.runtime_dir().join("system-proxy-recovery.json")
    }

    pub fn mihomo_control_socket(&self) -> PathBuf {
        self.runtime_dir().join("mihomo.sock")
    }

    pub fn daemon_socket(&self) -> PathBuf {
        self.runtime_dir().join("daemon.sock")
    }

    pub fn daemon_lock(&self) -> PathBuf {
        self.runtime_dir().join("verge.lock")
    }

    pub fn daemon_startup_error_file(&self) -> PathBuf {
        self.runtime_dir().join("daemon-startup-error.txt")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_all_canonical_v020_paths_under_three_top_level_dirs() {
        let root = PathBuf::from("/tmp/verge-data-paths-test");
        let paths = DataPaths::new(&root);

        assert_eq!(paths.root(), root.as_path());
        assert_eq!(paths.config_dir(), root.join("config"));
        assert_eq!(paths.profiles_dir(), root.join("profiles"));
        assert_eq!(paths.runtime_dir(), root.join("runtime"));

        // config/
        assert_eq!(paths.settings_file(), root.join("config/settings.json"));
        assert_eq!(
            paths.network_settings_file(),
            root.join("config/settings-network.json")
        );
        assert_eq!(
            paths.network_test_sites_file(),
            root.join("config/test-sites.json")
        );
        assert_eq!(
            paths.ip_provider_file(),
            root.join("config/ip-providers.json")
        );
        assert_eq!(paths.automation_file(), root.join("config/automation.json"));
        assert_eq!(paths.tap_config_dir(), root.join("config/tap"));
        assert_eq!(paths.tap_rules_file(), root.join("config/tap/rules.json"));
        assert_eq!(paths.tap_mock_dir(), root.join("config/tap/mock"));

        // profiles/
        assert_eq!(
            paths.profiles_manifest_file(),
            root.join("profiles/profiles.json")
        );
        assert_eq!(
            paths.global_pipeline_file(),
            root.join("profiles/global-pipeline.yaml")
        );
        assert_eq!(
            paths.global_script_file(),
            root.join("profiles/global-script.js")
        );
        assert_eq!(
            paths.global_script_draft_file(),
            root.join("profiles/global-script.draft.js")
        );
        assert_eq!(paths.nodes_file(), root.join("profiles/nodes.json"));
        assert_eq!(
            paths.node_metrics_file(),
            root.join("profiles/node-metrics.json")
        );
        assert_eq!(paths.profile_dir("daily"), root.join("profiles/daily"));
        assert_eq!(
            paths.profile_source_file("daily"),
            root.join("profiles/daily/source.yaml")
        );
        assert_eq!(
            paths.profile_composed_file("daily"),
            root.join("profiles/daily/composed.yaml")
        );
        assert_eq!(
            paths.profile_previous_file("daily"),
            root.join("profiles/daily/previous.yaml")
        );
        assert_eq!(
            paths.profile_lock_file("daily"),
            root.join("profiles/daily/lock.json")
        );
        assert_eq!(
            paths.profile_pipeline_file("daily"),
            root.join("profiles/daily/pipeline.yaml")
        );
        assert_eq!(
            paths.profile_script_file("daily"),
            root.join("profiles/daily/script.js")
        );
        assert_eq!(
            paths.profile_script_draft_file("daily"),
            root.join("profiles/daily/script.draft.js")
        );

        // runtime/
        assert_eq!(
            paths.runtime_config_yaml(),
            root.join("runtime/runtime-config.yaml")
        );
        assert_eq!(paths.compiled_dir(), root.join("runtime/compiled"));
        assert_eq!(
            paths.compiled_profile_dir("daily"),
            root.join("runtime/compiled/daily")
        );
        assert_eq!(paths.mihomo_work_dir(), root.join("runtime/mihomo"));
        assert_eq!(paths.tap_runtime_dir(), root.join("runtime/tap"));
        assert_eq!(
            paths.tap_runtime_rules_file(),
            root.join("runtime/tap/rules.json")
        );
        assert_eq!(paths.tap_runtime_mock_dir(), root.join("runtime/tap/mock"));
        assert_eq!(paths.bin_dir(), root.join("runtime/bin"));
        assert_eq!(paths.updates_dir(), root.join("runtime/updates"));
        assert_eq!(paths.logs_dir(), root.join("runtime/logs"));
        assert_eq!(paths.mcp_state_file(), root.join("runtime/mcp-state.json"));
        assert_eq!(
            paths.doctor_history_file(),
            root.join("runtime/doctor-history.json")
        );
        assert_eq!(
            paths.optimization_intent_file(),
            root.join("runtime/optimization-intent.json")
        );
        assert_eq!(
            paths.system_proxy_recovery_file(),
            root.join("runtime/system-proxy-recovery.json")
        );
        assert_eq!(
            paths.mihomo_control_socket(),
            root.join("runtime/mihomo.sock")
        );
        assert_eq!(paths.daemon_socket(), root.join("runtime/daemon.sock"));
        assert_eq!(paths.backups_dir(), root.join("backups"));
        assert_eq!(paths.daemon_lock(), root.join("runtime/verge.lock"));
        assert_eq!(
            paths.daemon_startup_error_file(),
            root.join("runtime/daemon-startup-error.txt")
        );
    }

    #[test]
    fn ensure_private_runtime_dir_creates_and_hardens_permissions() {
        let mut nonce = [0u8; 8];
        getrandom::fill(&mut nonce).unwrap();
        let root = std::env::temp_dir().join(format!(
            "verge-data-paths-runtime-{}-{}",
            std::process::id(),
            hex::encode(nonce)
        ));
        let paths = DataPaths::new(&root);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::create_dir_all(paths.runtime_dir()).unwrap();
            fs::set_permissions(paths.runtime_dir(), fs::Permissions::from_mode(0o755)).unwrap();
        }

        paths.ensure_private_runtime_dir().unwrap();
        assert!(paths.runtime_dir().is_dir());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(paths.runtime_dir())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o700);
        }

        let _ = fs::remove_dir_all(root);
    }
}
