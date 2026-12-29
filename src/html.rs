use crate::config::{AppConfig, JsonFormatMode};
use crate::{APP_META, APP_VERSION};
use cael_core::fonts::UserFontsPayload;
use cael_core::i18n::{strip_unsafe_bidi_controls, I18nBootPayload, Localizer};
use cael_core::themes::{self, ThemeInfo, ThemeWarning};
use cael_core::util::{escape_html_text, strip_bidi_controls};
use cael_shell::appearance::{effective_theme_str, ThemeMode};
use cael_shell::csp::{build_csp, generate_nonce, safe_json_for_script_tag, CspOptions};
use cael_shell::webview::custom_protocol_origin;
use cael_ui::{
    render_html_root_attrs_with_locale, render_shared_overlays_html_i18n, render_skip_link_html,
    render_sr_announcer_html,
};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct BootPayload {
    pub app_name: &'static str,
    pub version: &'static str,
    pub description: String,
    pub repo_url: String,
    pub license_url: String,
    pub theme_mode: ThemeMode,
    pub effective_theme: &'static str,
    pub color_theme: String,
    pub accent_light: String,
    pub accent_dark: String,
    pub ui_font: String,
    pub mono_font: String,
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
    pub theme_warnings: Vec<ThemeWarning>,
    pub recent_files: Vec<String>,
    pub is_registered: bool,
    pub is_windows: bool,
    pub initial_file_name: Option<String>,
    pub i18n: I18nBootPayload,
    pub user_fonts: UserFontsPayload,
}

pub fn app_origin() -> String {
    custom_protocol_origin(APP_META.slug)
}

#[allow(clippy::too_many_arguments)]
pub fn build_boot_payload(
    cfg: &AppConfig,
    system_dark: bool,
    themes_list: Vec<ThemeInfo>,
    theme_warnings: Vec<ThemeWarning>,
    is_registered: bool,
    initial_file_name: Option<&str>,
    localizer: &Localizer,
    i18n: I18nBootPayload,
    user_fonts: &UserFontsPayload,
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
        description: strip_unsafe_bidi_controls(localizer.t("caeljson.app.description")),
        repo_url,
        license_url,
        theme_mode: cfg.theme_mode,
        effective_theme: effective_theme_str(cfg.theme_mode, system_dark),
        color_theme: cfg.color_theme.clone(),
        accent_light: themes::sanitize_accent_pref(&cfg.accent_light),
        accent_dark: themes::sanitize_accent_pref(&cfg.accent_dark),
        ui_font: cfg.ui_font.clone(),
        mono_font: cfg.mono_font.clone(),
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
        theme_warnings,
        recent_files: safe_recent,
        is_registered,
        is_windows: cfg!(target_os = "windows"),
        initial_file_name: initial_file_name.map(strip_bidi_controls),
        i18n,
        user_fonts: user_fonts.clone(),
    }
}

pub fn render_shell_html(
    cfg: &AppConfig,
    boot: &BootPayload,
    theme_css: &str,
    custom_css: &str,
    localizer: &Localizer,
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
    let root_attrs = render_html_root_attrs_with_locale(
        localizer.active_locale(),
        localizer.dir().as_str(),
        boot.effective_theme,
        mode_str,
        cfg.boost_contrast,
        cfg.backdrop_blur,
    );
    let safe_theme_css = themes::neutralize_style_close(theme_css);
    let accent_css = themes::render_accent_override_css(&cfg.accent_light, &cfg.accent_dark);
    let safe_custom_css = themes::neutralize_style_close(custom_css);
    let mut theme_style_body = safe_theme_css;
    if !accent_css.is_empty() {
        theme_style_body.push_str("\n/* accent overrides */\n");
        theme_style_body.push_str(&accent_css);
    }
    if !safe_custom_css.trim().is_empty() {
        theme_style_body.push_str("\n/* custom.css */\n");
        theme_style_body.push_str(&safe_custom_css);
    }
    let boot_json = safe_json_for_script_tag(boot);
    let skip_label = strip_unsafe_bidi_controls(localizer.t("caeljson.a11y.skip_to_viewer"));
    let skip_link = render_skip_link_html("main-pane", &skip_label);
    let sr_announcer = render_sr_announcer_html();
    let ctx_menu_label = strip_unsafe_bidi_controls(localizer.t("common.a11y.context_menu"));
    let palette_label = strip_unsafe_bidi_controls(localizer.t("common.a11y.command_palette"));
    let overlays = render_shared_overlays_html_i18n(&ctx_menu_label, &palette_label);

    let t = |key: &str| escape_html_text(&strip_unsafe_bidi_controls(localizer.t(key)));

    let toolbar_aria = t("caeljson.a11y.toolbar");
    let dismiss_notice_aria = t("caeljson.a11y.dismiss_notice");
    let conflict_generic = t("caeljson.banner.conflict_generic");
    let conflict_reload = t("caeljson.banner.conflict_reload");
    let conflict_keep = t("caeljson.banner.conflict_keep");
    let progress_aria = t("caeljson.a11y.progress");
    let progress_working = t("caeljson.progress.working");
    let find_region_aria = t("caeljson.a11y.find_region");
    let find_placeholder = t("caeljson.find.placeholder");
    let search_query_aria = t("caeljson.a11y.search_query");
    let find_prev_title = t("caeljson.find.prev_title");
    let find_prev_aria = t("caeljson.find.prev_aria");
    let find_next_title = t("caeljson.find.next_title");
    let find_next_aria = t("caeljson.find.next_aria");
    let find_close_title = t("caeljson.find.close_title");
    let find_close_aria = t("caeljson.find.close_aria");
    let empty_subtitle = t("caeljson.empty.subtitle");
    let empty_open_file = t("caeljson.empty.open_file");
    let empty_new_file = t("caeljson.empty.new_file");
    let empty_recent_files = t("caeljson.empty.recent_files");
    let viewer_aria = t("caeljson.a11y.viewer");
    let inspector_aria = t("caeljson.a11y.inspector");
    let inspector_title = t("caeljson.inspector.title");
    let inspector_empty = t("caeljson.inspector.empty");
    let key_index = t("caeljson.inspector.key_index");
    let jsonpath_label = t("caeljson.inspector.jsonpath");
    let bidi_detected = t("caeljson.inspector.bidi_detected");
    let depth_capped = t("caeljson.inspector.depth_capped");
    let copy_value = t("caeljson.inspector.copy_value");
    let copy_path = t("caeljson.inspector.copy_path");
    let copy_pretty = t("caeljson.inspector.copy_pretty");
    let rename_key = t("caeljson.inspector.rename_key");
    let rename = t("caeljson.inspector.rename");
    let edit_value = t("caeljson.inspector.edit_value");
    let value_type_aria = t("caeljson.a11y.value_type");
    let type_string = t("caeljson.inspector.type_string");
    let type_number = t("caeljson.inspector.type_number");
    let type_boolean = t("caeljson.inspector.type_boolean");
    let type_null = t("caeljson.inspector.type_null");
    let type_object = t("caeljson.inspector.type_object");
    let type_array = t("caeljson.inspector.type_array");
    let value_editor_aria = t("caeljson.a11y.value_editor");
    let bool_value_aria = t("caeljson.a11y.bool_value");
    let apply_label = t("caeljson.inspector.apply");
    let add_child = t("caeljson.inspector.add_child");
    let key_name_placeholder = t("caeljson.inspector.key_name_placeholder");
    let new_child_key_aria = t("caeljson.a11y.new_child_key");
    let new_child_type_aria = t("caeljson.a11y.new_child_type");
    let value_placeholder = t("caeljson.inspector.value_placeholder");
    let new_child_value_aria = t("caeljson.a11y.new_child_value");
    let new_child_bool_aria = t("caeljson.a11y.new_child_bool");
    let add_label = t("caeljson.inspector.add");
    let jsonl_record = t("caeljson.inspector.jsonl_record");
    let new_jsonl_record_aria = t("caeljson.a11y.new_jsonl_record");
    let add_line = t("caeljson.inspector.add_line");
    let delete_line = t("caeljson.inspector.delete_line");
    let delete_node = t("caeljson.inspector.delete_node");
    let value_preview = t("caeljson.inspector.value_preview");
    let status_bar_aria = t("caeljson.a11y.status_bar");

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
<style id="cael-theme-style">{theme_style_body}</style>
<link rel="stylesheet" href="/app.css">
<script nonce="{nonce}">window.__BOOT__={boot_json};</script>
</head>
<body>
<div id="app-root">
  {skip_link}
  {sr_announcer}
  <header id="toolbar" role="toolbar" aria-label="{toolbar_aria}" data-i18n-aria-label="caeljson.a11y.toolbar"></header>

  <div id="diagnostic-banner" class="cj-banner hidden" role="alert" aria-live="assertive">
    <span id="diagnostic-banner-text" class="cj-banner-text"></span>
    <button class="tb-btn" id="diagnostic-banner-close" type="button" aria-label="{dismiss_notice_aria}" data-i18n-aria-label="caeljson.a11y.dismiss_notice">✕</button>
  </div>

  <div id="conflict-banner" class="cj-banner cj-banner-conflict hidden" role="alert" aria-live="assertive">
    <span id="conflict-banner-text" class="cj-banner-text" data-i18n="caeljson.banner.conflict_generic">{conflict_generic}</span>
    <div class="cj-banner-actions">
      <button class="about-btn about-btn-primary" id="btn-conflict-reload" type="button" data-i18n="caeljson.banner.conflict_reload">{conflict_reload}</button>
      <button class="about-btn" id="btn-conflict-keep" type="button" data-i18n="caeljson.banner.conflict_keep">{conflict_keep}</button>
    </div>
  </div>

  <div id="progress-bar-wrap" class="cj-progress-wrap hidden" aria-live="polite">
    <progress id="work-progress" aria-label="{progress_aria}" data-i18n-aria-label="caeljson.a11y.progress"></progress>
    <span id="work-progress-label" class="cj-progress-label" data-i18n="caeljson.progress.working">{progress_working}</span>
  </div>

  <div id="find-bar" class="hidden" role="search" aria-label="{find_region_aria}" data-i18n-aria-label="caeljson.a11y.find_region">
    <input id="find-input" type="text" placeholder="{find_placeholder}" data-i18n-placeholder="caeljson.find.placeholder" autocomplete="off" spellcheck="false" aria-label="{search_query_aria}" data-i18n-aria-label="caeljson.a11y.search_query">
    <span id="find-count" aria-live="polite"></span>
    <button class="tb-btn" id="find-prev" type="button" title="{find_prev_title}" data-i18n-title="caeljson.find.prev_title" aria-label="{find_prev_aria}" data-i18n-aria-label="caeljson.find.prev_aria" disabled>↑</button>
    <button class="tb-btn" id="find-next" type="button" title="{find_next_title}" data-i18n-title="caeljson.find.next_title" aria-label="{find_next_aria}" data-i18n-aria-label="caeljson.find.next_aria" disabled>↓</button>
    <button class="tb-btn" id="find-close" type="button" title="{find_close_title}" data-i18n-title="caeljson.find.close_title" aria-label="{find_close_aria}" data-i18n-aria-label="caeljson.find.close_aria">✕</button>
  </div>

  <div id="workspace" class="cj-workspace">
    <main id="main-pane" class="cj-main-pane" tabindex="-1">
      <div id="empty-state" class="cj-empty-state">
        <img class="cj-empty-icon" src="/icon-128.png" alt="">
        <h1>CaelJSON</h1>
        <p data-i18n="caeljson.empty.subtitle">{empty_subtitle}</p>
        <div class="cj-empty-actions">
          <button class="about-btn about-btn-primary" id="btn-empty-open" type="button" data-i18n="caeljson.empty.open_file">{empty_open_file}</button>
          <button class="about-btn" id="btn-empty-new" type="button" data-i18n="caeljson.empty.new_file">{empty_new_file}</button>
        </div>
        <div id="recent-files-wrap" class="cj-recent-wrap hidden">
          <h2 data-i18n="caeljson.empty.recent_files">{empty_recent_files}</h2>
          <ul id="recent-files-list" class="cj-recent-list"></ul>
        </div>
      </div>

      <div id="view-split" class="cj-view-split hidden" dir="ltr">
        <div id="viewport" class="cj-viewport" dir="ltr" tabindex="0" role="treegrid" aria-label="{viewer_aria}" data-i18n-aria-label="caeljson.a11y.viewer">
          <div id="viewport-spacer" class="cj-viewport-spacer">
            <div id="viewport-rows" class="cj-viewport-rows"></div>
          </div>
        </div>
      </div>
    </main>

    <aside id="inspector" class="cj-inspector{inspector_hidden}" aria-label="{inspector_aria}" data-i18n-aria-label="caeljson.a11y.inspector">
      <div class="cj-inspector-header">
        <h2 id="inspector-title" data-i18n="caeljson.inspector.title">{inspector_title}</h2>
        <span id="inspector-kind" class="cj-kind-badge hidden"></span>
      </div>
      <div id="inspector-empty" class="cj-inspector-empty" data-i18n="caeljson.inspector.empty">{inspector_empty}</div>
      <div id="inspector-content" class="cj-inspector-content hidden">
        <div class="cj-field">
          <div class="cj-field-label" data-i18n="caeljson.inspector.key_index">{key_index}</div>
          <div id="insp-key" class="cj-field-value cj-mono" dir="ltr" tabindex="0"></div>
        </div>
        <div class="cj-field">
          <div class="cj-field-label" data-i18n="caeljson.inspector.jsonpath">{jsonpath_label}</div>
          <div id="insp-path" class="cj-field-value cj-mono" dir="ltr" tabindex="0"></div>
        </div>
        <div class="cj-meta-row">
          <span id="insp-type" class="cj-meta-pill"></span>
          <span id="insp-size" class="cj-meta-pill"></span>
          <span id="insp-bidi" class="cj-meta-pill cj-pill-warn hidden" data-i18n="caeljson.inspector.bidi_detected">{bidi_detected}</span>
          <span id="insp-capped" class="cj-meta-pill cj-pill-warn hidden" data-i18n="caeljson.inspector.depth_capped">{depth_capped}</span>
        </div>
        <div class="cj-copy-actions">
          <button class="about-btn" id="btn-copy-value" type="button" data-i18n="caeljson.inspector.copy_value">{copy_value}</button>
          <button class="about-btn" id="btn-copy-path" type="button" data-i18n="caeljson.inspector.copy_path">{copy_path}</button>
          <button class="about-btn" id="btn-copy-pretty" type="button" data-i18n="caeljson.inspector.copy_pretty">{copy_pretty}</button>
        </div>
        <div id="insp-edit-error" class="cj-edit-error hidden" role="alert" aria-live="polite"></div>
        <div id="insp-edit-key-wrap" class="cj-edit-section hidden">
          <label class="cj-field-label" for="insp-key-input" data-i18n="caeljson.inspector.rename_key">{rename_key}</label>
          <div class="cj-edit-row">
            <input id="insp-key-input" class="cj-input cj-mono" dir="ltr" type="text" autocomplete="off" spellcheck="false">
            <button class="about-btn" id="btn-rename-key" type="button" data-i18n="caeljson.inspector.rename">{rename}</button>
          </div>
        </div>
        <div id="insp-edit-value-wrap" class="cj-edit-section hidden">
          <div class="cj-edit-header-row">
            <label class="cj-field-label" for="insp-type-select" data-i18n="caeljson.inspector.edit_value">{edit_value}</label>
            <select id="insp-type-select" class="cj-select" aria-label="{value_type_aria}" data-i18n-aria-label="caeljson.a11y.value_type">
              <option value="string" data-i18n="caeljson.inspector.type_string">{type_string}</option>
              <option value="number" data-i18n="caeljson.inspector.type_number">{type_number}</option>
              <option value="bool" data-i18n="caeljson.inspector.type_boolean">{type_boolean}</option>
              <option value="null" data-i18n="caeljson.inspector.type_null">{type_null}</option>
            </select>
          </div>
          <textarea id="insp-val-input" class="cj-val-textarea cj-mono" dir="ltr" rows="3" spellcheck="false" aria-label="{value_editor_aria}" data-i18n-aria-label="caeljson.a11y.value_editor"></textarea>
          <select id="insp-bool-select" class="cj-select hidden" aria-label="{bool_value_aria}" data-i18n-aria-label="caeljson.a11y.bool_value">
            <option value="true">true</option>
            <option value="false">false</option>
          </select>
          <div class="cj-edit-row">
            <button class="about-btn about-btn-primary" id="btn-apply-val" type="button" data-i18n="caeljson.inspector.apply">{apply_label}</button>
          </div>
        </div>
        <div id="insp-add-child-wrap" class="cj-edit-section hidden">
          <div class="cj-field-label" id="insp-add-label" data-i18n="caeljson.inspector.add_child">{add_child}</div>
          <input id="insp-add-key" class="cj-input cj-mono hidden" dir="ltr" type="text" placeholder="{key_name_placeholder}" data-i18n-placeholder="caeljson.inspector.key_name_placeholder" autocomplete="off" spellcheck="false" aria-label="{new_child_key_aria}" data-i18n-aria-label="caeljson.a11y.new_child_key">
          <div class="cj-edit-row">
            <select id="insp-add-type" class="cj-select" aria-label="{new_child_type_aria}" data-i18n-aria-label="caeljson.a11y.new_child_type">
              <option value="string" data-i18n="caeljson.inspector.type_string">{type_string}</option>
              <option value="number" data-i18n="caeljson.inspector.type_number">{type_number}</option>
              <option value="bool" data-i18n="caeljson.inspector.type_boolean">{type_boolean}</option>
              <option value="null" data-i18n="caeljson.inspector.type_null">{type_null}</option>
              <option value="object" data-i18n="caeljson.inspector.type_object">{type_object}</option>
              <option value="array" data-i18n="caeljson.inspector.type_array">{type_array}</option>
            </select>
            <input id="insp-add-val" class="cj-input cj-mono" dir="ltr" type="text" placeholder="{value_placeholder}" data-i18n-placeholder="caeljson.inspector.value_placeholder" autocomplete="off" spellcheck="false" aria-label="{new_child_value_aria}" data-i18n-aria-label="caeljson.a11y.new_child_value">
            <select id="insp-add-bool" class="cj-select hidden" aria-label="{new_child_bool_aria}" data-i18n-aria-label="caeljson.a11y.new_child_bool">
              <option value="true">true</option>
              <option value="false">false</option>
            </select>
            <button class="about-btn" id="btn-add-child" type="button" data-i18n="caeljson.inspector.add">{add_label}</button>
          </div>
        </div>
        <div id="insp-jsonl-actions" class="cj-edit-section hidden">
          <div class="cj-field-label" data-i18n="caeljson.inspector.jsonl_record">{jsonl_record}</div>
          <div class="cj-edit-row">
            <input id="insp-jsonl-add-val" class="cj-input cj-mono" dir="ltr" type="text" placeholder='{{"key": "value"}}' autocomplete="off" spellcheck="false" aria-label="{new_jsonl_record_aria}" data-i18n-aria-label="caeljson.a11y.new_jsonl_record">
            <button class="about-btn" id="btn-jsonl-add-line" type="button" data-i18n="caeljson.inspector.add_line">{add_line}</button>
          </div>
          <div class="cj-edit-row">
            <button class="about-btn cj-btn-danger" id="btn-jsonl-delete-line" type="button" data-i18n="caeljson.inspector.delete_line">{delete_line}</button>
          </div>
        </div>
        <div id="insp-node-danger-wrap" class="cj-edit-section hidden">
          <button class="about-btn cj-btn-danger" id="btn-delete-node" type="button" data-i18n="caeljson.inspector.delete_node">{delete_node}</button>
        </div>
        <div class="cj-field cj-field-grow">
          <div class="cj-field-label" data-i18n="caeljson.inspector.value_preview">{value_preview}</div>
          <pre id="insp-preview" class="cj-preview cj-mono" dir="ltr" tabindex="0"></pre>
        </div>
      </div>
    </aside>
  </div>

  <footer id="status-bar" aria-label="{status_bar_aria}" data-i18n-aria-label="caeljson.a11y.status_bar"></footer>

  {overlays}
</div>
<script nonce="{nonce}" src="/cael/i18n.js"></script>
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
    use crate::i18n::load_runtime_i18n;

    #[test]
    fn test_shell_title_format_and_sanitization() {
        let cfg = AppConfig::default();
        let (loc, i18n) = load_runtime_i18n("en-US");
        let empty_user_fonts = UserFontsPayload::default();
        let boot_empty = build_boot_payload(
            &cfg,
            false,
            Vec::new(),
            Vec::new(),
            false,
            None,
            &loc,
            i18n.clone(),
            &empty_user_fonts,
        );
        let html_empty = render_shell_html(&cfg, &boot_empty, "", "", &loc);
        assert!(html_empty.contains("<title>CaelJSON</title>"));
        assert!(!html_empty.contains("CaelJson"));
        assert!(!html_empty.contains("Prefs"));

        let boot_file = build_boot_payload(
            &cfg,
            false,
            Vec::new(),
            Vec::new(),
            false,
            Some("data.json"),
            &loc,
            i18n.clone(),
            &empty_user_fonts,
        );
        let html_file = render_shell_html(&cfg, &boot_file, "", "", &loc);
        assert!(html_file.contains("<title>CaelJSON - data.json</title>"));

        let boot_hostile = build_boot_payload(
            &cfg,
            false,
            Vec::new(),
            Vec::new(),
            false,
            Some("a\u{2028}b\u{2029}c\r\n</title>.json"),
            &loc,
            i18n,
            &empty_user_fonts,
        );
        let html_hostile = render_shell_html(&cfg, &boot_hostile, "", "", &loc);
        assert!(html_hostile.contains("<title>CaelJSON - abc&lt;/title&gt;.json</title>"));
    }

    #[test]
    fn test_shell_theme_style_accent_precedence_and_sanitization() {
        let (loc, i18n) = load_runtime_i18n("en-US");
        let empty_user_fonts = UserFontsPayload::default();
        let theme_marker = "/* theme-base */ html { --accent: #111111; }";
        let custom_marker = "/* user-custom */ html { --accent: #222222; }";

        // Default accents omit the override block completely.
        let cfg_default = AppConfig::default();
        let boot_default = build_boot_payload(
            &cfg_default,
            false,
            Vec::new(),
            Vec::new(),
            false,
            None,
            &loc,
            i18n.clone(),
            &empty_user_fonts,
        );
        let html_default = render_shell_html(
            &cfg_default,
            &boot_default,
            theme_marker,
            custom_marker,
            &loc,
        );
        assert!(html_default.contains(r#"<style id="cael-theme-style">"#));
        assert!(!html_default.contains("/* accent overrides */"));
        assert!(html_default.contains(theme_marker));
        assert!(html_default.contains(custom_marker));
        assert!(html_default.contains(r#""accent_light":"default""#));
        assert!(html_default.contains(r#""accent_dark":"default""#));

        // Configured accents sit strictly between theme CSS and custom.css inside #cael-theme-style.
        let cfg_accent = AppConfig {
            accent_light: "emerald".to_string(),
            accent_dark: "#F5B83D".to_string(),
            ..Default::default()
        };
        let boot_accent = build_boot_payload(
            &cfg_accent,
            true,
            Vec::new(),
            Vec::new(),
            false,
            None,
            &loc,
            i18n.clone(),
            &empty_user_fonts,
        );
        let html_accent =
            render_shell_html(&cfg_accent, &boot_accent, theme_marker, custom_marker, &loc);
        let start = html_accent
            .find(r#"<style id="cael-theme-style">"#)
            .expect("missing cael-theme-style");
        let end = html_accent[start..]
            .find("</style>")
            .map(|o| start + o)
            .expect("unclosed cael-theme-style");
        let style_block = &html_accent[start..end];
        let theme_pos = style_block.find(theme_marker).expect("theme marker");
        let accent_pos = style_block
            .find("/* accent overrides */")
            .expect("accent marker");
        let custom_pos = style_block.find(custom_marker).expect("custom marker");
        assert!(theme_pos < accent_pos && accent_pos < custom_pos);
        assert!(style_block.contains("html[data-theme=\"light\"]"));
        assert!(style_block.contains("html[data-theme=\"dark\"]"));
        assert!(style_block.contains("--accent: #f5b83d;"));
        assert!(html_accent.contains(r#""accent_light":"emerald""#));
        assert!(html_accent.contains(r##""accent_dark":"#f5b83d""##));

        // Hostile accent payloads are neutralized in both <style> and boot JSON.
        let cfg_hostile = AppConfig {
            accent_light: "</style><script>alert(1)</script>".to_string(),
            accent_dark: "rgb(0,0,0);}</style>".to_string(),
            ..Default::default()
        };
        let boot_hostile = build_boot_payload(
            &cfg_hostile,
            false,
            Vec::new(),
            Vec::new(),
            false,
            None,
            &loc,
            i18n,
            &empty_user_fonts,
        );
        let html_hostile = render_shell_html(
            &cfg_hostile,
            &boot_hostile,
            theme_marker,
            custom_marker,
            &loc,
        );
        assert!(!html_hostile.contains("/* accent overrides */"));
        assert!(!html_hostile.contains("<script>alert(1)</script>"));
        assert!(html_hostile.contains(r#""accent_light":"default""#));
        assert!(html_hostile.contains(r#""accent_dark":"default""#));
    }
}
