# CaelJSON

**A fast, single-binary offline JSON, JSONL & NDJSON viewer, tree explorer, JSONPath inspector, and editor for Windows and Linux written in Rust.**

Open `.json`, `.jsonl`, and `.ndjson` files directly from your file manager to inspect deeply nested structures, edit in Tree/Raw/Split views, stream large line-delimited logs, filter keys and paths, and copy formatted values—in a single portable Rust binary with zero Electron or Node.js runtime overhead.

## Screenshots

| Light Mode | Dark Mode |
| --- | --- |
| ![CaelJSON Light](docs/screenshots/light.png) | ![CaelJSON Dark](docs/screenshots/dark.png) |

## Highlights

- **Single Portable Binary:** Pure Rust backend (`cael-core`, `cael-shell`, `cael-ui` via `tao` and `wry`) using WebView2 on Windows and WebKitGTK 4.1 on Linux, with vanilla HTML/CSS/JS chrome and zero Node.js runtime.
- **100% Offline & Zero Telemetry:** Opens and inspects local files completely offline with no analytics, crash reporters, or background network calls.
- **Iterative, Large-File Engine:** Zero-recursion flat-arena JSON indexer (`MAX_SAFE_DEPTH = 512`, `MAX_FILE_BYTES = 256 MiB`) handles multi-megabyte JSON documents and deep nesting safely, while random-access byte-offset indexing streams 100k+ line JSONL/NDJSON files smoothly.
- **Inspector & Search:** Side inspector displays full untruncated keys, escaped JSONPaths, byte sizes, types, and iteratively pretty-printed values with **Copy Value**, **Copy JSONPath**, and **Copy Pretty JSON** actions, plus cancellable background search over keys, paths, and values.
- **JSON & JSONL Editing (`Tree` / `Raw` / `Split`):** Create new files (`Ctrl+N`), switch between Tree, Raw, and Split views, edit/add/delete/rename nodes inline, format (**Pretty JSON** / **Minify JSON** / **Compact Lines**), bounded Undo/Redo (`Ctrl+Z`/`Ctrl+Y`), live parse diagnostics, atomic saves preserving UTF-8 BOM & `CRLF`/`LF` line endings, and external-change conflict detection.
- **Accessible & Theme-Aware Chrome:** Built on shared CaelApps WCAG 2.1 AA tokens, 12 built-in themes with hardened dual-directory drop-in `themes/*.css` support (**Open Themes Folder**, **Export Current Theme…**, **Reload Themes**), offline bundled **Atkinson Hyperlegible Next** & **Atkinson Hyperlegible Mono** variable fonts (SIL OFL 1.1) plus drop-in `fonts/`, 66 embedded locales with RTL chrome mirroring (`ar`, `fa`, `ur`), locale-aware alphabetical **Preferences** categories & Language/Theme/Font pickers (`Intl.Collator`), keyboard-first Command Palette (`Ctrl+K`), forced-colors & reduced-motion support, opt-in RAM metrics, and screen-reader announcements.
- **No-Admin Desktop Integration:** Per-user `HKCU\Software\Classes` registration on Windows and XDG `.desktop` + `xdg-mime` registration on Linux, plus `--register` / `--unregister` / `--new-window` CLI flags.

## Security Model

CaelJSON treats every opened `.json`, `.jsonl`, and `.ndjson` file as untrusted input:

1. **Strict CSP with Per-Render Nonce:** Every view uses a fresh 128-bit cryptographic nonce (`default-src 'none'; script-src 'nonce-<nonce>'; connect-src 'none'; frame-src 'none'; object-src 'none'`).
2. **Script-Breakout & BiDi Neutralization:** JSON strings containing `</script>`, `<` / `>` / `&`, `U+2028` / `U+2029` line separators, or Unicode bidirectional override controls (`U+202E`, `U+2066`–`U+2069`) are safely escaped or neutralized before rendering or display in dialogs.
3. **Bounded Parsing & Nesting Safety:** Enforces explicit file size and nesting depth safeguards so pathological or truncated inputs (including invalid UTF-8 byte sequences) fail safely without unbounded recursion or memory exhaustion.
4. **UNC, Device & Symlink Path Blocking:** UNC shares (`\\server\share\...`, `//server/share/...`), raw device paths (`\\?\GLOBALROOT\...`, `\\.\...`), NTFS alternate data streams, and escaping symlinks/reparse points are rejected before filesystem canonicalization.
5. **Local-Only IPC:** Single-instance forwarding uses owner-SID Windows named pipes with `PIPE_REJECT_REMOTE_CLIENTS` on Windows and `0600` Unix domain sockets under `$XDG_RUNTIME_DIR` on Linux.

## Installation & Usage

### Portable Binary

#### Windows
1. Download `caeljson-windows-x64.exe` (or `caeljson-windows-arm64.exe`) from [GitHub Releases](https://github.com/cael-apps/caeljson/releases) and rename to `caeljson.exe` if desired.
2. Launch directly or pass a file path from a terminal:
   ```powershell
   caeljson.exe path\to\data.json
   caeljson.exe path\to\events.jsonl
   ```
3. Register `.json`, `.jsonl`, and `.ndjson` per-user (no admin required):
   ```powershell
   caeljson.exe --register
   caeljson.exe --unregister
   ```

#### Linux
1. Download packages or portable archives for `x64` and `arm64` from [GitHub Releases](https://github.com/cael-apps/caeljson/releases):
   - **Debian / Ubuntu (`.deb`):** `sudo apt install ./caeljson-linux-x64.deb` (or `arm64`)
   - **Fedora / RHEL / openSUSE (`.rpm`):** `sudo dnf install ./caeljson-linux-x64.rpm` (or `arm64`)
   - **Portable archive (`.tar.gz`):** Ensure GTK 3, WebKitGTK 4.1, and Fontconfig are installed (`sudo apt install libgtk-3-0 libwebkit2gtk-4.1-0 fontconfig`), extract `caeljson-linux-x64.tar.gz` (or `caeljson-linux-arm64.tar.gz`), and place `caeljson` on your `PATH`.
2. Register per-user MIME associations (`~/.local/share/applications/caeljson.desktop`):
   ```bash
   caeljson --register
   caeljson --unregister
   ```

### Winget (Windows, once published)
```powershell
winget install Cael.CaelJSON
```

### Localization

CaelJSON embeds **66 built-in locales** (**59 full base locales + 7 sparse regional deltas**, explicitly excluding `ru` and `he`), keeping the JSON tree, raw editor, and inspector value panes LTR even under RTL (`ar`, `fa`, `ur`):

- **Americas & English:** `en-US` (base), `en-GB` (delta → `en-US`), `en-CA` (delta → `en-US`), `en-AU` (delta → `en-GB`), `es-ES`, `es-419` (delta → `es-ES`), `fr-FR`, `fr-CA` (delta → `fr-FR`), `de-DE`, `de-CH` (delta → `de-DE`), `pt-BR`, `pt-PT` (delta → `pt-BR`), `ht`
- **Europe:** `uk`, `pl`, `nl`, `it`, `fi`, `sv`, `nb`, `da`, `cs`, `tr`, `el`, `hu`, `ro`, `ca`, `sk`, `bg`, `hr`, `sr`, `sl`, `lt`, `lv`, `et`, `sq`, `is`, `eu`, `gl`
- **Middle East & Caucasus (RTL noted):** `ar` (RTL), `fa` (RTL), `ka`, `az`
- **Africa:** `sw`, `af`, `am`, `ha`, `yo`
- **Asia (RTL noted):** `ja`, `ko`, `zh-CN`, `zh-TW`, `hi`, `bn`, `ur` (RTL), `ta`, `te`, `mr`, `gu`, `pa`, `kk`, `id`, `ms`, `fil`, `vi`, `th`

Open **Preferences → Language** (`Ctrl+,`; **Preferences** sidebar categories and Language/Color Theme/Font pickers are sorted alphabetically for the active locale via `Intl.Collator`) to switch languages live without restarting (or leave **System default** active to follow your OS locale), inspect any catalog load warnings, reload drop-in files, open your locales folder, or export a JSON template (`caeljson-en-US.json` or the active locale) as a starting point for a custom translation.

Place custom `<tag>.json` catalogs (named by canonical BCP 47 tag, e.g. `fr.json`) in either drop-in folder:

- **App-specific:** `%APPDATA%\Cael\CaelJSON\locales\` (Windows) / `~/.config/cael/caeljson/locales/` (Linux)
- **Shared publisher (all CaelApps):** `%APPDATA%\Cael\locales\` (Windows) / `~/.config/cael/locales/` (Linux)

All non-English built-in catalogs were initially AI-translated — native-speaker corrections are welcome via issues, pull requests, or local drop-in overrides; see [`locales/README.md`](locales/README.md).

### Data Locations
- Settings & recent files: `%APPDATA%\Cael\CaelJSON\config.toml` (Windows) / `~/.config/cael/caeljson/config.toml` (Linux)
- Custom themes & CSS overrides: `%APPDATA%\Cael\CaelJSON\themes\*.css`, shared `%APPDATA%\Cael\themes\*.css`, and `custom.css` (Windows) / `~/.config/cael/caeljson/themes/*.css`, shared `~/.config/cael/themes/*.css`, and `custom.css` (Linux)
- Drop-in custom fonts (`.woff2`, `.ttf`, `.otf`): `%APPDATA%\Cael\CaelJSON\fonts\` and shared `%APPDATA%\Cael\fonts\` (Windows) / `~/.config/cael/caeljson/fonts/` and shared `~/.config/cael/fonts/` (Linux)
- Drop-in locale catalogs: `%APPDATA%\Cael\CaelJSON\locales\*.json` and shared `%APPDATA%\Cael\locales\*.json` (Windows) / `~/.config/cael/caeljson/locales/*.json` and shared `~/.config/cael/locales/*.json` (Linux)
- WebView profile cache: `%LOCALAPPDATA%\Cael\CaelJSON\WebView2` (Windows) / `~/.local/share/cael/caeljson/WebKit` (Linux)

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+N` | New File |
| `Ctrl+O` | Open JSON / JSONL file |
| `Ctrl+S` / `Ctrl+Shift+S` | Save / Save As… |
| `Ctrl+R` / `F5` | Reload file from disk |
| `Ctrl+Z` / `Ctrl+Y` (`Ctrl+Shift+Z`) | Undo / Redo |
| `Ctrl+F` | Find keys, JSONPaths, or values |
| `Ctrl+,` | Open Preferences |
| `Ctrl+K` | Open Command Palette |
| `Ctrl+Shift+T` | Cycle Theme Mode (`System` / `Light` / `Dark`) |
| `Ctrl+Shift+P` | Toggle Always on Top |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | Zoom In / Zoom Out / Reset Zoom |
| `Shift+F10` / `ContextMenu` | Open row context menu |
| `Up` / `Down` / `PageUp` / `PageDown` / `Home` / `End` | Navigate tree or JSONL rows |
| `Enter` / `Space` / `Left` / `Right` | Expand or collapse selected JSON node |
| `Esc` | Close Command Palette, modal, or find bar |

## Building from Source

### Prerequisites
- **Windows:** Windows 10/11 (`x86_64-pc-windows-msvc` or `aarch64-pc-windows-msvc`), stable Rust toolchain, Visual Studio 2022 C++ Build Tools (including `rc.exe` from the Windows SDK), and Microsoft Edge WebView2 Runtime.
- **Linux:** Stable Rust toolchain plus GTK 3, WebKitGTK 4.1, libsoup 3, pkg-config, and Fontconfig (`libgtk-3-dev libwebkit2gtk-4.1-dev libsoup-3.0-dev pkg-config fontconfig` on Debian/Ubuntu).

### Local Setup, Icons & Test Fixtures

Configure local git hooks and path-remapping before building:

```powershell
Set-Location C:\path\to\caeljson
powershell -ExecutionPolicy Bypass -File scripts\setup-local.ps1
```

Regenerate the rounded-squircle application icons (`assets/icon-source.png`, `assets/icon.ico`, `assets/icon_64.rgba`, and Linux PNGs):

```powershell
Set-Location C:\path\to\caeljson
powershell -ExecutionPolicy Bypass -File scripts\build-icon-source.ps1
powershell -ExecutionPolicy Bypass -File scripts\generate-icon.ps1 -EmitLinuxPng
```

Generate the local synthetic and hostile test fixtures (written to gitignored `fixtures/generated/`):

```powershell
Set-Location C:\path\to\caeljson
powershell -ExecutionPolicy Bypass -File scripts\generate-fixtures.ps1
```

This creates deterministic, zero-PII test files in `fixtures/generated/`:
- `large-50mb.json` (`>= 52,428,800` bytes valid JSON)
- `stream-100k.jsonl` (100,000-line valid JSONL stream)
- `hostile/deep-nesting.json` (5,000-level nested JSON)
- `hostile/bidi-spoof.json` (`U+202E`, `U+2066`–`U+2069` BiDi override samples)
- `hostile/script-breakout.json` (`</script><script>alert(1)</script>`, `U+2028`/`U+2029`)
- `hostile/crlf-bom.json` (UTF-8 BOM + CRLF line endings)
- `hostile/malformed-and-invalid-utf8.json` (truncated JSON + `0xFF 0xFE` invalid UTF-8 bytes)

### Build & Test

#### Windows

```powershell
Set-Location C:\path\to\caeljson
cargo test
cargo build --release
```

#### Linux

```bash
cd /path/to/caeljson
sudo apt update && sudo apt install -y libgtk-3-dev libwebkit2gtk-4.1-dev libsoup-3.0-dev pkg-config fontconfig
cargo test
cargo build --release
```

### Keeping `target/` Tidy

Run `python scripts/tidy_builds.py` after the last commit of a ticket or task to keep only the newest 4 dev builds and incremental caches and the newest 1 release build per package (`--look` previews, `--test` runs the self-tests). Do not run it while a build is active on Linux.

## Privacy Policy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it.

- **Zero telemetry:** CaelJSON collects no analytics, usage metrics, crash reports, or personal data. All preferences and local recent-file history remain on your device.
- **User-initiated network requests only:** Clicking **Check for Updates…** in the **About** dialog sends a single HTTPS request to the GitHub Releases API (`https://api.github.com/repos/cael-apps/caeljson/releases/latest`) to check the latest release tag.

## Code Signing Policy

Official release binaries are built exclusively via GitHub Actions from [https://github.com/cael-apps/caeljson](https://github.com/cael-apps/caeljson) with SLSA build-provenance attestations.

### Team Roles
- **Committers and Reviewers:** Repository administrators of `cael-apps/caeljson` (`@vrabant`). All external pull requests are reviewed by a maintainer before merging.
- **Approvers:** Repository administrators of `cael-apps/caeljson` (`@vrabant`), responsible for approving release builds for signing.

All accounts with commit, review, or signing-approval privileges enforce two-factor authentication (2FA).

## License

MIT License — see [LICENSE](LICENSE). Third-party font and crate attributions — see [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
