#!/usr/bin/env python3
"""Sign the final Verge release assets with Ed25519 (requires cryptography).

VERGE_UPDATE_PRIVATE_KEY and VERGE_UPDATE_PUBLIC_KEY contain standard Base64
of the raw 32-byte seed and public key. The detached .json.sig is Base64 of
the signature over the exact published JSON bytes, including the final LF.
"""

import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey


NUMBER = r"(?:0|[1-9][0-9]*)"
TAG = re.compile(rf"v({NUMBER})\.({NUMBER})\.({NUMBER})(?:-(beta|rc)\.{NUMBER})?")
ASSET = re.compile(
    r"Verge-(?:macos-arm64\.(?:zip|dmg)"
    r"|windows-(?:x86_64|arm64)(?:\.zip|-setup\.exe)"
    r"|linux-(?:x86_64|arm64)\.(?:tar\.gz|AppImage|deb|rpm|pkg\.tar\.zst))"
)
DOWNLOAD = "https://github.com/zzzgydi/verge/releases/download"


def read_key(name):
    try:
        raw = base64.b64decode(os.environ.get(name, ""), validate=True)
    except ValueError:
        raise ValueError(f"{name} must be standard Base64") from None
    if base64.b64encode(raw).decode("ascii") != os.environ.get(name, ""):
        raise ValueError(f"{name} must use canonical Base64")
    if len(raw) != 32:
        raise ValueError(f"{name} must contain 32 bytes")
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
    key = Ed25519PrivateKey.from_private_bytes(read_key("VERGE_UPDATE_PRIVATE_KEY"))
    public = key.public_key().public_bytes(
        serialization.Encoding.Raw, serialization.PublicFormat.Raw
    )
    if public != read_key("VERGE_UPDATE_PUBLIC_KEY"):
        raise ValueError("update signing key does not match VERGE_UPDATE_PUBLIC_KEY")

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
    except (ValueError, OSError) as error:
        parser.error(str(error))
