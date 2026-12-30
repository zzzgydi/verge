"""Run with Python 3.11+ after a normal Cargo build, as a non-elevated user.

Compile the production updater twice in a temporary crate, then launch the
actual worker and replacement entry points. The fixture substitutes only the
application's GUI/daemon, domain error type and release channel. No network,
user installation, service, real package manager or GUI is involved.
"""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import tomllib
import unittest
import zipfile


HERE = Path(__file__).resolve().parent
WINDOWS = os.name == "nt"
EXE = ".exe" if WINDOWS else ""
MAIN = "verge-gpui" + EXE
FILES = [MAIN, "bin/verge-tapd" + EXE, "sidecar/verge-mihomo" + EXE,
         "helper/verge-helper" + EXE, "helper/verge-helper.sha256", "sidecar/manifest.json"]
NEW = "0.2.1-beta.1"
OLD = "0.2.0"

PROGRAM = r"""
pub mod portable_update;
pub mod domain {
    #[derive(Debug)]
    pub struct AppError(String);
    pub enum ErrorCode { PermissionDenied, ValidationFailed, Conflict, PlatformFailed }
    impl AppError { pub fn new(_: ErrorCode, message: String) -> Self { Self(message) } }
    impl std::fmt::Display for AppError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }
}
pub mod identity {
    pub struct AppChannel;
    impl AppChannel {
        pub fn current() -> Self { Self }
        pub fn is_dev(&self) -> bool { false }
    }
}
use portable_update::*;
use std::{env, fs, path::Path, thread, time::{Duration, Instant}};

fn main() {
    if handle_args() { return; }
    let args = env::args().collect::<Vec<_>>();
    let path = restart_path().unwrap();
    assert_eq!(fs::canonicalize(path.parent().unwrap()).unwrap(), fs::canonicalize(".").unwrap());
    let version = env!("CARGO_PKG_VERSION");
    match args.get(1).map(String::as_str) {
        Some("asset") => println!("{}", asset_name().unwrap()),
        Some("version") => println!("{version}"),
        Some("package") => relaunch_system_package(&args[2]).unwrap(),
        Some("--daemon") => {
            prepare(Path::new(&args[2]), &args[3], &args[4]).unwrap();
            fs::write("prepared", version).unwrap();
        }
        Some("old-gui") => {
            fs::write("gui-active", version).unwrap();
            let now = Instant::now();
            while !Path::new("quit").exists() {
                assert!(now.elapsed() < Duration::from_secs(60));
                thread::sleep(Duration::from_millis(50));
            }
        }
        None => {
            fs::write(format!("started-{version}"), path.file_name().unwrap().as_encoded_bytes()).unwrap();
            if Path::new("reject").exists() && env::var_os("VERGE_UPDATE_TRIAL").is_some() {
                std::process::exit(5);
            }
            confirm_startup();
            thread::sleep(Duration::from_millis(500));
        }
        _ => unreachable!(),
    }
}
"""


def build_fixture(work, version, target):
    """Reuse application dependency declarations and the workspace lockfile."""
    app = HERE.parents[2]
    manifest = tomllib.loads((app / "Cargo.toml").read_text(encoding="utf-8"))
    dependencies = manifest["dependencies"].copy()
    for table in manifest["target"].values():
        dependencies.update(table.get("dependencies", {}))
    required = ["sha2", "hex", "serde", "serde_json", "getrandom", "tempfile"]
    required += ["zip", "windows-sys"] if "windows" in target else ["libc", "tar", "flate2"]
    toml = ['[package]', 'name = "verge-gpui"', 'edition = "2024"', f'version = "{version}"']
    for name in required:
        dep = dependencies[name]
        toml.append(f"[dependencies.{name}]")
        if isinstance(dep, str):
            dep = {"version": dep}
        for key, value in dep.items():
            toml.append(f"{key} = {json.dumps(value)}")
    (work / "Cargo.toml").write_text("\n".join(toml), encoding="utf-8")
    src = work / "src"
    src.mkdir(exist_ok=True)
    (src / "main.rs").write_text(PROGRAM, encoding="utf-8")
    shutil.copyfile(HERE.with_suffix(".rs"), src / "portable_update.rs")
    (src / "portable_update").mkdir(exist_ok=True)
    for source in HERE.glob("*.rs"):
        shutil.copyfile(source, src / "portable_update" / source.name)
    shutil.copyfile(app.parents[1] / "Cargo.lock", work / "Cargo.lock")
    subprocess.run(["cargo", "build", "--quiet", "--offline", "--target", target,
                    "--target-dir", "target"], cwd=work, check=True)
    path = work / (version + EXE)
    shutil.copy2(work / "target" / target / "debug" / MAIN, path)
    return path


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def payload(root, executable):
    root.mkdir(mode=0o700)
    for name in FILES:
        path = root / name
        path.parent.mkdir(exist_ok=True)
        if name.endswith(".sha256"):
            path.write_text(sha(executable), encoding="ascii")
        elif name.endswith(".json"):
            path.write_text(json.dumps({"version": executable.name}), encoding="ascii")
        else:
            shutil.copy2(executable, path)
    return {name: sha(root / name) for name in FILES}


def wait_until(test, label):
    deadline = time.monotonic() + 30
    while not test():
        if time.monotonic() >= deadline:
            raise AssertionError(f"timed out waiting for {label}")
        time.sleep(0.1)


class UpdateProcesses(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        cls.work = Path(temp.name).resolve()
        info = subprocess.check_output(["rustc", "-vV"], text=True)
        target = next(line.split()[1] for line in info.splitlines() if line.startswith("host:"))
        cls.old = build_fixture(cls.work, OLD, target)
        cls.new = build_fixture(cls.work, NEW, target)

    def swap(self, reject):
        root = self.work / ("failed update" if reject else "healthy update")
        original = payload(root, self.old)
        entry = root / MAIN
        launcher = entry
        if sys.platform == "linux":
            launcher = root / "verge"
            launcher.symlink_to(entry)
        name = subprocess.check_output([launcher, "asset"], cwd=root, text=True).strip()
        archive = root / name
        source = root / name.split(".")[0]
        candidate = payload(source, self.new)
        if WINDOWS:
            with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=1) as z:
                for filename in FILES:
                    z.write(source / filename, source.name + "/" + filename)
        else:
            with tarfile.open(archive, "w:gz", format=tarfile.GNU_FORMAT, compresslevel=1) as tar:
                tar.add(source, arcname=source.name)
        if reject:
            (root / "reject").touch()
        notes = root / "bin" / "user.txt"
        notes.write_text("unchanged", encoding="ascii")
        gui = subprocess.Popen([launcher, "old-gui"], cwd=root)
        try:
            wait_until((root / "gui-active").exists, "old GUI")
            subprocess.run([launcher, "--daemon", archive, sha(archive), NEW],
                           cwd=root, timeout=45, check=True)
            self.assertEqual((root / "prepared").read_text(), OLD)
            time.sleep(0.3)
            self.assertFalse((root / ".verge-update" / "pending").exists())
            self.assertEqual(sha(entry), original[MAIN])
        finally:
            (root / "quit").touch()
            self.assertEqual(gui.wait(timeout=10), 0)
        journal = root / ".verge-update"
        outcome = journal / ("restored" if reject else "ready")
        wait_until(lambda: outcome.exists() or not journal.exists(), "worker outcome")
        expected = OLD if reject else NEW
        for version in {NEW, expected}:
            started = root / ("started-" + version)
            wait_until(started.exists, "stable launcher")
            self.assertEqual(started.read_text(), MAIN)
        self.assertEqual({name: sha(root / name) for name in FILES}, original if reject else candidate)
        self.assertEqual(notes.read_text(), "unchanged")
        # On Windows an executing worker cannot delete its own image. A fresh
        # launch after it exits reaps the finished transaction.
        time.sleep(0.8)
        self.assertEqual(subprocess.check_output([launcher, "version"], cwd=root, text=True).strip(), expected)
        self.assertFalse(journal.exists())

    def test_success(self):
        self.swap(False)

    def test_rollback(self):
        self.swap(True)

    @unittest.skipIf(WINDOWS, "Linux package handshake")
    def test_package_handshake(self):
        root = self.work / "package"
        payload(root, self.new)
        (root / ".verge-package").write_text("deb", encoding="ascii")
        subprocess.run([root / MAIN, "package", NEW], cwd=root, check=True, timeout=10)
        result = subprocess.run([root / MAIN, "package", OLD], cwd=root, capture_output=True,
                                text=True, timeout=10)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("system package manager", result.stderr)
        self.assertFalse((root / ".verge-update").exists())


if __name__ == "__main__":
    unittest.main(verbosity=2)
