# Windows overlay commands. Keep Git in WSL if you like; run these from the Windows checkout.
#
# Window 1: make dev
# Window 2: make run
#
# Do not use npm run tauri dev for this debug overlay.
# make build compiles a release exe and does not publish.
# make release VERSION=0.1.1 writes VERSION into src-tauri/Cargo.toml and
# src-tauri/tauri.conf.json, builds, copies Bards-Div-Master.exe, and creates
# GitHub release v0.1.1. Those version file edits stay uncommitted.
# GNU Make 3.81 on Windows runs recipes with cmd.exe, so release uses scripts/release.cmd.

.PHONY: help dev run build release

.DEFAULT_GOAL := help

help:
	@echo make help                      Show this list of commands
	@echo make dev                       Start the Vite dev server. Leave it running in window 1.
	@echo make run                       Build the debug exe and start the overlay. Use window 2 after make dev.
	@echo make build                     Build the release exe with npm run tauri build. Does not publish.
	@echo make release VERSION=0.1.1     Write VERSION into the app files, build, copy Bards-Div-Master.exe, and create GitHub release v0.1.1.
	@echo                                Refuses if VERSION is missing or that release already exists. Leaves the version file edits uncommitted.

dev:
	npm run dev

run:
	cargo build --manifest-path src-tauri/Cargo.toml
	src-tauri/target/debug/poe2-div-master.exe

build:
	npm run tauri build

release:
	call scripts\release.cmd check "$(VERSION)"
	call scripts\release.cmd stamp "$(VERSION)"
	$(MAKE) build
	call scripts\release.cmd publish "$(VERSION)"
