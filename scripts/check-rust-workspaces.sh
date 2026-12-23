#!/usr/bin/env bash
set -euo pipefail

root_dir="$(cd "$(dirname "$0")/.." && pwd)"
export MACOSX_DEPLOYMENT_TARGET=15.0

rust_toolchain="$("$root_dir/scripts/rust-toolchain.sh")"
if [ -n "$rust_toolchain" ]; then
  export RUSTUP_TOOLCHAIN="$rust_toolchain"
fi

cargo test --manifest-path "$root_dir/Cargo.toml" --workspace --locked
cargo clippy \
  --manifest-path "$root_dir/Cargo.toml" \
  --workspace --all-targets --locked -- -D warnings
