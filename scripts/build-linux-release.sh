#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "$0")" && pwd)"
repo_dir="$(cd "$script_dir/.." && pwd)"
dist_dir="${VERGE_DIST_DIR:-$repo_dir/dist}"
stage_name="Verge-linux-x86_64"
stage_dir="$dist_dir/$stage_name"
archive_name="${stage_name}.tar.gz"
archive_path="$dist_dir/$archive_name"
checksum_path="${archive_path}.sha256"

sha256_write() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1"
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1"
    else
        echo "error: sha256sum or shasum is required" >&2
        exit 1
    fi
}

sha256_check() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum -c "$1"
    else
        shasum -a 256 -c "$1"
    fi
}

mihomo_bin="$(python3 "$repo_dir/scripts/mihomo-release.py" fetch --platform linux-amd64)"
test -f "$mihomo_bin"
tapd_bin="$("$repo_dir/scripts/ensure-tapd.sh" --platform linux-amd64)"

VERGE_BUILD_CHANNEL=stable cargo build \
    --manifest-path "$repo_dir/Cargo.toml" \
    --release \
    --locked \
    -p verge \
    --bin verge-gpui \
    -p verge-helper \
    --bin verge-helper

target_dir="$(
    cargo metadata --manifest-path "$repo_dir/Cargo.toml" --no-deps --format-version 1 \
        | python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])'
)"
binary_path="$target_dir/release/verge-gpui"
helper_path="$target_dir/release/verge-helper"
test -f "$binary_path"
test -f "$helper_path"

mkdir -p "$dist_dir"
rm -rf "$stage_dir" "$archive_path" "$checksum_path"
mkdir -p "$stage_dir/sidecar"

cp "$binary_path" "$stage_dir/verge-gpui"
mkdir -p "$stage_dir/helper"
cp "$helper_path" "$stage_dir/helper/verge-helper"
chmod 755 "$stage_dir/helper/verge-helper"
sha256_write "$stage_dir/helper/verge-helper" | awk '{print $1}' > "$stage_dir/helper/verge-helper.sha256"
cp "$mihomo_bin" "$stage_dir/sidecar/verge-mihomo"
cp "$repo_dir/assets/mihomo/manifest.json" "$stage_dir/sidecar/manifest.json"
cp "$repo_dir/LICENSE" "$stage_dir/LICENSE"
cp "$repo_dir/THIRD_PARTY_NOTICES.md" "$stage_dir/THIRD_PARTY_NOTICES.md"
cp "$repo_dir/README.md" "$stage_dir/README.md"
chmod 755 "$stage_dir/verge-gpui" "$stage_dir/sidecar/verge-mihomo"
if [ -n "$tapd_bin" ]; then
    test -f "$tapd_bin"
    mkdir -p "$stage_dir/bin"
    cp "$tapd_bin" "$stage_dir/bin/verge-tapd"
    chmod 755 "$stage_dir/bin/verge-tapd"
fi

tar -C "$dist_dir" -czf "$archive_path" "$stage_name"
(
    cd "$dist_dir"
    sha256_write "$archive_name" > "$archive_name.sha256"
    sha256_check "$archive_name.sha256"
)

echo "$archive_path"
echo "$checksum_path"
