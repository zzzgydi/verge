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

use_headless_dmg() {
    if [ "${VERGE_DMG_HEADLESS:-0}" = "1" ] || [ "${CI:-false}" = "true" ] || [ "${GITHUB_ACTIONS:-false}" = "true" ]; then
        return 0
    fi
    if ! launchctl managername 2>/dev/null | grep -qx 'Aqua'; then
        return 0
    fi
    if ! pgrep -x Finder >/dev/null 2>&1; then
        return 0
    fi
    return 1
}

staging=$(mktemp -d "$dist_dir/.verge-dmg.XXXXXX")
cleanup() {
    # Detach only disk images created in this invocation's private directory.
    hdiutil info -plist | plutil -convert json -o - - | \
        jq -r --arg prefix "$staging/" '.images[]? | select(."image-path" | startswith($prefix)) | ."system-entities"[]? | select(."mount-point") | ."dev-entry"' | \
        while IFS= read -r device; do hdiutil detach "$device" >/dev/null 2>&1 || true; done
    rm -rf "$staging"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

mkdir "$staging/source"
ditto "$bundle" "$staging/source/Verge.app"

if use_headless_dmg; then
    ln -s /Applications "$staging/source/Applications"
    hdiutil create -volname Verge -srcfolder "$staging/source" -ov -format UDZO \
        "$staging/Verge-macos-arm64.dmg"
else
    create_dmg=$("$script_dir/ensure-create-dmg.sh")
    "$create_dmg" --volname Verge --volicon "$repo_dir/assets/icons/icon.icns" \
        --background "$repo_dir/assets/dmg/background.png" \
        --window-pos 200 160 --window-size 640 420 --icon-size 112 \
        --text-size 14 --icon Verge.app 170 185 --hide-extension Verge.app \
        --app-drop-link 470 185 --no-internet-enable \
        "$staging/Verge-macos-arm64.dmg" "$staging/source"
fi

hdiutil verify "$staging/Verge-macos-arm64.dmg"
mv "$staging/Verge-macos-arm64.dmg" "$dist_dir/Verge-macos-arm64.dmg"
(cd "$dist_dir" && shasum -a 256 Verge-macos-arm64.dmg > Verge-macos-arm64.dmg.sha256)
echo "$dist_dir/Verge-macos-arm64.dmg"
