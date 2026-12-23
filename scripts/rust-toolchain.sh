#!/bin/sh
set -eu

min_major=1
min_minor=100
preferred_version=1.100.1

fail() {
    echo "error: $*" >&2
    exit 1
}

version_ok() {
    ver=$1
    major=$(printf '%s\n' "$ver" | /usr/bin/awk -F. '{print $1 + 0}')
    minor=$(printf '%s\n' "$ver" | /usr/bin/awk -F. '{print $2 + 0}')
    [ "$major" -gt "$min_major" ] || { [ "$major" -eq "$min_major" ] && [ "$minor" -ge "$min_minor" ]; }
}

rustc_version() {
    "$1" --version 2>/dev/null | /usr/bin/awk '{print $2}'
}

has_installed_prefix() {
    printf '%s\n' "$installed" | /usr/bin/awk -v p="$1" '
        $0 == p || index($0, p "-") == 1 { found = 1; exit }
        END { exit !found }
    '
}

if [ -n "${RUSTUP_TOOLCHAIN:-}" ]; then
    rustc_bin=$(command -v rustc 2>/dev/null) || fail "rustc not found"
    ver=$(rustc_version "$rustc_bin")
    if [ -z "$ver" ] || ! version_ok "$ver"; then
        fail "RUSTUP_TOOLCHAIN=$RUSTUP_TOOLCHAIN resolved to Rust ${ver:-unknown}, but Verge requires Rust ${min_major}.${min_minor}+"
    fi
    printf '%s\n' "$RUSTUP_TOOLCHAIN"
    exit 0
fi

if command -v rustup >/dev/null 2>&1; then
    installed=$(rustup toolchain list 2>/dev/null | /usr/bin/awk '{print $1}')

    for candidate in "$preferred_version" stable; do
        if has_installed_prefix "$candidate"; then
            rustc_bin=$(rustup which --toolchain "$candidate" rustc 2>/dev/null) || continue
            ver=$(rustc_version "$rustc_bin")
            if [ -n "$ver" ] && version_ok "$ver"; then
                printf '%s\n' "$candidate"
                exit 0
            fi
        fi
    done

    for tc in $installed; do
        rustc_bin=$(rustup which --toolchain "$tc" rustc 2>/dev/null) || continue
        ver=$(rustc_version "$rustc_bin")
        if [ -n "$ver" ] && version_ok "$ver"; then
            printf '%s\n' "$tc"
            exit 0
        fi
    done

    fail "Rust ${min_major}.${min_minor}+ is required; run 'rustup update stable' or 'rustup toolchain install ${preferred_version} --component rustfmt --component clippy'"
fi

rustc_bin=$(command -v rustc 2>/dev/null) || fail "rustc not found; install Rust ${preferred_version}+"
ver=$(rustc_version "$rustc_bin")
if [ -z "$ver" ] || ! version_ok "$ver"; then
    fail "found Rust ${ver:-unknown}, but Verge requires Rust ${min_major}.${min_minor}+"
fi
printf '\n'
