#!/usr/bin/env python3
"""Sign the final Verge release assets with ML-DSA-65 (requires cryptography).

VERGE_UPDATE_MLDSA65_PRIVATE_SEED and VERGE_UPDATE_MLDSA65_PUBLIC_KEY contain
standard Base64 of the 32-byte seed and 1952-byte raw public key. The detached
.json.sig contains a Base64 signature over the exact published JSON bytes,
including the final LF, using pure ML-DSA-65 with an empty context.
"""

import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re

from cryptography.exceptions import UnsupportedAlgorithm
from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA65PrivateKey


NUMBER = r"(?:0|[1-9][0-9]*)"
TAG = re.compile(rf"v({NUMBER})\.({NUMBER})\.({NUMBER})(?:-(beta|rc)\.{NUMBER})?")
ASSET = re.compile(
    r"Verge-(?:macos-(?:arm64|x86_64)\.(?:zip|dmg)"
    r"|windows-(?:x86_64|arm64)(?:\.zip|-setup\.exe)"
    r"|linux-(?:x86_64|arm64)\.(?:tar\.gz|AppImage|deb|rpm|pkg\.tar\.zst))"
)
DOWNLOAD = "https://github.com/zzzgydi/verge/releases/download"


def read_key(name, size):
    encoded = os.environ.get(name, "")
    try:
        raw = base64.b64decode(encoded, validate=True)
    except ValueError:
        raise ValueError(f"{name} must be standard Base64") from None
    if base64.b64encode(raw).decode("ascii") != encoded:
        raise ValueError(f"{name} must use canonical Base64")
    if len(raw) != size:
        raise ValueError(f"{name} must contain {size} bytes")
    return raw


def describe_asset(path, tag):
    if not ASSET.fullmatch(path.name) or path.is_symlink() or not path.is_file():
        raise ValueError(f"unexpected release asset: {path.name}")
    size = path.stat().st_size
    if not size:
        raise ValueError(f"empty release asset: {path.name}")
    digest = hashlib.sha256()
    with path.open("rb") as archive:
        for chunk in iter(lambda: archive.read(1024 * 1024), b""):
            digest.update(chunk)
    return {
        "name": path.name,
        "url": f"{DOWNLOAD}/{tag}/{path.name}",
        "size": size,
        "sha256": digest.hexdigest(),
    }


def sign(directory, tag):
    match = TAG.fullmatch(tag)
    if not match or any(int(part) >= 2**64 for part in match.groups()[:3]):
        raise ValueError("expected vX.Y.Z, vX.Y.Z-beta.N or vX.Y.Z-rc.N")
    channel = "beta" if match.group(4) else "stable"
    seed = read_key("VERGE_UPDATE_MLDSA65_PRIVATE_SEED", 32)
    public = read_key("VERGE_UPDATE_MLDSA65_PUBLIC_KEY", 1952)
    key = MLDSA65PrivateKey.from_seed_bytes(seed)
    if key.public_key().public_bytes_raw() != public:
        raise ValueError("update signing seed does not match VERGE_UPDATE_MLDSA65_PUBLIC_KEY")

    assets = [
        describe_asset(path, tag)
        for path in sorted(directory.glob("Verge-*"))
        if not path.name.endswith(".sha256")
    ]
    if not assets:
        raise ValueError("no Verge release assets to sign")
    manifest = {
        "schema_version": 1,
        "channel": channel,
        "version": tag[1:],
        "assets": assets,
    }
    data = (json.dumps(manifest, sort_keys=True, indent=2) + "\n").encode("utf-8")
    signature = key.sign(data)
    (directory / f"{channel}.json").write_bytes(data)
    (directory / f"{channel}.json.sig").write_bytes(base64.b64encode(signature) + b"\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dir", type=Path, required=True)
    parser.add_argument("--tag", required=True)
    args = parser.parse_args()
    try:
        sign(args.dir, args.tag)
    except (ValueError, OSError, UnsupportedAlgorithm) as error:
        parser.error(str(error))
