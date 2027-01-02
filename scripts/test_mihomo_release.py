#!/usr/bin/env python3
import importlib.util
import gzip
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile


SCRIPT = Path(__file__).with_name("mihomo-release.py")
spec = importlib.util.spec_from_file_location("mihomo_release", SCRIPT)
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)


class ReleaseTests(unittest.TestCase):
    def test_latest_release_rejects_unexpected_redirect(self):
        with patch.object(release, "curl", return_value="https://example.org/v1.19.32"):
            with self.assertRaises(ValueError):
                release.latest_release()

    def test_latest_release_accepts_stable_tag(self):
        url = "https://github.com/MetaCubeX/mihomo/releases/tag/v1.19.32"
        with patch.object(release, "curl", return_value=url):
            self.assertEqual(release.latest_release(), "v1.19.32")

    def test_asset_digest_requires_exact_asset(self):
        html = ('<clipboard-copy aria-label="Copy to clipboard digest for other.gz" '
                'value="sha256:' + '0' * 64 + '"></clipboard-copy>'
                '<clipboard-copy aria-label="Copy to clipboard digest for mihomo.gz" '
                'value="sha256:' + 'a' * 64 + '"></clipboard-copy>')
        with patch.object(release, "curl", return_value=html):
            self.assertEqual(release.upstream_digest("v1.19.32", "mihomo.gz"), 'a' * 64)
            with self.assertRaises(ValueError):
                release.upstream_digest("v1.19.32", "missing.gz")

    def test_numeric_version_comparison(self):
        self.assertGreater(release.version_parts("v1.19.32"), release.version_parts("v1.19.9"))
        with self.assertRaises(ValueError):
            release.version_parts("v1.19.32-alpha")

    def test_failed_digest_does_not_change_manifest(self):
        with tempfile.TemporaryDirectory() as directory:
            manifest = Path(directory) / "manifest.json"
            manifest.write_text('{"version": "1.19.26"}\n')
            with patch.object(release, "upstream_digest", side_effect=ValueError("missing asset")):
                with self.assertRaises(ValueError):
                    release.update_manifest(manifest, {"version": "1.19.26"}, "v1.19.32")
            self.assertEqual(manifest.read_text(), '{"version": "1.19.26"}\n')

    def test_verified_archive_updates_pin(self):
        binary = b"test executable"
        archive = gzip.compress(binary)
        with tempfile.TemporaryDirectory() as directory:
            manifest = Path(directory) / "manifest.json"
            manifest.write_text('{"schema_version": 1, "version": "1.19.26", "targets": {}}\n')

            def fake_run(command, **kwargs):
                Path(command[command.index("--output") + 1]).write_bytes(archive)

            with patch.object(release, "upstream_digest", return_value=hashlib.sha256(archive).hexdigest()), \
                    patch.object(release.subprocess, "run", side_effect=fake_run):
                release.update_manifest(manifest, json.loads(manifest.read_text()), "v1.19.32")
            updated = json.loads(manifest.read_text())
            self.assertEqual(updated["version"], "1.19.32")
            self.assertEqual(updated["targets"][release.TARGET]["executable_sha256"],
                             hashlib.sha256(binary).hexdigest())

    def test_repo_manifest_has_valid_multi_platform_targets(self):
        manifest_path = Path(__file__).resolve().parent.parent / "assets/mihomo/manifest.json"
        manifest = json.loads(manifest_path.read_text())
        self.assertEqual(manifest["schema_version"], 1)
        self.assertEqual(manifest["version"], "1.19.36")
        for target in (
            "aarch64-apple-darwin",
            "x86_64-apple-darwin",
            "x86_64-unknown-linux-gnu",
            "aarch64-unknown-linux-gnu",
            "x86_64-pc-windows-msvc",
            "aarch64-pc-windows-msvc",
        ):
            entry = manifest["targets"][target]
            self.assertTrue(entry["download_url"].startswith(
                "https://github.com/MetaCubeX/mihomo/releases/download/v1.19.36/"
            ))
            self.assertEqual(len(entry["archive_sha256"]), 64)
            self.assertEqual(len(entry["executable_sha256"]), 64)
            self.assertNotEqual(entry["archive_sha256"], entry["executable_sha256"])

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
        self.assertEqual(release.resolve_target("x86_64-pc-windows-msvc"), "x86_64-pc-windows-msvc")
        with self.assertRaises(ValueError):
            release.resolve_target("solaris-sparc")

    def test_fetch_sidecar_supports_gzip_and_zip_and_reuses_cache(self):
        linux_bin = b"linux-mihomo-binary"
        linux_gz = gzip.compress(linux_bin)
        win_bin = b"windows-mihomo-binary"
        with tempfile.TemporaryDirectory() as directory:
            win_zip_path = Path(directory) / "win.zip"
            with zipfile.ZipFile(win_zip_path, "w") as zf:
                zf.writestr("mihomo-windows-amd64.exe", win_bin)
            win_zip = win_zip_path.read_bytes()

            manifest = {
                "schema_version": 1,
                "version": "1.19.36",
                "release_url": "https://github.com/MetaCubeX/mihomo/releases/tag/v1.19.36",
                "targets": {
                    "x86_64-unknown-linux-gnu": {
                        "asset": "mihomo-linux-amd64-v1.19.36.gz",
                        "download_url": "https://github.com/MetaCubeX/mihomo/releases/download/v1.19.36/mihomo-linux-amd64-v1.19.36.gz",
                        "archive_sha256": hashlib.sha256(linux_gz).hexdigest(),
                        "executable_sha256": hashlib.sha256(linux_bin).hexdigest(),
                    },
                    "x86_64-pc-windows-msvc": {
                        "asset": "mihomo-windows-amd64-v1.19.36.zip",
                        "download_url": "https://github.com/MetaCubeX/mihomo/releases/download/v1.19.36/mihomo-windows-amd64-v1.19.36.zip",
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
                out.write_bytes(win_zip if url.endswith(".zip") else linux_gz)

            cache = Path(directory) / "cache"
            with patch.object(release.subprocess, "run", side_effect=fake_run):
                linux_out = release.fetch_sidecar(manifest, "linux-amd64", cache_dir=cache)
                self.assertEqual(linux_out.name, "verge-mihomo")
                self.assertEqual(linux_out.read_bytes(), linux_bin)
                # Second call hits cache without re-downloading.
                linux_cached = release.fetch_sidecar(manifest, "linux-amd64", cache_dir=cache)
                self.assertEqual(linux_cached, linux_out)

                win_out = release.fetch_sidecar(manifest, "windows-amd64", cache_dir=cache)
                self.assertEqual(win_out.name, "verge-mihomo.exe")
                self.assertEqual(win_out.read_bytes(), win_bin)
            self.assertEqual(len(downloads), 2)

    def test_fetch_sidecar_rejects_bad_archive_digest(self):
        manifest = {
            "schema_version": 1,
            "version": "1.19.36",
            "targets": {
                "x86_64-unknown-linux-gnu": {
                    "asset": "mihomo-linux-amd64-v1.19.36.gz",
                    "download_url": "https://github.com/MetaCubeX/mihomo/releases/download/v1.19.36/mihomo-linux-amd64-v1.19.36.gz",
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
                        output_path=Path(directory) / "verge-mihomo",
                    )
            self.assertFalse((Path(directory) / "verge-mihomo").exists())

    def test_update_manifest_updates_multiple_targets(self):
        darwin_bin = b"darwin-exe"
        darwin_gz = gzip.compress(darwin_bin)
        win_bin = b"windows-exe"
        with tempfile.TemporaryDirectory() as directory:
            win_zip_path = Path(directory) / "win.zip"
            with zipfile.ZipFile(win_zip_path, "w") as zf:
                zf.writestr("mihomo-windows-amd64.exe", win_bin)
            win_zip = win_zip_path.read_bytes()

            manifest = Path(directory) / "manifest.json"
            initial = {
                "schema_version": 1,
                "version": "1.19.35",
                "targets": {
                    "aarch64-apple-darwin": {},
                    "x86_64-pc-windows-msvc": {},
                },
            }
            manifest.write_text(json.dumps(initial) + "\n")

            digests = {
                "mihomo-darwin-arm64-v1.19.36.gz": hashlib.sha256(darwin_gz).hexdigest(),
                "mihomo-windows-amd64-v1.19.36.zip": hashlib.sha256(win_zip).hexdigest(),
            }

            def fake_digest(_tag, asset):
                return digests[asset]

            def fake_run(command, **kwargs):
                out = Path(command[command.index("--output") + 1])
                out.write_bytes(win_zip if out.name.endswith(".zip") else darwin_gz)

            with patch.object(release, "upstream_digest", side_effect=fake_digest), \
                    patch.object(release.subprocess, "run", side_effect=fake_run):
                release.update_manifest(manifest, initial, "v1.19.36")

            updated = json.loads(manifest.read_text())
            self.assertEqual(updated["version"], "1.19.36")
            self.assertEqual(
                updated["targets"]["aarch64-apple-darwin"]["executable_sha256"],
                hashlib.sha256(darwin_bin).hexdigest(),
            )
            self.assertEqual(
                updated["targets"]["x86_64-pc-windows-msvc"]["executable_sha256"],
                hashlib.sha256(win_bin).hexdigest(),
            )


if __name__ == "__main__":
    unittest.main()
