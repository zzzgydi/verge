use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::domain::{
    AppError, ErrorCode, IpProviderSettings, MAX_CUSTOM_TEST_SITES, NetworkTestSite,
    next_custom_site_id, normalize_ip_provider_settings, validate_custom_site_input,
    validate_custom_sites,
};

use super::{atomic_write_private, storage_error};

pub const NETWORK_TEST_SITES_FILE: &str = "network-test-sites.json";
const NETWORK_TEST_SITES_VERSION: u32 = 1;
pub const NETWORK_TEST_SITES_LIMIT: usize = 64 * 1024;
pub const IP_PROVIDER_SETTINGS_FILE: &str = "ip-provider.json";
const IP_PROVIDER_SETTINGS_VERSION: u32 = 1;
pub const IP_PROVIDER_SETTINGS_LIMIT: usize = 16 * 1024;

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
struct StoredNetworkTestSites {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    sites: Vec<NetworkTestSite>,
}

const fn default_version() -> u32 {
    NETWORK_TEST_SITES_VERSION
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
struct StoredIpProviderSettings {
    #[serde(default = "default_ip_provider_version")]
    version: u32,
    #[serde(default)]
    settings: IpProviderSettings,
}

const fn default_ip_provider_version() -> u32 {
    IP_PROVIDER_SETTINGS_VERSION
}

pub fn network_test_sites_path() -> Result<PathBuf, AppError> {
    Ok(super::DataPaths::new(crate::daemon::data_directory()?).network_test_sites_file())
}

pub fn load_custom_sites() -> Result<Vec<NetworkTestSite>, AppError> {
    let path = network_test_sites_path()?;
    load_custom_sites_from(&path)
}

fn load_custom_sites_typed(path: &Path) -> Result<Vec<NetworkTestSite>, super::ConfigLoadError> {
    #[derive(Deserialize)]
    struct SitesVersionHeader {
        #[serde(default = "default_version")]
        version: u32,
    }
    let Some(bytes) = super::read_bounded_config(path, NETWORK_TEST_SITES_LIMIT)? else {
        return Ok(Vec::new());
    };
    let header: SitesVersionHeader = serde_json::from_slice(&bytes).map_err(|error| {
        super::ConfigLoadError::Incompatible(storage_error(super::format_serde_json_error(
            "test-sites.json",
            &error,
        )))
    })?;
    if header.version != NETWORK_TEST_SITES_VERSION {
        return Err(super::ConfigLoadError::Incompatible(storage_error(
            format!("unsupported test sites file version {}", header.version),
        )));
    }
    let parsed: StoredNetworkTestSites = serde_json::from_slice(&bytes).map_err(|error| {
        super::ConfigLoadError::Incompatible(storage_error(super::format_serde_json_error(
            "test-sites.json",
            &error,
        )))
    })?;
    validate_custom_sites(&parsed.sites).map_err(super::ConfigLoadError::Incompatible)
}

pub fn load_custom_sites_from(path: &Path) -> Result<Vec<NetworkTestSite>, AppError> {
    load_custom_sites_typed(path).map_err(super::ConfigLoadError::into_app_error)
}

pub(crate) fn load_custom_sites_with_quarantine(
    path: &Path,
    quarantine: &mut super::StartupQuarantineSession,
) -> Result<Vec<NetworkTestSite>, AppError> {
    quarantine.load_or_quarantine(path, load_custom_sites_typed, Vec::new)
}

pub fn save_custom_sites(sites: &[NetworkTestSite]) -> Result<(), AppError> {
    let path = network_test_sites_path()?;
    save_custom_sites_to(&path, sites)
}

pub fn save_custom_sites_to(path: &Path, sites: &[NetworkTestSite]) -> Result<(), AppError> {
    save_custom_sites_to_with_limit(path, sites, NETWORK_TEST_SITES_LIMIT)
}

fn save_custom_sites_to_with_limit(
    path: &Path,
    sites: &[NetworkTestSite],
    limit: usize,
) -> Result<(), AppError> {
    let validated = validate_custom_sites(sites)?;
    let payload = StoredNetworkTestSites {
        version: NETWORK_TEST_SITES_VERSION,
        sites: validated,
    };
    let bytes = serde_json::to_vec_pretty(&payload).map_err(storage_error)?;
    if bytes.len() > limit {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "custom test sites file exceeds {} byte storage limit ({} bytes)",
                limit,
                bytes.len()
            ),
        ));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(storage_error)?;
    }
    atomic_write_private(path, &bytes).map_err(storage_error)
}

pub fn add_custom_site(
    name: &str,
    url: &str,
) -> Result<(NetworkTestSite, Vec<NetworkTestSite>), AppError> {
    let path = network_test_sites_path()?;
    add_custom_site_to(&path, name, url)
}

pub fn add_custom_site_to(
    path: &Path,
    name: &str,
    url: &str,
) -> Result<(NetworkTestSite, Vec<NetworkTestSite>), AppError> {
    let (clean_name, clean_url) = validate_custom_site_input(name, url)?;
    let mut existing = load_custom_sites_from(path)?;
    if existing.len() >= MAX_CUSTOM_TEST_SITES {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("at most {MAX_CUSTOM_TEST_SITES} custom test sites are allowed"),
        ));
    }
    let site = NetworkTestSite {
        id: next_custom_site_id(&existing),
        name: clean_name,
        url: clean_url,
        custom: true,
    };
    existing.push(site.clone());
    save_custom_sites_to(path, &existing)?;
    Ok((site, existing))
}

pub fn remove_custom_site(site_id: &str) -> Result<Vec<NetworkTestSite>, AppError> {
    let path = network_test_sites_path()?;
    remove_custom_site_from(&path, site_id)
}

pub fn remove_custom_site_from(
    path: &Path,
    site_id: &str,
) -> Result<Vec<NetworkTestSite>, AppError> {
    let mut existing = load_custom_sites_from(path)?;
    let original_len = existing.len();
    existing.retain(|site| site.id != site_id);
    if existing.len() == original_len {
        return Err(AppError::new(
            ErrorCode::NotFound,
            "custom test site not found",
        ));
    }
    save_custom_sites_to(path, &existing)?;
    Ok(existing)
}

pub fn ip_provider_settings_path() -> Result<PathBuf, AppError> {
    Ok(super::DataPaths::new(crate::daemon::data_directory()?).ip_provider_file())
}

pub fn load_ip_provider_settings() -> Result<IpProviderSettings, AppError> {
    let path = ip_provider_settings_path()?;
    load_ip_provider_settings_from(&path)
}

fn load_ip_provider_settings_typed(
    path: &Path,
) -> Result<IpProviderSettings, super::ConfigLoadError> {
    #[derive(Deserialize)]
    struct IpProviderVersionHeader {
        #[serde(default = "default_ip_provider_version")]
        version: u32,
    }
    let Some(bytes) = super::read_bounded_config(path, IP_PROVIDER_SETTINGS_LIMIT)? else {
        return Ok(IpProviderSettings::default());
    };
    let header: IpProviderVersionHeader = serde_json::from_slice(&bytes).map_err(|error| {
        super::ConfigLoadError::Incompatible(storage_error(super::format_serde_json_error(
            "ip-providers.json",
            &error,
        )))
    })?;
    if header.version != IP_PROVIDER_SETTINGS_VERSION {
        return Err(super::ConfigLoadError::Incompatible(storage_error(
            format!(
                "unsupported ip provider settings version {}",
                header.version
            ),
        )));
    }
    let parsed: StoredIpProviderSettings = serde_json::from_slice(&bytes).map_err(|error| {
        super::ConfigLoadError::Incompatible(storage_error(super::format_serde_json_error(
            "ip-providers.json",
            &error,
        )))
    })?;
    normalize_ip_provider_settings(&parsed.settings).map_err(super::ConfigLoadError::Incompatible)
}

pub fn load_ip_provider_settings_from(path: &Path) -> Result<IpProviderSettings, AppError> {
    load_ip_provider_settings_typed(path).map_err(super::ConfigLoadError::into_app_error)
}

pub(crate) fn load_ip_provider_settings_with_quarantine(
    path: &Path,
    quarantine: &mut super::StartupQuarantineSession,
) -> Result<IpProviderSettings, AppError> {
    quarantine.load_or_quarantine(
        path,
        load_ip_provider_settings_typed,
        IpProviderSettings::default,
    )
}

pub fn save_ip_provider_settings(
    settings: &IpProviderSettings,
) -> Result<IpProviderSettings, AppError> {
    let path = ip_provider_settings_path()?;
    save_ip_provider_settings_to(&path, settings)
}

pub fn save_ip_provider_settings_to(
    path: &Path,
    settings: &IpProviderSettings,
) -> Result<IpProviderSettings, AppError> {
    save_ip_provider_settings_to_with_limit(path, settings, IP_PROVIDER_SETTINGS_LIMIT)
}

fn save_ip_provider_settings_to_with_limit(
    path: &Path,
    settings: &IpProviderSettings,
    limit: usize,
) -> Result<IpProviderSettings, AppError> {
    let normalized = normalize_ip_provider_settings(settings)?;
    let payload = StoredIpProviderSettings {
        version: IP_PROVIDER_SETTINGS_VERSION,
        settings: normalized.clone(),
    };
    let bytes = serde_json::to_vec_pretty(&payload).map_err(storage_error)?;
    if bytes.len() > limit {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "ip provider settings file exceeds {} byte storage limit ({} bytes)",
                limit,
                bytes.len()
            ),
        ));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(storage_error)?;
    }
    atomic_write_private(path, &bytes).map_err(storage_error)?;
    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_sites_path(tag: &str) -> PathBuf {
        let mut nonce = [0u8; 8];
        getrandom::fill(&mut nonce).unwrap();
        let suffix: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
        std::env::temp_dir()
            .join(format!("verge-network-test-{tag}-{suffix}"))
            .join(NETWORK_TEST_SITES_FILE)
    }

    fn temp_ip_provider_path(tag: &str) -> PathBuf {
        let mut nonce = [0u8; 8];
        getrandom::fill(&mut nonce).unwrap();
        let suffix: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
        std::env::temp_dir()
            .join(format!("verge-ip-provider-{tag}-{suffix}"))
            .join(IP_PROVIDER_SETTINGS_FILE)
    }

    #[test]
    fn missing_file_loads_empty_and_roundtrips_custom_sites() {
        let path = temp_sites_path("roundtrip");
        assert!(load_custom_sites_from(&path).unwrap().is_empty());

        let (added, list) = add_custom_site_to(&path, "Claude", "https://claude.ai").unwrap();
        assert!(added.custom);
        assert_eq!(added.name, "Claude");
        assert_eq!(added.url, "https://claude.ai");
        assert_eq!(list.len(), 1);

        let reloaded = load_custom_sites_from(&path).unwrap();
        assert_eq!(reloaded, list);

        let remaining = remove_custom_site_from(&path, &added.id).unwrap();
        assert!(remaining.is_empty());
        assert!(load_custom_sites_from(&path).unwrap().is_empty());

        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn rejects_invalid_sites_builtin_deletion_and_excess_count() {
        let path = temp_sites_path("limits");
        assert!(add_custom_site_to(&path, "", "https://example.com").is_err());
        assert!(add_custom_site_to(&path, "Bad", "ftp://example.com").is_err());
        assert!(remove_custom_site_from(&path, "builtin-github").is_err());

        for index in 0..MAX_CUSTOM_TEST_SITES {
            add_custom_site_to(
                &path,
                &format!("Site {index}"),
                &format!("https://site{index}.example.com"),
            )
            .unwrap();
        }
        assert!(add_custom_site_to(&path, "Overflow", "https://overflow.example.com").is_err());

        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn blocks_oversized_serialized_payload_before_writing_to_disk() {
        let path = temp_sites_path("size-guard");
        let sites = vec![
            NetworkTestSite {
                id: "custom-1".into(),
                name: "Site One".into(),
                url: "https://one.example.com/health-check".into(),
                custom: true,
            },
            NetworkTestSite {
                id: "custom-2".into(),
                name: "Site Two".into(),
                url: "https://two.example.com/health-check".into(),
                custom: true,
            },
        ];
        let err = save_custom_sites_to_with_limit(&path, &sites, 128).unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);
        assert!(err.message.contains("storage limit"));
        assert!(
            !path.exists(),
            "oversized payload must never be written to disk"
        );

        let max_sites: Vec<NetworkTestSite> = (0..MAX_CUSTOM_TEST_SITES)
            .map(|index| NetworkTestSite {
                id: format!("custom-{index:02}"),
                name: "A".repeat(crate::domain::MAX_SITE_NAME_CHARS),
                url: format!("https://example.com/{}", "x".repeat(480)),
                custom: true,
            })
            .collect();
        save_custom_sites_to(&path, &max_sites).unwrap();
        let written = fs::metadata(&path).unwrap().len() as usize;
        assert!(written <= NETWORK_TEST_SITES_LIMIT);
        assert_eq!(
            load_custom_sites_from(&path).unwrap().len(),
            MAX_CUSTOM_TEST_SITES
        );

        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn missing_ip_provider_file_loads_default_and_roundtrips_settings() {
        use crate::domain::{
            CustomIpFieldMapping, CustomIpProviderConfig, CustomIpResponseFormat, IpProviderKind,
        };

        let path = temp_ip_provider_path("roundtrip");
        assert_eq!(
            load_ip_provider_settings_from(&path).unwrap(),
            IpProviderSettings::default()
        );

        let preset = IpProviderSettings {
            active: IpProviderKind::IpSb,
            custom: CustomIpProviderConfig::default(),
        };
        let saved_preset = save_ip_provider_settings_to(&path, &preset).unwrap();
        assert_eq!(saved_preset, preset);
        assert_eq!(load_ip_provider_settings_from(&path).unwrap(), preset);

        let custom = IpProviderSettings {
            active: IpProviderKind::Custom,
            custom: CustomIpProviderConfig {
                name: "  Self Hosted  ".into(),
                ipv4_url: " https://geo.example.com/v4 ".into(),
                ipv6_url: " https://geo.example.com/v6 ".into(),
                format: CustomIpResponseFormat::Json,
                mapping: CustomIpFieldMapping {
                    ip_path: " data.ip ".into(),
                    country_path: " data.country_code ".into(),
                    region_path: " data.region ".into(),
                    city_path: " data.city ".into(),
                    org_path: " data.org ".into(),
                    asn_path: " data.asn ".into(),
                    ip_type_path: Some(" data.company.type ".into()),
                },
            },
        };
        let saved_custom = save_ip_provider_settings_to(&path, &custom).unwrap();
        assert_eq!(saved_custom.custom.name, "Self Hosted");
        assert_eq!(saved_custom.custom.ipv4_url, "https://geo.example.com/v4");
        assert_eq!(saved_custom.custom.mapping.ip_path, "data.ip");
        assert_eq!(
            saved_custom.custom.mapping.ip_type_path.as_deref(),
            Some("data.company.type")
        );
        assert_eq!(load_ip_provider_settings_from(&path).unwrap(), saved_custom);

        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn ip_type_path_is_backward_compatible_and_validated_on_save() {
        use crate::domain::{
            CustomIpFieldMapping, CustomIpResponseFormat, IpProviderKind,
            MAX_IP_PROVIDER_PATH_CHARS,
        };

        let path = temp_ip_provider_path("ip-type-path");
        fs::create_dir_all(path.parent().unwrap()).unwrap();

        // Legacy file without `ip_type_path` must deserialize cleanly with `None`.
        let legacy_json = r#"{
            "version": 1,
            "settings": {
                "active": "custom",
                "custom": {
                    "name": "Legacy",
                    "ipv4_url": "https://geo.example.com/v4",
                    "ipv6_url": "",
                    "format": "json",
                    "mapping": {
                        "ip_path": "ip",
                        "country_path": "country",
                        "region_path": "region",
                        "city_path": "city",
                        "org_path": "org",
                        "asn_path": "asn"
                    }
                }
            }
        }"#;
        atomic_write_private(&path, legacy_json.as_bytes()).unwrap();
        let loaded = load_ip_provider_settings_from(&path).unwrap();
        assert_eq!(loaded.custom.mapping.ip_type_path, None);

        // Whitespace-only `ip_type_path` normalizes to `None` and is omitted from JSON.
        let mut blank_type = loaded.clone();
        blank_type.custom.mapping.ip_type_path = Some("   ".into());
        let saved_blank = save_ip_provider_settings_to(&path, &blank_type).unwrap();
        assert_eq!(saved_blank.custom.mapping.ip_type_path, None);
        let raw_blank = fs::read_to_string(&path).unwrap();
        assert!(!raw_blank.contains("ip_type_path"));

        // Invalid `ip_type_path` values (oversized, empty dot segment, control chars) are rejected.
        for bad in [
            "a".repeat(MAX_IP_PROVIDER_PATH_CHARS + 1),
            "data..type".to_owned(),
            "data.\ntype".to_owned(),
        ] {
            let mut invalid = loaded.clone();
            invalid.active = IpProviderKind::Custom;
            invalid.custom.format = CustomIpResponseFormat::Json;
            invalid.custom.mapping = CustomIpFieldMapping {
                ip_path: "ip".into(),
                ip_type_path: Some(bad),
                ..CustomIpFieldMapping::default()
            };
            assert!(save_ip_provider_settings_to(&path, &invalid).is_err());
        }

        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn rejects_invalid_and_oversized_ip_provider_settings_before_writing() {
        use crate::domain::{CustomIpProviderConfig, IpProviderKind};

        let path = temp_ip_provider_path("invalid");
        let invalid = IpProviderSettings {
            active: IpProviderKind::Custom,
            custom: CustomIpProviderConfig {
                ipv4_url: "ftp://bad.example.com".into(),
                ..CustomIpProviderConfig::default()
            },
        };
        assert!(save_ip_provider_settings_to(&path, &invalid).is_err());
        assert!(!path.exists());

        let valid = IpProviderSettings {
            active: IpProviderKind::Cloudflare,
            custom: CustomIpProviderConfig::default(),
        };
        let err = save_ip_provider_settings_to_with_limit(&path, &valid, 32).unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);
        assert!(!path.exists());

        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
