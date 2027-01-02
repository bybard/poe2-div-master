# Windows overlay run. Keep Git in WSL if you like; run these from the Windows checkout.
# GNU make is not included with Windows PowerShell. Use overlay.ps1 if make is missing.
#
# Window 1: make dev
# Window 2: make run
#
# Do not use npm run tauri dev for this debug overlay.

.PHONY: dev run help

help:
	@echo Window 1: make dev
	@echo Window 2: make run

dev:
	npm run dev

run:
	cargo build --manifest-path src-tauri/Cargo.toml
	src-tauri/target/debug/poe2-div-master.exe
