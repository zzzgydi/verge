#!/usr/bin/env python3
"""Check, fetch, or advance the pinned multi-platform verge-tapd sidecar release."""

import argparse
import gzip
from html.parser import HTMLParser
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile


REPOSITORY = "https://github.com/zzzgydi/verge-tap"
TARGET = "aarch64-apple-darwin"
MAX_EXECUTABLE_SIZE = 128 * 1024 * 1024
VERSION_RE = re.compile(r"v(\d+)\.(\d+)\.(\d+)")
SHA256_RE = re.compile(r"sha256:([0-9a-f]{64})\Z")
HEX64_RE = re.compile(r"[0-9a-f]{64}\Z")

TARGETS = {
    "aarch64-apple-darwin": {
        "platform": "darwin-arm64",
        "asset_template": "verge-tapd-{version}-darwin-arm64.tar.gz",
        "executable": "verge-tapd",
    },
    "x86_64-apple-darwin": {
        "platform": "darwin-amd64",
        "asset_template": "verge-tapd-{version}-darwin-amd64.tar.gz",
        "executable": "verge-tapd",
    },
    "x86_64-unknown-linux-gnu": {
        "platform": "linux-amd64",
        "asset_template": "verge-tapd-{version}-linux-amd64.tar.gz",
        "executable": "verge-tapd",
    },
    "aarch64-unknown-linux-gnu": {
        "platform": "linux-arm64",
        "asset_template": "verge-tapd-{version}-linux-arm64.tar.gz",
        "executable": "verge-tapd",
    },
    "x86_64-pc-windows-msvc": {
        "platform": "windows-amd64",
        "asset_template": "verge-tapd-{version}-windows-amd64.zip",
        "executable": "verge-tapd.exe",
    },
    "aarch64-pc-windows-msvc": {
        "platform": "windows-arm64",
        "asset_template": "verge-tapd-{version}-windows-arm64.zip",
        "executable": "verge-tapd.exe",
    },
}

PLATFORM_TO_TARGET = {
    info["platform"]: target for target, info in TARGETS.items()
}


def resolve_target(platform_or_target=None):
    if platform_or_target:
        if platform_or_target in TARGETS:
            return platform_or_target
        if platform_or_target in PLATFORM_TO_TARGET:
            return PLATFORM_TO_TARGET[platform_or_target]
        raise ValueError(f"unsupported verge-tapd platform: {platform_or_target}")

    system = platform.system().lower()
    machine = platform.machine().lower()
    if system == "darwin" and machine in ("arm64", "aarch64"):
        return "aarch64-apple-darwin"
    if system == "darwin" and machine in ("x86_64", "amd64"):
        return "x86_64-apple-darwin"
    if system == "linux" and machine in ("x86_64", "amd64"):
        return "x86_64-unknown-linux-gnu"
    if system == "linux" and machine in ("aarch64", "arm64"):
        return "aarch64-unknown-linux-gnu"
    if system == "windows" and machine in ("amd64", "x86_64"):
        return "x86_64-pc-windows-msvc"
    if system == "windows" and machine in ("arm64", "aarch64"):
        return "aarch64-pc-windows-msvc"
    raise ValueError(f"unsupported host platform: {platform.system()} {platform.machine()}")


def curl(*args):
    return subprocess.check_output(
        ["curl", "--fail", "--silent", "--show-error", "--location",
         "--connect-timeout", "10", "--max-time", "30", *args],
        stderr=subprocess.PIPE,
    ).decode("utf-8").strip()


def latest_release():
    url = curl("--output", "/dev/null", "--write-out", "%{url_effective}",
               f"{REPOSITORY}/releases/latest")
    match = re.fullmatch(rf"{re.escape(REPOSITORY)}/releases/tag/(v\d+\.\d+\.\d+)", url)
    if not match:
        raise ValueError(f"unexpected latest release URL: {url}")
    return match.group(1)


def version_parts(version):
    match = VERSION_RE.fullmatch(version)
    if not match:
        raise ValueError(f"unsupported verge-tapd version: {version}")
    return tuple(map(int, match.groups()))


def is_target_pinned(manifest, target):
    version = str(manifest.get("version") or "").strip()
    if not version or version.lower() == "unreleased":
        return False
    entry = (manifest.get("targets") or {}).get(target)
    if not isinstance(entry, dict):
        return False
    asset = str(entry.get("asset") or "").strip()
    download_url = str(entry.get("download_url") or "").strip()
    archive_sha256 = str(entry.get("archive_sha256") or "").strip().lower()
    executable_sha256 = str(entry.get("executable_sha256") or "").strip().lower()
    return bool(
        asset
        and download_url
        and HEX64_RE.fullmatch(archive_sha256)
        and HEX64_RE.fullmatch(executable_sha256)
    )


class AssetDigestParser(HTMLParser):
    def __init__(self, asset):
        super().__init__()
        self.asset = asset
        self.digests = []

    def handle_starttag(self, tag, attrs):
        if tag != "clipboard-copy":
            return
        attrs = dict(attrs)
        if attrs.get("aria-label") != f"Copy to clipboard digest for {self.asset}":
            return
        digest = SHA256_RE.fullmatch(attrs.get("value", ""))
        if digest:
            self.digests.append(digest.group(1))


def upstream_digest(tag, asset):
    parser = AssetDigestParser(asset)
    parser.feed(curl(f"{REPOSITORY}/releases/expanded_assets/{tag}"))
    if len(parser.digests) != 1:
        raise ValueError(f"expected exactly one upstream SHA-256 for {asset}")
    return parser.digests[0]


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _copy_bounded(source, destination):
    remaining = MAX_EXECUTABLE_SIZE
    while chunk := source.read(min(1024 * 1024, remaining + 1)):
        remaining -= len(chunk)
        if remaining < 0:
            raise ValueError("extracted verge-tapd exceeds 128 MiB")
        destination.write(chunk)


def extract_archive(archive_path, destination_path, executable_name="verge-tapd"):
    name = archive_path.name
    if name.endswith(".tar.gz") or name.endswith(".tgz"):
        with tarfile.open(archive_path, "r:gz") as tf:
            members = [
                member for member in tf.getmembers()
                if member.isfile() and Path(member.name).name == executable_name
            ]
            if len(members) != 1:
                raise ValueError(
                    f"expected one {executable_name} inside {name}, found {len(members)}"
                )
            extracted = tf.extractfile(members[0])
            if extracted is None:
                raise ValueError(f"unable to read {executable_name} from {name}")
            with extracted as source, destination_path.open("wb") as destination:
                _copy_bounded(source, destination)
        return
    if name.endswith(".gz"):
        with gzip.open(archive_path, "rb") as source, destination_path.open("wb") as destination:
            _copy_bounded(source, destination)
        return
    if name.endswith(".zip"):
        expected_lower = executable_name.lower()
        with zipfile.ZipFile(archive_path, "r") as zf:
            executables = [
                info for info in zf.infolist()
                if not info.is_dir() and Path(info.filename).name.lower() == expected_lower
            ]
            if not executables and expected_lower.endswith(".exe"):
                executables = [
                    info for info in zf.infolist()
                    if not info.is_dir() and info.filename.lower().endswith(".exe")
                ]
            if len(executables) != 1:
                raise ValueError(
                    f"expected one {executable_name} inside {name}, found {len(executables)}"
                )
            with zf.open(executables[0], "r") as source, destination_path.open("wb") as destination:
                _copy_bounded(source, destination)
        return
    raise ValueError(f"unsupported verge-tapd archive format: {name}")


def download_archive(url, destination):
    subprocess.run(
        ["curl", "--fail", "--show-error", "--location", "--retry", "3",
         "--connect-timeout", "20", "--output", str(destination), url],
        check=True, stdout=subprocess.DEVNULL,
    )


def default_cache_dir():
    return Path(
        os.environ.get("VERGE_TAPD_CACHE_DIR")
        or Path(__file__).resolve().parent.parent / ".cache/tap"
    )


def fetch_sidecar(
    manifest,
    platform_or_target=None,
    output_path=None,
    cache_dir=None,
    env_override=None,
):
    override = env_override if env_override is not None else os.environ.get("VERGE_TAPD_PATH", "")
    if override:
        override_path = Path(override)
        if not override_path.is_file():
            raise ValueError(f"VERGE_TAPD_PATH does not point to an existing file: {override_path}")
        print(f"Using verge-tapd from VERGE_TAPD_PATH: {override_path}", file=sys.stderr)
        return override_path

    target = resolve_target(platform_or_target)
    executable_name = TARGETS[target]["executable"]

    if output_path is not None:
        destination = Path(output_path)
    else:
        base_cache = Path(cache_dir) if cache_dir is not None else default_cache_dir()
        destination = base_cache / target / executable_name

    if not is_target_pinned(manifest, target):
        if manifest.get("version") != "unreleased":
            raise ValueError(f"incomplete verge-tapd release pin for {target}")
        if destination.is_file():
            print(
                f"verge-tapd (local cache, manifest unreleased) is ready: {destination}",
                file=sys.stderr,
            )
            return destination
        print(
            f"verge-tapd release is not pinned yet and no local binary found at {destination}; "
            "skipping optional verge-tapd bundling.",
            file=sys.stderr,
        )
        return None

    entry = manifest["targets"][target]
    asset = entry["asset"]
    download_url = entry["download_url"]
    archive_digest = entry["archive_sha256"]
    executable_digest = entry["executable_sha256"]

    if destination.is_file() and sha256(destination) == executable_digest:
        print(f"verge-tapd v{manifest['version']} is ready: {destination}", file=sys.stderr)
        return destination

    with tempfile.TemporaryDirectory(prefix="verge-tapd-") as directory:
        archive = Path(directory) / asset
        candidate = Path(directory) / executable_name
        print(f"Downloading verge-tapd v{manifest['version']} for {target}...", file=sys.stderr)
        download_archive(download_url, archive)
        if sha256(archive) != archive_digest:
            raise ValueError("downloaded archive does not match upstream SHA-256")
        extract_archive(archive, candidate, executable_name=executable_name)
        if sha256(candidate) != executable_digest:
            raise ValueError("extracted verge-tapd does not match manifest SHA-256")
        destination.parent.mkdir(parents=True, exist_ok=True)
        staged = destination.with_name(f".{destination.name}.tmp-{os.getpid()}")
        try:
            shutil.copyfile(candidate, staged)
            if os.name != "nt":
                os.chmod(staged, 0o755)
            os.replace(staged, destination)
        except BaseException:
            staged.unlink(missing_ok=True)
            raise
    print(f"Installed verge-tapd v{manifest['version']}: {destination}", file=sys.stderr)
    return destination


def update_manifest(manifest_path, manifest, tag, targets=None):
    existing_targets = manifest.get("targets") or {}
    if targets is None:
        selected_targets = [
            target for target in existing_targets if target in TARGETS
        ] or [TARGET]
    else:
        selected_targets = [resolve_target(item) for item in targets]

    version = tag[1:] if tag.startswith("v") else tag
    updated = dict(manifest)
    updated["version"] = version
    updated["release_url"] = f"{REPOSITORY}/releases/tag/{tag}"
    updated["targets"] = dict(existing_targets)

    with tempfile.TemporaryDirectory(prefix="verge-tapd-") as directory:
        for target in selected_targets:
            meta = TARGETS[target]
            asset = meta["asset_template"].format(tag=tag, version=version)
            archive_digest = upstream_digest(tag, asset)
            download_url = f"{REPOSITORY}/releases/download/{tag}/{asset}"
            archive = Path(directory) / asset
            executable = Path(directory) / f"{target}-{meta['executable']}"
            download_archive(download_url, archive)
            if sha256(archive) != archive_digest:
                raise ValueError(f"downloaded archive {asset} does not match upstream SHA-256")
            extract_archive(archive, executable, executable_name=meta["executable"])
            updated["targets"][target] = {
                "asset": asset,
                "download_url": download_url,
                "archive_sha256": archive_digest,
                "executable_sha256": sha256(executable),
            }

        with tempfile.NamedTemporaryFile("w", dir=manifest_path.parent, delete=False) as output:
            staged = Path(output.name)
            try:
                json.dump(updated, output, indent=2)
                output.write("\n")
                output.flush()
                if os.name != "nt":
                    os.fchmod(output.fileno(), manifest_path.stat().st_mode & 0o777)
            except BaseException:
                staged.unlink(missing_ok=True)
                raise
        os.replace(staged, manifest_path)
    print(f"Pinned verge-tapd {tag} in {manifest_path}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("check", "update", "fetch"))
    parser.add_argument(
        "--platform",
        help="Platform alias (darwin-arm64, darwin-amd64, linux-amd64, linux-arm64, windows-amd64, windows-arm64) or Rust target triple",
    )
    parser.add_argument(
        "--output",
        type=Path,
        help="Destination path for fetched verge-tapd executable",
    )
    parser.add_argument(
        "--manifest",
        type=Path,
        default=Path(
            os.environ.get("VERGE_TAPD_MANIFEST")
            or Path(__file__).resolve().parent.parent / "assets/tap/manifest.json"
        ),
    )
    args = parser.parse_args()
    try:
        manifest = json.loads(args.manifest.read_text())
        if args.action == "fetch":
            destination = fetch_sidecar(
                manifest,
                platform_or_target=args.platform,
                output_path=args.output,
            )
            if destination is not None:
                print(destination)
            return 0
        raw_version = str(manifest.get("version") or "").strip()
        if args.action == "check" and (not raw_version or raw_version.lower() == "unreleased"):
            print(
                "verge-tapd manifest is currently unreleased; run `make tapd-upgrade` once a "
                "GitHub release is published.",
                file=sys.stderr,
            )
            return 0
        tag = latest_release()
        latest = version_parts(tag)
        if raw_version and raw_version.lower() != "unreleased":
            pinned = version_parts("v" + raw_version)
            if latest <= pinned:
                print(
                    f"verge-tapd pin v{raw_version} is up to date (upstream: {tag}).",
                    file=sys.stderr,
                )
                return 0
        if args.action == "check":
            print(
                f"verge-tapd {tag} is available; build still uses pinned v{raw_version}. "
                "Run `make tapd-upgrade` to verify and pin it.",
                file=sys.stderr,
            )
        else:
            targets = [args.platform] if args.platform else None
            update_manifest(args.manifest, manifest, tag, targets=targets)
        return 0
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        if args.action == "check":
            print(f"warning: unable to check upstream verge-tapd release: {error}", file=sys.stderr)
            return 0
        label = "fetch" if args.action == "fetch" else "upgrade"
        print(f"error: verge-tapd {label} failed: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
