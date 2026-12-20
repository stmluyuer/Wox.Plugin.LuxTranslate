.PHONY: help install reinstall clean dev lint format test build package

help:
	@echo "  make install   - Install dependencies from the lockfile"
	@echo "  make reinstall - Refresh dependencies from the lockfile"
	@echo "  make clean     - Remove dist"
	@echo "  make dev       - Watch sources and rebuild"
	@echo "  make lint      - Run linter"
	@echo "  make format    - Format source and metadata"
	@echo "  make test      - Run tests"
	@echo "  make build     - Build LuxTranslate into dist"
	@echo "  make package   - Build wox.plugin.luxtranslate.wox (non-Windows: -portable.wox)"

install:
	pnpm install --frozen-lockfile

reinstall:
	pnpm install --frozen-lockfile --force

clean:
	node -e "require('node:fs').rmSync('dist', { recursive: true, force: true })"

dev lint format test build package:
	pnpm run $@
