"""Verify core downloads and attach packages to the draft created by this run."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import tomllib


ARCHES = ("x86_64", "arm64")
CORE = (
    *(f"Verge-macos-{arch}.{ext}" for arch in ARCHES for ext in ("dmg", "zip")),
    *(f"Verge-windows-{arch}{suffix}" for arch in ARCHES for suffix in (".zip", "-setup.exe")),
    *(f"Verge-linux-{arch}.tar.gz" for arch in ARCHES),
)
OPTIONAL = {
    f"Verge-linux-{arch}.{suffix}": f"verge-linux-{arch}-{kind}"
    for arch in ARCHES
    for kind, suffix in (("deb", "deb"), ("rpm", "rpm"), ("AppImage", "AppImage"), ("arch", "pkg.tar.zst"))
}
DESTINATION = Path("release-assets")


def release_tag(version, requested):
    tag = requested or f"v{version}"
    number = r"(?:0|[1-9][0-9]*)"
    if not re.fullmatch(rf"v{number}\.{number}\.{number}(?:-(?:beta|rc)\.{number})?", tag):
        raise ValueError(f"Unsupported release tag {tag!r}")
    if tag != f"v{version}":
        raise ValueError(f"Tag {tag} does not match Cargo version {version}")
    return tag


def verified_pair(source, name):
    asset = source / name
    checksum = source / f"{name}.sha256"
    for path in (asset, checksum):
        if path.is_symlink() or not path.is_file() or not path.stat().st_size:
            raise ValueError(f"Missing or invalid file: {path.name}")
    with asset.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    if checksum.read_text(encoding="ascii").strip() != f"{digest}  {name}":
        raise ValueError(f"Invalid SHA-256 or filename: {name}")
    return asset, checksum


def collect_core(source, destination):
    destination.mkdir()
    for name in CORE:
        for path in verified_pair(source, name):
            path.rename(destination / path.name)


def upload(draft, path):
    # Use the draft ID for all writes. Never overwrite assets on another release.
    url = f"https://uploads.github.com/repos/{os.environ['GITHUB_REPOSITORY']}/releases/{draft}/assets"
    response = subprocess.check_output([
        "gh", "api", f"{url}?name={path.name}", "--method", "POST",
        "-H", "Content-Type: application/octet-stream", "--input", str(path),
    ], timeout=300)
    asset = json.loads(response)
    if (asset.get("state"), asset.get("name"), asset.get("size")) != (
        "uploaded", path.name, path.stat().st_size
    ):
        raise ValueError(f"Upload incomplete: {path.name}")


def discard_pair(draft, name):
    # A failed upload can leave a starter asset even if no ID was returned.
    releases = "repos/{owner}/{repo}/releases"
    assets = json.loads(subprocess.check_output([
        "gh", "api", f"{releases}/{draft}/assets?per_page=100",
    ], timeout=60))
    for item in assets:
        if item["name"] in (name, f"{name}.sha256"):
            try:
                subprocess.run([
                    "gh", "api", "--method", "DELETE", f"{releases}/assets/{item['id']}",
                ], check=True, timeout=60)
            except (OSError, subprocess.SubprocessError) as error:
                warn(f"Could not remove {item['name']} from draft {draft}: {error}")


def warn(message):
    print(f"::warning::{message}")
    if summary := os.getenv("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as stream:
            print(f"- {message}", file=stream)


def attach_optional(draft, run_id, destination):
    for name, artifact in OPTIONAL.items():
        uploading = False
        try:
            with tempfile.TemporaryDirectory(dir=destination.parent) as directory:
                subprocess.run([
                    "gh", "run", "download", run_id, "--name", artifact, "--dir", directory,
                ], check=True, timeout=180)
                pair = verified_pair(Path(directory), name)
                uploading = True
                for path in pair:
                    upload(draft, path)
                # Only successful pairs become visible to the signer.
                for path in pair:
                    path.rename(destination / path.name)
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            warn(f"Skipping optional asset {name}: {error}")
            if uploading:
                for filename in (name, f"{name}.sha256"):
                    (destination / filename).unlink(missing_ok=True)
                try:
                    discard_pair(draft, name)
                except (OSError, ValueError, subprocess.SubprocessError) as cleanup_error:
                    warn(f"Check draft {draft} for incomplete {name} uploads: {cleanup_error}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--collect-core", type=Path, metavar="SOURCE")
    mode.add_argument("--attach-packages", type=int, metavar="DRAFT_ID")
    mode.add_argument("--attach-manifest", type=int, metavar="DRAFT_ID")
    args = parser.parse_args()
    if args.collect_core:
        collect_core(args.collect_core, DESTINATION)
    elif args.attach_packages:
        for name in CORE:
            for path in verified_pair(DESTINATION, name):
                upload(args.attach_packages, path)
        attach_optional(args.attach_packages, os.environ["GITHUB_RUN_ID"], DESTINATION)
    elif args.attach_manifest:
        channel = os.environ["CHANNEL"]
        for suffix in ("json.sig", "json"):
            path = DESTINATION / f"{channel}.{suffix}"
            if not path.stat().st_size:
                raise ValueError(f"Empty manifest file: {path.name}")
            upload(args.attach_manifest, path)
    else:
        with Path("apps/verge/Cargo.toml").open("rb") as cargo:
            version = tomllib.load(cargo)["package"]["version"]
        requested = os.getenv("GITHUB_REF_NAME") if os.getenv("GITHUB_REF_TYPE") == "tag" else os.getenv("INPUT_TAG")
        tag = release_tag(version, requested)
        print(f"tag={tag}")
        print("channel=beta" if "-" in tag else "channel=stable")
