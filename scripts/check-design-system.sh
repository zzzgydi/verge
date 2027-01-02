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

# Gate 5: Zero raw gpui_kit::component::input::Input in apps/verge/src/pages/.
RAW_INPUT_HITS="$(grep -rnE "input::\{[^}]*\bInput\b|input::Input\b" apps/verge/src/pages/ 2>/dev/null || true)"
if [[ -z "$RAW_INPUT_HITS" ]]; then
  pass "Zero raw gpui_kit::component::input::Input in apps/verge/src/pages/"
else
  fail "Found raw gpui_kit::component::input::Input in apps/verge/src/pages/ (use cell_ui::SearchField / cell_ui::Input):"
  printf '%s\n' "$RAW_INPUT_HITS" | head -n 40 >&2
fi

# Gate 6: Zero PopupMenuItem / dropdown_menu / context_menu in apps/verge/src/pages/.
RAW_MENU_HITS="$(grep -rnE "\bPopupMenuItem\b|\bdropdown_menu(_with_anchor)?\b|\bcontext_menu\b" apps/verge/src/pages/ 2>/dev/null || true)"
if [[ -z "$RAW_MENU_HITS" ]]; then
  pass "Zero PopupMenuItem / dropdown_menu / context_menu in apps/verge/src/pages/"
else
  fail "Found legacy menu APIs in apps/verge/src/pages/ (use cell_ui::Menu / Select / cell_dropdown / cell_context_menu):"
  printf '%s\n' "$RAW_MENU_HITS" | head -n 40 >&2
fi

# Gate 7: Zero gpui_kit::component::switch in apps/verge/src/.
RAW_SWITCH_HITS="$(grep -rn "gpui_kit::component::switch" apps/verge/src/ 2>/dev/null || true)"
if [[ -z "$RAW_SWITCH_HITS" ]]; then
  pass "Zero gpui_kit::component::switch in apps/verge/src/"
else
  fail "Found gpui_kit::component::switch in apps/verge/src/ (use 3D cell_ui::Switch):"
  printf '%s\n' "$RAW_SWITCH_HITS" | head -n 40 >&2
fi

# Gate 8: Zero c::NEON / c::AZURE / tag_pill( in apps/verge/src/pages/ and apps/verge/src/view/.
LEGACY_COLOR_HITS="$(grep -rnE "c::NEON|c::AZURE|tag_pill\(" apps/verge/src/pages/ apps/verge/src/view/ 2>/dev/null || true)"
if [[ -z "$LEGACY_COLOR_HITS" ]]; then
  pass "Zero c::NEON / c::AZURE / tag_pill( in apps/verge/src/pages/ and apps/verge/src/view/"
else
  fail "Found c::NEON / c::AZURE / tag_pill( leaks in apps/verge/src/pages/ or apps/verge/src/view/:"
  printf '%s\n' "$LEGACY_COLOR_HITS" | head -n 40 >&2
fi

# Gate 9: Every tr(...) / i18n::fmt(...) key and known dotted i18n key in apps/verge/src/ exists in both locales.
if python3 - <<'PY'
import glob, json, re, sys
en = json.load(open("apps/verge/locales/en.json", encoding="utf-8"))
zh = json.load(open("apps/verge/locales/zh-CN.json", encoding="utf-8"))
pat = re.compile(r'\b(?:tr|i18n::tr|i18n::fmt)\(\s*[^,]+,\s*"([^"]+)"')
bad = []
for path in sorted(glob.glob("apps/verge/src/**/*.rs", recursive=True)):
    src = open(path, encoding="utf-8").read()
    for m in pat.finditer(src):
        k = m.group(1)
        if k not in en or k not in zh:
            bad.append(f"{path}:{src[:m.start()].count(chr(10))+1}: {k}")
if bad:
    print("\n".join(bad[:40]), file=sys.stderr)
    sys.exit(1)
PY
then
  pass "All direct i18n tr/fmt keys exist in both en.json and zh-CN.json"
else
  fail "Found missing i18n keys in apps/verge/src/ (causes runtime panic in debug builds)"
fi

# Gate 10: Globally ban AI-slop sparkles icon (Icon::Sparkles / sparkles.svg).
SPARKLES_HITS="$(grep -rnE "Icon::Sparkles|sparkles\.svg" apps/verge/src/ crates/cell-ui/src/ 2>/dev/null || true)"
if [[ -z "$SPARKLES_HITS" && ! -f "crates/cell-ui/icons/cell-icons/sparkles.svg" ]]; then
  pass "Zero AI-slop sparkles icons (Icon::Sparkles / sparkles.svg)"
else
  fail "Found banned AI-slop sparkles icon:"
  printf '%s\n' "$SPARKLES_HITS" | head -n 20 >&2
fi

# Gate 11: Zero hardcoded text sizes or heavy font weights in production UI files (Cell Desktop thin-editorial scale only).
RAW_TYPE_HITS="$(grep -rnE "text_size\(|text_(2xs|xs|sm|base|lg|xl|2xl|3xl)\(|font_(semibold|bold|extrabold|black)|FontWeight::(BOLD|SEMIBOLD|EXTRA_BOLD|BLACK)" apps/verge/src/ --exclude='tests.rs' --exclude='dialog_mechanism_tests.rs' --exclude='cell_bridge.rs' 2>/dev/null || true)"
if [[ -z "$RAW_TYPE_HITS" ]]; then
  pass "Zero hardcoded text sizes or bold/semibold weights in apps/verge/src/ (Cell thin-editorial scale)"
else
  fail "Found hardcoded typography in apps/verge/src/ (use cell_ui::TwExt::type_style(style::*)):"
  printf '%s\n' "$RAW_TYPE_HITS" | head -n 40 >&2
fi

# Gate 12: Zero screen-space backdrop blur inside number_flow.rs (isolated ShapedLine Gaussian painter only).
NF_BLUR_HITS="$(grep -rnE "paint_smooth_backdrop_blur|paint_backdrop_blur|optical_blur_overlay" apps/verge/src/pages/home/number_flow.rs 2>/dev/null || true)"
if [[ -z "$NF_BLUR_HITS" ]]; then
  pass "Zero screen-space backdrop blur hard cuts in number_flow.rs"
else
  fail "Found screen-space backdrop blur in number_flow.rs:"
  printf '%s\n' "$NF_BLUR_HITS" >&2
fi

# Gate 13: Zero hardcoded numeric spacing literals in pages/view/gui.
RAW_SPACE_HITS="$(grep -rnE "\.(p|px|py|pt|pb|pl|pr|m|mx|my|mt|mb|ml|mr|gap|gap_x|gap_y)\(px\(-?[0-9]" apps/verge/src/pages/ apps/verge/src/view/ apps/verge/src/view.rs apps/verge/src/gui.rs --exclude='tests.rs' --exclude='dialog_mechanism_tests.rs' 2>/dev/null || true)"
if [[ -z "$RAW_SPACE_HITS" ]]; then
  pass "Zero hardcoded numeric spacing literals in pages/view/gui"
else
  fail "Found hardcoded numeric spacing literals (use cell_ui::tokens::space::* or metrics::*):"
  printf '%s\n' "$RAW_SPACE_HITS" | head -n 40 >&2
fi

# Gate 14: Zero hardcoded line_height(px( / font_weight( / font_medium( in pages/view/gui.
RAW_TYPE_HELPER_HITS="$(grep -rnE "\.(line_height\(px\(|font_weight\(|font_medium\()" apps/verge/src/pages/ apps/verge/src/view/ apps/verge/src/view.rs apps/verge/src/gui.rs --exclude='tests.rs' --exclude='dialog_mechanism_tests.rs' 2>/dev/null || true)"
if [[ -z "$RAW_TYPE_HELPER_HITS" ]]; then
  pass "Zero hardcoded line_height/font_weight/font_medium helpers in pages/view/gui"
else
  fail "Found hardcoded typography helpers (use cell_ui::tokens::style::* via type_style):"
  printf '%s\n' "$RAW_TYPE_HELPER_HITS" | head -n 40 >&2
fi

# Gate 15: Zero hardcoded CJK UI strings outside locales/, keywords/aliases arrays, and tests.
if python3 - <<'PY'
import glob, pathlib, re, sys
files = sorted(set(
    glob.glob("apps/verge/src/pages/**/*.rs", recursive=True)
    + glob.glob("apps/verge/src/view/**/*.rs", recursive=True)
    + ["apps/verge/src/view.rs", "apps/verge/src/gui.rs"]
))
files = [f for f in files if not f.endswith(("tests.rs", "dialog_mechanism_tests.rs"))]
pat = re.compile(r'"[^"\n]*[\u4e00-\u9fff]+[^"\n]*"')
bad = []
for f in files:
    in_test = False
    depth = 0
    in_kw = False
    kw_depth = 0
    for i, line in enumerate(pathlib.Path(f).read_text(encoding="utf-8").splitlines(), 1):
        s = line.strip()
        if s.startswith("//"):
            continue
        if s.startswith("#[cfg(test)]"):
            in_test = True; depth = 0; continue
        if in_test:
            depth += line.count("{") - line.count("}")
            if depth <= 0 and ("}" in line or s.endswith(";")):
                in_test = False
            continue
        if "keywords" in line or "aliases" in line or "github_row(" in line:
            in_kw = True
            kw_depth = line.count("[") - line.count("]") + line.count("(") - line.count(")")
            if kw_depth <= 0:
                in_kw = False
            continue
        if in_kw:
            kw_depth += line.count("[") - line.count("]") + line.count("(") - line.count(")")
            if kw_depth <= 0:
                in_kw = False
            continue
        if any(k in line for k in ("assert", "panic!", "eprintln!", "println!", "tracing::", "log::", "debug_selector")):
            continue
        for m in pat.finditer(line):
            bad.append(f"{f}:{i}: {m.group(0)[:80]}")
if bad:
    print("\n".join(bad[:40]), file=sys.stderr)
    sys.exit(1)
PY
then
  pass "Zero hardcoded CJK UI strings outside locales/ and search keywords"
else
  fail "Found hardcoded CJK UI strings in pages/view/gui (move to locales/en.json & zh-CN.json)"
fi

# Gate 16: Zero hardcoded English UI prose strings in label/placeholder/title/description/Empty/Badge/tip calls.
if python3 - <<'PY'
import glob, pathlib, re, sys
files = sorted(set(
    glob.glob("apps/verge/src/pages/**/*.rs", recursive=True)
    + glob.glob("apps/verge/src/view/**/*.rs", recursive=True)
    + ["apps/verge/src/view.rs", "apps/verge/src/gui.rs"]
))
files = [f for f in files if not f.endswith(("tests.rs", "dialog_mechanism_tests.rs"))]
pat = re.compile(r'(?:\.(?:label|placeholder|title|description)\(|(?:Empty|Badge)::new\(|\btip\()\s*"([A-Za-z][^"\n]*)"')
allow = {
    "Cell GPUI · Hugeicons",
    "GET / POST",
    "User-Agent",
    "nd_...",
    "socks5://user:pass@host:1080#Alias",
    "JP-Relay-01",
    "Proxy, AI-Residential",
    "hk-provider",
    "Entry-CN",
    "name contains 'IEPL'",
    "AI-Residential",
    "US-Home, DIRECT",
    "Auto",
    "US-Home",
    "DOMAIN-SUFFIX,openai.com,Proxy",
    "DOMAIN-SUFFIX,corp.internal,DIRECT",
    "DOMAIN,ads.example.com,REJECT",
    "legacy-tracker.example",
    "scripts/custom-transform.js",
    r"any:53\ntcp://any:53",
    "verge",
}
tech_pat = re.compile(r'^[A-Z0-9_./:-]+$|^https?://\S+$|^127\.\S+$|^[\w-]+\.(?:yaml|yml|json|toml|js|pem|crt)$|^(?:GET|POST|PUT|DELETE|PATCH|HEAD|OPTIONS|CONNECT|DIRECT|PROXY|REJECT|TCP|UDP|HTTP|HTTPS|SSE|WS|DNS|TUN|MitM|MCP|IPv4|IPv6|ASN|ISP|TLS|URL|ID|YAML|JSON|OK|Beta|Dev|Verge|Mihomo|Tap|Tailscale|macOS|Linux|Windows|GitHub|Cell)$')
bad = []
for f in files:
    in_test = False
    depth = 0
    for i, line in enumerate(pathlib.Path(f).read_text(encoding="utf-8").splitlines(), 1):
        s = line.strip()
        if s.startswith("//"):
            continue
        if s.startswith("#[cfg(test)]"):
            in_test = True; depth = 0; continue
        if in_test:
            depth += line.count("{") - line.count("}")
            if depth <= 0 and ("}" in line or s.endswith(";")):
                in_test = False
            continue
        for m in pat.finditer(line):
            val = m.group(1)
            if val in allow or tech_pat.fullmatch(val):
                continue
            bad.append(f"{f}:{i}: {val[:80]}")
if bad:
    print("\n".join(bad[:40]), file=sys.stderr)
    sys.exit(1)
PY
then
  pass "Zero hardcoded English UI prose strings outside locales/ and technical allowlist"
else
  fail "Found hardcoded English UI prose strings in pages/view/gui (move to locales/en.json & zh-CN.json)"
fi

# Gate 17: Ensure 3D Switch subtracts 1px Surface border from TRACK_INSET via INNER_PAD (prevents skewed thumb regression).
if grep -q "const INNER_PAD: f32 = TRACK_INSET - BORDER_WIDTH;" crates/cell-ui/src/components/switch.rs \
  && grep -q "\.top(px(INNER_PAD))" crates/cell-ui/src/components/switch.rs \
  && grep -q "\.left(px(INNER_PAD" crates/cell-ui/src/components/switch.rs; then
  pass "Switch thumb uses INNER_PAD (strict horizontal/vertical centering inside bordered track)"
else
  fail "Switch thumb centering invariant broken in crates/cell-ui/src/components/switch.rs"
fi

exit "$FAILED"
