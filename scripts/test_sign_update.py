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
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA65PrivateKey


SCRIPT = Path(__file__).with_name("sign-update.py")
MAC = "Verge-macos-arm64.zip"
SEED = "VERGE_UPDATE_MLDSA65_PRIVATE_SEED"
PUBLIC = "VERGE_UPDATE_MLDSA65_PUBLIC_KEY"


class SignUpdateTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name)
        self.key = MLDSA65PrivateKey.generate()
        self.keys = {
            SEED: base64.b64encode(self.key.private_bytes_raw()).decode(),
            PUBLIC: base64.b64encode(self.key.public_key().public_bytes_raw()).decode(),
        }

    def invoke(self, tag, *, success=True, keys=None):
        # Never inherit a developer's or release runner's signing environment.
        env = dict(self.keys if keys is None else keys)
        if os.name == "nt":
            env["SystemRoot"] = os.environ["SystemRoot"]
        result = subprocess.run(
            [sys.executable, "-B", str(SCRIPT), "--dir", str(self.directory), "--tag", tag],
            env=env,
            capture_output=True,
            text=True,
        )
        for name in (SEED, "VERGE_UPDATE_PRIVATE_KEY"):
            if env.get(name) and env[name] in result.stdout + result.stderr:
                self.fail("signer printed the private key")
        if success:
            self.assertEqual(result.returncode, 0, result.stderr)
        else:
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse(list(self.directory.glob("*.json*")))
        return result.stderr

    def test_signs_final_assets_for_each_channel(self):
        names = [
            MAC, "Verge-macos-arm64.dmg", "Verge-macos-x86_64.zip", "Verge-macos-x86_64.dmg",
            "Verge-windows-arm64-setup.exe", "Verge-linux-x86_64.tar.gz",
        ]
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
                self.assertTrue(data.endswith(b"\n"))
                encoded = (self.directory / f"{channel}.json.sig").read_bytes()
                signature = base64.b64decode(encoded.removesuffix(b"\n"), validate=True)
                self.assertEqual(len(signature), 3309)
                self.assertEqual(encoded, base64.b64encode(signature) + b"\n")
                self.key.public_key().verify(signature, data)
                with self.assertRaises(InvalidSignature):
                    self.key.public_key().verify(signature, data[:-1])
                with self.assertRaises(InvalidSignature):
                    self.key.public_key().verify(signature, data, context=b"unexpected")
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

    def test_rejects_missing_malformed_and_noncanonical_keys(self):
        (self.directory / MAC).write_bytes(b"package")
        alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
        for name, size in ((SEED, 32), (PUBLIC, 1952)):
            key = self.keys[name]
            # Both encodings end in one '='. Flip an unused padding bit.
            padded = key[:-2] + alphabet[alphabet.index(key[-2]) + 1] + "="
            for case, value in (
                ("empty", ""),
                ("invalid", "bad-key"),
                ("short", base64.b64encode(bytes(size - 1)).decode()),
                ("long", base64.b64encode(bytes(size + 1)).decode()),
                ("padding", padded),
            ):
                with self.subTest(name=name, case=case):
                    error = self.invoke("v1.0.0", success=False, keys={**self.keys, name: value})
                    self.assertIn(name, error)

    def test_rejects_old_ed25519_keys_and_mismatched_seeds(self):
        (self.directory / MAC).write_bytes(b"package")
        old = Ed25519PrivateKey.generate()
        old_seed = base64.b64encode(old.private_bytes_raw()).decode()
        old_public = base64.b64encode(old.public_key().public_bytes_raw()).decode()
        legacy = {"VERGE_UPDATE_PRIVATE_KEY": old_seed, "VERGE_UPDATE_PUBLIC_KEY": old_public}
        self.assertIn(SEED, self.invoke("v1.0.0", success=False, keys=legacy))
        wrong_public = {**self.keys, PUBLIC: old_public}
        self.assertIn("1952 bytes", self.invoke("v1.0.0", success=False, keys=wrong_public))
        # An Ed25519 seed also has 32 bytes. Only the public key check catches a mix-up.
        other = MLDSA65PrivateKey.generate()
        for seed in (old_seed, base64.b64encode(other.private_bytes_raw()).decode()):
            error = self.invoke("v1.0.0", success=False, keys={**self.keys, SEED: seed})
            self.assertIn("does not match", error)

    def test_rejects_missing_empty_and_unknown_packages(self):
        self.invoke("v1.0.0", success=False)
        (self.directory / MAC).touch()
        self.invoke("v1.0.0", success=False)
        (self.directory / MAC).write_bytes(b"package")
        (self.directory / "Verge-unexpected.zip").write_bytes(b"unknown")
        self.invoke("v1.0.0", success=False)


if __name__ == "__main__":
    unittest.main()
