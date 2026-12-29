# Changelog

All notable changes to CaelJSON will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.6.0] - 2026-12-29

### Changed
- **Structured Toolbar Slots (`cael-kit v0.10.0`):** Updated `cael-core`, `cael-shell`, and `cael-ui` to `cael-kit v0.10.0` and migrated `renderToolbar()` from `quickActions` to canonical `standardActions` (`reload`, `sidebar`, `find`) while keeping existing IDs, tooltips, and handlers. Bumped app version to `0.6.0`.
- **Stable Theme Button:** Adopted the centered `84px` `#btn-theme` from `cael-kit v0.10.0` so cycling theme modes no longer shifts adjacent toolbar controls.
- **UI Conformance Suite:** Updated `scripts/ci/cael_ui_conformance.py` and `ui-test/run_ui_test.py` with `assert_standard_toolbar` checks.

### Added
- **Automated `cael-kit` Sync Workflow:** Added `.github/workflows/sync-cael-kit.yml` delegating to the reusable org workflow on `cael-kit-release` dispatch or manual trigger.

## [0.5.0] - 2026-12-28

### Added
- **Configurable Light & Dark Accent / Highlight Colors (`cael-kit v0.9.0`):** Updated `cael-core`, `cael-shell`, and `cael-ui` to `cael-kit v0.9.0` and added independent `accent_light` and `accent_dark` preferences in **Preferences → Appearance** (right after **Color Theme**), supporting curated WCAG-safe presets, custom `#rgb`/`#rrggbb` hex inputs with live preview and contrast warnings, and strict precedence (`theme CSS` → `accent overrides` → `custom.css`) inside `<style id="cael-theme-style">`. Bumped app version to `0.5.0`.

## [0.4.0] - 2026-12-28

### Changed
- **Standardized External Link Confirmation Dialog (Option A, `cael-kit v0.8.0`):** Updated `cael-core`, `cael-shell`, and `cael-ui` to `cael-kit v0.8.0` so external links in the About dialog show the exact BiDi-stripped destination URL with **Open in Browser**, **Copy Link** (with confirmation toast), and **Cancel**, plus URL hover tooltips on About links. Bumped app version to `0.4.0`.

## [0.3.0] - 2026-12-27

### Added
- **66-Locale Baseline (`cael-kit v0.7.0`):** Expanded built-in localization from 47 to **66 embedded locales** (**59 full base catalogs + 7 sparse regional deltas**, excluding `ru` and `he`), adding `bn`, `ur` (RTL), `fil`, `ms`, `ta`, `te`, `mr`, `gu`, `pa`, `sr`, `sl`, `lv`, `sq`, `ka`, `az`, `kk`, `is`, `eu`, and `gl`. Bumped app version to `0.3.0` and updated `cael-core`, `cael-shell`, and `cael-ui` to `cael-kit v0.7.0` (including updated CLDR plural rules, `tl` → `fil` alias, and 128 drop-in file cap).

### Fixed
- **Preferences Language Selector Sorting (`cael-kit v0.6.2`):** Bumped `cael-core`, `cael-shell`, and `cael-ui` to `cael-kit v0.6.2` so `#pref-language-select` options are sorted alphabetically after `System default` via `Intl.Collator`.

### Changed
- **UI Conformance Suite:** Updated `scripts/ci/check_locales.py`, `scripts/ci/cael_ui_conformance.py`, and `ui-test/run_ui_test.py` for 66 locales, `ur` RTL mirroring, and alphabetical Preferences category and language option ordering across `ar`, `ur`, and `de-CH` live switches.

## [0.2.1] - 2026-12-27

### Added
- **Tier 2 Playwright UI Conformance Suite (`scripts/ci/cael_ui_conformance.py`, `examples/emit_ui_shell.rs`, `ui-test/`):** Emits the real Rust-rendered HTML shell and verifies 47 locales, RTL/LTR isolation, unlocalized RFC 8259 literals, CLDR plurals, 12 themes, Atkinson/custom font switching, tree/raw/split/search/conflict smoke flows, BiDi-safe warnings, focus traps, `forced-colors`, and `prefers-reduced-motion` in a deduplicated Forgejo `ui` job.
- **Manual Winget Publishing Workflow (`.github/workflows/winget.yml`):** Added `workflow_dispatch`-only Winget release workflow so pushing release tags never auto-submits Winget PRs.

### Fixed
- **Theme Reload Crash (`assets/app.js`):** Bound `const UI = window.CaelUI;` inside `onThemesReloaded` so reloading themes while **Preferences → Appearance** is open no longer throws `ReferenceError: UI is not defined`.
- **Modal Focus Trap (`cael-kit v0.6.1`):** Updated `cael-core`, `cael-shell`, and `cael-ui` to `cael-kit v0.6.1` so `Tab`/`Shift+Tab` stay trapped inside `#palette-modal` and modals containing `tabindex="-1"` buttons.

### Added
- **Hardened Dual-Dir Theme Drop-Ins (`cael-kit v0.6.0`):** Added shared publisher `%APPDATA%\Cael\themes\*.css` / `~/.config/cael/themes/*.css` support (app-specific overrides shared), pre-open symlink/UNC/ADS/size/UTF-8 hardening, **Open Themes Folder**, **Export Current Theme…**, **Reload Themes**, and inline BiDi-stripped theme warning diagnostics in **Preferences → Appearance**.
- **Shared Atkinson Font System (`cael-kit v0.5.0`):** Switched default UI typography to **Atkinson Hyperlegible Next** and monospace typography to **Atkinson Hyperlegible Mono** (bundled offline variable `.woff2`, SIL OFL 1.1) with OS native fallback scripts immediately behind Atkinson. Added **UI Font** and **Monospace Font** pickers (lazy OS font enumeration), **Open Fonts Folder**, **Reload Fonts**, and basename-only BiDi-stripped load warnings in **Preferences → Appearance**, backed by hardened drop-in `fonts/` folders served via opaque `/cael/user-fonts/<id>` routes (`X-Content-Type-Options: nosniff`, `Cache-Control: no-store`). Added `THIRD_PARTY_LICENSES.md` and SIL OFL 1.1 attribution in **About**.
- **47-Locale Full Pack:** Expanded built-in localization from the 5-locale seed to **47 embedded locales** (**40 full base locales + 7 sparse regional deltas**: `en-GB`, `en-CA`, `en-AU`, `es-419`, `fr-CA`, `de-CH`, `pt-PT`; explicitly excluding `ru` and `he`), including Persian (`fa`) RTL chrome mirroring, African (`sw`, `af`, `am`, `ha`, `yo`), and Asian (`ja`, `ko`, `zh-CN`, `zh-TW`, `hi`, `id`, `vi`, `th`) packs, and bumped `cael-core`, `cael-shell`, and `cael-ui` to `cael-kit` `v0.4.0`.
- Localization support powered by `cael-kit` (`cael-core::i18n` and `cael-ui` `i18n.js`), embedding gzip-compressed catalogs at build time with lazy decompression.
- **Preferences → Language** (`Ctrl+,`) with OS locale auto-detection (`language = "system"` in `config.toml`), live language switching and RTL chrome layout updates without restarting, **Reload Locales**, **Open Locales Folder**, and clean JSON template export (`caeljson-en-US.json` or the active locale).
- Drop-in user locale catalog loading from `%APPDATA%\Cael\CaelJSON\locales\` / `~/.config/cael/caeljson/locales/` and the shared publisher folder `%APPDATA%\Cael\locales\` / `~/.config/cael/locales/`, enforcing strict UTF-8, JSON, BiDi, and size/count caps (while safe DOM `textContent`/`setAttribute` rendering and HTML/JSON escaping defend against hostile strings at runtime, and `check_locales.py` rejects HTML tags in CI/tests).
- Localized CLI `--help` and `--register`/`--unregister` error output, plus in-app notice/confirmation dialogs.
- `scripts/ci/check_locales.py` catalog validation (`--self-test` and `--strict locales`) wired into GitHub Actions and Forgejo CI.

### Changed
- Upgraded `cael-core`, `cael-shell`, and `cael-ui` dependencies to `cael-kit` `v0.3.3` (including globe icon on **Preferences → Language**), adding logical CSS properties for RTL chrome while keeping technical JSON tree, raw editor, and inspector value panes isolated in LTR.
- Localized `Default` and `High Contrast` theme names in Preferences and the Command Palette via `CaelUI.themeDisplayName` / `CaelUI.orderThemes` (keeping named palette themes and custom user `.css` themes verbatim), with `default` pinned first and remaining themes sorted via `Intl.Collator`.

## [0.1.0] - 2026-12-25

### Added
- Initial **CaelJSON** release built on `cael-kit` `v0.2.2`: single-binary offline JSON, JSONL & NDJSON viewer, tree explorer, and JSONPath inspector for Windows (`x64`/`ARM64`) and Linux (`x64`/`ARM64`).
- Pure-Rust iterative (zero-recursion) JSON flat-arena indexer (`MAX_FILE_BYTES = 256 MiB`, `MAX_SAFE_DEPTH = 512`) with opaque depth-capped subtree summarization, UTF-8 BOM and CRLF/LF/Mixed EOL detection, lossy invalid UTF-8 recovery with structured diagnostics, and BiDi control neutralization.
- Random-access byte-offset JSONL/NDJSON line indexer with on-demand per-line parsing and iterative pretty-printing.
- Cancellable background case-insensitive search over keys, JSONPaths, and values with monotonic `query_id` cancellation and capped results.
- Virtualized keyboard-navigable tree/JSONL viewport (`role="treegrid"`) with `24×24` SVG chevron disclosure buttons, Inspector sidebar with non-collapsing fields (**Copy Value**, **Copy JSONPath**, **Copy Pretty JSON**), CaelMark-standardized toolbar/menus (`File`, `Edit`, `View`, `Commands`, `About`), `zoom_percent` (`50%`–`250%`), Always-on-Top pushpin, Command Palette (`Ctrl+K`), Preferences (`Ctrl+,`), standardized About modal with linked `MIT License`, opt-in throttled **Check for Updates…** (in-flight guard + 5 min success / 60 s error cache + 30 s UI cooldown), and opt-in status-bar RAM metrics.
- Hostile-input and synthetic fixture test suite covering `large-50mb.json`, `stream-100k.jsonl`, `deep-nesting.json`, `bidi-spoof.json`, `script-breakout.json`, `crlf-bom.json`, and `malformed-and-invalid-utf8.json`, plus UNC/device/ADS path rejection, CSP nonce generation, config clamping, and zero-hardcoded-hex CSS verification.
- Tier 1 repository baseline, Linux `.desktop`/`.deb`/`.rpm` packaging metadata, GitHub Actions release workflow with SLSA attestations, rounded-squircle Amber Gold (`{ }`) icon pipeline, and fixture generator.
