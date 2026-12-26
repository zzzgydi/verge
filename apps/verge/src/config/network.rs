use super::*;
use crate::domain::CoreNetworkSettings;
use serde_yaml::Value;

#[derive(serde::Serialize, serde::Deserialize)]
struct NetworkFile {
    settings: CoreNetworkSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    secret_account: Option<String>,
}

pub(super) fn load(
    root: &Path,
    keychain_service: Option<&str>,
) -> Result<Option<CoreNetworkSettings>, AppError> {
    let path = root.join("network-settings.yaml");
    if !path.exists() {
        return Ok(None);
    }
    let invalid = |_| AppError::new(ErrorCode::StorageFailed, "invalid network settings file");
    let mut value: Value =
        serde_yaml::from_slice(&fs::read(path).map_err(storage_error)?).map_err(invalid)?;
    // The single-device preview never opted into tailnet-wide routing.
    if let Some(ts) = value
        .get_mut("settings")
        .and_then(|s| s.get_mut("tailscale"))
        .and_then(Value::as_mapping_mut)
        && ts.remove("target").is_some()
    {
        ts.remove("ipv4");
        ts.remove("port");
        ts.insert(Value::String("enabled".into()), Value::Bool(false));
    }
    let mut file: NetworkFile = serde_yaml::from_value(value).map_err(invalid)?;
    if let Some(account) = file.secret_account {
        let service = keychain_service.ok_or_else(|| {
            AppError::new(
                ErrorCode::StorageFailed,
                "network settings require the system keychain",
            )
        })?;
        file.settings.external_controller.secret =
            crate::platform::MacKeychain::new(crate::platform::ProcessRunner, service)?
                .get(&account)?;
    }
    file.settings.validate()?;
    Ok(Some(file.settings))
}

impl FileProfileStore {
    pub(crate) fn set_tun_device(&mut self, device: Option<(String, bool)>) {
        self.runtime_tun = Some(device.is_some());
        self.tun_device = device;
    }
    pub fn preserve_runtime_tun(&mut self, enabled: bool) {
        self.runtime_tun = Some(enabled);
    }

    pub fn set_internal_socket(&mut self, path: PathBuf) {
        self.internal_socket = Some(path);
    }
    pub fn network_override(&self) -> Option<CoreNetworkSettings> {
        self.network.clone()
    }

    pub fn network_override_ref(&self) -> Option<&CoreNetworkSettings> {
        self.network.as_ref()
    }

    /// Before first save, initialize controls from the selected subscription + Merge.
    pub fn network_settings(&self) -> Result<CoreNetworkSettings, AppError> {
        if let Some(settings) = &self.network {
            return Ok(settings.clone());
        }
        let mut settings = CoreNetworkSettings::default();
        if let Some(id) = self.selected() {
            let value = self.effective_value(id)?;
            settings.allow_lan = value
                .get("allow-lan")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            settings.ipv6 = value.get("ipv6").and_then(Value::as_bool).unwrap_or(true);
            settings.unified_delay = value
                .get("unified-delay")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if let Some(level) = value.get("log-level").and_then(Value::as_str) {
                settings.log_level = level.into();
            }
            if let Ok(endpoint) = self.system_proxy_endpoint(id) {
                settings.mixed_port = endpoint.port;
            }
            if let Some(dns) = value.get("dns").filter(|dns| dns.is_mapping()) {
                settings.dns_yaml = serde_yaml::to_string(dns).map_err(storage_error)?;
            }
        }
        Ok(settings)
    }

    pub fn set_network_override(
        &mut self,
        settings: Option<CoreNetworkSettings>,
    ) -> Result<(), AppError> {
        let path = self.root.join("network-settings.yaml");
        let previous_account = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_yaml::from_slice::<NetworkFile>(&bytes).ok())
            .and_then(|file| file.secret_account);
        let mut next_account = None;
        if let Some(settings) = &settings {
            settings.validate()?;
            let mut file = NetworkFile {
                settings: settings.clone(),
                secret_account: None,
            };
            if let Some(service) = &self.keychain_service {
                let secret = &settings.external_controller.secret;
                if !secret.is_empty() {
                    let existing = previous_account.clone();
                    if self
                        .network
                        .as_ref()
                        .is_some_and(|old| old.external_controller.secret == *secret)
                        && existing.is_some()
                    {
                        file.secret_account = existing;
                    } else {
                        let mut nonce = [0_u8; 16];
                        getrandom::fill(&mut nonce).map_err(|_| {
                            AppError::new(
                                ErrorCode::StorageFailed,
                                "could not generate keychain account",
                            )
                        })?;
                        let account = format!(
                            "controller-{}",
                            nonce.iter().map(|b| format!("{b:02x}")).collect::<String>()
                        );
                        crate::platform::MacKeychain::new(crate::platform::ProcessRunner, service)?
                            .set(&account, secret)?;
                        file.secret_account = Some(account);
                    }
                    file.settings.external_controller.secret.clear();
                }
            }
            let yaml = serde_yaml::to_string(&file).map_err(storage_error)?;
            next_account = file.secret_account;
            if let Err(error) = atomic_write_private(&path, yaml.as_bytes()) {
                if next_account != previous_account {
                    self.remove_secret_account(next_account.as_deref());
                }
                return Err(storage_error(error));
            }
        } else if path.exists() {
            fs::remove_file(path).map_err(storage_error)?;
        }
        if previous_account != next_account {
            self.remove_secret_account(previous_account.as_deref());
        }
        self.network = settings;
        Ok(())
    }

    fn remove_secret_account(&self, account: Option<&str>) {
        if let (Some(service), Some(account)) = (&self.keychain_service, account)
            && let Ok(mut keychain) =
                crate::platform::MacKeychain::new(crate::platform::ProcessRunner, service)
        {
            let _ = keychain.delete(account);
        }
    }

    pub(super) fn apply_network(&self, mut value: Value) -> Result<Value, AppError> {
        if let Some(settings) = &self.network {
            let mapping = value.as_mapping_mut().ok_or_else(|| {
                AppError::new(
                    ErrorCode::ValidationFailed,
                    "profile YAML root must be a mapping",
                )
            })?;
            for (key, value) in [
                ("allow-lan", Value::Bool(settings.allow_lan)),
                ("ipv6", Value::Bool(settings.ipv6)),
                ("unified-delay", Value::Bool(settings.unified_delay)),
                ("log-level", Value::String(settings.log_level.clone())),
                ("mixed-port", Value::Number(settings.mixed_port.into())),
            ] {
                mapping.insert(Value::String(key.into()), value);
            }
            if settings.dns_override {
                // DNS override replaces the whole DNS mapping; disabling it restores the source.
                mapping.insert(
                    Value::String("dns".into()),
                    serde_yaml::from_str(&settings.dns_yaml).map_err(storage_error)?,
                );
            }
            if settings.tailscale.enabled {
                super::tailscale::inject(mapping, &settings.tailscale)?;
            }
        }
        Ok(value)
    }

    #[cfg(test)]
    pub(super) fn render_runtime(
        &self,
        source: &str,
        controller: SocketAddr,
        secret: &str,
    ) -> Result<String, AppError> {
        let source = apply_merge(
            &serde_yaml::from_str(source).map_err(storage_error)?,
            &self.merge,
        )?;
        self.render_compiled_runtime(&source, controller, secret)
    }

    pub(super) fn render_compiled_runtime(
        &self,
        value: &Value,
        controller: SocketAddr,
        secret: &str,
    ) -> Result<String, AppError> {
        self.render_runtime_value(value, controller, secret, true)
    }

    /// Renders a value that has already passed through `apply_network` (such as
    /// `effective_value_ephemeral`, `preview_script_state_redacted_ephemeral`, or
    /// `validate_agent_*`) into Mihomo runtime YAML without re-applying network
    /// overrides or double-injecting `Verge-Tailscale`.
    pub(super) fn render_effective_runtime(
        &self,
        value: &Value,
        controller: SocketAddr,
        secret: &str,
    ) -> Result<String, AppError> {
        self.render_runtime_value(value, controller, secret, false)
    }

    fn render_runtime_value(
        &self,
        value: &Value,
        controller: SocketAddr,
        secret: &str,
        apply_network: bool,
    ) -> Result<String, AppError> {
        let source = serde_yaml::to_string(value).map_err(storage_error)?;
        let yaml = render_runtime_yaml(&source, &MergeConfig::default(), controller, secret)?;
        let parsed: Value = serde_yaml::from_str(&yaml).map_err(storage_error)?;
        let mut value = if apply_network {
            self.apply_network(parsed)?
        } else {
            parsed
        };
        if let Some(tap) = &self.tap_injection {
            let mapping = value.as_mapping_mut().expect("validated runtime mapping");
            super::tap::inject(mapping, tap)?;
        }
        if let Some(enabled) = self.dev_mode.then_some(false).or(self.runtime_tun) {
            let mapping = value.as_mapping_mut().expect("validated runtime mapping");
            let tun = mapping
                .entry(Value::String("tun".into()))
                .or_insert_with(|| Value::Mapping(Default::default()));
            if !tun.is_mapping() {
                *tun = Value::Mapping(Default::default());
            }
            if let Some(tun) = tun.as_mapping_mut() {
                tun.insert(Value::String("enable".into()), Value::Bool(enabled));
            }
        }
        if self.internal_socket.is_some() || self.dev_mode || cfg!(windows) {
            let mapping = value.as_mapping_mut().expect("validated runtime mapping");
            if let Some((_, ipv6)) = self.tun_device.as_ref().filter(|_| !self.dev_mode) {
                // Validate the final compiler result on every profile/script/Merge reload.
                // A running lease cannot silently change its routed address families.
                if mapping.get("ipv6").and_then(Value::as_bool).unwrap_or(true) != *ipv6 {
                    return Err(AppError::new(
                        ErrorCode::Conflict,
                        "Disable TUN before changing IPv6 routing",
                    ));
                }
                let dns = mapping.get("dns");
                if dns.and_then(|v| v.get("enable")).and_then(Value::as_bool) != Some(true) {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        crate::i18n::tr(crate::i18n::Lang::ZhCn, "tun.error.dns_required"),
                    ));
                }
                if dns
                    .and_then(|v| v.get("fake-ip-range"))
                    .and_then(Value::as_str)
                    .is_some_and(|v| v != "198.18.0.1/16")
                {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        crate::i18n::tr(crate::i18n::Lang::ZhCn, "tun.error.fake_ip_range"),
                    ));
                }
            }
            // The app owns the device and descriptor. Source, Merge and scripts
            // cannot inject another descriptor or activate a TUN without a lease.
            let tun = mapping
                .entry(Value::String("tun".into()))
                .or_insert_with(|| Value::Mapping(Default::default()));
            if !tun.is_mapping() {
                *tun = Value::Mapping(Default::default());
            }
            let tun = tun.as_mapping_mut().unwrap();
            tun.remove(Value::String("file-descriptor".into()));
            if let Some((device, _)) = self.tun_device.as_ref().filter(|_| !self.dev_mode) {
                let tun_cfg = self
                    .network
                    .as_ref()
                    .map(|n| &n.tun)
                    .cloned()
                    .unwrap_or_default();
                let dns_hijack =
                    Value::Sequence(tun_cfg.dns_hijack.into_iter().map(Value::String).collect());
                for (key, value) in [
                    // Safe user-configured Mihomo TUN knobs.
                    ("stack", Value::String(tun_cfg.stack.as_str().into())),
                    ("mtu", Value::Number(tun_cfg.mtu.into())),
                    ("strict-route", Value::Bool(tun_cfg.strict_route)),
                    (
                        "auto-detect-interface",
                        Value::Bool(tun_cfg.auto_detect_interface),
                    ),
                    ("dns-hijack", dns_hijack),
                    (
                        "endpoint-independent-nat",
                        Value::Bool(tun_cfg.endpoint_independent_nat),
                    ),
                    ("gso", Value::Bool(tun_cfg.gso)),
                    ("udp-timeout", Value::Number(tun_cfg.udp_timeout.into())),
                    // App-owned lease invariants: never overridable by profiles, scripts, or settings.
                    ("enable", Value::Bool(true)),
                    ("device", Value::String(device.clone())),
                    ("auto-route", Value::Bool(cfg!(windows))),
                    ("auto-redirect", Value::Bool(false)),
                    (
                        "inet6-address",
                        serde_yaml::to_value(["fdfe:dcba:9876::1/126"]).unwrap(),
                    ),
                ] {
                    tun.insert(Value::String(key.into()), value);
                }
                if cfg!(unix) {
                    tun.insert(
                        Value::String("file-descriptor".into()),
                        Value::Number(3.into()),
                    );
                }
            } else {
                tun.insert(Value::String("enable".into()), Value::Bool(false));
            }
        }
        let mapping = value.as_mapping_mut().expect("runtime root was validated");
        // Subscription files cannot add a second unprotected control listener.
        for key in RESERVED_MERGE_KEYS {
            mapping.remove(Value::String(key.into()));
        }
        if let Some(socket) = &self.internal_socket {
            mapping.insert(
                Value::String("external-controller-unix".into()),
                Value::String(socket.display().to_string()),
            );
            let external = self
                .network
                .as_ref()
                .map(|settings| &settings.external_controller);
            mapping.insert(
                Value::String("external-controller".into()),
                Value::String(
                    external
                        .filter(|c| c.enabled)
                        .map(|c| c.address.clone())
                        .unwrap_or_default(),
                ),
            );
            mapping.insert(
                Value::String("secret".into()),
                Value::String(
                    external
                        .filter(|c| c.enabled)
                        .map(|c| c.secret.clone())
                        .unwrap_or_default(),
                ),
            );
        } else {
            mapping.insert(
                Value::String("external-controller".into()),
                Value::String(controller.to_string()),
            );
            mapping.insert(
                Value::String("secret".into()),
                Value::String(secret.to_owned()),
            );
        }
        serde_yaml::to_string(&value).map_err(storage_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::tests::{TestDir, profile};

    #[test]
    fn private_tun_overrides_cannot_be_changed_by_source_merge_or_scripts() {
        let directory = TestDir::new("leased-tun");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        store.set_internal_socket(directory.0.join("controller.sock"));
        let id = ProfileId::parse("daily").unwrap();
        let source = "ipv6: false\ndns: {enable: true, nameserver: [1.1.1.1]}\ntun: {enable: true, file-descriptor: 88, auto-route: true}\n";
        store
            .import(profile("daily", UpdatePolicy::Manual), source)
            .unwrap();
        let controller = "127.0.0.1:9090".parse().unwrap();
        let read = |store: &FileProfileStore| -> Value {
            let path = store.materialize_runtime(&id, controller, "test").unwrap();
            serde_yaml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
        };
        let value = read(&store);
        assert_eq!(value["tun"]["enable"], false);
        assert!(value["tun"].get("file-descriptor").is_none());
        store.set_tun_device(Some(("utun9".into(), false)));
        let mut script = store.script(None).unwrap();
        script.active=Some("function main(c){c.tun={enable:false,'file-descriptor':77,'auto-route':true};return c}".into());
        store.set_script(None, &script).unwrap();
        let value = read(&store);
        assert_eq!(value["tun"]["enable"], true);
        assert_eq!(value["tun"]["device"], "utun9");
        if cfg!(windows) {
            assert!(value["tun"].get("file-descriptor").is_none());
            assert_eq!(value["tun"]["auto-route"], true);
        } else {
            assert_eq!(value["tun"]["file-descriptor"], 3);
            assert_eq!(value["tun"]["auto-route"], false);
        }
        assert_eq!(value["tun"]["auto-detect-interface"], true);
        assert_eq!(store.yaml(&id).unwrap(), source);
        for mutation in [
            "c.ipv6=true",
            "c.dns.enable=false",
            "c.dns['fake-ip-range']='10.0.0.1/8'",
        ] {
            script.active = Some(format!("function main(c){{{mutation};return c}}"));
            store.set_script(None, &script).unwrap();
            assert!(store.materialize_runtime(&id, controller, "test").is_err());
        }
    }

    #[test]
    fn tailscale_preview_does_not_silently_expand_routing() {
        let directory = TestDir::new("tailscale-migrate");
        fs::write(directory.0.join("network-settings.yaml"),
            "settings:\n  tailscale: {enabled: true, hostname: work, target: mac.home.ts.net, port: 7443, ipv4: null}\n"
        ).unwrap();
        let settings = super::load(&directory.0, None).unwrap().unwrap();
        assert_eq!(settings.tailscale.hostname, "work");
        assert!(!settings.tailscale.enabled);
    }

    #[test]
    fn tailscale_respects_dns_override_and_optional_routing() {
        let directory = TestDir::new("tailscale-policy");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let mut settings = CoreNetworkSettings {
            dns_override: true,
            dns_yaml:
                "enable: true\nnameserver: [1.1.1.1]\nnameserver-policy: {corp.example: 10.0.0.1}\n"
                    .into(),
            ..Default::default()
        };
        *settings.tailscale = crate::domain::TailscaleSettings::from_inputs(
            "office",
            "10.2.0.0/16,fd99::/64",
            "100.75.0.1",
        )
        .unwrap();
        settings.tailscale.route_ips = false;
        store.set_network_override(Some(settings.clone())).unwrap();
        let source: Value =
            serde_yaml::from_str("dns: {enable: false}\nrules: ['MATCH,DIRECT']").unwrap();
        let result = store.apply_network(source.clone()).unwrap();
        let dns = &result["dns"]["nameserver-policy"];
        assert_eq!(dns["+.ts.net"], "tailscale://Verge-Tailscale");
        assert_eq!(dns["corp.example"], "10.0.0.1");
        assert_eq!(result["proxies"][0]["accept-routes"], true);
        assert_eq!(result["proxies"][0]["exit-node"], "100.75.0.1");
        assert_eq!(
            result["rules"][1],
            "IP-CIDR,10.2.0.0/16,Verge-Tailscale,no-resolve"
        );
        assert_eq!(
            result["rules"][2],
            "IP-CIDR6,fd99::/64,Verge-Tailscale,no-resolve"
        );
        assert_eq!(result["rules"][3], "MATCH,DIRECT");
        settings.tailscale.magic_dns = false;
        settings.tailscale.subnets.clear();
        settings.tailscale.exit_node = None;
        store.set_network_override(Some(settings)).unwrap();
        let result = store.apply_network(source.clone()).unwrap();
        assert!(result["dns"]["nameserver-policy"].get("+.ts.net").is_none());
        assert_eq!(result["rules"], source["rules"]);
        assert!(result["proxies"][0].get("exit-node").is_none());
    }

    #[test]
    fn tailscale_routes_tailnet_after_merge_and_disables_cleanly() {
        let directory = TestDir::new("tailscale");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("daily").unwrap();
        let source = "proxies: [{name: other, type: direct}]\nproxy-groups: [{name: Test, type: select, include-all: true, exclude-filter: old}]\nrules: ['MATCH,DIRECT']\n";
        store
            .import(profile("daily", UpdatePolicy::Manual), source)
            .unwrap();
        store.select(&id).unwrap();
        store.set_merge_yaml("rules:\n  - key: rules\n    op: prepend\n    items: ['DOMAIN,example.com,REJECT']\n").unwrap();
        let mut settings = CoreNetworkSettings::default();
        store.set_network_override(Some(settings.clone())).unwrap();
        let before = store.merged_yaml(&id).unwrap();
        *settings.tailscale =
            crate::domain::TailscaleSettings::from_inputs("office", "", "").unwrap();
        store.set_network_override(Some(settings.clone())).unwrap();
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let yaml = store.merged_yaml(&id).unwrap();
        let root: Value = serde_yaml::from_str(&yaml).unwrap();
        assert_eq!(
            root["rules"],
            serde_yaml::to_value([
                "DOMAIN-SUFFIX,ts.net,Verge-Tailscale",
                "IP-CIDR,100.64.0.0/10,Verge-Tailscale,no-resolve",
                "IP-CIDR6,fd7a:115c:a1e0::/48,Verge-Tailscale,no-resolve",
                "DOMAIN,example.com,REJECT",
                "MATCH,DIRECT",
            ])
            .unwrap()
        );
        assert_eq!(root["proxies"][1]["type"], "tailscale");
        assert_eq!(root["proxies"][1]["udp"], true);
        assert_eq!(root["proxies"][1]["accept-routes"], false);
        assert!(
            root["proxy-groups"][0]["exclude-filter"]
                .as_str()
                .unwrap()
                .starts_with("old")
        );
        assert!(!yaml.contains("auth-key"));
        assert_eq!(store.yaml(&id).unwrap(), source);
        let mut collision = root.clone();
        assert_eq!(
            super::super::tailscale::inject(
                collision.as_mapping_mut().unwrap(),
                &settings.tailscale
            )
            .unwrap_err()
            .code,
            ErrorCode::Conflict
        );
        settings.tailscale.enabled = false;
        store.set_network_override(Some(settings)).unwrap();
        assert_eq!(store.merged_yaml(&id).unwrap(), before);
    }

    #[test]
    fn network_overrides_merge_after_rules_and_preserve_source() {
        let directory = TestDir::new("network-merge");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("daily").unwrap();
        let source = "mixed-port: 7890\nipv6: true\ndns:\n  enable: false\n  nameserver: [original]\nrules: [MATCH,DIRECT]\n";
        store
            .import(profile("daily", UpdatePolicy::Manual), source)
            .unwrap();
        store.select(&id).unwrap();
        assert_eq!(store.network_settings().unwrap().mixed_port, 7890);
        assert!(store.network_settings().unwrap().ipv6);
        store
            .set_merge_yaml("rules:\n  - key: mixed-port\n    op: override\n    value: 8000\n")
            .unwrap();
        let mut settings = CoreNetworkSettings {
            mixed_port: 9000,
            dns_override: true,
            ..Default::default()
        };
        store.set_network_override(Some(settings.clone())).unwrap();
        let merged: Value = serde_yaml::from_str(&store.merged_yaml(&id).unwrap()).unwrap();
        assert_eq!(merged["mixed-port"].as_u64(), Some(9000));
        assert_eq!(merged["dns"]["enable"].as_bool(), Some(true));
        assert_eq!(store.system_proxy_endpoint(&id).unwrap().port, 9000);
        assert_eq!(
            store
                .system_proxy_socks_endpoint(&id)
                .unwrap()
                .unwrap()
                .port,
            9000
        );
        assert_eq!(store.yaml(&id).unwrap(), source);
        settings.dns_override = false;
        store.set_network_override(Some(settings.clone())).unwrap();
        let reopened = FileProfileStore::open(&directory.0).unwrap();
        assert_eq!(reopened.network_settings().unwrap(), settings);
        let merged: Value = serde_yaml::from_str(&reopened.merged_yaml(&id).unwrap()).unwrap();
        assert_eq!(merged["dns"]["nameserver"][0].as_str(), Some("original"));
    }

    #[test]
    fn runtime_uses_single_private_file_and_controls_external_listeners() {
        let directory = TestDir::new("runtime-network");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("daily").unwrap();
        store.import(profile("daily", UpdatePolicy::Manual), "external-controller: 0.0.0.0:9999\nexternal-controller-tls: 0.0.0.0:9998\nsecret: source-secret\n").unwrap();
        store.set_internal_socket(PathBuf::from("/tmp/private/control.sock"));
        let path = store
            .materialize_runtime(&id, "127.0.0.1:12345".parse().unwrap(), "private")
            .unwrap();
        assert_eq!(path.file_name().unwrap(), "runtime-config.yaml");
        let value: Value = serde_yaml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["external-controller"].as_str(), Some(""));
        assert!(value.get("external-controller-tls").is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let mut settings = CoreNetworkSettings::default();
        settings.external_controller.enabled = true;
        settings.external_controller.secret = "test-external-secret".into();
        store.set_network_override(Some(settings)).unwrap();
        assert_eq!(
            store
                .materialize_runtime(&id, "127.0.0.1:12345".parse().unwrap(), "private")
                .unwrap(),
            path
        );
        let value: Value = serde_yaml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            value["external-controller"].as_str(),
            Some("127.0.0.1:9097")
        );
        assert_eq!(value["secret"].as_str(), Some("test-external-secret"));
    }

    #[test]
    fn tcp_controller_mode_keeps_loopback_controller_and_strips_reserved_listeners() {
        let directory = TestDir::new("runtime-tcp-controller");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("daily").unwrap();
        store
            .import(
                profile("daily", UpdatePolicy::Manual),
                "external-controller: 0.0.0.0:9999\nexternal-controller-unix: /tmp/bad.sock\nexternal-controller-pipe: \\\\.\\pipe\\bad\nexternal-controller-tls: 0.0.0.0:9998\nsecret: source-secret\n",
            )
            .unwrap();
        let path = store
            .materialize_runtime(&id, "127.0.0.1:12345".parse().unwrap(), "private-secret")
            .unwrap();
        let value: Value = serde_yaml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            value["external-controller"].as_str(),
            Some("127.0.0.1:12345")
        );
        assert_eq!(value["secret"].as_str(), Some("private-secret"));
        assert!(value.get("external-controller-unix").is_none());
        assert!(value.get("external-controller-pipe").is_none());
        assert!(value.get("external-controller-tls").is_none());
    }

    #[test]
    fn missing_ipv6_matches_mihomo_default_and_tun_dns_errors_are_actionable() {
        let directory = TestDir::new("ipv6-default-and-tun-dns");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        store.set_internal_socket(directory.0.join("controller.sock"));
        let id = ProfileId::parse("daily").unwrap();
        let source = "mixed-port: 7890\ndns: {enable: false}\nrules: ['MATCH,DIRECT']\n";
        store
            .import(profile("daily", UpdatePolicy::Manual), source)
            .unwrap();
        store.select(&id).unwrap();
        assert!(store.network_settings().unwrap().ipv6);

        let controller = "127.0.0.1:9090".parse().unwrap();
        store.set_tun_device(Some(("utun8".into(), true)));
        let dns_err = store
            .materialize_runtime(&id, controller, "test")
            .unwrap_err();
        assert_eq!(dns_err.code, ErrorCode::ValidationFailed);
        assert!(dns_err.message.contains("DNS 覆写"));

        let bad_fake_ip = "mixed-port: 7890\ndns: {enable: true, fake-ip-range: 10.0.0.1/8}\nrules: ['MATCH,DIRECT']\n";
        let bad_id = ProfileId::parse("bad-fake-ip").unwrap();
        store
            .import(profile("bad-fake-ip", UpdatePolicy::Manual), bad_fake_ip)
            .unwrap();
        let range_err = store
            .materialize_runtime(&bad_id, controller, "test")
            .unwrap_err();
        assert_eq!(range_err.code, ErrorCode::ValidationFailed);
        assert!(range_err.message.contains("198.18.0.1/16"));
        assert!(range_err.message.contains("DNS 覆写"));
    }

    #[test]
    fn preview_runtime_rendering_does_not_double_inject_tailscale_or_tap() {
        use crate::domain::{TAILSCALE_PROXY, TailscaleSettings};
        use crate::tap::{
            TAP_PROXY_NAME, TAP_RETURN_LISTENER_NAME, TapCaptureConfig, TapRuntimeInjection,
        };

        let directory = TestDir::new("preview-tailscale-tap");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("daily").unwrap();
        let source = r#"
proxies:
  - name: HK-01
    type: ss
    server: example.com
    port: 443
    cipher: aes-128-gcm
    password: test-password
proxy-groups:
  - name: Auto
    type: select
    include-all: true
rules:
  - MATCH,Auto
"#;
        store
            .import(profile("daily", UpdatePolicy::Manual), source)
            .unwrap();
        store.select(&id).unwrap();

        let mut settings = CoreNetworkSettings::default();
        *settings.tailscale = TailscaleSettings::from_inputs("office", "", "").unwrap();
        store.set_network_override(Some(settings)).unwrap();
        store.set_tap_injection(Some(TapRuntimeInjection {
            diagnostic_intersection: false,
            tap_proxy_port: 18787,
            return_port: 18788,
            config: TapCaptureConfig {
                domains: vec!["example.com".into()],
                ..TapCaptureConfig::default()
            },
        }));

        let controller = "127.0.0.1:9090".parse().unwrap();
        let effective = store.effective_value_ephemeral(&id).unwrap();
        let effective_proxies = effective["proxies"].as_sequence().unwrap();
        assert_eq!(
            effective_proxies
                .iter()
                .filter(|proxy| proxy["name"].as_str() == Some(TAILSCALE_PROXY))
                .count(),
            1
        );
        assert_eq!(
            effective_proxies
                .iter()
                .filter(|proxy| proxy["name"].as_str() == Some(TAP_PROXY_NAME))
                .count(),
            0
        );
        assert!(effective.get("listeners").is_none());

        let preview_runtime = store
            .render_compiled_runtime_yaml(&effective, controller, "test")
            .unwrap();
        let materialized_path = store.materialize_runtime(&id, controller, "test").unwrap();
        let materialized_runtime = fs::read_to_string(materialized_path).unwrap();
        let parsed: Value = serde_yaml::from_str(&preview_runtime).unwrap();
        let materialized_value: Value = serde_yaml::from_str(&materialized_runtime).unwrap();
        assert_eq!(parsed, materialized_value);
        let proxies = parsed["proxies"].as_sequence().unwrap();
        assert_eq!(
            proxies
                .iter()
                .filter(|proxy| proxy["name"].as_str() == Some(TAILSCALE_PROXY))
                .count(),
            1
        );
        assert_eq!(
            proxies
                .iter()
                .filter(|proxy| proxy["name"].as_str() == Some(TAP_PROXY_NAME))
                .count(),
            1
        );
        let listeners = parsed["listeners"].as_sequence().unwrap();
        assert_eq!(
            listeners
                .iter()
                .filter(|listener| listener["name"].as_str() == Some(TAP_RETURN_LISTENER_NAME))
                .count(),
            1
        );
        assert_eq!(
            parsed["proxy-groups"][0]["exclude-filter"].as_str(),
            Some("^Verge-Tailscale$`^Verge-Tap$")
        );

        let script_preview = store
            .preview_script_state_redacted_ephemeral(
                Some(&id),
                &id,
                Some("function main(config) { return config; }"),
            )
            .unwrap();
        let after_value = redact_yaml_value(&parse_yaml_mapping(&script_preview.yaml).unwrap());
        let mihomo_candidate = sanitize_redacted_value_for_mihomo_check(&after_value);
        let script_runtime = store
            .render_compiled_runtime_yaml(&mihomo_candidate, controller, "test")
            .unwrap();
        let parsed_script: Value = serde_yaml::from_str(&script_runtime).unwrap();
        assert_eq!(
            parsed_script["proxies"]
                .as_sequence()
                .unwrap()
                .iter()
                .filter(|proxy| proxy["name"].as_str() == Some(TAILSCALE_PROXY))
                .count(),
            1
        );
        assert_eq!(
            parsed_script["proxies"]
                .as_sequence()
                .unwrap()
                .iter()
                .filter(|proxy| proxy["name"].as_str() == Some(TAP_PROXY_NAME))
                .count(),
            1
        );

        let created_id = ProfileId::parse("created").unwrap();
        let created_effective = store
            .validate_agent_create_local_profile(&created_id, "Created", source, false)
            .unwrap();
        assert!(
            store
                .render_compiled_runtime_yaml(&created_effective, controller, "test")
                .is_ok()
        );
    }

    #[test]
    fn preview_pipeline_still_rejects_genuine_user_tailscale_and_tap_conflicts() {
        use crate::domain::TailscaleSettings;
        use crate::tap::{TapCaptureConfig, TapRuntimeInjection};

        let directory = TestDir::new("preview-user-conflicts");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let controller = "127.0.0.1:9090".parse().unwrap();

        let mut settings = CoreNetworkSettings::default();
        *settings.tailscale = TailscaleSettings::from_inputs("office", "", "").unwrap();
        store.set_network_override(Some(settings)).unwrap();
        store.set_tap_injection(Some(TapRuntimeInjection {
            diagnostic_intersection: false,
            tap_proxy_port: 18787,
            return_port: 18788,
            config: TapCaptureConfig::default(),
        }));

        let ts_conflict_id = ProfileId::parse("ts-conflict").unwrap();
        store
            .import(
                profile("ts-conflict", UpdatePolicy::Manual),
                "proxies:\n  - name: Verge-Tailscale\n    type: direct\nrules:\n  - MATCH,DIRECT\n",
            )
            .unwrap();
        assert_eq!(
            store
                .effective_value_ephemeral(&ts_conflict_id)
                .unwrap_err()
                .code,
            ErrorCode::Conflict
        );
        assert_eq!(
            store
                .materialize_runtime(&ts_conflict_id, controller, "test")
                .unwrap_err()
                .code,
            ErrorCode::Conflict
        );

        let tap_proxy_conflict_id = ProfileId::parse("tap-proxy-conflict").unwrap();
        store
            .import(
                profile("tap-proxy-conflict", UpdatePolicy::Manual),
                "proxies:\n  - name: Verge-Tap\n    type: http\n    server: 127.0.0.1\n    port: 8888\nrules:\n  - MATCH,DIRECT\n",
            )
            .unwrap();
        let tap_proxy_effective = store
            .effective_value_ephemeral(&tap_proxy_conflict_id)
            .unwrap();
        assert_eq!(
            store
                .render_compiled_runtime_yaml(&tap_proxy_effective, controller, "test")
                .unwrap_err()
                .code,
            ErrorCode::Conflict
        );
        assert_eq!(
            store
                .materialize_runtime(&tap_proxy_conflict_id, controller, "test")
                .unwrap_err()
                .code,
            ErrorCode::Conflict
        );

        let tap_listener_conflict_id = ProfileId::parse("tap-listener-conflict").unwrap();
        store
            .import(
                profile("tap-listener-conflict", UpdatePolicy::Manual),
                "listeners:\n  - name: verge-tap-return\n    type: http\n    listen: 127.0.0.1\n    port: 9999\nrules:\n  - MATCH,DIRECT\n",
            )
            .unwrap();
        let tap_listener_effective = store
            .effective_value_ephemeral(&tap_listener_conflict_id)
            .unwrap();
        assert_eq!(
            store
                .render_compiled_runtime_yaml(&tap_listener_effective, controller, "test")
                .unwrap_err()
                .code,
            ErrorCode::Conflict
        );

        let merge_clean_id = ProfileId::parse("merge-clean").unwrap();
        store
            .import(
                profile("merge-clean", UpdatePolicy::Manual),
                "proxies:\n  - name: HK-01\n    type: direct\nrules:\n  - MATCH,DIRECT\n",
            )
            .unwrap();
        store
            .set_merge_yaml(
                "rules:\n  - key: proxies\n    op: prepend\n    items:\n      - name: Verge-Tailscale\n        type: direct\n",
            )
            .unwrap();
        assert_eq!(
            store
                .effective_value_ephemeral(&merge_clean_id)
                .unwrap_err()
                .code,
            ErrorCode::Conflict
        );
    }

    #[test]
    fn custom_tun_knobs_render_in_leased_runtime_while_lease_invariants_stay_locked() {
        let directory = TestDir::new("leased-tun-knobs");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        store.set_internal_socket(directory.0.join("controller.sock"));
        let id = ProfileId::parse("daily").unwrap();
        let source = "ipv6: false\ndns: {enable: true, nameserver: [1.1.1.1]}\ntun: {enable: false, device: utun99, file-descriptor: 88, auto-route: true, auto-redirect: true, inet6-address: ['::1/128'], stack: system, mtu: 1400}\n";
        store
            .import(profile("daily", UpdatePolicy::Manual), source)
            .unwrap();
        store.select(&id).unwrap();

        let mut settings = CoreNetworkSettings::default();
        assert!(settings.tun.set_stack_name("gvisor"));
        settings.tun.mtu = 1500;
        settings.tun.strict_route = true;
        settings.tun.auto_detect_interface = false;
        settings.tun.dns_hijack = vec!["any:53".into(), "tcp://any:53".into()];
        settings.tun.endpoint_independent_nat = true;
        settings.tun.gso = true;
        settings.tun.udp_timeout = 600;
        store.set_network_override(Some(settings.clone())).unwrap();
        store.set_tun_device(Some(("utun7".into(), false)));

        let mut script = store.script(None).unwrap();
        script.active = Some(
            "function main(c){c.tun={enable:false,device:'utun55','file-descriptor':77,'auto-route':true,'auto-redirect':true,'inet6-address':['fd00::1/128']};return c}"
                .into(),
        );
        store.set_script(None, &script).unwrap();

        let controller = "127.0.0.1:9090".parse().unwrap();
        let path = store.materialize_runtime(&id, controller, "test").unwrap();
        let value: Value = serde_yaml::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        let tun = &value["tun"];

        // User-configured safe Mihomo TUN knobs.
        assert_eq!(tun["stack"], "gvisor");
        assert_eq!(tun["mtu"], 1500);
        assert_eq!(tun["strict-route"], true);
        assert_eq!(tun["auto-detect-interface"], false);
        assert_eq!(
            tun["dns-hijack"],
            serde_yaml::to_value(["any:53", "tcp://any:53"]).unwrap()
        );
        assert_eq!(tun["endpoint-independent-nat"], true);
        assert_eq!(tun["gso"], true);
        assert_eq!(tun["udp-timeout"], 600);

        // App-owned lease invariants remain locked.
        assert_eq!(tun["enable"], true);
        assert_eq!(tun["device"], "utun7");
        if cfg!(windows) {
            assert!(tun.get("file-descriptor").is_none());
            assert_eq!(tun["auto-route"], true);
        } else {
            assert_eq!(tun["file-descriptor"], 3);
            assert_eq!(tun["auto-route"], false);
        }
        assert_eq!(tun["auto-redirect"], false);
        assert_eq!(
            tun["inet6-address"],
            serde_yaml::to_value(["fdfe:dcba:9876::1/126"]).unwrap()
        );

        // Persisted TUN settings survive store reload.
        let reopened = FileProfileStore::open(&directory.0).unwrap();
        assert_eq!(reopened.network_settings().unwrap().tun, settings.tun);
    }
}
