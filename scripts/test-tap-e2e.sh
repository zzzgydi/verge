#!/bin/sh
set -eu
case "${VERGE_TAPD_PATH:-}" in
    ""|/*) ;;
    *) export VERGE_TAPD_PATH="$PWD/$VERGE_TAPD_PATH" ;;
esac
case "${VERGE_TEST_MIHOMO_PATH:-}" in
    ""|/*) ;;
    *) export VERGE_TEST_MIHOMO_PATH="$PWD/$VERGE_TEST_MIHOMO_PATH" ;;
esac
cd "$(dirname "$0")/.."

if [ "$(uname -s)" = Darwin ]; then
    export MACOSX_DEPLOYMENT_TARGET=15.0
fi
rust_toolchain=$(./scripts/rust-toolchain.sh)
if [ -n "$rust_toolchain" ]; then
    export RUSTUP_TOOLCHAIN="$rust_toolchain"
fi

command -v curl >/dev/null || { echo "curl is required" >&2; exit 1; }

# Resolve these before running Cargo so a missing optional sidecar fails explicitly.
VERGE_TAPD_PATH=$(./scripts/ensure-tapd.sh)
if [ ! -x "$VERGE_TAPD_PATH" ]; then
    echo "Set VERGE_TAPD_PATH to an executable verge-tapd with temporary capture support." >&2
    exit 1
fi
if [ -z "${VERGE_TEST_MIHOMO_PATH:-}" ]; then
    VERGE_TEST_MIHOMO_PATH=$(./scripts/ensure-mihomo.sh)
fi
if [ ! -x "$VERGE_TEST_MIHOMO_PATH" ]; then
    echo "Set VERGE_TEST_MIHOMO_PATH to an executable Mihomo binary." >&2
    exit 1
fi

cargo test --locked -p verge --lib -- config::tap::tests daemon::tap::diagnosis::tests \
    daemon::mcp::diagnosis_tests pages::mitm::
export VERGE_TAPD_PATH VERGE_TEST_MIHOMO_PATH
set -- live_verge_tapd_sidecar_handshake_status_flows_and_clean_stop live_tap_
if [ "${VERGE_TEST_TAP_PROCESS:-0}" = 1 ]; then
    set -- "$@" live_mihomo_process_scope
fi
cargo test --locked -p verge --lib -- --ignored --test-threads=1 "$@"
