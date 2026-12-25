# Changelog

All notable changes to CaelJson will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- Initial Tier 1 repository baseline (`README.md`, `CHANGELOG.md`, `LICENSE`, `SECURITY.md`, `.editorconfig`, `.gitattributes`, `.gitignore`, `.cargo/config.toml.example`, `.githooks/*`, `scripts/setup-local.ps1`, `.github/dependabot.yml`, and CI workflows).
- Rounded-squircle Amber Gold (`{ }`) master icon generator (`scripts/build-icon-source.ps1`) and derived icon assets (`assets/icon-source.png`, `assets/icon.ico`, `assets/icon_64.rgba`, `assets/icon-512.png`, `assets/icon-256.png`, `assets/icon-128.png`) via `scripts/generate-icon.ps1`.
- Deterministic synthetic and hostile JSON/JSONL fixture generator (`scripts/generate-fixtures.ps1`) outputting to gitignored `fixtures/generated/`.
