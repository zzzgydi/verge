//! GitHub supplies release discovery and display notes. Only a detached
//! ML-DSA-65 signature over the original manifest bytes authorizes an update.
use std::{io::Write, path::Path};

use aws_lc_rs::signature::{ML_DSA_65, ML_DSA_65_SIGNING, UnparsedPublicKey};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::ArtifactFetcher;
use crate::domain::{AppError, ErrorCode};

const RELEASES: &str = "https://api.github.com/repos/zzzgydi/verge/releases";
const DOWNLOAD: &str = "https://github.com/zzzgydi/verge/releases/download";
const PER_PAGE: usize = 30;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    #[default]
    Stable,
    Beta,
}

impl Channel {
    fn manifest(self) -> &'static str {
        match self {
            Self::Stable => "stable.json",
            Self::Beta => "beta.json",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedUpdate {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub asset_name: String,
    /// GitHub release body for display only. Kept outside the trust decision.
    pub notes: Option<String>,
    signed: SignedAsset,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

#[derive(Deserialize)]
struct ReleaseAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Deserialize)]
struct Manifest {
    schema_version: u32,
    version: String,
    channel: Channel,
    assets: Vec<SignedAsset>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct SignedAsset {
    name: String,
    url: String,
    sha256: String,
    size: u64,
}

fn invalid(message: impl Into<String>) -> AppError {
    AppError::new(ErrorCode::ValidationFailed, message)
}

fn missing(name: &str) -> AppError {
    AppError::new(
        ErrorCode::NotFound,
        format!("No Verge update package for {name}"),
    )
}

// Match scripts/sign-update.py. Reject build metadata and unsupported
// prereleases rather than using lexical order (e.g. beta.10 vs beta.2).
fn parse_version(value: &str) -> Option<Version> {
    let version = Version::parse(value).ok()?;
    let allowed = version.pre.is_empty()
        || matches!(version.pre.as_str().split_once('.'), Some(("beta" | "rc", n))
            if n.bytes().all(|c| c.is_ascii_digit()));
    (version.build.is_empty() && allowed).then_some(version)
}

impl Release {
    fn version(&self) -> Option<Version> {
        let version = parse_version(self.tag_name.strip_prefix('v')?)?;
        (!self.draft && self.prerelease != version.pre.is_empty()).then_some(version)
    }

    fn asset_url(&self, name: &str) -> Result<String, AppError> {
        let expected = format!("{DOWNLOAD}/{}/{name}", self.tag_name);
        let asset = self
            .assets
            .iter()
            .find(|a| a.name == name)
            .ok_or_else(|| missing(name))?;
        if asset.browser_download_url != expected {
            return Err(invalid(format!("Unexpected GitHub release URL for {name}")));
        }
        Ok(expected)
    }

    fn metadata(
        &self,
        fetcher: &mut impl ArtifactFetcher,
        name: &str,
    ) -> Result<Vec<u8>, AppError> {
        self.asset_url(name)
            .and_then(|url| fetcher.fetch(&url))
            .map_err(|e| {
                if e.code == ErrorCode::NotFound {
                    invalid(format!(
                        "Release {} is missing signed update metadata: {name}",
                        self.tag_name
                    ))
                } else {
                    e
                }
            })
    }
}

fn latest(
    fetcher: &mut impl ArtifactFetcher,
    channel: Channel,
) -> Result<Option<(Version, Release)>, AppError> {
    let malformed = |e| invalid(format!("Invalid GitHub release response: {e}"));
    if channel == Channel::Stable {
        let bytes = match fetcher.fetch(&format!("{RELEASES}/latest")) {
            Err(e) if e.code == ErrorCode::NotFound => return Ok(None),
            result => result?,
        };
        let release: Release = serde_json::from_slice(&bytes).map_err(malformed)?;
        let version = release
            .version()
            .filter(|v| v.pre.is_empty())
            .ok_or_else(|| invalid("Expected a published stable Verge release"))?;
        return Ok(Some((version, release)));
    }

    // The API lists by publication history, not SemVer precedence.
    let mut best: Option<(Version, Release)> = None;
    let mut page = 1;
    loop {
        let bytes = fetcher.fetch(&format!("{RELEASES}?per_page={PER_PAGE}&page={page}"))?;
        let releases: Vec<Release> = serde_json::from_slice(&bytes).map_err(malformed)?;
        let last = releases.len() < PER_PAGE;
        for release in releases {
            if let Some(version) = release.version()
                && best.as_ref().is_none_or(|(v, _)| version > *v)
            {
                best = Some((version, release));
            }
        }
        if last {
            return Ok(best);
        }
        page += 1;
    }
}

/// `asset_name` is the exact package for the local installation, selected by
/// the caller. Never fall back to another platform or another package format.
pub fn check(
    fetcher: &mut impl ArtifactFetcher,
    channel: Channel,
    current: &str,
    asset_name: &str,
) -> Result<Option<VerifiedUpdate>, AppError> {
    check_with_key(
        fetcher,
        channel,
        current,
        asset_name,
        option_env!("VERGE_UPDATE_MLDSA65_PUBLIC_KEY"),
    )
}

fn check_with_key(
    fetcher: &mut impl ArtifactFetcher,
    channel: Channel,
    current: &str,
    asset_name: &str,
    key: Option<&str>,
) -> Result<Option<VerifiedUpdate>, AppError> {
    let current = parse_version(current.strip_prefix('v').unwrap_or(current))
        .ok_or_else(|| invalid("Invalid installed Verge version"))?;
    let Some((version, release)) = latest(fetcher, channel)? else {
        return Ok(None);
    };
    if version <= current {
        return Ok(None);
    }

    let key = key
        .filter(|k| !k.is_empty())
        .ok_or_else(|| invalid("This build has no VERGE_UPDATE_MLDSA65_PUBLIC_KEY"))?;
    let public_key = STANDARD
        .decode(key)
        .ok()
        .filter(|bytes| bytes.len() == ML_DSA_65_SIGNING.public_key_len())
        .ok_or_else(|| invalid("Invalid VERGE_UPDATE_MLDSA65_PUBLIC_KEY"))?;
    // Beta users also receive final releases, signed under the stable channel.
    let published = if release.prerelease {
        Channel::Beta
    } else {
        Channel::Stable
    };
    let name = published.manifest();
    let bytes = release.metadata(fetcher, name)?;
    let signature = release.metadata(fetcher, &format!("{name}.sig"))?;
    let signature = STANDARD
        .decode(signature.trim_ascii_end())
        .map_err(|_| invalid("Invalid Verge update signature encoding"))?;
    // Verify the original bytes (including the final LF) before parsing any fields.
    UnparsedPublicKey::new(&ML_DSA_65, public_key)
        .verify(&bytes, &signature)
        .map_err(|_| invalid("Verge update manifest signature verification failed"))?;

    let manifest: Manifest = serde_json::from_slice(&bytes)
        .map_err(|e| invalid(format!("Invalid signed Verge update manifest: {e}")))?;
    if manifest.schema_version != 1
        || manifest.channel != published
        || manifest.version != version.to_string()
    {
        return Err(invalid(
            "Signed manifest does not match the release version or channel",
        ));
    }
    let mut packages = manifest.assets.into_iter().filter(|a| a.name == asset_name);
    let signed = packages.next().ok_or_else(|| missing(asset_name))?;
    if packages.next().is_some()
        || signed.size == 0
        || signed.sha256.len() != 64
        || !signed.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        || signed.url != release.asset_url(asset_name)?
    {
        return Err(invalid(format!("Invalid signed package for {asset_name}")));
    }
    Ok(Some(VerifiedUpdate {
        version: manifest.version,
        url: signed.url.clone(),
        sha256: signed.sha256.clone(),
        asset_name: signed.name.clone(),
        notes: release.body.filter(|body| !body.trim().is_empty()),
        signed,
    }))
}

pub fn download(
    fetcher: &mut impl ArtifactFetcher,
    update: &VerifiedUpdate,
    dest: &Path,
) -> Result<(), AppError> {
    let signed = &update.signed;
    if update.asset_name != signed.name
        || update.sha256 != signed.sha256
        || update.url != signed.url
        || signed.url != format!("{DOWNLOAD}/v{}/{}", update.version, signed.name)
    {
        return Err(invalid("Update no longer matches the signed package"));
    }
    let bytes = fetcher.fetch(&signed.url)?;
    if bytes.len() as u64 != signed.size
        || !hex::encode(Sha256::digest(&bytes)).eq_ignore_ascii_case(&signed.sha256)
    {
        return Err(invalid("Verge update package size or SHA-256 mismatch"));
    }
    let storage = |e: std::io::Error| AppError::new(ErrorCode::StorageFailed, e.to_string());
    let parent = dest
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(storage)?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(storage)?;
    file.write_all(&bytes).map_err(storage)?;
    file.persist(dest).map_err(|e| storage(e.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::signature::{KeyPair, PqdsaKeyPair};
    use serde_json::{Value, json};
    use std::{collections::HashMap, fs};

    const ASSET: &str = "Verge-macos-arm64.zip";
    const PACKAGE: &[u8] = b"archive";
    const STABLE: &str = "0.2.0";

    #[derive(Default)]
    struct Fake(HashMap<String, Vec<u8>>);

    impl ArtifactFetcher for Fake {
        fn fetch(&mut self, url: &str) -> Result<Vec<u8>, AppError> {
            self.0
                .get(url)
                .cloned()
                .ok_or_else(|| AppError::new(ErrorCode::NotFound, url))
        }
    }

    fn release(version: &str) -> Value {
        let prerelease = version.contains('-');
        let manifest = if prerelease {
            "beta.json"
        } else {
            "stable.json"
        };
        let assets = [ASSET, manifest, &format!("{manifest}.sig")].map(|name|
            json!({"name":name, "browser_download_url":format!("{DOWNLOAD}/v{version}/{name}")}));
        json!({
            "tag_name": format!("v{version}"), "draft": false, "prerelease": prerelease,
            "body":"release notes", "assets":assets,
        })
    }

    fn page(page: usize) -> String {
        format!("{RELEASES}?per_page={PER_PAGE}&page={page}")
    }

    fn manifest(version: &str) -> Value {
        let channel = if version.contains('-') {
            Channel::Beta
        } else {
            Channel::Stable
        };
        json!({
            "schema_version":1, "version":version, "channel":channel,
            "assets":[{"name":ASSET, "url": format!("{DOWNLOAD}/v{version}/{ASSET}"),
                       "size":PACKAGE.len(), "sha256":hex::encode(Sha256::digest(PACKAGE))}]
        })
    }

    fn fixture(version: &str, data: Value) -> (Fake, String) {
        let pair = PqdsaKeyPair::generate(&ML_DSA_65_SIGNING).unwrap();
        let mut bytes = serde_json::to_vec_pretty(&data).unwrap();
        bytes.push(b'\n');
        let mut signature = vec![0; ML_DSA_65_SIGNING.signature_len()];
        let len = pair.sign(&bytes, &mut signature).unwrap();
        let signature = STANDARD.encode(&signature[..len]);
        let mut f = release_files(version);
        let url = manifest_url(version);
        f.0.insert(format!("{url}.sig"), format!("{signature}\n").into_bytes());
        f.0.insert(url, bytes);
        (f, STANDARD.encode(pair.public_key().as_ref()))
    }

    fn manifest_url(version: &str) -> String {
        let name = if version.contains('-') {
            "beta.json"
        } else {
            "stable.json"
        };
        format!("{DOWNLOAD}/v{version}/{name}")
    }

    fn release_files(version: &str) -> Fake {
        let mut f = Fake::default();
        f.0.insert(
            format!("{RELEASES}/latest"),
            release(version).to_string().into_bytes(),
        );
        f.0.insert(page(1), json!([release(version)]).to_string().into_bytes());
        f.0.insert(format!("{DOWNLOAD}/v{version}/{ASSET}"), PACKAGE.to_vec());
        f
    }

    #[test]
    #[ignore = "requires Python with the release workflow's cryptography wheel"]
    fn verifies_python_release_signatures() {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).unwrap();
        let pair = PqdsaKeyPair::from_seed(&ML_DSA_65_SIGNING, &seed).unwrap();
        let public = STANDARD.encode(pair.public_key().as_ref());
        let signer = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/sign-update.py");
        for (version, channel) in [(STABLE, Channel::Stable), ("0.3.0-rc.1", Channel::Beta)] {
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join(ASSET), PACKAGE).unwrap();
            let status =
                std::process::Command::new(if cfg!(windows) { "python" } else { "python3" })
                    .arg(&signer)
                    .arg("--tag")
                    .arg(format!("v{version}"))
                    .arg("--dir")
                    .arg(dir.path())
                    .env("VERGE_UPDATE_MLDSA65_PRIVATE_SEED", STANDARD.encode(seed))
                    .env("VERGE_UPDATE_MLDSA65_PUBLIC_KEY", &public)
                    .status()
                    .unwrap();
            assert!(status.success());

            let mut f = release_files(version);
            let url = manifest_url(version);
            for suffix in ["", ".sig"] {
                let file = dir.path().join(format!("{}{suffix}", channel.manifest()));
                f.0.insert(format!("{url}{suffix}"), fs::read(file).unwrap());
            }
            let update = check_with_key(&mut f, channel, "0.1.1", ASSET, Some(&public))
                .unwrap()
                .unwrap();
            assert_eq!(update.version, version);
            let dest = dir.path().join("download");
            download(&mut f, &update, &dest).unwrap();
            assert_eq!(fs::read(dest).unwrap(), PACKAGE);
            assert_eq!(f.0.get_mut(&url).unwrap().pop(), Some(b'\n'));
            assert!(check_with_key(&mut f, channel, "0.1.1", ASSET, Some(&public)).is_err());
        }
    }

    fn stable(f: &mut Fake, key: &str) -> Result<VerifiedUpdate, AppError> {
        check_with_key(f, Channel::Stable, "0.1.0", ASSET, Some(key)).map(Option::unwrap)
    }

    #[test]
    fn beta_compares_semver_across_pages_and_ignores_unpublished_or_invalid_tags() {
        let rc = "0.2.0-rc.1";
        let (mut f, key) = fixture(rc, manifest(rc));
        let mut first = vec![release("0.1.9"); PER_PAGE];
        first[0] = release("0.2.0-beta.2");
        first[1] = release("0.2.0-beta.10");
        first[2] = release("1.0.0-alpha.1");
        first[3] = release("1.0.0-beta.02");
        first[4] = release("1.0.0");
        first[4]["draft"] = json!(true);
        first[5] = release("1.0.0-rc.1");
        first[5]["prerelease"] = json!(false);
        f.0.insert(page(1), serde_json::to_vec(&first).unwrap());
        f.0.insert(page(2), b"[]".to_vec());
        assert_eq!(
            latest(&mut f, Channel::Beta)
                .unwrap()
                .unwrap()
                .0
                .to_string(),
            "0.2.0-beta.10"
        );
        f.0.insert(page(2), json!([release(rc)]).to_string().into_bytes());
        let found = check_with_key(&mut f, Channel::Beta, "0.2.0-beta.10", ASSET, Some(&key))
            .unwrap()
            .unwrap();
        assert_eq!(found.version, rc);
        assert!(stable(&mut f, &key).is_err());
    }

    #[test]
    fn beta_promotes_to_a_final_release_with_the_stable_manifest() {
        let (mut f, key) = fixture(STABLE, manifest(STABLE));
        f.0.insert(
            page(1),
            json!([release("0.2.0-rc.12"), release(STABLE)])
                .to_string()
                .into_bytes(),
        );
        let found = check_with_key(&mut f, Channel::Beta, "0.2.0-rc.12", ASSET, Some(&key))
            .unwrap()
            .unwrap();
        assert_eq!(found.version, STABLE);
        assert_eq!(found.notes.as_deref(), Some("release notes"));
        assert_eq!(json!(Channel::default()), "stable");
    }

    #[test]
    fn old_or_absent_release_never_requests_a_manifest_or_downgrades() {
        let mut f = Fake::default();
        assert_eq!(check(&mut f, Channel::Stable, STABLE, ASSET).unwrap(), None);
        f.0.insert(
            format!("{RELEASES}/latest"),
            release(STABLE).to_string().into_bytes(),
        );
        for current in [STABLE, "0.2.1-beta.1"] {
            assert_eq!(
                check_with_key(&mut f, Channel::Stable, current, ASSET, None).unwrap(),
                None
            );
        }
        assert!(check_with_key(&mut f, Channel::Stable, "0.1.1", ASSET, None).is_err());
    }

    #[test]
    fn missing_signature_wrong_key_and_altered_manifest_are_rejected() {
        let (mut f, key) = fixture(STABLE, manifest(STABLE));
        let (_, wrong) = fixture(STABLE, manifest(STABLE));
        assert!(stable(&mut f, &wrong).is_err());
        let url = format!("{DOWNLOAD}/v{STABLE}/stable.json");
        f.0.get_mut(&url).unwrap().push(b' ');
        assert!(
            stable(&mut f, &key)
                .unwrap_err()
                .message
                .contains("signature")
        );
        f.0.remove(&format!("{url}.sig"));
        let error = stable(&mut f, &key).unwrap_err();
        assert_eq!(error.code, ErrorCode::ValidationFailed);
        assert!(error.message.contains("stable.json.sig"));
    }

    #[test]
    fn rejects_legacy_key_sizes_and_invalid_detached_signatures() {
        let (mut f, key) = fixture(STABLE, manifest(STABLE));
        for invalid_key in [String::new(), "bad-key".into(), STANDARD.encode([0; 32])] {
            let err = stable(&mut f, &invalid_key).unwrap_err();
            assert!(err.message.contains("VERGE_UPDATE_MLDSA65_PUBLIC_KEY"));
        }
        let url = format!("{DOWNLOAD}/v{STABLE}/stable.json.sig");
        let mut corrupted = STANDARD.decode(f.0[&url].trim_ascii_end()).unwrap();
        corrupted[0] ^= 1;
        for invalid_sig in [
            "bad-encoding".into(),
            STANDARD.encode([0; 64]),
            STANDARD.encode(corrupted),
        ] {
            f.0.insert(url.clone(), invalid_sig.into_bytes());
            let err = stable(&mut f, &key).unwrap_err();
            assert_eq!(err.code, ErrorCode::ValidationFailed);
            assert!(err.message.contains("signature"));
        }
    }

    #[test]
    fn even_valid_signatures_cannot_authorize_another_channel_version_or_package() {
        for (pointer, value) in [
            ("/version", "0.1.0"),
            ("/channel", "beta"),
            (
                "/assets/0/url",
                "https://github.com/zzzgydi/verge/releases/download/v0.1.0/Verge-macos-arm64.zip",
            ),
            (
                "/assets/0/url",
                "https://github.com/other/verge/releases/download/v0.2.0/Verge-macos-arm64.zip",
            ),
            ("/assets/0/sha256", "incomplete"),
        ] {
            let mut data = manifest(STABLE);
            *data.pointer_mut(pointer).unwrap() = json!(value);
            let (mut f, key) = fixture(STABLE, data);
            assert_eq!(
                stable(&mut f, &key).unwrap_err().code,
                ErrorCode::ValidationFailed
            );
        }
        let (mut f, key) = fixture(STABLE, manifest(STABLE));
        let other = "Verge-windows-arm64.zip";
        let error =
            check_with_key(&mut f, Channel::Stable, "0.1.0", other, Some(&key)).unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound);
        assert!(error.message.contains(other));
    }

    #[test]
    fn github_asset_urls_must_match_the_release_even_before_fetching_metadata() {
        for index in 0..3 {
            let (mut f, key) = fixture(STABLE, manifest(STABLE));
            let mut api = release(STABLE);
            api["assets"][index]["browser_download_url"] = json!("https://example.org/invalid");
            f.0.insert(format!("{RELEASES}/latest"), api.to_string().into_bytes());
            let error = stable(&mut f, &key).unwrap_err();
            assert!(error.message.contains("Unexpected GitHub release URL"));
        }
    }

    #[test]
    fn download_preserves_destination_on_tampered_bytes_or_changed_target() {
        let (mut f, key) = fixture(STABLE, manifest(STABLE));
        let mut update = stable(&mut f, &key).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("staged").join(ASSET);
        download(&mut f, &update, &path).unwrap();
        assert_eq!(fs::read(&path).unwrap(), PACKAGE);
        f.0.insert(update.url.clone(), b"changed".to_vec());
        assert!(download(&mut f, &update, &path).is_err());
        update.sha256 = hex::encode(Sha256::digest(b"changed"));
        assert!(download(&mut f, &update, &path).is_err());
        assert_eq!(fs::read(path).unwrap(), PACKAGE);
    }
}
