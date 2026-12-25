# Changelog

All notable changes to CaelJson will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-25

### Added
- Wave 1 desktop application built on `cael-kit` (`v0.1.0`): single-binary offline JSON and JSONL/NDJSON viewer & inspector with `tao` 0.38 and `wry` 0.58.
- Pure-Rust iterative (zero-recursion) JSON flat-arena indexer (`MAX_FILE_BYTES = 256 MiB`, `MAX_SAFE_DEPTH = 512`) with opaque depth-capped subtree summarization, UTF-8 BOM and CRLF/LF/Mixed EOL detection, lossy invalid UTF-8 recovery with structured diagnostics, and BiDi control neutralization.
- Random-access byte-offset JSONL/NDJSON line indexer with on-demand per-line parsing and iterative pretty-printing.
- Cancellable background case-insensitive search over keys, JSONPaths, and values with monotonic `query_id` cancellation and capped results.
- Virtualized keyboard-navigable tree/JSONL viewport (`role="treegrid"`), inspector sidebar with **Copy Value**, **Copy JSONPath**, and **Copy Pretty JSON**, Command Palette (`Ctrl+K`), Preferences (`Ctrl+,`), About modal with opt-in **Check for Updates…**, and opt-in status-bar RAM metrics.
- Hostile-input and synthetic fixture test suite covering `large-50mb.json`, `stream-100k.jsonl`, `deep-nesting.json`, `bidi-spoof.json`, `script-breakout.json`, `crlf-bom.json`, and `malformed-and-invalid-utf8.json`, plus UNC/device/ADS path rejection, CSP nonce generation, config clamping, and zero-hardcoded-hex CSS verification.
- Initial Tier 1 repository baseline, rounded-squircle Amber Gold (`{ }`) icon pipeline, and fixture generator.
