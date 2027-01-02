# Windows overlay commands. Keep Git in WSL if you like; run these from the Windows checkout.
#
# Window 1: make dev
# Window 2: make run
#
# Do not use npm run tauri dev for this debug overlay.
# make build compiles a release exe and does not publish.
# make release VERSION=0.1.1 builds, copies Bards-Div-Master.exe, and creates GitHub release v0.1.1.

.PHONY: help dev run build release

.DEFAULT_GOAL := help

RELEASE_EXE := src-tauri/target/release/poe2-div-master.exe
RELEASE_ASSET := Bards-Div-Master.exe

help:
	@echo make help                      Show this list of commands
	@echo make dev                       Start the Vite dev server. Leave it running in window 1.
	@echo make run                       Build the debug exe and start the overlay. Use window 2 after make dev.
	@echo make build                     Build the release exe with npm run tauri build. Does not publish.
	@echo make release VERSION=0.1.1     Build, copy Bards-Div-Master.exe, and create GitHub release v0.1.1.
	@echo                                Refuses if VERSION is missing or that release already exists.

dev:
	npm run dev

run:
	cargo build --manifest-path src-tauri/Cargo.toml
	src-tauri/target/debug/poe2-div-master.exe

build:
	npm run tauri build

release:
	$(if $(strip $(VERSION)),,$(error VERSION is required. Example: make release VERSION=0.1.1))
	@if gh release view "v$(VERSION)" >/dev/null 2>&1; then \
		echo "Release v$(VERSION) already exists. Refusing to replace it."; \
		exit 1; \
	fi
	$(MAKE) build
	cp "$(RELEASE_EXE)" "$(RELEASE_ASSET)"
	gh release create "v$(VERSION)" "$(RELEASE_ASSET)" --title "Bards Div Master $(VERSION)" --notes "Windows release of Bards Div Master. Run $(RELEASE_ASSET). Node and Rust are not required. Microsoft Edge WebView2 is required; current Windows 10 and Windows 11 usually already have it."
