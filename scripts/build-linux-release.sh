#!/usr/bin/env bash
set -euo pipefail

repo_dir="$(cd "$(dirname "$0")/.." && pwd)"
dist_dir="${VERGE_DIST_DIR:-$repo_dir/dist}"
case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) arch=x86_64; target=x86_64-unknown-linux-gnu; machine="Advanced Micro Devices X86-64" ;;
    Linux-aarch64) arch=arm64; target=aarch64-unknown-linux-gnu; machine=AArch64 ;;
    *) echo "A native Linux x86_64 or aarch64 host is required" >&2; exit 1 ;;
esac
export LC_ALL=C
test "$(rustc -vV | sed -n 's/^host: //p')" = "$target"
name="Verge-linux-$arch"
stage="$dist_dir/$name"
archive="$name.tar.gz"

mihomo_bin="$(python3 "$repo_dir/scripts/mihomo-release.py" fetch --platform "$target")"
tapd_bin="$("$repo_dir/scripts/ensure-tapd.sh" --platform "$target")"

VERGE_BUILD_CHANNEL=stable cargo build \
    --manifest-path "$repo_dir/Cargo.toml" --target "$target" --release --locked \
    -p verge --bin verge-gpui -p verge-helper --bin verge-helper

target_dir="$(
    cargo metadata --manifest-path "$repo_dir/Cargo.toml" --no-deps --format-version 1 \
        | python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])'
)"

rm -rf "$stage"
mkdir -p "$stage"/{sidecar,bin,helper}
install -m755 "$target_dir/$target/release/verge-gpui" "$stage/verge-gpui"
install -m755 "$target_dir/$target/release/verge-helper" "$stage/helper/verge-helper"
install -m755 "$mihomo_bin" "$stage/sidecar/verge-mihomo"
install -m755 "$tapd_bin" "$stage/bin/verge-tapd"
cp "$repo_dir/assets/mihomo/manifest.json" "$stage/sidecar/manifest.json"
cp "$repo_dir/assets/branding/app-icon.svg" "$stage/verge.svg"
cp "$repo_dir"/{LICENSE,THIRD_PARTY_NOTICES.md,README.md} "$stage/"

python3 "$repo_dir/scripts/verify-payload.py" "$stage" "$target"
for binary in verge-gpui helper/verge-helper sidecar/verge-mihomo bin/verge-tapd; do
    header=$(readelf -h "$stage/$binary")
    grep -Eq 'Class: +ELF64$' <<< "$header"
    grep -Eq "Machine: +$machine$" <<< "$header" || { echo "Wrong architecture: $binary" >&2; exit 1; }
    if readelf -d "$stage/$binary" | grep 'NEEDED'; then
        deps=$(ldd "$stage/$binary")
        if grep 'not found' <<< "$deps"; then exit 1; fi
    fi
done
glibc=$("$repo_dir/scripts/linux-glibc.sh" "$stage")
echo "$name requires glibc >= $glibc" | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
if [[ -n "${VERGE_MAX_GLIBC:-}" ]] && ! dpkg --compare-versions "$glibc" le "$VERGE_MAX_GLIBC"; then
    echo "glibc $glibc exceeds the release baseline $VERGE_MAX_GLIBC" >&2
    exit 1
fi
"$stage/verge-gpui" cli --help | grep 'Usage: verge-gpui cli'

(
    cd "$dist_dir"
    tar --owner=0 --group=0 --numeric-owner -czf "$archive" "$name"
    sha256sum "$archive" > "$archive.sha256"
    sha256sum -c "$archive.sha256"
)
echo "$dist_dir/$archive"
echo "$dist_dir/$archive.sha256"
