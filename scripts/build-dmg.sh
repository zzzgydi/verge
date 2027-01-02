#!/bin/sh
set -eu
script_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
repo_dir=$(CDPATH= cd -- "$script_dir/.." && pwd)
dist_dir=${VERGE_DIST_DIR:-"$repo_dir/dist"}
case "$dist_dir" in
    /*) ;;
    *) echo "VERGE_DIST_DIR must be an absolute path" >&2; exit 1 ;;
esac
bundle="$dist_dir/Verge.app"
[ -d "$bundle" ] || { echo 'Build Verge.app first.' >&2; exit 1; }

# These are pure Python wheels. Cache them outside the application bundle.
requirements="$script_dir/dmg-requirements.txt"
deps="$repo_dir/.cache/dmgbuild/$(shasum -a 256 "$requirements" | awk '{print $1}')"

try_python() {
    "$1" -c 'import sys; sys.exit(sys.version_info < (3, 11))' 2>/dev/null || return 1
    if [ ! -d "$deps" ]; then
        "$1" -m pip --version >/dev/null 2>&1 || return 1
    fi
    command -v "$1"
}

find_dmg_python() {
    # Prefer the active environment (including actions/setup-python).
    try_python python3 && return 0
    if candidate=$(uv python find --system --no-python-downloads '>=3.11' 2>/dev/null); then
        try_python "$candidate" && return 0
    fi
    if prefix=$(brew --prefix 2>/dev/null); then
        for candidate in "$prefix"/bin/python3 "$prefix"/opt/python@3.*/libexec/bin/python3; do
            try_python "$candidate" && return 0
        done
    fi
    echo "DMG packaging requires Python 3.11+ with pip. Run 'uv python install 3.12' or 'brew install python'." >&2
    return 1
}

python=$(find_dmg_python)
echo "DMG packaging: $python"
if [ ! -d "$deps" ]; then
    "$python" -m pip install --disable-pip-version-check --only-binary=:all: \
        --require-hashes --target "$deps" -r "$requirements"
fi

staging=$(mktemp -d "$dist_dir/.verge-dmg.XXXXXX")
trap 'rm -rf "$staging"' EXIT
trap 'exit 1' HUP INT TERM
arch=$(uname -m)
name=Verge-macos-$arch.dmg
PYTHONPATH="$deps" "$python" -B "$script_dir/dmg.py" "$bundle" "$staging/$name"
mv "$staging/$name" "$dist_dir/$name"
(cd "$dist_dir" && shasum -a 256 "$name" > "$name.sha256")
echo "$dist_dir/$name"
