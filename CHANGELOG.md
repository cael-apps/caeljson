# Changelog

All notable changes to CaelJSON will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0] - 2026-12-25

### Added
- Initial **CaelJSON** release built on `cael-kit` `v0.2.2`: single-binary offline JSON, JSONL & NDJSON viewer, tree explorer, and JSONPath inspector for Windows (`x64`/`ARM64`) and Linux (`x64`/`ARM64`).
- Pure-Rust iterative (zero-recursion) JSON flat-arena indexer (`MAX_FILE_BYTES = 256 MiB`, `MAX_SAFE_DEPTH = 512`) with opaque depth-capped subtree summarization, UTF-8 BOM and CRLF/LF/Mixed EOL detection, lossy invalid UTF-8 recovery with structured diagnostics, and BiDi control neutralization.
- Random-access byte-offset JSONL/NDJSON line indexer with on-demand per-line parsing and iterative pretty-printing.
- Cancellable background case-insensitive search over keys, JSONPaths, and values with monotonic `query_id` cancellation and capped results.
- Virtualized keyboard-navigable tree/JSONL viewport (`role="treegrid"`) with `24×24` SVG chevron disclosure buttons, Inspector sidebar with non-collapsing fields (**Copy Value**, **Copy JSONPath**, **Copy Pretty JSON**), CaelMark-standardized toolbar/menus (`File`, `Edit`, `View`, `Commands`, `About`), `zoom_percent` (`50%`–`250%`), Always-on-Top pushpin, Command Palette (`Ctrl+K`), Preferences (`Ctrl+,`), standardized About modal with linked `MIT License`, opt-in throttled **Check for Updates…** (in-flight guard + 5 min success / 60 s error cache + 30 s UI cooldown), and opt-in status-bar RAM metrics.
- Hostile-input and synthetic fixture test suite covering `large-50mb.json`, `stream-100k.jsonl`, `deep-nesting.json`, `bidi-spoof.json`, `script-breakout.json`, `crlf-bom.json`, and `malformed-and-invalid-utf8.json`, plus UNC/device/ADS path rejection, CSP nonce generation, config clamping, and zero-hardcoded-hex CSS verification.
- Tier 1 repository baseline, Linux `.desktop`/`.deb`/`.rpm` packaging metadata, GitHub Actions release workflow with SLSA attestations, rounded-squircle Amber Gold (`{ }`) icon pipeline, and fixture generator.
