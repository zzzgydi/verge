"""Select CI platforms using the complete push or pull request diff."""

import json
import os
from pathlib import Path
import subprocess


def mac_path(path):
    name = Path(path).name
    if name.endswith(".ps1") or "linux" in name or "windows" in name:
        return False
    return (
        path.startswith((
            ".cargo/", "apps/verge/macos/", "apps/verge/scripts/", "apps/verge/src/platform/",
            "apps/verge-helper/", "crates/verge-helper-protocol/", "assets/dmg/",
            "assets/mihomo/", "assets/tap/", "scripts/",
        ))
        or path in {".github/workflows/ci.yml", ".github/workflows/release.yml"}
        or name in {"Cargo.toml", "Cargo.lock", "build.rs", "rust-toolchain.toml", "Makefile"}
        or path.endswith((".icns", ".plist", ".entitlements", ".swift", ".m", ".mm"))
        or name.startswith("mac_")
        or "macos" in path
        or "darwin" in path
    )


def touches_apple_code(base, head, paths):
    # Shared modules can include Apple-only branches. Check both revisions so
    # removing the last platform guard also requests a native build.
    rust = [path for path in paths if path.endswith(".rs")]
    if not rust:
        return False
    result = subprocess.run([
        "git", "--literal-pathspecs", "grep", "-qE",
        '"macos"|"apple"|macOS|apple-darwin|objc2|AppKit|CoreFoundation',
        base, head, "--", *rust,
    ])
    if result.returncode == 1:  # git grep found no matches
        return False
    result.check_returncode()
    return True


def select_scope(event, payload):
    if event == "workflow_dispatch":
        return "full"
    if event == "pull_request":
        pr = payload["pull_request"]
        head = pr["head"]["sha"]
        base = subprocess.check_output(
            ["git", "merge-base", pr["base"]["sha"], head], text=True
        ).strip()
    else:
        base, head = payload["before"], payload["after"]
        # New branches and force pushes may have no reachable previous commit.
        if subprocess.run(["git", "cat-file", "-e", base], stderr=subprocess.DEVNULL).returncode:
            return "full"

    names = subprocess.check_output(["git", "diff", "--name-only", "--no-renames", "-z", base, head])
    # Nix files are built and tested by .github/workflows/nix.yml.
    paths = [
        path for path in os.fsdecode(names).split("\0")
        if path and not path.startswith(("docs/", "site/", "skills/", "nix/")) and not path.endswith(".md")
        and path not in {
            ".envrc", "flake.nix", "flake.lock",
            ".github/workflows/nix.yml", ".github/workflows/flake-lock.yml",
        }
    ]
    if not paths:
        return "docs"
    if event == "push" and payload["ref"] == "refs/heads/main":
        return "full"
    if any(map(mac_path, paths)) or touches_apple_code(base, head, paths):
        return "full"
    return "desktop"


if __name__ == "__main__":
    payload = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    scope = select_scope(os.environ["GITHUB_EVENT_NAME"], payload)
    print(f"CI scope: {scope}")
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        print(f"scope={scope}", file=output)
