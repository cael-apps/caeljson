use crate::config::AppConfig;
use crate::{APP_META, APP_VERSION};
use cael_core::themes::{self, ThemeInfo};
use cael_core::util::{escape_html_text, strip_bidi_controls};
use cael_shell::appearance::{effective_theme_str, ThemeMode};
use cael_shell::csp::{build_csp, generate_nonce, safe_json_for_script_tag, CspOptions};
use cael_shell::webview::custom_protocol_origin;
use cael_ui::{
    render_html_root_attrs, render_shared_overlays_html, render_skip_link_html,
    render_sr_announcer_html,
};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct BootPayload {
    pub app_name: &'static str,
    pub version: &'static str,
    pub description: &'static str,
    pub repo_url: String,
    pub license_url: String,
    pub theme_mode: ThemeMode,
    pub effective_theme: &'static str,
    pub color_theme: String,
    pub boost_contrast: bool,
    pub backdrop_blur: bool,
    pub match_titlebar_color: bool,
    pub mica_backdrop: bool,
    pub always_on_top: bool,
    pub gpu_acceleration: bool,
    pub show_memory_metrics: bool,
    pub font_size: u32,
    pub indent_size: u32,
    pub themes: Vec<ThemeInfo>,
    pub recent_files: Vec<String>,
    pub is_registered: bool,
    pub is_windows: bool,
    pub initial_file_name: Option<String>,
}

pub fn app_origin() -> String {
    custom_protocol_origin(APP_META.slug)
}

pub fn build_boot_payload(
    cfg: &AppConfig,
    system_dark: bool,
    themes_list: Vec<ThemeInfo>,
    is_registered: bool,
    initial_file_name: Option<&str>,
) -> BootPayload {
    let repo_url = APP_META.repo_url();
    let license_url = format!("{repo_url}/blob/main/LICENSE");
    let safe_recent = cfg
        .recent_files
        .iter()
        .map(|p| strip_bidi_controls(p))
        .collect();
    BootPayload {
        app_name: APP_META.display_name,
        version: APP_VERSION,
        description: APP_META.description,
        repo_url,
        license_url,
        theme_mode: cfg.theme_mode,
        effective_theme: effective_theme_str(cfg.theme_mode, system_dark),
        color_theme: cfg.color_theme.clone(),
        boost_contrast: cfg.boost_contrast,
        backdrop_blur: cfg.backdrop_blur,
        match_titlebar_color: cfg.match_titlebar_color,
        mica_backdrop: cfg.mica_backdrop,
        always_on_top: cfg.always_on_top,
        gpu_acceleration: cfg.gpu_acceleration,
        show_memory_metrics: cfg.show_memory_metrics,
        font_size: cfg.font_size,
        indent_size: cfg.indent_size,
        themes: themes_list,
        recent_files: safe_recent,
        is_registered,
        is_windows: cfg!(target_os = "windows"),
        initial_file_name: initial_file_name.map(strip_bidi_controls),
    }
}

pub fn render_shell_html(
    cfg: &AppConfig,
    boot: &BootPayload,
    theme_css: &str,
    custom_css: &str,
) -> String {
    let nonce = generate_nonce();
    let origin = app_origin();
    let csp = build_csp(&CspOptions {
        nonce: &nonce,
        app_origin: &origin,
        extra_img_origins: &[],
        allow_remote_https_images: false,
        allow_data_images: true,
        allow_unsafe_inline_styles: true,
    });
    let mode_str = match cfg.theme_mode {
        ThemeMode::System => "system",
        ThemeMode::Light => "light",
        ThemeMode::Dark => "dark",
    };
    let root_attrs = render_html_root_attrs(
        boot.effective_theme,
        mode_str,
        cfg.boost_contrast,
        cfg.backdrop_blur,
    );
    let safe_theme_css = themes::neutralize_style_close(theme_css);
    let safe_custom_css = themes::neutralize_style_close(custom_css);
    let boot_json = safe_json_for_script_tag(boot);
    let skip_link = render_skip_link_html("main-pane", "Skip to JSON viewer");
    let sr_announcer = render_sr_announcer_html();
    let overlays = render_shared_overlays_html();
    let title = escape_html_text(APP_META.display_name);

    let font_size = cfg.font_size;
    format!(
        r#"<!DOCTYPE html>
<html {root_attrs} style="--viewer-font-size: {font_size}px;">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="{csp}">
<title>{title}</title>
<link rel="stylesheet" href="/cael/base-tokens.css">
<link rel="stylesheet" href="/cael/chrome.css">
<style id="cael-theme-css">{safe_theme_css}</style>
<style id="cael-custom-css">{safe_custom_css}</style>
<link rel="stylesheet" href="/app.css">
<script nonce="{nonce}">window.__BOOT__={boot_json};</script>
</head>
<body>
<div id="app-root">
  {skip_link}
  {sr_announcer}
  <header id="toolbar" role="toolbar" aria-label="CaelJson toolbar">
    <div class="tb-group">
      <button class="tb-btn" id="btn-open" type="button" title="Open JSON / JSONL file (Ctrl+O)" aria-label="Open file">
        <svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true" focusable="false"><path d="M1.75 1A1.75 1.75 0 0 0 0 2.75v10.5C0 14.216.784 15 1.75 15h12.5A1.75 1.75 0 0 0 16 13.25v-8.5A1.75 1.75 0 0 0 14.25 3H7.5a.25.25 0 0 1-.2-.1l-.9-1.2C6.07 1.26 5.55 1 5 1H1.75Z"/></svg>
        <span>Open</span>
      </button>
      <button class="tb-btn" id="btn-reload" type="button" title="Reload file (Ctrl+R / F5)" aria-label="Reload file" disabled>
        <svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true" focusable="false"><path d="M1.705 8.005a.75.75 0 0 1 .834.656 5.5 5.5 0 0 0 9.592 2.97l-1.204-1.204a.25.25 0 0 1 .177-.427h3.646a.25.25 0 0 1 .25.25v3.646a.25.25 0 0 1-.427.177l-1.38-1.38A7.002 7.002 0 0 1 1.05 8.84a.75.75 0 0 1 .656-.834ZM8 2.5a5.487 5.487 0 0 0-4.131 1.869l1.204 1.204A.25.25 0 0 1 4.896 6H1.25A.25.25 0 0 1 1 5.75V2.104a.25.25 0 0 1 .427-.177l1.38 1.38A7.002 7.002 0 0 1 14.95 7.16a.75.75 0 0 1-1.49.178A5.5 5.5 0 0 0 8 2.5Z"/></svg>
      </button>
      <span class="tb-sep" aria-hidden="true"></span>
      <button class="tb-btn" id="btn-expand-all" type="button" title="Expand level" aria-label="Expand shallow" disabled>Expand</button>
      <button class="tb-btn" id="btn-collapse-all" type="button" title="Collapse all" aria-label="Collapse all" disabled>Collapse</button>
      <span class="tb-sep" aria-hidden="true"></span>
      <button class="tb-btn" id="btn-find" type="button" title="Find keys, paths, or values (Ctrl+F)" aria-label="Find">
        <svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true" focusable="false"><path d="M10.68 11.74a6 6 0 0 1-7.922-8.982 6 6 0 0 1 8.982 7.922l3.04 3.04a.749.749 0 0 1-.326 1.275.749.749 0 0 1-.734-.215ZM11.5 7a4.499 4.499 0 1 0-8.997 0A4.499 4.499 0 0 0 11.5 7Z"/></svg>
        <span>Find</span>
      </button>
    </div>
    <div class="tb-group tb-center">
      <span id="doc-title" class="tb-doc-title" title="">No file open</span>
    </div>
    <div class="tb-group">
      <button class="tb-btn" id="btn-palette" type="button" title="Command Palette (Ctrl+K)" aria-label="Command palette">Ctrl+K</button>
      <button class="tb-btn" id="btn-theme" type="button" title="Cycle theme mode (Ctrl+Shift+T)" aria-label="Cycle theme mode">Theme</button>
      <button class="tb-btn" id="btn-pin" type="button" title="Toggle Always on Top (Ctrl+Shift+P)" aria-label="Toggle always on top" aria-pressed="false">Pin</button>
      <button class="tb-btn" id="btn-prefs" type="button" title="Preferences (Ctrl+,)" aria-label="Preferences">Prefs</button>
      <button class="tb-btn" id="btn-about" type="button" title="About CaelJson" aria-label="About CaelJson">About</button>
    </div>
  </header>

  <div id="diagnostic-banner" class="cj-banner hidden" role="alert" aria-live="assertive">
    <span id="diagnostic-banner-text" class="cj-banner-text"></span>
    <button class="tb-btn" id="diagnostic-banner-close" type="button" aria-label="Dismiss notice">✕</button>
  </div>

  <div id="progress-bar-wrap" class="cj-progress-wrap hidden" aria-live="polite">
    <progress id="work-progress" aria-label="Indexing or searching"></progress>
    <span id="work-progress-label" class="cj-progress-label">Working…</span>
  </div>

  <div id="find-bar" class="hidden" role="search" aria-label="Find in JSON">
    <input id="find-input" type="text" placeholder="Find key, path, or value…" autocomplete="off" spellcheck="false" aria-label="Search query">
    <span id="find-count" aria-live="polite"></span>
    <button class="tb-btn" id="find-prev" type="button" title="Previous match (Shift+Enter)" aria-label="Previous match" disabled>↑</button>
    <button class="tb-btn" id="find-next" type="button" title="Next match (Enter)" aria-label="Next match" disabled>↓</button>
    <button class="tb-btn" id="find-close" type="button" title="Close find (Esc)" aria-label="Close find">✕</button>
  </div>

  <div id="workspace" class="cj-workspace">
    <main id="main-pane" class="cj-main-pane" tabindex="-1">
      <div id="empty-state" class="cj-empty-state">
        <img class="cj-empty-icon" src="/icon-128.png" alt="">
        <h1>CaelJson</h1>
        <p>Fast offline viewer &amp; inspector for JSON, JSONL, and NDJSON files.</p>
        <div class="cj-empty-actions">
          <button class="about-btn about-btn-primary" id="btn-empty-open" type="button">Open File…</button>
        </div>
        <div id="recent-files-wrap" class="cj-recent-wrap hidden">
          <h2>Recent Files</h2>
          <ul id="recent-files-list" class="cj-recent-list"></ul>
        </div>
      </div>

      <div id="viewport" class="cj-viewport hidden" tabindex="0" role="treegrid" aria-label="JSON structure viewer">
        <div id="viewport-spacer" class="cj-viewport-spacer">
          <div id="viewport-rows" class="cj-viewport-rows"></div>
        </div>
      </div>
    </main>

    <aside id="inspector" class="cj-inspector" aria-label="Node inspector">
      <div class="cj-inspector-header">
        <h2 id="inspector-title">Inspector</h2>
        <span id="inspector-kind" class="cj-kind-badge hidden"></span>
      </div>
      <div id="inspector-empty" class="cj-inspector-empty">Select a node or line to inspect its full value and JSONPath.</div>
      <div id="inspector-content" class="cj-inspector-content hidden">
        <div class="cj-field">
          <div class="cj-field-label">Key / Index</div>
          <div id="insp-key" class="cj-field-value cj-mono" tabindex="0"></div>
        </div>
        <div class="cj-field">
          <div class="cj-field-label">JSONPath</div>
          <div id="insp-path" class="cj-field-value cj-mono" tabindex="0"></div>
        </div>
        <div class="cj-meta-row">
          <span id="insp-type" class="cj-meta-pill"></span>
          <span id="insp-size" class="cj-meta-pill"></span>
          <span id="insp-bidi" class="cj-meta-pill cj-pill-warn hidden">BiDi controls detected</span>
          <span id="insp-capped" class="cj-meta-pill cj-pill-warn hidden">Depth capped</span>
        </div>
        <div class="cj-copy-actions">
          <button class="about-btn" id="btn-copy-value" type="button">Copy Value</button>
          <button class="about-btn" id="btn-copy-path" type="button">Copy JSONPath</button>
          <button class="about-btn" id="btn-copy-pretty" type="button">Copy Pretty JSON</button>
        </div>
        <div class="cj-field cj-field-grow">
          <div class="cj-field-label">Value Preview</div>
          <pre id="insp-preview" class="cj-preview cj-mono" tabindex="0"></pre>
        </div>
      </div>
    </aside>
  </div>

  <footer id="status-bar" aria-label="Document status">
    <div class="sb-left-zone">
      <span id="sb-mode" class="sb-item">Ready</span>
      <span class="sb-sep" aria-hidden="true"></span>
      <span id="sb-count" class="sb-item sb-mono">0 items</span>
      <span class="sb-sep" aria-hidden="true"></span>
      <span id="sb-size" class="sb-item sb-mono">0 B</span>
      <span class="sb-sep" aria-hidden="true"></span>
      <span id="sb-encoding" class="sb-item">UTF-8</span>
      <span id="sb-depth-warn" class="sb-item cj-sb-warn hidden"></span>
    </div>
    <div class="sb-right-zone">
      <span id="sb-memory" class="sb-item sb-mono hidden"></span>
      <span id="sb-selection" class="sb-item sb-mono"></span>
    </div>
  </footer>

  {overlays}
</div>
<script nonce="{nonce}" src="/cael/chrome.js"></script>
<script nonce="{nonce}" src="/app.js"></script>
</body>
</html>
"#
    )
}
