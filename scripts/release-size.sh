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
arch=$(uname -m)
case "$arch" in
    arm64) target=aarch64-apple-darwin ;;
    x86_64) target=x86_64-apple-darwin ;;
    *) echo "Unsupported macOS architecture: $arch" >&2; exit 1 ;;
esac
archive="$dist_dir/Verge-macos-$arch.zip"

if [ ! -d "$bundle" ] || [ ! -f "$archive" ]; then
    echo "No packaged release found. Run make release first." >&2
    exit 1
fi

rust_toolchain=$("$script_dir/rust-toolchain.sh")
if [ -n "$rust_toolchain" ]; then
    export RUSTUP_TOOLCHAIN="$rust_toolchain"
fi
target_dir=$(cargo metadata --manifest-path "$repo_dir/Cargo.toml" --no-deps --format-version 1 | jq -r '.target_directory')
file_size() {
    if [ -f "$2" ]; then
        bytes=$(/usr/bin/stat -f '%z' "$2")
        /usr/bin/awk -v label="$1" -v bytes="$bytes" 'BEGIN { printf "%-28s %8.2f MiB\n", label, bytes / 1048576 }'
    fi
}

echo "File sizes (not runtime memory):"
file_size "Debug executable (if built)" "$target_dir/debug/verge-gpui"
file_size "Release executable (Cargo)" "$target_dir/$target/release/verge-gpui"
file_size "App executable (stripped)" "$bundle/Contents/MacOS/verge-gpui"
file_size "Bundled Mihomo" "$bundle/Contents/Resources/bin/verge-mihomo"
file_size "Bundled verge-tapd" "$bundle/Contents/Resources/bin/verge-tapd"
file_size "Bundled helper" "$bundle/Contents/Resources/helper/verge-helper"
file_size "ZIP archive" "$archive"
file_size "DMG installer" "$dist_dir/Verge-macos-$arch.dmg"
size_kib=$(/usr/bin/du -sk "$bundle" | /usr/bin/awk '{print $1}')
/usr/bin/awk -v kib="$size_kib" 'BEGIN { printf "%-28s %8.2f MiB\n", "Verge.app (disk usage)", kib / 1024 }'
