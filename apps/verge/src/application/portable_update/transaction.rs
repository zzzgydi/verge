use super::*;
use serde::{Deserialize, Serialize};
use std::{
    fs::TryLockError,
    process::{Child, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(super) const DIR: &str = ".verge-update";
pub(super) const WORKER: &str = "--verge-update-worker";
const TRIAL: &str = "VERGE_UPDATE_TRIAL";
const OWNER: &str = "verge-update-v1.sha256";
const LOCK: &str = "verge-update-v1.lock";
const PAUSE: Duration = Duration::from_millis(100);
#[cfg(unix)]
const RUNNER: &str = "worker";
#[cfg(windows)]
const RUNNER: &str = "worker.exe";

// The journal contains only checksums, never executable paths. The complete
// old set exists before the first rename. On interruption, a file must match
// one side of the transaction or recovery leaves it untouched.
#[derive(Serialize, Deserialize)]
struct Plan {
    entry_hash: String,
    token: String,
    version: String,
    old: Vec<String>,
    new: Vec<String>,
}

pub(super) fn nonce() -> io::Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    Ok(hex::encode(bytes))
}

fn sync_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(windows)]
    let _ = path;
    Ok(())
}

fn mark(dir: &Path, name: &str) -> io::Result<()> {
    File::create_new(dir.join(name))?.sync_all()?;
    sync_dir(dir)
}

fn targets(loc: &Location) -> io::Result<Vec<PathBuf>> {
    #[cfg(unix)]
    if loc.format == Format::Image {
        linux::check_image(&loc.entry)?;
        return Ok(vec![loc.entry.clone()]);
    }
    let paths = FILES
        .iter()
        .map(|name| managed(loc.root(), name))
        .collect::<io::Result<Vec<_>>>()?;
    #[cfg(unix)]
    let paths = {
        let mut paths = paths;
        let receipt = loc.root().join(linux::RECEIPT);
        if receipt.try_exists()? {
            checked(&receipt, false)?;
            paths.push(receipt);
        }
        paths
    };
    Ok(paths)
}

fn entry_hash(loc: &Location) -> io::Result<String> {
    digest(loc.entry.file_name().unwrap().as_encoded_bytes())
}

fn stage(loc: &Location, archive: &Path, sha: &str, version: &str) -> io::Result<Plan> {
    let dir = loc.root().join(DIR);
    let download = dir.join("download");
    copy_new(archive, &download, loc.format != Format::Bundle)?;
    if !hash_file(&download)?.eq_ignore_ascii_case(sha) {
        return Err(invalid("download checksum mismatch"));
    }
    match loc.format {
        Format::Bundle => {
            archive::extract(File::open(&download)?, &dir, &loc.asset()?)?;
            fs::remove_file(download)?;
        }
        #[cfg(unix)]
        Format::Image => {
            linux::check_image(&download)?;
            fs::rename(download, dir.join("new-0"))?;
        }
        #[cfg(unix)]
        Format::System(_) | Format::Nix => return Err(invalid("use the native package manager")),
    }
    let mut plan = Plan {
        entry_hash: entry_hash(loc)?,
        token: nonce()?,
        version: version.trim_start_matches('v').to_owned(),
        old: Vec::new(),
        new: Vec::new(),
    };
    for (index, path) in targets(loc)?.iter().enumerate() {
        let old = dir.join(format!("old-{index}"));
        let new = dir.join(format!("new-{index}"));
        #[cfg(unix)]
        if index == FILES.len() {
            let body = linux::update_receipt(path, &plan.old, &plan.new)?;
            write_new(&new, body.as_slice(), body.len() as u64, false)?;
        }
        copy_new(
            path,
            &old,
            loc.format != Format::Bundle || FILES.get(index).is_some_and(|name| is_binary(name)),
        )?;
        plan.old.push(hash_file(&old)?);
        plan.new.push(hash_file(&new)?);
    }
    let body = serde_json::to_vec(&plan)?;
    write_new(&dir.join("plan"), body.as_slice(), body.len() as u64, false)?;
    let checksum = digest(body.as_slice())?;
    write_new(&dir.join(OWNER), checksum.as_bytes(), 64, false)?;
    sync_dir(&dir)?;
    sync_dir(loc.root())?;
    Ok(plan)
}

fn read_plan(dir: &Path) -> io::Result<Plan> {
    let path = dir.join("plan");
    if checked(&path, false)?.len() > 4096 {
        return Err(invalid("oversized update journal"));
    }
    // A colliding directory, lock or terminal marker alone never authorizes
    // cleanup. Only reuse a complete journal, sealed before the worker starts.
    let seal = dir.join(OWNER);
    let body = fs::read(path)?;
    if checked(&seal, false)?.len() != 64 || fs::read_to_string(seal)? != digest(body.as_slice())? {
        return Err(invalid("unrecognized update journal"));
    }
    let plan: Plan = serde_json::from_slice(&body)?;
    if plan.token.len() != 32 || !plan.token.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(invalid("invalid update journal"));
    }
    Ok(plan)
}

fn owned_plan(loc: &Location, dir: &Path) -> io::Result<Plan> {
    let plan = read_plan(dir)?;
    let layout_valid = if loc.format == Format::Bundle {
        plan.old.len() == FILES.len() || (cfg!(unix) && plan.old.len() == FILES.len() + 1)
    } else {
        plan.old.len() == 1
    };
    if plan.entry_hash != entry_hash(loc)?
        || plan.old.len() != plan.new.len()
        || !layout_valid
        || !plan
            .old
            .iter()
            .chain(&plan.new)
            .all(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
    {
        return Err(invalid("update journal does not match this installation"));
    }
    // Setup can replace B with C while Windows still has the completed A→B
    // worker image open. Only an unfinished swap needs a matching live tree.
    if finished(dir)? {
        return Ok(plan);
    }
    if plan.old.len() != targets(loc)?.len() {
        return Err(invalid("update layout changed"));
    }
    let index = if loc.format == Format::Bundle {
        FILES.len() - 1
    } else {
        0
    };
    let current = hash_file(&loc.entry)?;
    if current != plan.old[index] && current != plan.new[index] {
        return Err(invalid("launcher changed since update preparation"));
    }
    Ok(plan)
}

fn replace(loc: &Location, plan: &Plan, restore: bool) -> io::Result<()> {
    let paths = targets(loc)?;
    let dir = loc.root().join(DIR);
    if paths.len() != plan.old.len() || paths.len() != plan.new.len() {
        return Err(invalid("update layout changed"));
    }
    let (from, to, prefix) = if restore {
        (&plan.new, &plan.old, "old")
    } else {
        (&plan.old, &plan.new, "new")
    };
    for (i, path) in paths.iter().enumerate() {
        let current = hash_file(path)?;
        if current == to[i] {
            continue;
        }
        let staged = dir.join(format!("{prefix}-{i}"));
        if current != from[i] || hash_file(&staged)? != to[i] {
            return Err(invalid("managed file changed during update"));
        }
        fs::rename(staged, path)?;
        sync_dir(path.parent().unwrap())?;
    }
    Ok(())
}

// Never recursively remove a tree. Leave unknown files and all recovery
// material intact on an unfinished transaction.
fn cleanup(dir: &Path, lock: Option<File>) -> io::Result<()> {
    for index in 0..=FILES.len() {
        for prefix in ["old", "new"] {
            remove(&dir.join(format!("{prefix}-{index}")))?;
        }
    }
    for file in [
        "download", RUNNER, "stop", "running", "pending", "ready", "restored", OWNER, "plan",
    ] {
        remove(&dir.join(file))?;
    }
    drop(lock);
    remove(&dir.join(LOCK))?;
    fs::remove_dir(dir)
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn marker(dir: &Path, name: &str) -> io::Result<bool> {
    match checked(&dir.join(name), false) {
        Ok(meta) if meta.len() == 0 => Ok(true),
        Ok(_) => Err(invalid("invalid update marker")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn finished(dir: &Path) -> io::Result<bool> {
    Ok(marker(dir, "ready")? || marker(dir, "restored")?)
}

pub(super) fn prepare(loc: &Location, archive: &Path, sha: &str, version: &str) -> io::Result<()> {
    let dir = loc.root().join(DIR);
    if dir.try_exists()? {
        checked(&dir, true)?;
        if finished(&dir)? {
            checked(&dir.join(LOCK), false)?;
            let lock = File::open(dir.join(LOCK))?;
            lock.try_lock()?;
            owned_plan(loc, &dir)?;
            cleanup(&dir, Some(lock))?;
        }
    }
    #[cfg(windows)]
    fs::create_dir(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
    }
    let result = (|| {
        let lock = File::create_new(dir.join(LOCK))?;
        lock.try_lock()?;
        let plan = stage(loc, archive, sha, version)?;
        launch_worker(loc, &plan, false, lock)
    })();
    if result.is_err() && !dir.join("pending").exists() {
        let _ = cleanup(&dir, None);
    }
    result
}

fn launch_worker(loc: &Location, plan: &Plan, restore: bool, lock: File) -> io::Result<()> {
    let dir = loc.root().join(DIR);
    if plan.entry_hash != entry_hash(loc)? {
        return Err(invalid("pending update belongs to a different launcher"));
    }
    let runner = dir.join(RUNNER);
    if restore {
        remove(&runner)?;
        remove(&dir.join("running"))?;
    }
    copy_new(&env::current_exe()?, &runner, true)?;
    let mut cmd = Command::new(&runner);
    cmd.arg(WORKER)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .env_remove(TRIAL)
        .env_remove("APPDIR")
        .env_remove("APPIMAGE")
        .env_remove("VERGE_UPDATE_IMAGE");
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
        if loc.format == Format::Image {
            cmd.env("VERGE_UPDATE_IMAGE", loc.entry.file_name().unwrap());
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn()?;
    // Only the preparing process supplies the in-memory digest via a pipe.
    let mut input = child.stdin.take().unwrap();
    let mode = if restore { "restore" } else { "apply" };
    write!(
        input,
        "{mode} {}",
        digest(serde_json::to_vec(plan)?.as_slice())?
    )?;
    drop(input);
    drop(lock);
    let start = Instant::now();
    while !dir.join("running").try_exists()? {
        if let Some(status) = child.try_wait()? {
            return Err(io::Error::other(format!("update worker failed: {status}")));
        }
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(invalid("update worker did not start"));
        }
        thread::sleep(PAUSE);
    }
    Ok(())
}

fn wait_for_exit(entry: &Path) -> io::Result<()> {
    let file = File::open(entry)?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(()),
            Err(TryLockError::WouldBlock) if start.elapsed() < Duration::from_secs(60) => {
                thread::sleep(PAUSE)
            }
            Err(err) => return Err(err.into()),
        }
    }
}

fn start(loc: &Location, token: Option<&str>) -> io::Result<Child> {
    let mut cmd = Command::new(&loc.entry);
    cmd.env_remove("VERGE_UPDATE_IMAGE").env_remove(TRIAL);
    if let Some(token) = token {
        cmd.env(TRIAL, token);
    }
    cmd.spawn()
}

fn trial(loc: &Location, plan: &Plan) -> io::Result<()> {
    let dir = loc.root().join(DIR);
    replace(loc, plan, false)?;
    let mut gui = start(loc, Some(&plan.token))?;
    let started = Instant::now();
    loop {
        if gui.try_wait()?.is_some() {
            return Err(invalid("updated GUI exited before startup"));
        }
        if marker(&dir, "ready")? {
            return Ok(());
        }
        if started.elapsed() > Duration::from_secs(60) {
            mark(&dir, "stop")?;
            let _ = gui.kill();
            let _ = gui.wait();
            return Err(invalid("updated GUI startup timed out"));
        }
        thread::sleep(PAUSE);
    }
}

pub(super) fn worker() -> io::Result<()> {
    user_only()?;
    let exe = env::current_exe()?;
    let dir = exe.parent().unwrap();
    if exe.file_name() != Some(RUNNER.as_ref()) || dir.file_name() != Some(DIR.as_ref()) {
        return Err(invalid("invalid updater location"));
    }
    checked(dir, true)?;
    #[cfg(unix)]
    linux::owned_directory(dir)?;
    let root = dir.parent().unwrap();
    let loc = Location {
        entry: root.join(MAIN),
        format: Format::Bundle,
    };
    #[cfg(unix)]
    let loc = if let Some(name) = env::var_os("VERGE_UPDATE_IMAGE") {
        if Path::new(&name).file_name() != Some(&name) {
            return Err(invalid("unexpected AppImage name"));
        }
        Location {
            entry: root.join(name),
            format: Format::Image,
        }
    } else {
        loc
    };
    loc.validate()?;
    let mut input = String::new();
    io::stdin().take(100).read_to_string(&mut input)?;
    checked(&dir.join(LOCK), false)?;
    let lock = File::open(dir.join(LOCK))?;
    lock.lock()?;
    let plan = read_plan(dir)?;
    let sha = digest(serde_json::to_vec(&plan)?.as_slice())?;
    let restore = input == format!("restore {sha}");
    if plan.entry_hash != entry_hash(&loc)?
        || (!restore && input != format!("apply {sha}"))
        || finished(dir)?
        || marker(dir, "pending")? != restore
    {
        return Err(invalid("unexpected update request"));
    }
    mark(dir, "running")?;
    if !restore {
        if let Err(error) = wait_for_exit(&loc.entry) {
            mark(dir, "restored")?;
            return Err(error);
        }
        mark(dir, "pending")?;
        match trial(&loc, &plan) {
            Ok(()) => {
                // Windows keeps its own executable locked until process exit;
                // the next launch reaps the remaining worker and markers.
                let _ = cleanup(dir, Some(lock));
                return Ok(());
            }
            Err(error) => {
                let _ = writeln!(
                    io::stderr(),
                    "Update failed, restoring the previous release: {error}"
                );
            }
        }
    }
    if !dir.join("stop").try_exists()? {
        mark(dir, "stop")?;
    }
    wait_for_exit(&loc.entry)?;
    replace(&loc, &plan, true)?;
    mark(dir, "restored")?;
    start(&loc, None)?;
    let _ = cleanup(dir, Some(lock));
    Ok(())
}

pub(super) fn recover(loc: &Location) -> io::Result<bool> {
    let dir = loc.root().join(DIR);
    if !dir.try_exists()? {
        return Ok(false);
    }
    checked(&dir, true)?;
    let lock_path = dir.join(LOCK);
    if !lock_path.try_exists()? {
        return Ok(false);
    }
    if !dir.join(OWNER).try_exists()? {
        if marker(&dir, "pending")? {
            return Err(invalid("pending update has no journal checksum"));
        }
        return Ok(false);
    }
    #[cfg(unix)]
    linux::owned_directory(&dir)?;
    checked(&lock_path, false)?;
    let lock = File::open(lock_path)?;
    match lock.try_lock() {
        Err(TryLockError::WouldBlock) => {
            // Only the trial and its daemon may start while files are being swapped.
            return Ok(!finished(&dir)? && !is_trial(&dir));
        }
        Err(error) => return Err(error.into()),
        Ok(()) => {}
    }
    let done = finished(&dir)?;
    let pending = marker(&dir, "pending")?;
    let plan = match owned_plan(loc, &dir) {
        Ok(plan) => plan,
        Err(_) if done || !pending => return Ok(false),
        Err(error) => return Err(error),
    };
    if done {
        // A cleanup failure (e.g. a still locked worker.exe) must not prevent
        // a healthy installation from launching. Retry on a later launch.
        if loc.validate().is_ok()
            && let Err(error) = cleanup(&dir, Some(lock))
        {
            eprintln!("Could not remove finished Verge update: {error}");
        }
        return Ok(false);
    }
    loc.validate()?;
    if !pending {
        cleanup(&dir, Some(lock))?;
        return Ok(false);
    }
    // The updater vanished before the handshake. Resume only the restore
    // direction. Never retry a failed version on the next normal launch.
    let active = File::open(&loc.entry)?;
    active.try_lock_shared()?;
    let _ = LIFETIME.set(active);
    launch_worker(loc, &plan, true, lock)?;
    Ok(true)
}

fn is_trial(dir: &Path) -> bool {
    env::var(TRIAL).is_ok_and(|token| read_plan(dir).is_ok_and(|plan| plan.token == token))
}

pub fn confirm_startup() {
    #[cfg(unix)]
    if is_system_package() {
        if let Err(error) = linux::confirm_package() {
            eprintln!("Could not confirm the package update: {error}");
        }
        return;
    }
    let Ok(token) = env::var(TRIAL) else { return };
    let Ok(loc) = location() else { return };
    let dir = loc.root().join(DIR);
    if let Ok(plan) = read_plan(&dir)
        && plan.token == token
        && plan.version == env!("CARGO_PKG_VERSION")
        && !dir.join("stop").exists()
        && !dir.join("ready").exists()
        && let Err(error) = mark(&dir, "ready")
    {
        eprintln!("Could not confirm Verge update: {error}");
    }
}

pub fn watch_trial_shutdown(quit: impl FnOnce() + Send + 'static) {
    let Ok(loc) = location() else { return };
    let dir = loc.root().join(DIR);
    if !is_trial(&dir) {
        return;
    }
    thread::spawn(move || {
        loop {
            if dir.join("stop").exists() {
                quit();
                return;
            }
            if dir.join("ready").exists() || !dir.join("pending").exists() {
                return;
            }
            if File::open(dir.join(LOCK)).is_ok_and(|lock| lock.try_lock().is_ok()) {
                if dir.join("pending").exists() && !dir.join("ready").exists() {
                    quit();
                }
                return;
            }
            thread::sleep(PAUSE);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, Location, Plan) {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(DIR);
        fs::create_dir(&dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let loc = Location {
            entry: root.path().join(MAIN),
            format: Format::Bundle,
        };
        let mut plan = Plan {
            entry_hash: entry_hash(&loc).unwrap(),
            token: nonce().unwrap(),
            version: "0.2.1".into(),
            old: vec![],
            new: vec![],
        };
        for (index, name) in FILES.iter().enumerate() {
            let target = root.path().join(name);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(&target, format!("old-{index}")).unwrap();
            let old = dir.join(format!("old-{index}"));
            fs::copy(&target, &old).unwrap();
            let next = dir.join(format!("new-{index}"));
            fs::write(&next, format!("new-{index}")).unwrap();
            plan.old.push(hash_file(&old).unwrap());
            plan.new.push(hash_file(&next).unwrap());
        }
        (root, loc, plan)
    }

    #[test]
    fn interrupted_swap_and_restore_are_idempotent_and_preserve_unmanaged_files() {
        let (_root, loc, plan) = fixture();
        let dir = loc.root().join(DIR);
        fs::write(loc.root().join("README.md"), "personal notes").unwrap();
        fs::write(loc.root().join("bin/user"), "custom").unwrap();
        fs::rename(dir.join("new-0"), loc.root().join(FILES[0])).unwrap();
        replace(&loc, &plan, true).unwrap();
        replace(&loc, &plan, true).unwrap();
        for (index, name) in FILES.iter().enumerate() {
            assert_eq!(hash_file(&loc.root().join(name)).unwrap(), plan.old[index]);
        }
        assert_eq!(
            fs::read_to_string(loc.root().join("README.md")).unwrap(),
            "personal notes"
        );
        assert_eq!(
            fs::read_to_string(loc.root().join("bin/user")).unwrap(),
            "custom"
        );
    }

    #[test]
    fn corrupt_staging_is_never_installed_and_changed_files_are_not_overwritten() {
        let (_root, loc, plan) = fixture();
        fs::write(loc.root().join(DIR).join("new-2"), "tampered").unwrap();
        assert!(replace(&loc, &plan, false).is_err());
        assert_eq!(hash_file(&loc.root().join(FILES[2])).unwrap(), plan.old[2]);
        replace(&loc, &plan, true).unwrap();
        fs::write(&loc.entry, "user replacement").unwrap();
        assert!(replace(&loc, &plan, true).is_err());
        assert_eq!(fs::read_to_string(&loc.entry).unwrap(), "user replacement");
    }

    #[test]
    fn complete_transaction_can_restore_every_binary() {
        let (_root, loc, plan) = fixture();
        replace(&loc, &plan, false).unwrap();
        assert_eq!(hash_file(&loc.entry).unwrap(), *plan.new.last().unwrap());
        replace(&loc, &plan, true).unwrap();
        assert_eq!(hash_file(&loc.entry).unwrap(), *plan.old.last().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn appimage_updates_only_the_original_file_and_can_be_restored() {
        let tmp = tempfile::tempdir().unwrap();
        let loc = Location {
            entry: tmp.path().join("Renamed Verge.AppImage"),
            format: Format::Image,
        };
        let mut image = [0; 21];
        image[..6].copy_from_slice(b"\x7fELF\x02\x01");
        image[8..11].copy_from_slice(b"AI\x02");
        image[18] = if cfg!(target_arch = "aarch64") {
            183
        } else {
            62
        };
        fs::write(&loc.entry, image).unwrap();
        let download = tmp.path().join("candidate");
        let dir = tmp.path().join(DIR);
        fs::create_dir(&dir).unwrap();
        image[20] = 1;
        fs::write(&download, image).unwrap();
        let next = hash_file(&download).unwrap();
        let old = hash_file(&loc.entry).unwrap();
        let plan = stage(&loc, &download, &next, "0.2.2").unwrap();
        assert_eq!(plan.old.len(), 1);
        replace(&loc, &plan, false).unwrap();
        assert_eq!(hash_file(&loc.entry).unwrap(), next);
        replace(&loc, &plan, true).unwrap();
        assert_eq!(hash_file(&loc.entry).unwrap(), old);
    }

    #[test]
    fn bad_download_stops_before_the_installed_files_change() {
        let (_root, loc, plan) = fixture();
        let candidate = loc.root().join("candidate");
        fs::write(&candidate, b"unsigned").unwrap();
        assert!(stage(&loc, &candidate, "wrong", "0.2.2").is_err());
        assert_eq!(hash_file(&loc.entry).unwrap(), *plan.old.last().unwrap());
        assert!(!loc.root().join(DIR).join("pending").exists());
    }

    #[test]
    fn unrelated_directory_is_never_reaped_on_startup_or_prepare() {
        let (_root, loc, _) = fixture();
        let dir = loc.root().join(DIR);
        File::create_new(dir.join(LOCK)).unwrap();
        for name in ["download", RUNNER, "plan"] {
            fs::write(dir.join(name), "user data").unwrap();
        }
        assert!(!recover(&loc).unwrap());
        mark(&dir, "ready").unwrap();
        assert!(!recover(&loc).unwrap());
        fs::write(dir.join(OWNER), "0".repeat(64)).unwrap();
        assert!(!recover(&loc).unwrap());
        assert!(prepare(&loc, &dir.join("download"), "fake", "0.2.1").is_err());
        for name in ["download", RUNNER, "plan"] {
            assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), "user data");
        }
        assert!(dir.join(LOCK).exists());
    }

    #[test]
    fn setup_can_replace_a_confirmed_update_before_the_worker_is_reaped() {
        let (_root, loc, plan) = fixture();
        let dir = loc.root().join(DIR);
        File::create_new(dir.join(LOCK)).unwrap();
        fs::write(dir.join(RUNNER), "original worker").unwrap();
        let body = serde_json::to_vec(&plan).unwrap();
        fs::write(dir.join("plan"), &body).unwrap();
        fs::write(dir.join(OWNER), digest(body.as_slice()).unwrap()).unwrap();
        mark(&dir, "pending").unwrap();
        replace(&loc, &plan, false).unwrap();
        fs::write(&loc.entry, "setup version C").unwrap();
        assert!(recover(&loc).is_err());
        assert!(dir.join("plan").exists());

        mark(&dir, "ready").unwrap();
        assert!(!recover(&loc).unwrap());
        assert_eq!(fs::read_to_string(&loc.entry).unwrap(), "setup version C");
        if loc.validate().is_ok() {
            assert!(!dir.exists());
        }
    }

    #[test]
    fn journal_seal_and_launcher_must_both_match() {
        let (_root, loc, plan) = fixture();
        let dir = loc.root().join(DIR);
        let bytes = serde_json::to_vec(&plan).unwrap();
        fs::write(dir.join("plan"), &bytes).unwrap();
        assert!(owned_plan(&loc, &dir).is_err());
        fs::write(dir.join(OWNER), digest(bytes.as_slice()).unwrap()).unwrap();
        assert!(owned_plan(&loc, &dir).is_ok());
        fs::write(&loc.entry, "different program").unwrap();
        assert!(owned_plan(&loc, &dir).is_err());
    }
}
