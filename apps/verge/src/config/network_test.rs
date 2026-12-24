use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::domain::{
    AppError, ErrorCode, MAX_CUSTOM_TEST_SITES, NetworkTestSite, next_custom_site_id,
    validate_custom_site_input, validate_custom_sites,
};

use super::{atomic_write_private, read_bounded, storage_error};

pub const NETWORK_TEST_SITES_FILE: &str = "network-test-sites.json";
const NETWORK_TEST_SITES_VERSION: u32 = 1;
pub const NETWORK_TEST_SITES_LIMIT: usize = 64 * 1024;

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

pub fn network_test_sites_path() -> Result<PathBuf, AppError> {
    Ok(crate::daemon::data_directory()?.join(NETWORK_TEST_SITES_FILE))
}

pub fn load_custom_sites() -> Result<Vec<NetworkTestSite>, AppError> {
    let path = network_test_sites_path()?;
    load_custom_sites_from(&path)
}

pub fn load_custom_sites_from(path: &Path) -> Result<Vec<NetworkTestSite>, AppError> {
    let bytes = match read_bounded(path, NETWORK_TEST_SITES_LIMIT) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(storage_error(error)),
    };
    let parsed: StoredNetworkTestSites = serde_json::from_slice(&bytes).map_err(storage_error)?;
    validate_custom_sites(&parsed.sites)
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
}
