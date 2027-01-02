#!/usr/bin/env python3
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import zipfile


SCRIPT = Path(__file__).with_name("tap-release.py")
spec = importlib.util.spec_from_file_location("tap_release", SCRIPT)
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)


def make_tar_gz(member_name, payload):
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as tf:
        info = tarfile.TarInfo(name=member_name)
        info.size = len(payload)
        tf.addfile(info, io.BytesIO(payload))
    return buf.getvalue()


def make_zip(member_name, payload):
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as zf:
        zf.writestr(member_name, payload)
    return buf.getvalue()


class TapReleaseTests(unittest.TestCase):
    def test_repo_manifest_pins_all_supported_targets(self):
        manifest_path = Path(__file__).resolve().parent.parent / "assets/tap/manifest.json"
        manifest = json.loads(manifest_path.read_text())
        self.assertEqual(manifest["schema_version"], 1)
        version = manifest["version"]
        tag = f"v{version}"
        self.assertIsNotNone(release.VERSION_RE.fullmatch(tag))
        self.assertEqual(manifest["release_url"], f"{release.REPOSITORY}/releases/tag/{tag}")
        expected_targets = (
            "aarch64-apple-darwin",
            "x86_64-apple-darwin",
            "x86_64-unknown-linux-gnu",
            "aarch64-unknown-linux-gnu",
            "x86_64-pc-windows-msvc",
            "aarch64-pc-windows-msvc",
        )
        self.assertCountEqual(manifest["targets"], expected_targets)
        for target in expected_targets:
            entry = manifest["targets"][target]
            asset = release.TARGETS[target]["asset_template"].format(version=version)
            self.assertTrue(release.is_target_pinned(manifest, target), target)
            self.assertEqual(entry["asset"], asset)
            self.assertEqual(entry["download_url"], f"{release.REPOSITORY}/releases/download/{tag}/{asset}")

    def test_incomplete_release_pin_cannot_reuse_unverified_cache(self):
        manifest = {"version": "0.1.0", "targets": {}}
        with tempfile.TemporaryDirectory() as directory:
            cached = Path(directory) / "verge-tapd"
            cached.write_bytes(b"unverified")
            with self.assertRaisesRegex(ValueError, "incomplete"):
                release.fetch_sidecar(manifest, "linux-amd64", output_path=cached, env_override="")

    def test_platform_alias_resolution(self):
        self.assertEqual(release.resolve_target("darwin-amd64"), "x86_64-apple-darwin")
        self.assertEqual(release.resolve_target("darwin-arm64"), "aarch64-apple-darwin")
        self.assertEqual(release.resolve_target("linux-amd64"), "x86_64-unknown-linux-gnu")
        self.assertEqual(release.resolve_target("linux-arm64"), "aarch64-unknown-linux-gnu")
        self.assertEqual(release.resolve_target("windows-amd64"), "x86_64-pc-windows-msvc")
        self.assertEqual(release.resolve_target("windows-arm64"), "aarch64-pc-windows-msvc")
        with patch.object(release.platform, "system", return_value="Windows"), \
                patch.object(release.platform, "machine", return_value="ARM64"):
            self.assertEqual(release.resolve_target(), "aarch64-pc-windows-msvc")
        with self.assertRaises(ValueError):
            release.resolve_target("freebsd-riscv64")

    def test_unreleased_manifest_skips_when_no_local_binary(self):
        manifest = {
            "schema_version": 1,
            "version": "unreleased",
            "release_url": "https://github.com/zzzgydi/verge-tap/releases",
            "targets": {
                "aarch64-apple-darwin": {
                    "asset": "",
                    "download_url": "",
                    "archive_sha256": "",
                    "executable_sha256": "",
                },
                "aarch64-pc-windows-msvc": {
                    "asset": "",
                    "download_url": "",
                    "archive_sha256": "",
                    "executable_sha256": "",
                },
            },
        }
        with tempfile.TemporaryDirectory() as directory:
            for platform_name in ("darwin-arm64", "windows-arm64"):
                result = release.fetch_sidecar(
                    manifest,
                    platform_name,
                    cache_dir=Path(directory) / "cache",
                    env_override="",
                )
                self.assertIsNone(result)

    def test_unreleased_manifest_uses_local_cache_binary(self):
        manifest = {
            "schema_version": 1,
            "version": "unreleased",
            "release_url": "https://github.com/zzzgydi/verge-tap/releases",
            "targets": {
                "aarch64-apple-darwin": {
                    "asset": "",
                    "download_url": "",
                    "archive_sha256": "",
                    "executable_sha256": "",
                }
            },
        }
        with tempfile.TemporaryDirectory() as directory:
            cache = Path(directory) / "cache"
            local_bin = cache / "aarch64-apple-darwin" / "verge-tapd"
            local_bin.parent.mkdir(parents=True, exist_ok=True)
            local_bin.write_bytes(b"local-tapd-binary")

            result = release.fetch_sidecar(
                manifest,
                "darwin-arm64",
                cache_dir=cache,
                env_override="",
            )
            self.assertEqual(result, local_bin)

    def test_env_override_takes_precedence_and_rejects_missing(self):
        manifest = {"schema_version": 1, "version": "unreleased", "targets": {}}
        with tempfile.TemporaryDirectory() as directory:
            custom_bin = Path(directory) / "custom-tapd"
            custom_bin.write_bytes(b"override-tapd")
            self.assertEqual(
                release.fetch_sidecar(manifest, "darwin-arm64", env_override=str(custom_bin)),
                custom_bin,
            )
            with self.assertRaises(ValueError):
                release.fetch_sidecar(
                    manifest,
                    "darwin-arm64",
                    env_override=str(Path(directory) / "missing-tapd"),
                )

    def test_pinned_manifest_downloads_verifies_and_caches_tar_gz_and_zip(self):
        linux_bin = b"linux-tapd-binary"
        linux_tgz = make_tar_gz("verge-tapd", linux_bin)
        win_bin = b"windows-tapd-binary"
        with tempfile.TemporaryDirectory() as directory:
            win_zip_path = Path(directory) / "win.zip"
            with zipfile.ZipFile(win_zip_path, "w") as zf:
                zf.writestr("verge-tapd.exe", win_bin)
            win_zip = win_zip_path.read_bytes()

            manifest = {
                "schema_version": 1,
                "version": "0.1.0",
                "release_url": "https://github.com/zzzgydi/verge-tap/releases/tag/v0.1.0",
                "targets": {
                    "x86_64-unknown-linux-gnu": {
                        "asset": "verge-tapd-0.1.0-linux-amd64.tar.gz",
                        "download_url": "https://github.com/zzzgydi/verge-tap/releases/download/v0.1.0/verge-tapd-0.1.0-linux-amd64.tar.gz",
                        "archive_sha256": hashlib.sha256(linux_tgz).hexdigest(),
                        "executable_sha256": hashlib.sha256(linux_bin).hexdigest(),
                    },
                    "x86_64-pc-windows-msvc": {
                        "asset": "verge-tapd-0.1.0-windows-amd64.zip",
                        "download_url": "https://github.com/zzzgydi/verge-tap/releases/download/v0.1.0/verge-tapd-0.1.0-windows-amd64.zip",
                        "archive_sha256": hashlib.sha256(win_zip).hexdigest(),
                        "executable_sha256": hashlib.sha256(win_bin).hexdigest(),
                    },
                },
            }

            downloads = []

            def fake_run(command, **kwargs):
                url = command[-1]
                downloads.append(url)
                out = Path(command[command.index("--output") + 1])
                out.write_bytes(win_zip if url.endswith(".zip") else linux_tgz)

            cache = Path(directory) / "cache"
            with patch.object(release.subprocess, "run", side_effect=fake_run):
                linux_out = release.fetch_sidecar(
                    manifest, "linux-amd64", cache_dir=cache, env_override=""
                )
                self.assertEqual(linux_out.name, "verge-tapd")
                self.assertEqual(linux_out.read_bytes(), linux_bin)
                linux_cached = release.fetch_sidecar(
                    manifest, "linux-amd64", cache_dir=cache, env_override=""
                )
                self.assertEqual(linux_cached, linux_out)

                win_out = release.fetch_sidecar(
                    manifest, "windows-amd64", cache_dir=cache, env_override=""
                )
                self.assertEqual(win_out.name, "verge-tapd.exe")
                self.assertEqual(win_out.read_bytes(), win_bin)
            self.assertEqual(len(downloads), 2)

    def test_pinned_manifest_rejects_tampered_archive(self):
        manifest = {
            "schema_version": 1,
            "version": "0.1.0",
            "targets": {
                "x86_64-unknown-linux-gnu": {
                    "asset": "verge-tapd-0.1.0-linux-amd64.tar.gz",
                    "download_url": "https://github.com/zzzgydi/verge-tap/releases/download/v0.1.0/verge-tapd-0.1.0-linux-amd64.tar.gz",
                    "archive_sha256": "0" * 64,
                    "executable_sha256": "0" * 64,
                },
            },
        }
        with tempfile.TemporaryDirectory() as directory:
            def fake_run(command, **kwargs):
                Path(command[command.index("--output") + 1]).write_bytes(b"tampered")

            with patch.object(release.subprocess, "run", side_effect=fake_run):
                with self.assertRaises(ValueError):
                    release.fetch_sidecar(
                        manifest,
                        "linux-amd64",
                        output_path=Path(directory) / "verge-tapd",
                        env_override="",
                    )
            self.assertFalse((Path(directory) / "verge-tapd").exists())

    def test_update_manifest_pins_tar_gz_and_zip_targets(self):
        darwin_bin = b"darwin-tapd-exe"
        darwin_tgz = make_tar_gz("verge-tapd", darwin_bin)
        win_bin = b"windows-tapd-exe"
        with tempfile.TemporaryDirectory() as directory:
            win_zip_path = Path(directory) / "win.zip"
            with zipfile.ZipFile(win_zip_path, "w") as zf:
                zf.writestr("verge-tapd.exe", win_bin)
            win_zip = win_zip_path.read_bytes()

            manifest_path = Path(directory) / "manifest.json"
            initial = {
                "schema_version": 1,
                "version": "unreleased",
                "targets": {
                    "aarch64-apple-darwin": {},
                    "x86_64-pc-windows-msvc": {},
                },
            }
            manifest_path.write_text(json.dumps(initial) + "\n")

            digests = {
                "verge-tapd-0.1.0-darwin-arm64.tar.gz": hashlib.sha256(darwin_tgz).hexdigest(),
                "verge-tapd-0.1.0-windows-amd64.zip": hashlib.sha256(win_zip).hexdigest(),
            }

            def fake_digest(_tag, asset):
                return digests[asset]

            def fake_run(command, **kwargs):
                out = Path(command[command.index("--output") + 1])
                out.write_bytes(win_zip if out.name.endswith(".zip") else darwin_tgz)

            with patch.object(release, "upstream_digest", side_effect=fake_digest),                     patch.object(release.subprocess, "run", side_effect=fake_run):
                release.update_manifest(manifest_path, initial, "v0.1.0")

            updated = json.loads(manifest_path.read_text())
            self.assertEqual(updated["version"], "0.1.0")
            self.assertEqual(
                updated["targets"]["aarch64-apple-darwin"]["executable_sha256"],
                hashlib.sha256(darwin_bin).hexdigest(),
            )
            self.assertEqual(
                updated["targets"]["x86_64-pc-windows-msvc"]["executable_sha256"],
                hashlib.sha256(win_bin).hexdigest(),
            )

    def test_default_update_and_cold_fetch_cover_all_repo_targets(self):
        repo_manifest = Path(__file__).resolve().parent.parent / "assets/tap/manifest.json"
        initial = json.loads(repo_manifest.read_text())
        archives = {}
        for target, meta in release.TARGETS.items():
            asset = meta["asset_template"].format(tag="v0.1.0", version="0.1.0")
            pack = make_zip if asset.endswith(".zip") else make_tar_gz
            archives[asset] = pack(meta["executable"], target.encode())

        def digest(_tag, asset):
            return hashlib.sha256(archives[asset]).hexdigest()

        def download(url, dest):
            dest.write_bytes(archives[url.rsplit("/", 1)[-1]])

        with tempfile.TemporaryDirectory() as directory, \
                patch.object(release, "upstream_digest", side_effect=digest), \
                patch.object(release, "download_archive", side_effect=download):
            manifest_path = Path(directory) / "manifest.json"
            manifest_path.write_text(json.dumps(initial))
            release.update_manifest(manifest_path, initial, "v0.1.0")
            updated = json.loads(manifest_path.read_text())
            self.assertEqual(updated["version"], "0.1.0")
            self.assertEqual(set(updated["targets"]), set(release.TARGETS))
            cache = Path(directory) / "cache"
            for target, meta in release.TARGETS.items():
                with self.subTest(target=target):
                    binary = release.fetch_sidecar(updated, target, cache_dir=cache, env_override="")
                    self.assertEqual(binary, cache / target / meta["executable"])
                    self.assertEqual(binary.read_bytes(), target.encode())
            for arch, platform in (("arm64", "aarch64"), ("amd64", "x86_64")):
                target = f"{platform}-pc-windows-msvc"
                entry = updated["targets"][target]
                self.assertEqual(entry["asset"], f"verge-tapd-0.1.0-windows-{arch}.zip")
                self.assertTrue(entry["download_url"].endswith("/v0.1.0/" + entry["asset"]))


if __name__ == "__main__":
    unittest.main()
