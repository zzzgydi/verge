#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

FAILED=0

pass() {
  printf '[PASS] %s\n' "$1"
}

fail() {
  printf '[FAIL] %s\n' "$1" >&2
  FAILED=1
}

# Gate 1: Zero external /BARNBURNS/cell references in Cargo manifests or source code.
BARNBURNS_HITS="$(grep -rn "BARNBURNS/cell" Cargo.toml apps/ crates/ 2>/dev/null || true)"
if [[ -z "$BARNBURNS_HITS" ]]; then
  pass "Zero external /BARNBURNS/cell references in Cargo manifests or source code"
else
  fail "Found external /BARNBURNS/cell references:"
  printf '%s\n' "$BARNBURNS_HITS" >&2
fi

# Gate 2: Zero kubai_icons imports remaining anywhere in apps/verge/src/.
KUBAI_HITS="$(grep -rn "kubai_icons" apps/verge/src/ 2>/dev/null || true)"
if [[ -z "$KUBAI_HITS" ]]; then
  pass "Zero kubai_icons references anywhere in apps/verge/src/"
else
  fail "Found kubai_icons references in apps/verge/src/:"
  printf '%s\n' "$KUBAI_HITS" | head -n 40 >&2
fi

# Gate 3: Embedded Cell Sans, Cell Sans Latin, Google Sans Code fonts and Hugeicons SVGs exist.
REQUIRED_FONTS=(
  "crates/cell-ui/fonts/ttf/CellSans-Regular.ttf"
  "crates/cell-ui/fonts/ttf/CellSans-Medium.ttf"
  "crates/cell-ui/fonts/ttf/CellSansLatin-Regular.ttf"
  "crates/cell-ui/fonts/ttf/CellSansLatin-Medium.ttf"
  "crates/cell-ui/fonts/ttf/GoogleSansCode-Regular.ttf"
)
MISSING_FONTS=0
for font in "${REQUIRED_FONTS[@]}"; do
  if [[ ! -s "$font" ]]; then
    fail "Missing or empty embedded font: $font"
    MISSING_FONTS=1
  fi
done
if [[ "$MISSING_FONTS" -eq 0 ]]; then
  pass "All 5 embedded Cell Sans / Google Sans Code fonts present"
fi

ICON_DIR="crates/cell-ui/icons/cell-icons"
if [[ -d "$ICON_DIR" ]]; then
  SVG_COUNT="$(find "$ICON_DIR" -maxdepth 1 -name '*.svg' | wc -l | tr -d ' ')"
  if [[ "$SVG_COUNT" -ge 100 ]]; then
    pass "Hugeicons SVG directory present ($SVG_COUNT SVGs in $ICON_DIR)"
  else
    fail "Insufficient Hugeicons SVGs in $ICON_DIR (found $SVG_COUNT, expected >= 100)"
  fi
else
  fail "Missing Hugeicons SVG directory: $ICON_DIR"
fi

# Gate 4: Valid GEB protocol markers in GEMINI.md maps.
REQUIRED_MARKER="[PROTOCOL]: 变更时更新此头部，然后检查 GEMINI.md"
if [[ ! -s "GEMINI.md" ]]; then
  fail "Missing root L1 map: GEMINI.md"
else
  pass "Root L1 map present: GEMINI.md"
fi

L2_MAPS=(
  "crates/cell-ui/GEMINI.md"
  "apps/verge/src/pages/GEMINI.md"
)
MARKER_OK=1
for map in "${L2_MAPS[@]}"; do
  if [[ ! -s "$map" ]]; then
    fail "Missing L2 map: $map"
    MARKER_OK=0
  elif ! grep -qF "$REQUIRED_MARKER" "$map"; then
    fail "Missing GEB protocol marker in $map"
    MARKER_OK=0
  fi
done
if [[ "$MARKER_OK" -eq 1 ]]; then
  pass "GEB protocol markers valid in all L2 GEMINI.md maps"
fi

exit "$FAILED"
