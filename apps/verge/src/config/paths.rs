use std::path::{Path, PathBuf};

const RUNTIME_CONFIG_FILENAME: &str = "runtime-config.yaml";

/// Centralized `<data_dir>` subpath resolver.
///
/// Phase 0 keeps all resolved paths identical to the existing on-disk layout so
/// there is zero behavioral change while making Phase 1's three-directory layout
/// migration (`config/`, `profiles/`, `runtime/`) a single-file swap here.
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

    pub fn settings_file(&self) -> PathBuf {
        self.root.join("settings.json")
    }

    pub fn settings_lock(&self) -> PathBuf {
        self.root.join("settings.lock")
    }

    pub fn profiles_dir(&self) -> PathBuf {
        self.root.join("profiles")
    }

    pub fn runtime_config_yaml(&self) -> PathBuf {
        Self::runtime_config_yaml_in_profiles_dir(&self.profiles_dir())
    }

    pub(crate) fn runtime_config_yaml_in_profiles_dir(profiles_dir: &Path) -> PathBuf {
        profiles_dir.join(RUNTIME_CONFIG_FILENAME)
    }

    pub fn mihomo_work_dir(&self) -> PathBuf {
        self.root.join("mihomo")
    }

    pub fn mihomo_control_dir(&self) -> PathBuf {
        self.root.join("control")
    }

    pub fn mihomo_control_socket(&self) -> PathBuf {
        self.mihomo_control_dir().join("mihomo.sock")
    }

    pub fn daemon_socket(&self) -> PathBuf {
        self.root.join("daemon.sock")
    }

    pub fn daemon_lock(&self) -> PathBuf {
        self.root.join("verge.lock")
    }

    pub fn tap_dir(&self) -> PathBuf {
        self.root.join("tap")
    }

    pub fn tap_rules_file(&self) -> PathBuf {
        self.tap_dir().join("rules.json")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }

    pub fn bin_dir(&self) -> PathBuf {
        self.root.join("bin")
    }

    pub fn updates_dir(&self) -> PathBuf {
        self.root.join("updates")
    }

    pub fn mcp_state_file(&self) -> PathBuf {
        self.root.join("mcp").join("state.json")
    }

    pub fn optimization_file(&self) -> PathBuf {
        self.root.join("optimization.json")
    }

    pub fn optimization_intent_file(&self) -> PathBuf {
        self.root.join("optimization-intent.json")
    }

    pub fn system_proxy_recovery_file(&self) -> PathBuf {
        self.root.join("system-proxy-recovery.json")
    }

    pub fn network_test_sites_file(&self) -> PathBuf {
        self.root.join("network-test-sites.json")
    }

    pub fn ip_provider_file(&self) -> PathBuf {
        self.root.join("ip-provider.json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_all_canonical_phase0_paths_under_data_dir() {
        let root = PathBuf::from("/tmp/verge-data-paths-test");
        let paths = DataPaths::new(&root);

        assert_eq!(paths.root(), root.as_path());
        assert_eq!(paths.settings_file(), root.join("settings.json"));
        assert_eq!(paths.settings_lock(), root.join("settings.lock"));
        assert_eq!(paths.profiles_dir(), root.join("profiles"));
        assert_eq!(
            paths.runtime_config_yaml(),
            root.join("profiles").join("runtime-config.yaml")
        );
        assert_eq!(
            DataPaths::runtime_config_yaml_in_profiles_dir(&paths.profiles_dir()),
            paths.runtime_config_yaml()
        );
        assert_eq!(paths.mihomo_work_dir(), root.join("mihomo"));
        assert_eq!(paths.mihomo_control_dir(), root.join("control"));
        assert_eq!(
            paths.mihomo_control_socket(),
            root.join("control").join("mihomo.sock")
        );
        assert_eq!(paths.daemon_socket(), root.join("daemon.sock"));
        assert_eq!(paths.daemon_lock(), root.join("verge.lock"));
        assert_eq!(paths.tap_dir(), root.join("tap"));
        assert_eq!(paths.tap_rules_file(), root.join("tap").join("rules.json"));
        assert_eq!(paths.logs_dir(), root.join("logs"));
        assert_eq!(paths.bin_dir(), root.join("bin"));
        assert_eq!(paths.updates_dir(), root.join("updates"));
        assert_eq!(paths.mcp_state_file(), root.join("mcp").join("state.json"));
        assert_eq!(paths.optimization_file(), root.join("optimization.json"));
        assert_eq!(
            paths.optimization_intent_file(),
            root.join("optimization-intent.json")
        );
        assert_eq!(
            paths.system_proxy_recovery_file(),
            root.join("system-proxy-recovery.json")
        );
        assert_eq!(
            paths.network_test_sites_file(),
            root.join("network-test-sites.json")
        );
        assert_eq!(paths.ip_provider_file(), root.join("ip-provider.json"));
    }
}
