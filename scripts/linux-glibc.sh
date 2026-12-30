#!/usr/bin/env bash
set -euo pipefail
# Include every ELF shipped in the archive. Static sidecars have no version needs.
LC_ALL=C readelf --version-info "$1"/{verge-gpui,helper/verge-helper,sidecar/verge-mihomo,bin/verge-tapd} \
    | grep -oE 'GLIBC_[0-9]+(\.[0-9]+)+' | cut -d_ -f2 | sort -Vu | tail -1
