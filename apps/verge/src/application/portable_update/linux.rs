use super::*;
use std::ffi::OsStr;
use std::os::unix::{
    fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink},
    net::UnixDatagram,
};
use std::time::{Duration, Instant};

pub(super) const RECEIPT: &str = ".verge-user.json";
const DOCS: &[&str] = &[
    "LICENSE",
    "README.md",
    "THIRD_PARTY_NOTICES.md",
    "verge.svg",
];
const LAUNCHER: &str = "bin/verge";
const DESKTOP: &str = "share/applications/com.zzzgydi.verge.desktop";
const ICON: &str = "share/icons/hicolor/scalable/apps/verge.svg";

pub(super) fn owned_directory(path: &Path) -> io::Result<()> {
    let meta = checked(path, true)?;
    if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0 {
        return Err(invalid("choose a private directory owned by this user"));
    }
    Ok(())
}

pub(super) fn valid_elf(header: &[u8; 20]) -> bool {
    let machine = if cfg!(target_arch = "aarch64") {
        183
    } else {
        62
    };
    header.starts_with(b"\x7fELF\x02\x01")
        && u16::from_le_bytes([header[18], header[19]]) == machine
}

pub(super) fn check_image(image: &Path) -> io::Result<()> {
    checked(image, false)?;
    let mut header = [0; 20];
    File::open(image)?.read_exact(&mut header)?;
    if !valid_elf(&header) || &header[8..11] != b"AI\x02" {
        return Err(invalid("expected a Type 2 AppImage"));
    }
    Ok(())
}

pub(super) fn locate(entry: PathBuf) -> io::Result<Location> {
    if let Some(dir) = env::var_os("APPDIR")
        && entry.starts_with(&dir)
        && Path::new(&dir).is_absolute()
    {
        let image =
            PathBuf::from(env::var_os("APPIMAGE").ok_or_else(|| invalid("missing APPIMAGE"))?);
        if !image.is_absolute() {
            return Err(invalid("expected an absolute AppImage path"));
        }
        check_image(&image)?;
        return Ok(Location {
            entry: image,
            format: Format::Image,
        });
    }
    let marker = entry.with_file_name(".verge-package");
    let format = if marker.try_exists()? {
        if checked(&marker, false)?.len() > 32 {
            return Err(invalid("invalid package marker"));
        }
        match fs::read_to_string(marker)?.trim() {
            "deb" => Format::System("deb"),
            "rpm" => Format::System("rpm"),
            "arch" => Format::System("pkg.tar.zst"),
            "nix" => Format::Nix,
            _ => return Err(invalid("unsupported native package")),
        }
    } else {
        Format::Bundle
    };
    Ok(Location { entry, format })
}

/// Finds `verge` in a Nix profile on `paths`. The result stays unresolved so
/// that it follows the profile to the next generation.
pub(super) fn profile_launcher(paths: &OsStr, store: &Path) -> io::Result<PathBuf> {
    env::split_paths(paths)
        .filter(|dir| dir.is_absolute() && !dir.starts_with(store))
        .map(|dir| dir.join("verge"))
        .find(|launcher| {
            launcher.canonicalize().is_ok_and(|target| {
                target.starts_with(store)
                    && target
                        .parent()
                        .and_then(Path::parent)
                        .is_some_and(|package| package.join("lib/verge").join(MAIN).is_file())
            })
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "add Verge to your NixOS or Home Manager configuration before enabling launch at login",
            )
        })
}

// Only the signed-download path may invoke this function. PackageKit handles
// its own policy, authorization, package format and transaction. No shell,
// sudo, caller-selected program, or fallback to writing system directories.
pub(super) fn package_install(loc: &Location, source: &Path, sha: &str) -> io::Result<()> {
    let base = source.canonicalize()?;
    checked(source, false)?;
    let dir = base
        .parent()
        .ok_or_else(|| invalid("missing package parent"))?
        .join(format!(".verge-package-{}", transaction::nonce()?));
    let package = dir.join(loc.asset()?);
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let result = (|| {
        copy_new(source, &package, false)?;
        if !hash_file(&package)?.eq_ignore_ascii_case(sha) {
            return Err(invalid("native package checksum mismatch"));
        }
        let status = Command::new("/usr/bin/pkcon")
            .args(["--noninteractive", "install-local"])
            .arg(&package)
            .status()
            .map_err(|err| {
                io::Error::new(
                    err.kind(),
                    format!("PackageKit (pkcon) is required for native updates: {err}"),
                )
            })?;
        if !status.success() {
            return Err(io::Error::other(format!(
                "PackageKit installation failed ({status})"
            )));
        }
        Ok(())
    })();
    let _ = fs::remove_file(package);
    let _ = fs::remove_dir(dir);
    result
}

const PACKAGE_TRIAL: &str = "VERGE_PACKAGE_TRIAL";

pub(super) fn confirm_package() -> io::Result<()> {
    let Ok(id) = env::var(PACKAGE_TRIAL) else {
        return Ok(());
    };
    if !id.starts_with("vg-")
        || id.len() != 23
        || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        return Err(invalid("invalid package trial identifier"));
    }
    let dir = env::temp_dir().join(id);
    owned_directory(&dir)?;
    let message = format!("{} {}", process::id(), env!("CARGO_PKG_VERSION"));
    UnixDatagram::unbound()?.send_to(message.as_bytes(), dir.join("ready"))?;
    Ok(())
}

pub(super) fn relaunch_package(entry: &Path, version: &str) -> io::Result<()> {
    user_only()?;
    checked(entry, false)?;
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .prefix("vg-")
        .rand_bytes(20)
        .tempdir()?;
    let socket = UnixDatagram::bind(dir.path().join("ready"))?;
    socket.set_read_timeout(Some(Duration::from_millis(150)))?;
    let mut gui = Command::new(entry)
        .env(PACKAGE_TRIAL, dir.path().file_name().unwrap())
        .spawn()?;
    let expected = format!("{} {}", gui.id(), version.trim_start_matches('v'));
    let mut buf = [0; 256];
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(60) {
        let notice = socket.recv(&mut buf);
        if let Some(status) = gui.try_wait()? {
            return Err(io::Error::other(format!(
                "GUI exited before startup: {status}"
            )));
        }
        match notice {
            Ok(n) if &buf[..n] == expected.as_bytes() => return Ok(()),
            Ok(_) => return Err(invalid("GUI identity or package version mismatch")),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "GUI did not acknowledge the package within 60 seconds",
    ))
}

fn local_root() -> io::Result<PathBuf> {
    let home = env::home_dir()
        .filter(|p| p.is_absolute())
        .ok_or_else(|| invalid("missing user home directory"))?
        .canonicalize()?;
    owned_directory(&home)?;
    Ok(home.join(".local"))
}

// symlink_metadata distinguishes absent paths from dangling links.
fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

// Ubuntu creates ~/.local and its children with umask 002 and a group
// dedicated to the account. A shared group must not control our launcher.
fn private_group(uid: u32, gid: u32, users: &str, group: &str) -> bool {
    let mut accounts = users.lines().filter_map(|line| {
        let mut fields = line.split(':');
        let name = fields.next()?;
        let account = fields.nth(1)?.parse::<u32>().ok()?;
        let primary = fields.next()?.parse::<u32>().ok()?;
        (primary == gid).then_some((name, account))
    });
    let Some((name, account)) = accounts.next() else {
        return false;
    };
    if account != uid || accounts.next().is_some() || name.is_empty() {
        return false;
    }
    let mut fields = group.trim_end().split(':');
    fields.next() == Some(name)
        && fields.nth(1).and_then(|id| id.parse::<u32>().ok()) == Some(gid)
        && fields
            .next()
            .is_some_and(|members| members.is_empty() || members == name)
        && fields.next().is_none()
}

fn private_primary_group() -> bool {
    let uid = unsafe { libc::geteuid() };
    let gid = unsafe { libc::getegid() };
    let lookup = |args: &[&str]| {
        let out = Command::new("/usr/bin/getent").args(args).output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8(out.stdout).ok())
            .flatten()
    };
    match (lookup(&["passwd"]), lookup(&["group", &gid.to_string()])) {
        (Some(users), Some(group)) => private_group(uid, gid, &users, &group),
        _ => false,
    }
}

fn ensure_directories(local: &Path, create: bool) -> io::Result<()> {
    let mut private = None;
    for sub in [
        "",
        "opt",
        "bin",
        "share",
        "share/applications",
        "share/icons",
        "share/icons/hicolor",
        "share/icons/hicolor/scalable",
        "share/icons/hicolor/scalable/apps",
    ] {
        let path = if sub.is_empty() {
            local.to_owned()
        } else {
            local.join(sub)
        };
        if let Some(meta) = optional(checked(&path, true))? {
            let writable_by_group = meta.mode() & 0o020 != 0;
            if meta.uid() != unsafe { libc::geteuid() }
                || meta.mode() & 0o002 != 0
                || (writable_by_group
                    && (meta.gid() != unsafe { libc::getegid() }
                        || !*private.get_or_insert_with(private_primary_group)))
            {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!(
                        "Verge needs a user-owned installation directory without shared write access: {}",
                        path.display()
                    ),
                ));
            }
        } else if create {
            fs::DirBuilder::new().mode(0o755).create(&path)?;
        }
    }
    Ok(())
}

fn desktop(local: &Path) -> io::Result<String> {
    let launcher = local.join(LAUNCHER);
    let exec = launcher
        .to_str()
        .filter(|value| {
            !value
                .chars()
                .any(|c| c.is_control() || matches!(c, '"' | '\\' | '$' | '%' | '\u{60}'))
        })
        .ok_or_else(|| invalid("unsupported desktop launcher path"))?;
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName=Verge\nExec=\"{exec}\"\nIcon=verge\nTerminal=false\nCategories=Network;\n"
    ))
}

fn read_receipt(path: &Path) -> io::Result<Vec<String>> {
    if checked(path, false)?.len() > 4096 {
        return Err(invalid("oversized installation receipt"));
    }
    let sums: Vec<String> = serde_json::from_reader(File::open(path)?)?;
    if sums.len() != FILES.len() + DOCS.len() + 2 {
        return Err(invalid("invalid installation receipt"));
    }
    Ok(sums)
}

pub(super) fn update_receipt(path: &Path, old: &[String], new: &[String]) -> io::Result<Vec<u8>> {
    let mut sums = read_receipt(path)?;
    if &sums[..FILES.len()] != old {
        return Err(invalid("installed program files have been modified"));
    }
    sums[..FILES.len()].clone_from_slice(new);
    Ok(serde_json::to_vec(&sums)?)
}

pub(super) fn install() -> io::Result<()> {
    user_only()?;
    let loc = location()?;
    if loc.format != Format::Bundle || loc.entry.file_name() != Some(MAIN.as_ref()) {
        return Err(invalid("install from an extracted Verge release"));
    }
    install_at(loc.root(), &local_root()?)
}

fn install_at(source: &Path, local: &Path) -> io::Result<()> {
    let root = local.join("opt/Verge");
    let menu = desktop(local)?;
    ensure_directories(local, true)?;
    // Never merge with an existing installation, overwrite a launcher or
    // recursively delete a directory. Only undo files this invocation created.
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    let mut created = Vec::new();
    let result = (|| {
        for dir in ["sidecar", "helper", "bin"] {
            fs::create_dir(root.join(dir))?;
        }
        let mut sums = Vec::new();
        for &name in FILES.iter().chain(DOCS) {
            let target = root.join(name);
            copy_new(
                &managed(source, name)?,
                &target,
                FILES.contains(&name) && is_binary(name),
            )?;
            created.push(target.clone());
            sums.push(hash_file(&target)?);
        }
        let icon = local.join(ICON);
        copy_new(&root.join("verge.svg"), &icon, false)?;
        created.push(icon.clone());
        sums.push(hash_file(&icon)?);
        let desktop = local.join(DESKTOP);
        write_new(&desktop, menu.as_bytes(), menu.len() as u64, false)?;
        created.push(desktop);
        sums.push(digest(menu.as_bytes())?);
        let bytes = serde_json::to_vec(&sums)?;
        write_new(
            &root.join(RECEIPT),
            bytes.as_slice(),
            bytes.len() as u64,
            false,
        )?;
        created.push(root.join(RECEIPT));
        symlink(root.join(MAIN), local.join(LAUNCHER))
    })();
    if result.is_err() {
        for path in created {
            let _ = fs::remove_file(path);
        }
        remove_empty_dirs(&root);
    }
    result
}

fn remove_empty_dirs(root: &Path) {
    for dir in ["sidecar", "helper", "bin"] {
        let _ = fs::remove_dir(root.join(dir));
    }
    let _ = fs::remove_dir(root);
}

pub(super) fn uninstall() -> io::Result<()> {
    user_only()?;
    let xdg = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    uninstall_at(&local_root()?, xdg.as_deref())?;
    eprintln!(
        "Verge user installation removed. User data, modified files and any system helper were retained."
    );
    Ok(())
}

// Match the single Exec in [Desktop Entry], never an action, wrapper, prefix
// or another installation. auto-launch may leave a trailing space.
fn autostart_matches(data: &str, main: &Path, launcher: Option<&Path>) -> bool {
    let mut in_entry = false;
    let mut exec = None;
    for line in data.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        } else if in_entry
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "Exec"
            && exec.replace(value.trim()).is_some()
        {
            return false;
        }
    }
    let Some(exec) = exec else { return false };
    let path = exec.strip_suffix(" --daemon").unwrap_or(exec).trim_end();
    let path = if let Some(quoted) = path.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        quoted
    } else if path.contains(char::is_whitespace) {
        return false;
    } else {
        path
    };
    let path = Path::new(path);
    path == main || Some(path) == launcher
}

fn matching_autostart(
    config: &Path,
    main: &Path,
    launcher: Option<&Path>,
) -> io::Result<Option<PathBuf>> {
    let dir = config.join("autostart");
    let mut parent = PathBuf::new();
    for component in dir.components() {
        parent.push(component);
        if optional(checked(&parent, true))?.is_none() {
            return Ok(None);
        }
    }
    let file = dir.join("Verge.desktop");
    let Some(meta) = optional(file.symlink_metadata())? else {
        return Ok(None);
    };
    if !meta.is_file() || meta.len() > 65536 || meta.uid() != unsafe { libc::geteuid() } {
        return Ok(None);
    }
    let bytes = fs::read(&file)?;
    let matches =
        std::str::from_utf8(&bytes).is_ok_and(|data| autostart_matches(data, main, launcher));
    Ok(matches.then_some(file))
}

fn uninstall_at(local: &Path, xdg: Option<&Path>) -> io::Result<()> {
    ensure_directories(local, false)?;
    let root = local.join("opt/Verge");
    if optional(owned_directory(&root))?.is_none() {
        return Ok(());
    }
    if root.join(transaction::DIR).try_exists()? {
        return Err(invalid("finish the pending update before uninstalling"));
    }
    let receipt = root.join(RECEIPT);
    let sums = read_receipt(&receipt)?;
    let main = root.join(MAIN);
    let active = optional(checked(&main, false))?
        .map(|_| File::open(&main))
        .transpose()?;
    if let Some(active) = &active {
        active
            .try_lock()
            .map_err(|_| invalid("quit Verge before uninstalling"))?;
    }
    // Check all directories before deleting anything. A missing directory
    // keeps its slots in the receipt so subsequent hashes stay aligned.
    let mut paths = Vec::new();
    for &name in FILES.iter().chain(DOCS) {
        let path = root.join(name);
        optional(checked(path.parent().unwrap(), true))?;
        paths.push(path);
    }
    paths.extend([local.join(ICON), local.join(DESKTOP)]);
    let launcher = local.join(LAUNCHER);
    let owned_launcher = fs::read_link(&launcher).is_ok_and(|target| target == main);
    // auto-launch 0.6 writes ~/.config even when XDG_CONFIG_HOME is set.
    let default = local.parent().unwrap().join(".config");
    let configs = std::iter::once(default.as_path())
        .chain(xdg.filter(|path| path.is_absolute() && *path != default));
    let mut autostarts = Vec::new();
    for config in configs {
        if let Some(path) = matching_autostart(config, &main, owned_launcher.then_some(&launcher))?
        {
            autostarts.push(path);
        }
    }
    for path in autostarts {
        fs::remove_file(path)?;
    }
    for (path, sum) in paths.iter().zip(sums) {
        if hash_file(path).is_ok_and(|hash| hash == sum) {
            fs::remove_file(path)?;
        }
    }
    if owned_launcher {
        fs::remove_file(launcher)?;
    }
    fs::remove_file(receipt)?;
    remove_empty_dirs(&root);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_group_requires_a_single_owner_and_no_other_members() {
        let users = "demo:x:1000:1200::/:/bin/sh";
        let group = "demo:x:1200:";
        assert!(private_group(1000, 1200, users, group));
        assert!(!private_group(1000, 1200, users, "demo:x:1200:other"));
        assert!(!private_group(1000, 1200, users, "staff:x:1200:"));
        assert!(!private_group(
            1000,
            1200,
            &format!("{users}\nother:x:1100:1200::/:/bin/sh"),
            group
        ));
        assert!(!private_group(1000, 1200, "", group));
    }

    fn bundle(root: &Path) {
        for name in FILES.iter().chain(DOCS) {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, name).unwrap();
        }
    }

    #[test]
    fn install_uninstall_preserves_modified_files_and_external_links() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("source");
        let local = tmp.path().canonicalize().unwrap().join("user directory");
        bundle(&source);
        install_at(&source, &local).unwrap();
        let root = local.join("opt/Verge");
        assert_eq!(
            fs::read_link(local.join(LAUNCHER)).unwrap(),
            root.join(MAIN)
        );
        assert!(
            fs::read_to_string(local.join(DESKTOP))
                .unwrap()
                .contains("Exec=\"")
        );
        assert!(local.join(ICON).is_file());
        fs::write(root.join("LICENSE"), "modified").unwrap();
        fs::write(root.join("bin/other"), "user").unwrap();
        fs::remove_file(local.join(ICON)).unwrap();
        symlink(source.join(MAIN), local.join(ICON)).unwrap();
        uninstall_at(&local, None).unwrap();
        assert!(local.join(ICON).is_symlink());
        assert!(source.join(MAIN).exists());
        assert!(!local.join(LAUNCHER).is_symlink());
        assert!(!local.join(DESKTOP).exists());
        assert!(!root.join(MAIN).exists());
        assert_eq!(
            fs::read_to_string(root.join("LICENSE")).unwrap(),
            "modified"
        );
        assert_eq!(fs::read_to_string(root.join("bin/other")).unwrap(), "user");
    }

    #[test]
    fn refuses_redirected_program_directories_and_conflicting_launchers() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("source");
        let local = tmp.path().join("local");
        bundle(&source);
        fs::create_dir_all(local.join("bin")).unwrap();
        fs::write(local.join(LAUNCHER), "existing").unwrap();
        assert!(install_at(&source, &local).is_err());
        assert_eq!(
            fs::read_to_string(local.join(LAUNCHER)).unwrap(),
            "existing"
        );
        assert!(!local.join("opt/Verge").exists());
        fs::remove_file(local.join(LAUNCHER)).unwrap();
        fs::rename(source.join("bin"), source.join("real")).unwrap();
        symlink(source.join("real"), source.join("bin")).unwrap();
        assert!(install_at(&source, &local).is_err());
        assert!(!local.join("opt/Verge").exists());
    }

    fn login_entry(dir: &Path, exec: &str) -> PathBuf {
        let file = dir.join("autostart/Verge.desktop");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(
            &file,
            format!("[Desktop Entry]\nType=Application\nExec={exec} \n"),
        )
        .unwrap();
        file
    }

    #[test]
    fn uninstall_checks_default_and_xdg_autostart_against_our_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap().join("user name");
        let source = home.join("source");
        let local = home.join(".local");
        let config = home.join(".config");
        let xdg = home.join("custom");
        bundle(&source);
        install_at(&source, &local).unwrap();
        let main = local.join("opt/Verge").join(MAIN);
        let owned = login_entry(&config, &format!(r#""{}""#, main.display()));
        let other = login_entry(&xdg, &format!(r#""{}""#, source.join(MAIN).display()));
        uninstall_at(&local, Some(&xdg)).unwrap();
        assert!(!owned.exists());
        assert!(other.is_file());

        install_at(&source, &local).unwrap();
        let launcher = local.join(LAUNCHER);
        let owned = login_entry(&xdg, &format!(r#""{}" --daemon"#, launcher.display()));
        let other = login_entry(&config, &format!(r#""{}.other""#, main.display()));
        uninstall_at(&local, Some(&xdg)).unwrap();
        assert!(!owned.exists());
        assert!(other.is_file());
    }

    #[test]
    fn login_actions_and_ambiguous_commands_are_not_our_registration() {
        let main = Path::new("/opt/Verge/verge-gpui");
        let entry = "[Desktop Entry]\nExec=/opt/Verge/verge-gpui ";
        assert!(autostart_matches(entry, main, None));
        for text in [
            "[Desktop Action Start]\nExec=/opt/Verge/verge-gpui",
            "[Desktop Entry]\nExec=/usr/bin/env /opt/Verge/verge-gpui",
            "[Desktop Entry]\nExec=/opt/Verge/verge-gpui-other",
            "[Desktop Entry]\nExec=/opt/Verge/verge-gpui\nExec=/other/verge",
            "[Desktop Entry]\nExec=/other/verge\n[Desktop Action Start]\nExec=/opt/Verge/verge-gpui",
        ] {
            assert!(!autostart_matches(text, main, None));
        }
    }

    #[test]
    fn missing_directories_do_not_shift_the_receipt_or_prevent_removal() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("source");
        let local = tmp.path().canonicalize().unwrap().join(".local");
        bundle(&source);
        install_at(&source, &local).unwrap();
        let root = local.join("opt/Verge");
        for sub in ["share/icons", "opt/Verge/sidecar", "bin"] {
            fs::rename(
                local.join(sub),
                tmp.path().join(Path::new(sub).file_name().unwrap()),
            )
            .unwrap();
        }
        uninstall_at(&local, None).unwrap();
        assert!(!local.join(DESKTOP).exists());
        assert!(!root.exists());
        assert!(tmp.path().join("sidecar/verge-mihomo").exists());
        uninstall_at(&local, None).unwrap();
    }

    #[test]
    fn uninstall_refuses_linked_directories_before_removing_any_files() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let source = home.join("source");
        let local = home.join(".local");
        bundle(&source);
        install_at(&source, &local).unwrap();
        let root = local.join("opt/Verge");
        for sub in ["share/icons", "opt/Verge/sidecar"] {
            let link = local.join(sub);
            let real = home.join("redirect");
            fs::rename(&link, &real).unwrap();
            symlink(&real, &link).unwrap();
            assert!(uninstall_at(&local, None).is_err());
            assert!(root.join(MAIN).exists() && root.join(RECEIPT).exists());
            fs::remove_file(&link).unwrap();
            fs::rename(&real, &link).unwrap();
        }
        symlink(home.join("nonexistent"), home.join(".config")).unwrap();
        assert!(uninstall_at(&local, None).is_err());
        assert!(root.join(MAIN).exists() && local.join(DESKTOP).exists());
    }

    #[test]
    fn native_package_selection_uses_the_packager_marker() {
        let tmp = tempfile::tempdir().unwrap();
        for (marker, ext) in [("deb", "deb"), ("rpm", "rpm"), ("arch", "pkg.tar.zst")] {
            fs::write(tmp.path().join(".verge-package"), marker).unwrap();
            let loc = locate(tmp.path().join(MAIN)).unwrap();
            assert_eq!(loc.format, Format::System(ext));
            assert!(loc.asset().unwrap().ends_with(ext));
        }
    }

    #[test]
    fn nix_installs_are_recognized_and_never_download_a_release() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join(".verge-package"), "nix\n").unwrap();
        let loc = locate(tmp.path().join(MAIN)).unwrap();
        assert_eq!(loc.format, Format::Nix);
        assert!(loc.asset().unwrap_err().to_string().contains("Nix manages"));
    }

    #[test]
    fn nix_login_entry_uses_the_profile_link_not_the_store_path() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let store = root.join("store");
        let package = store.join("hash-verge");
        fs::create_dir_all(package.join("bin")).unwrap();
        fs::create_dir_all(package.join("lib/verge")).unwrap();
        fs::write(package.join("bin/verge"), "wrapper").unwrap();
        fs::write(package.join("lib/verge").join(MAIN), "program").unwrap();
        let foreign = root.join("usr/bin");
        fs::create_dir_all(&foreign).unwrap();
        fs::write(foreign.join("verge"), "another program").unwrap();
        let profile = root.join("profile/bin");
        fs::create_dir_all(&profile).unwrap();
        symlink(package.join("bin/verge"), profile.join("verge")).unwrap();

        let paths = env::join_paths([&package.join("bin"), &foreign, &profile]).unwrap();
        assert_eq!(
            profile_launcher(&paths, &store).unwrap(),
            profile.join("verge")
        );
        let paths = env::join_paths([&package.join("bin"), &foreign]).unwrap();
        assert_eq!(
            profile_launcher(&paths, &store).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }
}
