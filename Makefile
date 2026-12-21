.PHONY: help install reinstall clean dev lint format test legacy-test build package

ifeq ($(OS),Windows_NT)
POWERSHELL ?= powershell.exe
else
POWERSHELL ?= pwsh
endif

BUILD_WASM = $(POWERSHELL) -NoProfile -NonInteractive -File scripts/build-wasm.ps1

help:
	@echo "  make install   - Install the WASI target and fetch locked Rust dependencies"
	@echo "  make clean     - Clean Cargo artifacts for LuxTranslate (keeps packaged files)"
	@echo "  make dev       - Build the debug WASM module"
	@echo "  make lint      - Run Clippy for WASI"
	@echo "  make format    - Format the Rust sources"
	@echo "  make test      - Run the legacy Jest suite (requires pnpm dependencies)"
	@echo "  make build     - Assemble the WASM plugin in target/wox/dist"
	@echo "  make package   - Build target/wox/wox.plugin.luxtranslate.wox"

install reinstall:
	rustup target add wasm32-wasip1
	cargo fetch --locked --target wasm32-wasip1

clean:
	cargo clean --package luxtranslate --target wasm32-wasip1 --target-dir target

dev:
	cargo build --locked --target wasm32-wasip1 --target-dir target

lint:
	cargo clippy --locked --target wasm32-wasip1

format:
	cargo fmt

test: legacy-test

legacy-test:
	pnpm test

build:
	$(BUILD_WASM)

package:
	$(BUILD_WASM) -Package
