SHELL := /bin/sh

.PHONY: dev dev-build dev-stop mihomo mihomo-check mihomo-upgrade tapd tapd-check tapd-upgrade test-tap-e2e release release-run release-size

dev:
	@./scripts/dev.sh

dev-build:
	@./scripts/dev.sh --build-only

dev-stop:
	@./scripts/dev.sh --stop

mihomo:
	@./scripts/ensure-mihomo.sh

mihomo-check:
	@python3 ./scripts/mihomo-release.py check

# Explicitly advance the verified pin and refresh the repository's local cache.
mihomo-upgrade:
	@python3 ./scripts/mihomo-release.py update
	@./scripts/ensure-mihomo.sh

tapd:
	@./scripts/ensure-tapd.sh

tapd-check:
	@python3 ./scripts/tap-release.py check

test-tap-e2e:
	@./scripts/test-tap-e2e.sh

# Explicitly advance the verified pin and refresh the repository's local cache.
tapd-upgrade:
	@python3 ./scripts/tap-release.py update
	@./scripts/ensure-tapd.sh

# Local optimized .app, updater ZIP and drag-to-install DMG.
release:
	@./apps/verge/scripts/build-macos-app.sh
	@$(MAKE) --no-print-directory release-size

# Quit any existing Verge daemon first; VERGE_DATA_DIR can isolate test data.
release-run: release
	@bundle="$${VERGE_DIST_DIR:-./dist}/Verge.app"; "$$bundle/Contents/MacOS/verge-gpui"

release-size:
	@./scripts/release-size.sh
