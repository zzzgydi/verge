import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey


SCRIPT = Path(__file__).with_name("sign-update.py")
MAC = "Verge-macos-arm64.zip"


class SignUpdateTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name)
        self.key = Ed25519PrivateKey.generate()
        seed = self.key.private_bytes(
            serialization.Encoding.Raw,
            serialization.PrivateFormat.Raw,
            serialization.NoEncryption(),
        )
        public = self.key.public_key().public_bytes(
            serialization.Encoding.Raw, serialization.PublicFormat.Raw
        )
        self.keys = {
            "VERGE_UPDATE_PRIVATE_KEY": base64.b64encode(seed).decode(),
            "VERGE_UPDATE_PUBLIC_KEY": base64.b64encode(public).decode(),
        }

    def invoke(self, tag, success=True):
        result = subprocess.run(
            [sys.executable, str(SCRIPT), "--dir", str(self.directory), "--tag", tag],
            env={**os.environ, **self.keys},
            capture_output=True,
            text=True,
        )
        private_key = self.keys["VERGE_UPDATE_PRIVATE_KEY"]
        if private_key and private_key in result.stdout + result.stderr:
            self.fail("signer printed the private key")
        if success:
            self.assertEqual(result.returncode, 0, result.stderr)
        else:
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse(list(self.directory.glob("*.json*")))

    def test_signs_final_assets_for_each_channel(self):
        names = [MAC, "Verge-windows-arm64-setup.exe", "Verge-linux-x86_64.tar.gz"]
        for name in names:
            (self.directory / name).write_bytes(name.encode())
            (self.directory / (name + ".sha256")).write_text("ignored")
        for version, channel in (
            ("0.2.0", "stable"),
            ("0.3.0-beta.10", "beta"),
            ("0.3.0-rc.1", "beta"),
        ):
            with self.subTest(version=version):
                self.invoke("v" + version)
                data = (self.directory / f"{channel}.json").read_bytes()
                signature = base64.b64decode((self.directory / f"{channel}.json.sig").read_bytes())
                self.key.public_key().verify(signature, data)
                with self.assertRaises(InvalidSignature):
                    self.key.public_key().verify(signature, data.rstrip())
                manifest = json.loads(data)
                self.assertEqual(manifest["schema_version"], 1)
                self.assertEqual(manifest["version"], version)
                self.assertEqual(manifest["channel"], channel)
                self.assertEqual([asset["name"] for asset in manifest["assets"]], sorted(names))
                for asset in manifest["assets"]:
                    name = asset["name"]
                    self.assertEqual(asset["size"], len(name))
                    self.assertEqual(asset["sha256"], hashlib.sha256(name.encode()).hexdigest())
                    self.assertEqual(
                        asset["url"],
                        f"https://github.com/zzzgydi/verge/releases/download/v{version}/{name}",
                    )

    def test_rejects_bad_tags(self):
        (self.directory / MAC).write_bytes(b"package")
        for tag in ("v01.0.0", "1.0.0", "v1.0.0-alpha.1", "v1.0.0-rc.01", "v1.0.0+build"):
            with self.subTest(tag=tag):
                self.invoke(tag, success=False)

    def test_rejects_invalid_or_mismatched_keys(self):
        (self.directory / MAC).write_bytes(b"package")
        seed = self.keys["VERGE_UPDATE_PRIVATE_KEY"]
        for bad_value in (
            "",
            "bad-key",
            base64.b64encode(b"short").decode(),
            self.keys["VERGE_UPDATE_PUBLIC_KEY"],
        ):
            self.keys["VERGE_UPDATE_PRIVATE_KEY"] = bad_value
            self.invoke("v1.0.0", success=False)
        self.keys["VERGE_UPDATE_PRIVATE_KEY"] = seed
        # Nonzero trailing padding bits decode in Python but fail in the client.
        key = self.keys["VERGE_UPDATE_PUBLIC_KEY"]
        alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
        self.keys["VERGE_UPDATE_PUBLIC_KEY"] = key[:-2] + alphabet[alphabet.index(key[-2])+1] + "="
        self.invoke("v1.0.0", success=False)
        self.keys["VERGE_UPDATE_PUBLIC_KEY"] = ""
        self.invoke("v1.0.0", success=False)

    def test_rejects_missing_empty_and_unknown_packages(self):
        self.invoke("v1.0.0", success=False)
        (self.directory / MAC).touch()
        self.invoke("v1.0.0", success=False)
        (self.directory / MAC).write_bytes(b"package")
        (self.directory / "Verge-unexpected.zip").write_bytes(b"unknown")
        self.invoke("v1.0.0", success=False)


if __name__ == "__main__":
    unittest.main()
