import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from scripts import release_assets as release


class ReleaseAssetsTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.source = Path(tmp.name)
        self.destination = self.source / "release-assets"
        for name in (*release.CORE, *release.OPTIONAL):
            (self.source / name).write_bytes(name.encode())
            digest = hashlib.sha256(name.encode()).hexdigest()
            (self.source / f"{name}.sha256").write_text(f"{digest}  {name}\n")

    def test_exact_release_tags(self):
        for version in ("0.2.0", "0.2.0-beta.1", "0.2.0-rc.12"):
            self.assertEqual(release.release_tag(version, ""), f"v{version}")
        for tag in ("v0.2.1", "0.2.0", "v0.2.0-beta.1"):
            with self.assertRaises(ValueError):
                release.release_tag("0.2.0", tag)
        for version in ("0.2.0-dev", "0.2.0-rc.01", "00.2.0", "0.2.0+build"):
            with self.assertRaises(ValueError):
                release.release_tag(version, None)

    def test_core_excludes_optional_and_unknown_files(self):
        (self.source / "beta.json").write_text("unexpected")
        release.collect_core(self.source, self.destination)
        self.assertEqual(len(list(self.destination.iterdir())), 20)
        for arch in release.ARCHES:
            for suffix in ("dmg", "zip"):
                release.verified_pair(self.destination, f"Verge-macos-{arch}.{suffix}")
        self.assertFalse((self.destination / "beta.json").exists())

    def test_required_installer_missing(self):
        name = "Verge-windows-arm64-setup.exe"
        (self.source / name).unlink()
        with self.assertRaisesRegex(ValueError, name):
            release.collect_core(self.source, self.destination)

    def test_required_archive_wrong_checksum_filename(self):
        name = "Verge-linux-arm64.tar.gz"
        checksum = self.source / (name + ".sha256")
        checksum.write_text(checksum.read_text().replace(name, "other.tar.gz"))
        with self.assertRaisesRegex(ValueError, name):
            release.collect_core(self.source, self.destination)

    def test_optional_failures_do_not_poison_manifest(self):
        release.collect_core(self.source, self.destination)
        broken, missing, partial, failed, *valid = release.OPTIONAL
        (self.source / broken).write_bytes(b"corrupt")
        (self.source / f"{missing}.sha256").unlink()
        names = {artifact: name for name, artifact in release.OPTIONAL.items()}
        downloaded = []
        uploaded = []

        def download(args, **kwargs):
            self.assertEqual(args[:5], ["gh", "run", "download", "9001", "--name"])
            name = names[args[5]]
            downloaded.append(name)
            if name == failed:
                raise subprocess.CalledProcessError(1, args)
            for filename in (name, f"{name}.sha256"):
                if (self.source / filename).exists():
                    shutil.copy(self.source / filename, args[-1])

        def upload(draft, path):
            self.assertEqual(draft, 123)
            if path.name == f"{partial}.sha256":
                raise OSError("checksum upload failed")
            uploaded.append(path.name)

        with (
            patch.object(subprocess, "run", side_effect=download),
            patch.object(release, "upload", side_effect=upload),
            patch.object(release, "discard_pair") as discard,
            patch.dict(os.environ, GITHUB_STEP_SUMMARY=str(self.source / "summary")),
            contextlib.redirect_stdout(io.StringIO()) as output,
        ):
            release.attach_optional(123, "9001", self.destination)
        discard.assert_called_once_with(123, partial)
        self.assertEqual(downloaded, list(release.OPTIONAL))
        self.assertIn(partial, uploaded)
        for name in (broken, missing, partial, failed):
            self.assertIn(name, output.getvalue())
            self.assertIn(name, (self.source / "summary").read_text())
        expected = {f"{name}{ext}" for name in (*release.CORE, *valid) for ext in ("", ".sha256")}
        self.assertEqual({path.name for path in self.destination.iterdir()}, expected)

    def test_discard_only_failed_pair_from_this_draft(self):
        name = "Verge-linux-arm64.deb"
        items = [
            {"id": 17, "name": name}, {"id": 18, "name": name + ".sha256"},
            {"id": 19, "name": "Verge-linux-x86_64.deb"},
            {"id": 20, "name": "Verge-linux-arm64.tar.gz"},
        ]
        with (
            patch.object(subprocess, "check_output", return_value=json.dumps(items)) as query,
            patch.object(subprocess, "run") as delete,
        ):
            release.discard_pair(123, name)
        self.assertIn("/releases/123/assets?", query.call_args.args[0][-1])
        self.assertEqual([c.args[0][-1].split("/")[-1] for c in delete.call_args_list], ["17", "18"])
        self.assertTrue(all("DELETE" in c.args[0] for c in delete.call_args_list))

    def test_upload_rejects_incomplete_response(self):
        path = self.source / release.CORE[0]
        with (
            patch.dict(os.environ, GITHUB_REPOSITORY="example/verge"),
            patch.object(subprocess, "check_output", return_value=b'{"state":"starter"}') as api,
        ):
            with self.assertRaisesRegex(ValueError, "Upload incomplete"):
                release.upload(123, path)
        self.assertIn("/example/verge/releases/123/assets?", api.call_args.args[0][2])
