#!/usr/bin/env bash
# Repackage one verified native tarball, independently of the other formats.
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
dist="$(cd "${VERGE_DIST_DIR:-$repo/dist}" && pwd)"
case "$(uname -s)-$(uname -m)" in
    Linux-x86_64)
        arch=x86_64; export VERGE_ARCH=amd64
        runtime_sha=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
        nfpm_sha=494554fc9105c0bcea5c5e8e6cb9b4ac155ff5b22f27501c9e9e8d8803ca1c15 ;;
    Linux-aarch64)
        arch=arm64; export VERGE_ARCH=arm64
        runtime_sha=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444
        nfpm_sha=c8fbda66464c76d0dff238ac6edbca5d818c14b333a10611f7dd9a492b7cefde ;;
    *) echo "Unsupported host" >&2; exit 1 ;;
esac
case "${1:-}" in
    deb|rpm|AppImage) ext=$1; packager=$1 ;;
    arch) ext=pkg.tar.zst; packager=archlinux ;;
    *) echo "Usage: $0 deb|rpm|arch|AppImage" >&2; exit 1 ;;
esac

name="Verge-linux-$arch"
asset="$name.$ext"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
(cd "$dist" && sha256sum -c "$name.tar.gz.sha256")
cd "$work"
tar -xzf "$dist/$name.tar.gz"
mv "$name" payload
test ! -e payload/.verge-package
cp "$repo/packaging/linux/verge.desktop" .
desktop-file-validate verge.desktop

if [[ $packager == AppImage ]]; then
    curl --fail --location --retry 3 -o runtime \
        "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-$(uname -m)"
    echo "$runtime_sha  runtime" | sha256sum -c -
    sed 's|^Exec=.*|Exec=verge-gpui|' verge.desktop > payload/com.zzzgydi.verge.desktop
    ln -s verge-gpui payload/AppRun
    ln -s verge.svg payload/.DirIcon
    mksquashfs payload image.squashfs -all-root -noappend -comp zstd -no-progress
    cat runtime image.squashfs > "$asset"
    chmod 755 "$asset"
    "./$asset" --appimage-extract >/dev/null
    diff -qr --no-dereference payload squashfs-root
    "./$asset" --appimage-extract-and-run cli --help | grep 'Usage: verge-gpui cli'
else
    curl --fail --location --retry 3 -o nfpm.tar.gz \
        "https://github.com/goreleaser/nfpm/releases/download/v2.49.2/nfpm_2.49.2_Linux_${arch}.tar.gz"
    echo "$nfpm_sha  nfpm.tar.gz" | sha256sum -c -
    tar -xzf nfpm.tar.gz nfpm
    version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$repo/apps/verge/Cargo.toml" | head -1)
    # Preserve prerelease ordering in each package manager.
    if [[ $packager == archlinux ]]; then
        VERGE_VERSION=${version/-/}
    else
        VERGE_VERSION=${version/-/"~"}
    fi
    VERGE_GLIBC=$("$repo/scripts/linux-glibc.sh" payload)
    export VERGE_VERSION VERGE_GLIBC
    printf '%s\n' "$1" > payload/.verge-package
    ./nfpm package --config "$repo/packaging/linux/nfpm.yaml" -p "$packager" -t "$asset"
    mkdir extracted
    case "$packager" in
        deb)
            test "$(dpkg-deb -f "$asset" Architecture)" = "$VERGE_ARCH"
            dpkg-deb -x "$asset" extracted ;;
        rpm)
            test "$(rpm -qp --qf '%{ARCH}' "$asset")" = "$(uname -m)"
            bsdtar -xf "$asset" -C extracted ;;
        archlinux)
            bsdtar -xf "$asset" -C extracted
            grep -Fx "arch = $(uname -m)" extracted/.PKGINFO ;;
    esac
    diff -qr payload extracted/opt/Verge
    test "$(readlink extracted/usr/bin/verge)" = /opt/Verge/verge-gpui
    cmp verge.desktop extracted/usr/share/applications/com.zzzgydi.verge.desktop
    cmp payload/verge.svg extracted/usr/share/icons/hicolor/scalable/apps/verge.svg
    extracted/opt/Verge/verge-gpui cli --help | grep 'Usage: verge-gpui cli'
fi
mv "$asset" "$dist/"
cd "$dist"
sha256sum "$asset" > "$asset.sha256"
sha256sum -c "$asset.sha256"
