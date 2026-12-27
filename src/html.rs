use crate::config::{AppConfig, JsonFormatMode};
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
    pub show_inspector: bool,
    pub font_size: u32,
    pub zoom_percent: u32,
    pub indent_size: u32,
    pub open_format: JsonFormatMode,
    pub save_format: JsonFormatMode,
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
    let license_url = "https://opensource.org/license/mit".to_string();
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
        show_inspector: cfg.show_inspector,
        font_size: cfg.font_size,
        zoom_percent: cfg.zoom_percent,
        indent_size: cfg.indent_size,
        open_format: cfg.open_format,
        save_format: cfg.save_format,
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
    let title_raw = match boot.initial_file_name.as_deref() {
        Some(name) if !name.is_empty() => {
            let clean: String = strip_bidi_controls(name)
                .chars()
                .filter(|c| !c.is_control() && !matches!(*c, '\u{2028}' | '\u{2029}'))
                .collect();
            let clean = clean.trim();
            if clean.is_empty() {
                APP_META.display_name.to_string()
            } else {
                format!("{} - {clean}", APP_META.display_name)
            }
        }
        _ => APP_META.display_name.to_string(),
    };
    let title = escape_html_text(&title_raw);

    let font_size = cfg.font_size;
    let zoom_scale = f64::from(cfg.zoom_percent) / 100.0;
    let row_height = ((26.0 * zoom_scale).round() as u32).max(20);
    let inspector_hidden = if cfg.show_inspector { "" } else { " hidden" };
    format!(
        r#"<!DOCTYPE html>
<html {root_attrs} style="--viewer-font-size: {font_size}px; --zoom-scale: {zoom_scale:.2}; --cj-row-height: {row_height}px;">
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
  <header id="toolbar" role="toolbar" aria-label="CaelJSON toolbar"></header>

  <div id="diagnostic-banner" class="cj-banner hidden" role="alert" aria-live="assertive">
    <span id="diagnostic-banner-text" class="cj-banner-text"></span>
    <button class="tb-btn" id="diagnostic-banner-close" type="button" aria-label="Dismiss notice">✕</button>
  </div>

  <div id="conflict-banner" class="cj-banner cj-banner-conflict hidden" role="alert" aria-live="assertive">
    <span id="conflict-banner-text" class="cj-banner-text">This file changed on disk.</span>
    <div class="cj-banner-actions">
      <button class="about-btn about-btn-primary" id="btn-conflict-reload" type="button">Reload from Disk</button>
      <button class="about-btn" id="btn-conflict-keep" type="button">Keep My Edits</button>
    </div>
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
        <h1>CaelJSON</h1>
        <p>Fast offline viewer &amp; editor for JSON, JSONL, and NDJSON files.</p>
        <div class="cj-empty-actions">
          <button class="about-btn about-btn-primary" id="btn-empty-open" type="button">Open File…</button>
          <button class="about-btn" id="btn-empty-new" type="button">New File</button>
        </div>
        <div id="recent-files-wrap" class="cj-recent-wrap hidden">
          <h2>Recent Files</h2>
          <ul id="recent-files-list" class="cj-recent-list"></ul>
        </div>
      </div>

      <div id="view-split" class="cj-view-split hidden">
        <div id="viewport" class="cj-viewport" tabindex="0" role="treegrid" aria-label="JSON structure viewer">
          <div id="viewport-spacer" class="cj-viewport-spacer">
            <div id="viewport-rows" class="cj-viewport-rows"></div>
          </div>
        </div>
      </div>
    </main>

    <aside id="inspector" class="cj-inspector{inspector_hidden}" aria-label="Node inspector">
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
        <div id="insp-edit-error" class="cj-edit-error hidden" role="alert" aria-live="polite"></div>
        <div id="insp-edit-key-wrap" class="cj-edit-section hidden">
          <label class="cj-field-label" for="insp-key-input">Rename Key</label>
          <div class="cj-edit-row">
            <input id="insp-key-input" class="cj-input cj-mono" type="text" autocomplete="off" spellcheck="false">
            <button class="about-btn" id="btn-rename-key" type="button">Rename</button>
          </div>
        </div>
        <div id="insp-edit-value-wrap" class="cj-edit-section hidden">
          <div class="cj-edit-header-row">
            <label class="cj-field-label" for="insp-type-select">Edit Value</label>
            <select id="insp-type-select" class="cj-select" aria-label="Value type">
              <option value="string">string</option>
              <option value="number">number</option>
              <option value="bool">boolean</option>
              <option value="null">null</option>
            </select>
          </div>
          <textarea id="insp-val-input" class="cj-val-textarea cj-mono" rows="3" spellcheck="false" aria-label="Value editor"></textarea>
          <select id="insp-bool-select" class="cj-select hidden" aria-label="Boolean value">
            <option value="true">true</option>
            <option value="false">false</option>
          </select>
          <div class="cj-edit-row">
            <button class="about-btn about-btn-primary" id="btn-apply-val" type="button">Apply</button>
          </div>
        </div>
        <div id="insp-add-child-wrap" class="cj-edit-section hidden">
          <div class="cj-field-label" id="insp-add-label">Add Child</div>
          <input id="insp-add-key" class="cj-input cj-mono hidden" type="text" placeholder="Key name" autocomplete="off" spellcheck="false" aria-label="New child key">
          <div class="cj-edit-row">
            <select id="insp-add-type" class="cj-select" aria-label="New child type">
              <option value="string">string</option>
              <option value="number">number</option>
              <option value="bool">boolean</option>
              <option value="null">null</option>
              <option value="object">object {{}}</option>
              <option value="array">array []</option>
            </select>
            <input id="insp-add-val" class="cj-input cj-mono" type="text" placeholder="Value" autocomplete="off" spellcheck="false" aria-label="New child value">
            <select id="insp-add-bool" class="cj-select hidden" aria-label="New child boolean">
              <option value="true">true</option>
              <option value="false">false</option>
            </select>
            <button class="about-btn" id="btn-add-child" type="button">Add</button>
          </div>
        </div>
        <div id="insp-jsonl-actions" class="cj-edit-section hidden">
          <div class="cj-field-label">JSONL Record</div>
          <div class="cj-edit-row">
            <input id="insp-jsonl-add-val" class="cj-input cj-mono" type="text" placeholder='{{"key": "value"}}' autocomplete="off" spellcheck="false" aria-label="New JSONL record">
            <button class="about-btn" id="btn-jsonl-add-line" type="button">Add Line</button>
          </div>
          <div class="cj-edit-row">
            <button class="about-btn cj-btn-danger" id="btn-jsonl-delete-line" type="button">Delete Line</button>
          </div>
        </div>
        <div id="insp-node-danger-wrap" class="cj-edit-section hidden">
          <button class="about-btn cj-btn-danger" id="btn-delete-node" type="button">Delete Node</button>
        </div>
        <div class="cj-field cj-field-grow">
          <div class="cj-field-label">Value Preview</div>
          <pre id="insp-preview" class="cj-preview cj-mono" tabindex="0"></pre>
        </div>
      </div>
    </aside>
  </div>

  <footer id="status-bar" aria-label="Document status"></footer>

  {overlays}
</div>
<script nonce="{nonce}" src="/cael/chrome.js"></script>
<script nonce="{nonce}" src="/app.js"></script>
</body>
</html>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_shell_title_format_and_sanitization() {
        let cfg = AppConfig::default();
        let boot_empty = build_boot_payload(&cfg, false, Vec::new(), false, None);
        let html_empty = render_shell_html(&cfg, &boot_empty, "", "");
        assert!(html_empty.contains("<title>CaelJSON</title>"));
        assert!(!html_empty.contains("CaelJson"));
        assert!(!html_empty.contains("Prefs"));

        let boot_file = build_boot_payload(&cfg, false, Vec::new(), false, Some("data.json"));
        let html_file = render_shell_html(&cfg, &boot_file, "", "");
        assert!(html_file.contains("<title>CaelJSON - data.json</title>"));

        let boot_hostile = build_boot_payload(
            &cfg,
            false,
            Vec::new(),
            false,
            Some("a\u{2028}b\u{2029}c\r\n</title>.json"),
        );
        let html_hostile = render_shell_html(&cfg, &boot_hostile, "", "");
        assert!(html_hostile.contains("<title>CaelJSON - abc&lt;/title&gt;.json</title>"));
    }
}
