#!/usr/bin/env python3
"""Keep Apple numeric metadata and the complete updater SemVer in one plist."""
import pathlib
import plistlib
import re
import sys


def set_version(path, version):
    match = re.fullmatch(r"(\d+\.\d+\.\d+)(?:-(beta|rc)\.(\d+))?", version)
    if not match:
        raise ValueError("expected X.Y.Z, X.Y.Z-beta.N or X.Y.Z-rc.N")
    numeric, channel, sequence = match.groups()
    ordinal = int(sequence or 0)
    if ordinal > 999:
        raise ValueError("prerelease sequence must fit three digits")
    build = {None: 3000, "beta": 1000, "rc": 2000}[channel] + ordinal
    plist = plistlib.loads(path.read_bytes())
    plist.update(CFBundleShortVersionString=numeric, CFBundleVersion=str(build),
                 VergeReleaseVersion=version)
    path.write_bytes(plistlib.dumps(plist, sort_keys=False))


if __name__ == "__main__":
    set_version(pathlib.Path(sys.argv[1]), sys.argv[2])
