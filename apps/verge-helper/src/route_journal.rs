//! Physical routes outlive the helper process. Save only confirmed additions
//! in the system runtime directory and recheck ownership before every delete.
use super::*;
use std::{
    io,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
};

pub(super) const PATH: &str = "/var/run/com.zzzgydi.verge.helper.routes.json";

fn failure(error: impl std::fmt::Display) -> HelperFailure {
    HelperFailure::new("tun_cleanup_failed", format!("TUN route journal: {error}"))
}

pub(super) fn save(path: &Path, owned: &[MacScopedRoute]) -> Result<(), HelperFailure> {
    if owned.is_empty() {
        return match fs::remove_file(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result.map_err(failure),
        };
    }
    let rows: Vec<_> = owned
        .iter()
        .map(|r| (r.prefix, &r.gateway, &r.interface))
        .collect();
    let mut staged = tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(failure)?;
    serde_json::to_writer(&mut staged, &rows).map_err(failure)?;
    staged.as_file().sync_all().map_err(failure)?;
    staged.persist(path).map_err(|err| failure(err.error))?;
    Ok(())
}

pub(super) fn load(path: &Path) -> Result<Vec<MacScopedRoute>, HelperFailure> {
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(failure(err)),
    };
    let meta = file.metadata().map_err(failure)?;
    if !meta.is_file()
        || meta.uid() != current_uid()
        || meta.mode() & 0o077 != 0
        || meta.len() > 64 * 1024
    {
        return Err(failure("invalid owner, permissions or file type/size"));
    }
    let rows: Vec<(String, String, String)> =
        serde_json::from_reader(file).map_err(|_| failure("invalid record"))?;
    rows.into_iter()
        .map(|(prefix, gateway, interface)| {
            let ipv6 = prefix.contains(':');
            let prefix = normalize_macos_half_prefix(&prefix, ipv6)
                .ok_or_else(|| failure("invalid prefix"))?;
            if !valid_uplink(&interface, &gateway, ipv6) {
                return Err(failure("invalid gateway or interface"));
            }
            Ok(MacScopedRoute {
                prefix,
                gateway,
                interface,
                ipv6,
            })
        })
        .collect()
}

#[test]
fn refuses_untrusted_or_unsupported_records() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("routes.json");
    let alias = dir.path().join("alias");
    assert!(load(&path).unwrap().is_empty());
    let row = MacScopedRoute {
        prefix: "::/1",
        gateway: "fe80::1%en0".into(),
        interface: "en0".into(),
        ipv6: true,
    };
    save(&path, std::slice::from_ref(&row)).unwrap();
    assert_eq!(load(&path).unwrap(), [row]);
    symlink(&path, &alias).unwrap();
    assert!(load(&alias).is_err());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(load(&path).is_err());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    for raw in [
        r#"[["0.0.0.0/0","192.0.2.1","en0"]]"#,
        r#"[["::/1","fe80::1%en1","en0"]]"#,
        r#"[["128.0.0.0/1","192.0.2.1","utun7"]]"#,
    ] {
        fs::write(&path, raw).unwrap();
        assert!(load(&path).is_err());
    }
}
