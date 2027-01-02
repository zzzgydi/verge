import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from scripts import ci_scope


class ScopeTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(directory.name)
        subprocess.run(["git", "init", "-q"], check=True)
        self.base = self.tree("README.md")

    def tree(self, path, content=""):
        file = Path(path)
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(content)
        subprocess.run(["git", "add", "-A"], check=True)
        return subprocess.check_output(["git", "write-tree"], text=True).strip()

    def scope(self, head, branch="v2"):
        return ci_scope.select_scope("push", {
            "before": self.base, "after": head, "ref": f"refs/heads/{branch}",
        })

    def test_docs_and_platforms(self):
        self.tree("docs/guide.md")
        self.assertEqual(self.scope(self.tree("site/src/index.astro"), "main"), "docs")
        head = self.tree("apps/verge/src/config.rs", "fn parse() {}")
        self.assertEqual(self.scope(head), "desktop")
        self.assertEqual(self.scope(head, "main"), "full")
        self.assertEqual(self.scope(self.tree("scripts/test-windows-setup.ps1")), "desktop")
        self.assertEqual(self.scope(self.tree("apps/verge/src/platform/tray.rs")), "full")

    def test_nix_changes_skip_native_builds(self):
        self.tree("flake.lock")
        self.assertEqual(self.scope(self.tree("nix/package.nix"), "main"), "docs")
        self.assertEqual(self.scope(self.tree("apps/verge/src/config.rs", "fn parse() {}")), "desktop")

    def test_shared_code_and_removed_guards(self):
        module = "apps/verge/src/daemon.rs"
        head = self.tree(module, '#[cfg(target_os = "macos")] fn test() {}')
        self.assertEqual(self.scope(head), "full")
        self.base = head
        self.assertEqual(self.scope(self.tree(module, "fn test() {}")), "full")

    def test_moving_mac_file_into_docs(self):
        self.base = self.tree("scripts/dmg.py")
        Path("scripts/dmg.py").rename("example.md")
        self.assertEqual(self.scope(self.tree("example.md")), "full")

    def test_manual_and_missing_base(self):
        self.assertEqual(ci_scope.select_scope("workflow_dispatch", {}), "full")
        self.base = "0" * 40
        self.assertEqual(self.scope(self.tree("README.md")), "full")
