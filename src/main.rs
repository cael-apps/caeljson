#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

use cael_core::app_meta::AppMeta;
use cael_core::fonts::{list_system_fonts, sanitize_font_pref, SystemFonts, UserFontStore};
use cael_core::i18n::{sanitize_config_language, write_exported_locale_atomic, Localizer};
use cael_core::single_instance;
use cael_core::storage::{
    atomic_write_text, detect_line_ending as detect_storage_line_ending, fingerprint_file,
    normalize_save_as_path, ContentFingerprint, LineEnding as StorageLineEnding,
};
use cael_core::themes;
use cael_core::updater;
use cael_core::util::{
    canonical_local_regular_file, escape_js_string, has_ntfs_ads_colon,
    has_relative_symlink_component, is_symlink_or_reparse_path, is_unc_or_device_path_str,
    paths_equal, strip_bidi_controls, symlink_targets_unc,
};
use cael_core::watcher::{is_self_save, FileWatcher};
use cael_core::windows_assoc;
use cael_shell::appearance::{apply_window_appearance, effective_theme_str, ThemeMode};
use cael_shell::config_store::{load_from, DebouncedConfigWriter};
use cael_shell::dialog::{AppDialogSpec, PendingDialogGuard};
use cael_shell::protocol::{build_asset_response, resolve_cael_asset};
#[cfg(target_os = "windows")]
use cael_shell::webview::build_webview2_browser_args;
use cael_shell::webview::{
    cleanup_stale_ephemeral_profiles, init_linux_webkit_env_pre_threads, prepare_web_context,
    WebViewLaunchOptions,
};
use cael_shell::window::{
    build_zero_flash_window, toggle_always_on_top, window_hwnd, ZeroFlashWindowOptions,
};
use caeljson::config::{
    AppConfig, JsonFormatMode, MAX_FONT_SIZE, MAX_INDENT_SIZE, MAX_ZOOM_PERCENT, MIN_FONT_SIZE,
    MIN_INDENT_SIZE, MIN_ZOOM_PERCENT,
};
use caeljson::editor::{self, EditError, RawSyncAssembler, SpliceRecord, UndoHistory};
use caeljson::engine::{
    is_jsonl_path, DocMode, DocumentSummary, IndexedDocument, LineEndingKind, OriginalJsonStyle,
    ParseDiagnostic, SearchResult, MAX_EDIT_BYTES, MAX_FILE_BYTES,
};
use caeljson::html::{app_origin, build_boot_payload, render_shell_html};
use caeljson::i18n::{build_export_locale_json, load_runtime_i18n};
use caeljson::ipc::{parse_ipc_message, CopyMode, IpcRequest, RawSyncAfter, MAX_IPC_BYTES};
use caeljson::{APP_META, APP_VERSION};
use serde::Serialize;
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::Window;
use wry::http::{header::CONTENT_TYPE, Response, StatusCode};
#[cfg(target_os = "windows")]
use wry::WebViewBuilderExtWindows;
use wry::{DragDropEvent, WebView, WebViewBuilder};

const ICON_64_RGBA: &[u8] = include_bytes!("../assets/icon_64.rgba");
const ICON_128_PNG: &[u8] = include_bytes!("../assets/icon-128.png");
const APP_CSS: &str = include_str!("../assets/app.css");
const APP_JS: &str = include_str!("../assets/app.js");

fn ensure_safe_dir_with_base(base: Option<&Path>, dir: &Path) -> Result<(), String> {
    let raw = dir.to_string_lossy();
    if is_unc_or_device_path_str(&raw) || has_ntfs_ads_colon(dir) || symlink_targets_unc(dir) {
        return Err("Invalid directory path".to_string());
    }
    if let Some(b) = base {
        if has_relative_symlink_component(b, dir) {
            return Err("Invalid directory path".to_string());
        }
    }
    match std::fs::symlink_metadata(dir) {
        Ok(meta) => {
            if is_symlink_or_reparse_path(dir, &meta) || !meta.file_type().is_dir() {
                return Err("Invalid directory path".to_string());
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
            if symlink_targets_unc(dir) {
                return Err("Invalid directory path".to_string());
            }
            if let Some(b) = base {
                if has_relative_symlink_component(b, dir) {
                    return Err("Invalid directory path".to_string());
                }
            }
            let meta = std::fs::symlink_metadata(dir).map_err(|err| err.to_string())?;
            if is_symlink_or_reparse_path(dir, &meta) || !meta.file_type().is_dir() {
                return Err("Invalid directory path".to_string());
            }
            Ok(())
        }
        Err(e) => Err(e.to_string()),
    }
}

fn ensure_safe_dir(dir: &Path) -> Result<(), String> {
    // `APP_META.locales_dir()` is `<config_dir>/<publisher>/<app>/locales`; walk up three levels
    // so every existing app-owned component (`Cael`/`cael`, `CaelJSON`/`caeljson`, `locales`)
    // is checked without rejecting legitimate OS-level symlinks above `config_dir`.
    let base = dir.parent().and_then(Path::parent).and_then(Path::parent);
    ensure_safe_dir_with_base(base, dir)
}

enum CliCommand {
    Help,
    Version,
    Register,
    Unregister,
    Run {
        new_window: bool,
        file: Option<PathBuf>,
    },
}

fn parse_cli() -> CliCommand {
    let mut new_window = false;
    let mut file: Option<PathBuf> = None;
    let mut after_double_dash = false;

    for arg in std::env::args_os().skip(1) {
        if after_double_dash {
            if file.is_none() {
                file = Some(PathBuf::from(arg));
            }
            continue;
        }
        let s = arg.to_string_lossy();
        match s.as_ref() {
            "--" => after_double_dash = true,
            "-h" | "--help" => return CliCommand::Help,
            "-V" | "--version" => return CliCommand::Version,
            "--register" => return CliCommand::Register,
            "--unregister" => return CliCommand::Unregister,
            "--new-window" => new_window = true,
            _ if s.starts_with('-') => {}
            _ => {
                if file.is_none() {
                    file = Some(PathBuf::from(arg));
                }
            }
        }
    }
    CliCommand::Run { new_window, file }
}

enum UserEvent {
    IpcMessage(String),
    ExternalOpen(Option<PathBuf>),
    DocLoaded {
        doc_version: u64,
        doc: Box<IndexedDocument>,
    },
    DocLoadFailed {
        doc_version: u64,
        headline: &'static str,
        detail: String,
    },
    SearchDone {
        doc_version: u64,
        search_gen: u64,
        result: SearchResult,
    },
    FileChangedOnDisk(PathBuf),
    ExternalFingerprintChecked {
        doc_version: u64,
        path: PathBuf,
        fingerprint: ContentFingerprint,
    },
    RawValidated {
        doc_version: u64,
        edit_seq: u64,
        diagnostics: Vec<ParseDiagnostic>,
    },
    UpdateChecked(updater::UpdateCheckResult),
    FontsListed(SystemFonts),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum AfterDirtyPrompt {
    NewDocument,
    OpenDialog,
    OpenPath(PathBuf),
    Reload,
    CloseWindow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PendingDialog {
    OpenExternal(String),
    UnsavedChanges(AfterDirtyPrompt),
}

struct AppState {
    cfg: AppConfig,
    cfg_writer: DebouncedConfigWriter<AppConfig>,
    localizer: Localizer,
    shared_language: Arc<Mutex<String>>,
    user_fonts: Arc<UserFontStore>,
    doc_version: u64,
    doc: Option<Arc<RwLock<IndexedDocument>>>,
    undo: Option<UndoHistory>,
    raw_dirty_pending: bool,
    raw_sync_assembler: Option<RawSyncAssembler>,
    raw_validate_gen: Arc<AtomicU64>,
    pending_after_flush: Option<AfterDirtyPrompt>,
    watcher: Option<FileWatcher>,
    last_saved_fp: Option<ContentFingerprint>,
    ignored_external_fp: Option<ContentFingerprint>,
    pending_external_fp: Option<ContentFingerprint>,
    auto_reload_toast_pending: bool,
    explicit_format_override: Option<JsonFormatMode>,
    /// Strictly monotonic server-side search generation (never overwritten with frontend `query_id`).
    search_gen: Arc<AtomicU64>,
    last_frontend_query_id: u64,
    pending_open_version: Arc<AtomicU64>,
    pending_dialog: PendingDialogGuard<PendingDialog>,
}

impl AppState {
    fn is_dirty(&self) -> bool {
        self.raw_dirty_pending || self.undo.as_ref().is_some_and(UndoHistory::is_dirty)
    }

    fn can_undo(&self) -> bool {
        self.undo.as_ref().is_some_and(UndoHistory::can_undo)
    }

    fn can_redo(&self) -> bool {
        self.undo.as_ref().is_some_and(UndoHistory::can_redo)
    }

    fn current_edit_gen(&self) -> u64 {
        self.undo.as_ref().map_or(0, UndoHistory::current_gen)
    }

    fn ensure_undo(&mut self) -> &mut UndoHistory {
        self.undo.get_or_insert_with(UndoHistory::new)
    }

    fn build_summary(&self, doc: &IndexedDocument) -> DocumentSummary {
        let mut s = doc.summary();
        s.dirty = self.is_dirty();
        s.can_undo = self.can_undo();
        s.can_redo = self.can_redo();
        s
    }

    fn reset_doc_ephemeral_state(&mut self) {
        self.undo = None;
        self.raw_dirty_pending = false;
        self.raw_sync_assembler = None;
        self.pending_after_flush = None;
        self.ignored_external_fp = None;
        self.pending_external_fp = None;
        self.explicit_format_override = None;
        self.raw_validate_gen.fetch_add(1, Ordering::Release);
    }
}

#[derive(Serialize)]
struct LoadedPayload {
    doc_version: u64,
    edit_gen: u64,
    summary: DocumentSummary,
    offset: usize,
    rows: Vec<caeljson::engine::ViewportRow>,
    recent_files: Vec<String>,
}

#[derive(Serialize)]
struct DocUpdatedPayload {
    doc_version: u64,
    edit_gen: u64,
    sync_raw: bool,
    summary: DocumentSummary,
    offset: usize,
    rows: Vec<caeljson::engine::ViewportRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected_item_id: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected_row_idx: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    inspection: Option<caeljson::engine::NodeInspection>,
}

#[derive(Serialize)]
struct RawDiagPayload {
    doc_version: u64,
    edit_seq: u64,
    diagnostics: Vec<ParseDiagnostic>,
}

const RAW_PUSH_CHUNK_BYTES: usize = 64 * 1024;

#[derive(Serialize)]
struct SlicePayload {
    doc_version: u64,
    offset: usize,
    visible_count: usize,
    rows: Vec<caeljson::engine::ViewportRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reveal_row_idx: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reveal_item_id: Option<u32>,
}

#[derive(Serialize)]
struct InspectPayload {
    doc_version: u64,
    #[serde(flatten)]
    info: caeljson::engine::NodeInspection,
}

#[derive(Serialize)]
struct SearchPayload {
    doc_version: u64,
    #[serde(flatten)]
    result: SearchResult,
}

#[derive(Serialize)]
struct ThemeUpdatePayload {
    effective_theme: &'static str,
    theme_mode: ThemeMode,
    color_theme: String,
    accent_light: String,
    accent_dark: String,
    ui_font: String,
    mono_font: String,
    theme_css: String,
    boost_contrast: bool,
    backdrop_blur: bool,
    match_titlebar_color: bool,
    mica_backdrop: bool,
    always_on_top: bool,
    gpu_acceleration: bool,
    show_memory_metrics: bool,
    show_inspector: bool,
    font_size: u32,
    zoom_percent: u32,
    indent_size: u32,
    open_format: JsonFormatMode,
    save_format: JsonFormatMode,
    is_registered: bool,
}

fn emit_js(webview: &WebView, fn_name: &str, json_payload: &str) {
    let script = format!("window.CaelJsonApp&&window.CaelJsonApp.{fn_name}({json_payload});");
    let _ = webview.evaluate_script(&script);
}

fn emit_json<T: Serialize>(webview: &WebView, fn_name: &str, value: &T) {
    let json = serde_json::to_string(value).unwrap_or_else(|_| "null".to_string());
    emit_js(webview, fn_name, &json);
}

fn emit_toast(webview: &WebView, msg: &str) {
    let safe = escape_js_string(&strip_bidi_controls(msg));
    let _ = webview.evaluate_script(&format!(
        "window.CaelJsonApp&&window.CaelJsonApp.onToast(\"{safe}\");"
    ));
}

fn emit_notice(
    webview: &WebView,
    localizer: &Localizer,
    level: &'static str,
    title: &str,
    message: &str,
    detail: Option<String>,
) {
    let spec = AppDialogSpec::notice_i18n(localizer, level, title, message, detail);
    emit_json(webview, "onDialog", &spec);
}

fn emit_edit_error(webview: &WebView, msg: &str) {
    let safe = escape_js_string(&strip_bidi_controls(msg));
    let _ = webview.evaluate_script(&format!(
        "window.CaelJsonApp&&window.CaelJsonApp.onEditError(\"{safe}\");"
    ));
}

fn format_window_title(file_name: &str, dirty: bool) -> String {
    let clean_name: String = strip_bidi_controls(file_name)
        .chars()
        .filter(|c| !c.is_control() && !matches!(*c, '\u{2028}' | '\u{2029}'))
        .collect();
    let clean_name = clean_name.trim();
    if clean_name.is_empty() {
        APP_META.display_name.to_string()
    } else if dirty {
        format!("{} - ● {clean_name}", APP_META.display_name)
    } else {
        format!("{} - {clean_name}", APP_META.display_name)
    }
}

fn sync_window_title(window: &Window, state: &AppState) {
    if let Some(doc_arc) = &state.doc {
        if let Ok(doc) = doc_arc.read() {
            window.set_title(&format_window_title(&doc.file_name, state.is_dirty()));
            return;
        }
    }
    window.set_title(APP_META.display_name);
}

fn push_raw_text_chunked(webview: &WebView, doc_version: u64, edit_gen: u64, text: &str) {
    let begin = serde_json::json!({
        "doc_version": doc_version,
        "edit_gen": edit_gen,
        "total_bytes": text.len(),
    });
    emit_json(webview, "onRawBegin", &begin);

    let mut start = 0usize;
    while start < text.len() {
        let mut end = start.saturating_add(RAW_PUSH_CHUNK_BYTES).min(text.len());
        while end > start && !text.is_char_boundary(end) {
            end -= 1;
        }
        if end == start {
            if let Some(ch) = text[start..].chars().next() {
                end = start + ch.len_utf8();
            } else {
                break;
            }
        }
        let chunk = serde_json::json!({
            "doc_version": doc_version,
            "edit_gen": edit_gen,
            "data": &text[start..end],
        });
        emit_json(webview, "onRawChunk", &chunk);
        start = end;
    }

    let end_msg = serde_json::json!({
        "doc_version": doc_version,
        "edit_gen": edit_gen,
    });
    emit_json(webview, "onRawEnd", &end_msg);
}

#[allow(clippy::too_many_arguments)]
fn emit_doc_updated(
    webview: &WebView,
    window: &Window,
    state: &AppState,
    offset: usize,
    limit: usize,
    select_path: Option<&str>,
    sync_raw: bool,
) {
    let Some(doc_arc) = &state.doc else {
        return;
    };
    let (payload, file_name) = {
        let Ok(mut doc) = doc_arc.write() else {
            return;
        };
        let mut selected_item_id = None;
        let mut selected_row_idx = None;
        let mut effective_offset = offset;
        if let Some(path) = select_path {
            if let Some(id) = doc.find_node_by_json_path(path) {
                selected_item_id = Some(id);
                if let Some(ridx) = doc.reveal_item(id) {
                    selected_row_idx = Some(ridx);
                    if ridx < effective_offset || ridx >= effective_offset.saturating_add(limit) {
                        effective_offset = ridx.saturating_sub(limit / 2);
                    }
                }
            }
        }
        let visible_count = doc.visible_count();
        let clamped_off = effective_offset.min(visible_count.saturating_sub(1));
        let rows = doc.visible_slice(clamped_off, limit);
        let inspection =
            selected_item_id.and_then(|id| doc.inspect_item(id, state.cfg.indent_size as usize));
        let summary = state.build_summary(&doc);
        let file_name = doc.file_name.clone();
        (
            DocUpdatedPayload {
                doc_version: state.doc_version,
                edit_gen: state.current_edit_gen(),
                sync_raw,
                summary,
                offset: clamped_off,
                rows,
                selected_item_id,
                selected_row_idx,
                inspection,
            },
            file_name,
        )
    };
    window.set_title(&format_window_title(&file_name, state.is_dirty()));
    emit_json(webview, "onDocUpdated", &payload);
}

fn start_new_document(state: &mut AppState, window: &Window, webview: &WebView) {
    let next_ver = state.doc_version.wrapping_add(1).max(1);
    state.doc_version = next_ver;
    state
        .pending_open_version
        .store(next_ver, Ordering::Release);
    state.search_gen.fetch_add(1, Ordering::Release);
    state.last_frontend_query_id = 0;
    state.pending_dialog.clear();
    state.raw_sync_assembler = None;
    state.pending_after_flush = None;
    state.reset_doc_ephemeral_state();
    state.last_saved_fp = None;
    state.auto_reload_toast_pending = false;
    if let Some(w) = state.watcher.as_mut() {
        w.clear();
    }

    let doc = IndexedDocument::new_untitled();
    let summary = state.build_summary(&doc);
    let rows = doc.visible_slice(0, 180);
    window.set_title(&format_window_title(&doc.file_name, false));
    state.doc = Some(Arc::new(RwLock::new(doc)));
    let payload = LoadedPayload {
        doc_version: next_ver,
        edit_gen: 0,
        summary,
        offset: 0,
        rows,
        recent_files: state.cfg.recent_files.clone(),
    };
    emit_json(webview, "onDocumentLoaded", &payload);
}

fn save_current_document(
    state: &mut AppState,
    window: &Window,
    webview: &WebView,
    force_save_as: bool,
) -> bool {
    let Some(doc_arc) = state.doc.as_ref().map(Arc::clone) else {
        return false;
    };
    let (ro_reason, current_path, file_name, has_bom, line_ending, mode, text_snapshot) = {
        let Ok(doc) = doc_arc.read() else {
            return false;
        };
        let save_text = editor::prepare_save_text(
            &doc,
            state.cfg.save_format,
            state.explicit_format_override,
            state.cfg.indent_size as usize,
        );
        (
            doc.read_only_reason(),
            doc.path.clone(),
            doc.file_name.clone(),
            doc.has_bom,
            doc.line_ending,
            doc.mode,
            save_text,
        )
    };
    if let Some(reason) = ro_reason {
        emit_notice(
            webview,
            &state.localizer,
            "warning",
            state.localizer.t("caeljson.dialog.cannot_save_readonly"),
            reason,
            None,
        );
        return false;
    }

    let default_ext = if mode == DocMode::Jsonl {
        ".jsonl"
    } else {
        ".json"
    };
    let (target_path, expected_parent) = if !force_save_as {
        if let Some(ref existing) = current_path {
            (existing.clone(), existing.parent().map(Path::to_path_buf))
        } else {
            let Some(picked) = rfd::FileDialog::new()
                .set_title(state.localizer.t("caeljson.dialog.save_title"))
                .set_file_name(&file_name)
                .add_filter(
                    state.localizer.t("caeljson.dialog.filter_json"),
                    &["json", "jsonl", "ndjson"],
                )
                .add_filter(state.localizer.t("caeljson.dialog.filter_all"), &["*"])
                .save_file()
            else {
                return false;
            };
            match normalize_save_as_path(&picked, Some(default_ext), None) {
                Ok(p) => (p, None),
                Err(e) => {
                    emit_notice(
                        webview,
                        &state.localizer,
                        "error",
                        state.localizer.t("caeljson.dialog.invalid_save_path"),
                        &e.to_string(),
                        None,
                    );
                    return false;
                }
            }
        }
    } else {
        let Some(picked) = rfd::FileDialog::new()
            .set_title(state.localizer.t("caeljson.dialog.save_as_title"))
            .set_file_name(&file_name)
            .add_filter(
                state.localizer.t("caeljson.dialog.filter_json"),
                &["json", "jsonl", "ndjson"],
            )
            .add_filter(state.localizer.t("caeljson.dialog.filter_all"), &["*"])
            .save_file()
        else {
            return false;
        };
        match normalize_save_as_path(&picked, Some(default_ext), None) {
            Ok(p) => (p, None),
            Err(e) => {
                emit_notice(
                    webview,
                    &state.localizer,
                    "error",
                    state.localizer.t("caeljson.dialog.invalid_save_path"),
                    &e.to_string(),
                    None,
                );
                return false;
            }
        }
    };

    let eol = match line_ending {
        LineEndingKind::CrLf => StorageLineEnding::CrLf,
        LineEndingKind::Lf | LineEndingKind::None => StorageLineEnding::Lf,
        LineEndingKind::Mixed => detect_storage_line_ending(&text_snapshot),
    };

    let (written, fp) = match atomic_write_text(
        &target_path,
        expected_parent.as_deref(),
        &text_snapshot,
        eol,
        has_bom,
        MAX_EDIT_BYTES,
    ) {
        Ok(res) => res,
        Err(e) => {
            emit_notice(
                webview,
                &state.localizer,
                "error",
                state.localizer.t("caeljson.dialog.save_failed"),
                &e.to_string(),
                None,
            );
            return false;
        }
    };

    let saved_name = written
        .file_name()
        .and_then(|s| s.to_str())
        .map(strip_bidi_controls)
        .unwrap_or_else(|| "document.json".to_string());
    let new_mode = if is_jsonl_path(&written) {
        DocMode::Jsonl
    } else {
        DocMode::Json
    };

    let mut mode_changed = false;
    if let Ok(mut doc) = doc_arc.write() {
        doc.path = Some(written.clone());
        doc.file_name = saved_name.clone();
        doc.disk_fingerprint = Some(fp);
        if doc.mode == DocMode::Json {
            doc.original_style = if text_snapshot.trim().contains('\n') {
                OriginalJsonStyle::Pretty
            } else {
                OriginalJsonStyle::Minified
            };
            doc.had_trailing_newline = text_snapshot.ends_with('\n');
        }
        if doc.mode != new_mode {
            mode_changed = true;
            doc.set_mode_and_reindex(new_mode);
        }
    }

    state.last_saved_fp = Some(fp);
    state.ignored_external_fp = None;
    state.pending_external_fp = None;
    state.raw_dirty_pending = false;
    state.explicit_format_override = None;
    if let Some(u) = state.undo.as_mut() {
        u.mark_saved();
    }
    if let Some(w) = state.watcher.as_mut() {
        let _ = w.watch(&written);
    }
    let path_str = written.to_string_lossy().into_owned();
    state.cfg.push_recent_file(&path_str);
    save_cfg(state);

    emit_json(webview, "onRecentFiles", &state.cfg.recent_files);
    emit_json(webview, "onConflictCleared", &serde_json::json!({}));
    if mode_changed {
        emit_doc_updated(webview, window, state, 0, 180, None, false);
    } else {
        sync_window_title(window, state);
        if let Ok(doc) = doc_arc.read() {
            let summary = state.build_summary(&doc);
            emit_json(
                webview,
                "onSummaryUpdated",
                &serde_json::json!({
                    "doc_version": state.doc_version,
                    "edit_gen": state.current_edit_gen(),
                    "summary": summary,
                }),
            );
        }
    }
    emit_toast(
        webview,
        &state
            .localizer
            .t_fmt("caeljson.toast.saved", &[("name", saved_name.as_str())]),
    );
    true
}

fn guard_or_run(
    after: AfterDirtyPrompt,
    state: &mut AppState,
    window: &Window,
    webview: &WebView,
    proxy: &EventLoopProxy<UserEvent>,
) -> bool {
    if !state.is_dirty() {
        return execute_after_dirty(after, state, window, webview, proxy);
    }
    let title = state
        .doc
        .as_ref()
        .and_then(|d| d.read().ok().map(|g| g.file_name.clone()))
        .unwrap_or_else(|| "Untitled.json".to_string());
    let closing = matches!(after, AfterDirtyPrompt::CloseWindow);
    let id = state.pending_dialog.alloc_id();
    state.pending_dialog.set(
        id,
        state.doc_version,
        0,
        PendingDialog::UnsavedChanges(after),
    );
    let spec = AppDialogSpec::unsaved_changes_i18n(&state.localizer, id, &title, closing);
    emit_json(webview, "onDialog", &spec);
    false
}

fn execute_after_dirty(
    after: AfterDirtyPrompt,
    state: &mut AppState,
    window: &Window,
    webview: &WebView,
    proxy: &EventLoopProxy<UserEvent>,
) -> bool {
    match after {
        AfterDirtyPrompt::NewDocument => {
            start_new_document(state, window, webview);
            false
        }
        AfterDirtyPrompt::OpenDialog => {
            let picked = rfd::FileDialog::new()
                .set_title(state.localizer.t("caeljson.dialog.open_title"))
                .add_filter(
                    state.localizer.t("caeljson.dialog.filter_json"),
                    &["json", "jsonl", "ndjson"],
                )
                .add_filter(state.localizer.t("caeljson.dialog.filter_all"), &["*"])
                .pick_file();
            if let Some(path) = picked {
                start_open_file(path, state, proxy, webview);
            }
            false
        }
        AfterDirtyPrompt::OpenPath(path) => {
            start_open_file(path, state, proxy, webview);
            false
        }
        AfterDirtyPrompt::Reload => {
            let current_path = state
                .doc
                .as_ref()
                .and_then(|d| d.read().ok().and_then(|g| g.path.clone()));
            if let Some(path) = current_path {
                start_open_file(path, state, proxy, webview);
            }
            false
        }
        AfterDirtyPrompt::CloseWindow => {
            capture_window_geometry(window, state);
            true
        }
    }
}

fn apply_edit_result(
    res: Result<SpliceRecord, EditError>,
    state: &mut AppState,
    window: &Window,
    webview: &WebView,
    offset: usize,
    limit: usize,
    sync_raw: bool,
) {
    match res {
        Ok(splice) => {
            let target = splice.path_after.clone();
            state.ensure_undo().record(splice);
            emit_doc_updated(
                webview,
                window,
                state,
                offset,
                limit,
                target.as_deref(),
                sync_raw,
            );
        }
        Err(err) => {
            emit_edit_error(webview, &err.message());
        }
    }
}

fn perform_undo(
    state: &mut AppState,
    window: &Window,
    webview: &WebView,
    offset: usize,
    limit: usize,
) {
    let Some(doc_arc) = state.doc.as_ref().map(Arc::clone) else {
        return;
    };
    let target_opt = if let (Some(history), Ok(mut doc)) = (state.undo.as_mut(), doc_arc.write()) {
        history.apply_undo(&mut doc)
    } else {
        None
    };
    if let Some(target_path) = target_opt {
        state.raw_dirty_pending = false;
        emit_doc_updated(
            webview,
            window,
            state,
            offset,
            limit,
            target_path.as_deref(),
            true,
        );
    }
}

fn perform_redo(
    state: &mut AppState,
    window: &Window,
    webview: &WebView,
    offset: usize,
    limit: usize,
) {
    let Some(doc_arc) = state.doc.as_ref().map(Arc::clone) else {
        return;
    };
    let target_opt = if let (Some(history), Ok(mut doc)) = (state.undo.as_mut(), doc_arc.write()) {
        history.apply_redo(&mut doc)
    } else {
        None
    };
    if let Some(target_path) = target_opt {
        state.raw_dirty_pending = false;
        emit_doc_updated(
            webview,
            window,
            state,
            offset,
            limit,
            target_path.as_deref(),
            true,
        );
    }
}

fn perform_format_or_minify(
    minify: bool,
    state: &mut AppState,
    window: &Window,
    webview: &WebView,
    offset: usize,
    limit: usize,
) {
    let Some(doc_arc) = state.doc.as_ref().map(Arc::clone) else {
        return;
    };
    let indent = state.cfg.indent_size as usize;
    let (res, is_json_mode, orig_style) = if let Ok(mut doc) = doc_arc.write() {
        let is_json = doc.mode == DocMode::Json;
        let orig = doc.original_style;
        let r = if minify {
            editor::minify_document(&mut doc)
        } else {
            editor::format_document(&mut doc, indent)
        };
        (r, is_json, orig)
    } else {
        return;
    };
    let target_mode = if minify {
        JsonFormatMode::Minified
    } else {
        JsonFormatMode::Pretty
    };
    match res {
        Ok(Some(splice)) => {
            if is_json_mode {
                state.explicit_format_override = Some(target_mode);
            }
            state.ensure_undo().record(splice);
            state.raw_dirty_pending = false;
            emit_doc_updated(webview, window, state, offset, limit, None, true);
        }
        Ok(None) => {
            state.raw_dirty_pending = false;
            let msg = if is_json_mode {
                state.explicit_format_override = Some(target_mode);
                match (minify, orig_style) {
                    (false, OriginalJsonStyle::Minified) => {
                        state.localizer.t("caeljson.toast.already_pretty_override")
                    }
                    (true, OriginalJsonStyle::Pretty) => state
                        .localizer
                        .t("caeljson.toast.already_minified_override"),
                    (false, _) => state.localizer.t("caeljson.toast.already_pretty"),
                    (true, _) => state.localizer.t("caeljson.toast.already_minified"),
                }
            } else {
                state.localizer.t("caeljson.toast.already_compact")
            };
            emit_toast(webview, msg);
        }
        Err(err) => {
            emit_edit_error(webview, &err.message());
            emit_toast(webview, &err.message());
        }
    }
}

fn spawn_raw_validation(
    doc_version: u64,
    edit_seq: u64,
    mode: DocMode,
    text: String,
    state: &AppState,
    proxy: &EventLoopProxy<UserEvent>,
) {
    let expected_gen = state.raw_validate_gen.fetch_add(1, Ordering::AcqRel) + 1;
    let cancel_gen = Arc::clone(&state.raw_validate_gen);
    let proxy = proxy.clone();
    let _ = std::thread::Builder::new()
        .name("caeljson-validate".to_string())
        .spawn(move || {
            if cancel_gen.load(Ordering::Acquire) != expected_gen {
                return;
            }
            let diagnostics = editor::validate_raw_text(mode, &text);
            if cancel_gen.load(Ordering::Acquire) == expected_gen {
                let _ = proxy.send_event(UserEvent::RawValidated {
                    doc_version,
                    edit_seq,
                    diagnostics,
                });
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn finish_raw_sync(
    doc_version: u64,
    edit_seq: u64,
    text: String,
    apply: bool,
    offset: usize,
    limit: usize,
    then: Option<RawSyncAfter>,
    state: &mut AppState,
    window: &Window,
    webview: &WebView,
    proxy: &EventLoopProxy<UserEvent>,
) -> bool {
    let Some(doc_arc) = state.doc.as_ref().map(Arc::clone) else {
        return false;
    };
    if !apply {
        let mode = doc_arc.read().map(|d| d.mode).unwrap_or(DocMode::Json);
        spawn_raw_validation(doc_version, edit_seq, mode, text, state, proxy);
        return false;
    }

    let apply_res = if let Ok(mut doc) = doc_arc.write() {
        editor::apply_raw_text(&mut doc, text)
    } else {
        return false;
    };

    match apply_res {
        Ok(Some(splice)) => {
            state.ensure_undo().record(splice);
            state.raw_dirty_pending = false;
            emit_doc_updated(webview, window, state, offset, limit, None, false);
        }
        Ok(None) => {
            state.raw_dirty_pending = false;
            emit_doc_updated(webview, window, state, offset, limit, None, false);
        }
        Err(err) => {
            emit_edit_error(webview, &err.message());
            return false;
        }
    }

    if let Some(pending_after) = state.pending_after_flush.take() {
        if save_current_document(state, window, webview, false) {
            return execute_after_dirty(pending_after, state, window, webview, proxy);
        }
        return false;
    }

    if let Some(after_op) = then {
        match after_op {
            RawSyncAfter::Save => {
                let _ = save_current_document(state, window, webview, false);
            }
            RawSyncAfter::SaveAs => {
                let _ = save_current_document(state, window, webview, true);
            }
            RawSyncAfter::Undo => perform_undo(state, window, webview, offset, limit),
            RawSyncAfter::Redo => perform_redo(state, window, webview, offset, limit),
            RawSyncAfter::Format => {
                perform_format_or_minify(false, state, window, webview, offset, limit)
            }
            RawSyncAfter::Minify => {
                perform_format_or_minify(true, state, window, webview, offset, limit)
            }
            RawSyncAfter::Close => {
                return guard_or_run(AfterDirtyPrompt::CloseWindow, state, window, webview, proxy);
            }
        }
    }
    false
}

fn build_response(
    status: StatusCode,
    mime: &str,
    body: Cow<'static, [u8]>,
) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, mime)
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store")
        .body(body)
        .unwrap_or_else(|_| Response::new(Cow::Borrowed(&[])))
}

fn handle_custom_protocol(
    path: &str,
    cfg_snapshot: &AppConfig,
    shared_language: &Arc<Mutex<String>>,
    user_fonts: &UserFontStore,
    initial_name: Option<&str>,
) -> Response<Cow<'static, [u8]>> {
    let clean = path.split('?').next().unwrap_or("/");
    if let Some(asset) = resolve_cael_asset(clean, Some(user_fonts)) {
        return build_asset_response(200, asset.mime, asset.bytes);
    }
    match clean {
        "/app.css" => build_response(
            StatusCode::OK,
            "text/css; charset=utf-8",
            Cow::Borrowed(APP_CSS.as_bytes()),
        ),
        "/app.js" => build_response(
            StatusCode::OK,
            "application/javascript; charset=utf-8",
            Cow::Borrowed(APP_JS.as_bytes()),
        ),
        "/icon-128.png" => build_response(StatusCode::OK, "image/png", Cow::Borrowed(ICON_128_PNG)),
        "/" | "/index.html" => {
            let current_lang = shared_language
                .lock()
                .map(|g| g.clone())
                .unwrap_or_else(|_| cfg_snapshot.language.clone());
            let (localizer, i18n) = load_runtime_i18n(&current_lang);
            let mut live_cfg = cfg_snapshot.clone();
            live_cfg.language = current_lang;
            let sys_dark = windows_assoc::is_system_dark_mode();
            let theme_catalog = themes::load_themes(&APP_META);
            let is_reg = windows_assoc::is_registered(&APP_META);
            let user_fonts_snap = user_fonts.snapshot();
            let boot = build_boot_payload(
                &live_cfg,
                sys_dark,
                theme_catalog.themes,
                theme_catalog.warnings,
                is_reg,
                initial_name,
                &localizer,
                i18n,
                &user_fonts_snap,
            );
            let theme_css = themes::resolve_theme_css(&APP_META, &live_cfg.color_theme);
            let custom_css = themes::load_custom_css(&APP_META);
            let html = render_shell_html(&live_cfg, &boot, &theme_css, &custom_css, &localizer);
            build_response(
                StatusCode::OK,
                "text/html; charset=utf-8",
                Cow::Owned(html.into_bytes()),
            )
        }
        _ => build_response(
            StatusCode::NOT_FOUND,
            "text/plain; charset=utf-8",
            Cow::Borrowed(b"Not found"),
        ),
    }
}

fn start_open_file(
    path: PathBuf,
    state: &mut AppState,
    proxy: &EventLoopProxy<UserEvent>,
    webview: &WebView,
) {
    let next_ver = state.doc_version.wrapping_add(1).max(1);
    state.doc_version = next_ver;
    state
        .pending_open_version
        .store(next_ver, Ordering::Release);
    // Cancel any in-flight search from the previous document and invalidate pending dialogs.
    state.search_gen.fetch_add(1, Ordering::Release);
    state.last_frontend_query_id = 0;
    state.pending_dialog.clear();
    state.raw_sync_assembler = None;
    state.pending_after_flush = None;

    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .map(strip_bidi_controls)
        .unwrap_or_else(|| "file".to_string());
    let safe_name = escape_js_string(&file_name);
    let _ = webview.evaluate_script(&format!(
        "window.CaelJsonApp&&window.CaelJsonApp.onLoading(\"{safe_name}\");"
    ));

    let proxy = proxy.clone();
    let pending = Arc::clone(&state.pending_open_version);
    let open_format = state.cfg.open_format;
    let indent_size = state.cfg.indent_size as usize;
    let _ = std::thread::Builder::new()
        .name("caeljson-indexer".to_string())
        .spawn(move || match IndexedDocument::open_file(&path) {
            Ok(mut doc) => {
                doc.apply_open_format(open_format, indent_size);
                if pending.load(Ordering::Acquire) == next_ver {
                    let _ = proxy.send_event(UserEvent::DocLoaded {
                        doc_version: next_ver,
                        doc: Box::new(doc),
                    });
                }
            }
            Err(err) => {
                if pending.load(Ordering::Acquire) == next_ver {
                    let _ = proxy.send_event(UserEvent::DocLoadFailed {
                        doc_version: next_ver,
                        headline: err.headline(),
                        detail: err.detail(),
                    });
                }
            }
        });
}

fn push_theme_update(state: &AppState, window: &Window, webview: &WebView) {
    let sys_dark = windows_assoc::is_system_dark_mode();
    let hwnd = window_hwnd(window);
    apply_window_appearance(
        hwnd,
        &APP_META,
        state.cfg.theme_mode,
        &state.cfg.color_theme,
        sys_dark,
        state.cfg.match_titlebar_color,
        state.cfg.mica_backdrop,
    );
    let theme_css = themes::render_theme_style_payload(
        &APP_META,
        &state.cfg.color_theme,
        &state.cfg.accent_light,
        &state.cfg.accent_dark,
    );
    let payload = ThemeUpdatePayload {
        effective_theme: effective_theme_str(state.cfg.theme_mode, sys_dark),
        theme_mode: state.cfg.theme_mode,
        color_theme: state.cfg.color_theme.clone(),
        accent_light: state.cfg.accent_light.clone(),
        accent_dark: state.cfg.accent_dark.clone(),
        ui_font: state.cfg.ui_font.clone(),
        mono_font: state.cfg.mono_font.clone(),
        theme_css,
        boost_contrast: state.cfg.boost_contrast,
        backdrop_blur: state.cfg.backdrop_blur,
        match_titlebar_color: state.cfg.match_titlebar_color,
        mica_backdrop: state.cfg.mica_backdrop,
        always_on_top: state.cfg.always_on_top,
        gpu_acceleration: state.cfg.gpu_acceleration,
        show_memory_metrics: state.cfg.show_memory_metrics,
        show_inspector: state.cfg.show_inspector,
        font_size: state.cfg.font_size,
        zoom_percent: state.cfg.zoom_percent,
        indent_size: state.cfg.indent_size,
        open_format: state.cfg.open_format,
        save_format: state.cfg.save_format,
        is_registered: windows_assoc::is_registered(&APP_META),
    };
    emit_json(webview, "onThemeUpdated", &payload);
}

fn save_cfg(state: &AppState) {
    let snap = state.cfg.clone();
    state.cfg_writer.schedule(move |cfg| {
        *cfg = snap;
    });
}

fn handle_ipc(
    raw: &str,
    state: &mut AppState,
    window: &Window,
    webview: &WebView,
    proxy: &EventLoopProxy<UserEvent>,
) -> bool {
    let Some(req) = parse_ipc_message(raw) else {
        return false;
    };

    match req {
        IpcRequest::NewDocument => {
            return guard_or_run(AfterDirtyPrompt::NewDocument, state, window, webview, proxy);
        }
        IpcRequest::OpenDialog => {
            return guard_or_run(AfterDirtyPrompt::OpenDialog, state, window, webview, proxy);
        }
        IpcRequest::OpenPath { path } => {
            return guard_or_run(
                AfterDirtyPrompt::OpenPath(PathBuf::from(path)),
                state,
                window,
                webview,
                proxy,
            );
        }
        IpcRequest::Save { doc_version } => {
            if doc_version != state.doc_version {
                return false;
            }
            let _ = save_current_document(state, window, webview, false);
        }
        IpcRequest::SaveAs { doc_version } => {
            if doc_version != state.doc_version {
                return false;
            }
            let _ = save_current_document(state, window, webview, true);
        }
        IpcRequest::MarkRawDirty { doc_version } => {
            if doc_version != state.doc_version {
                return false;
            }
            if !state.raw_dirty_pending {
                state.raw_dirty_pending = true;
                sync_window_title(window, state);
            }
        }
        IpcRequest::Reload { doc_version } => {
            if doc_version != state.doc_version {
                return false;
            }
            return guard_or_run(AfterDirtyPrompt::Reload, state, window, webview, proxy);
        }
        IpcRequest::Undo {
            doc_version,
            offset,
            limit,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            perform_undo(state, window, webview, offset, limit);
        }
        IpcRequest::Redo {
            doc_version,
            offset,
            limit,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            perform_redo(state, window, webview, offset, limit);
        }
        IpcRequest::FormatDoc {
            doc_version,
            offset,
            limit,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            perform_format_or_minify(false, state, window, webview, offset, limit);
        }
        IpcRequest::MinifyDoc {
            doc_version,
            offset,
            limit,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            perform_format_or_minify(true, state, window, webview, offset, limit);
        }
        IpcRequest::EditNodeValue {
            doc_version,
            node_id,
            kind,
            value,
            offset,
            limit,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            let Some(doc_arc) = state.doc.as_ref().map(Arc::clone) else {
                return false;
            };
            let res = if let Ok(mut doc) = doc_arc.write() {
                editor::edit_node_value(&mut doc, node_id, kind, &value)
            } else {
                return false;
            };
            apply_edit_result(res, state, window, webview, offset, limit, true);
        }
        IpcRequest::RenameNodeKey {
            doc_version,
            node_id,
            new_key,
            offset,
            limit,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            let Some(doc_arc) = state.doc.as_ref().map(Arc::clone) else {
                return false;
            };
            let res = if let Ok(mut doc) = doc_arc.write() {
                editor::rename_node_key(&mut doc, node_id, &new_key)
            } else {
                return false;
            };
            apply_edit_result(res, state, window, webview, offset, limit, true);
        }
        IpcRequest::AddNodeChild {
            doc_version,
            parent_id,
            key,
            kind,
            value,
            offset,
            limit,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            let Some(doc_arc) = state.doc.as_ref().map(Arc::clone) else {
                return false;
            };
            let indent = state.cfg.indent_size as usize;
            let res = if let Ok(mut doc) = doc_arc.write() {
                editor::add_node_child(&mut doc, parent_id, key.as_deref(), kind, &value, indent)
            } else {
                return false;
            };
            apply_edit_result(res, state, window, webview, offset, limit, true);
        }
        IpcRequest::DeleteNode {
            doc_version,
            node_id,
            offset,
            limit,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            let Some(doc_arc) = state.doc.as_ref().map(Arc::clone) else {
                return false;
            };
            let res = if let Ok(mut doc) = doc_arc.write() {
                editor::delete_node(&mut doc, node_id)
            } else {
                return false;
            };
            apply_edit_result(res, state, window, webview, offset, limit, true);
        }
        IpcRequest::EditJsonlLine {
            doc_version,
            line_idx,
            value,
            offset,
            limit,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            let Some(doc_arc) = state.doc.as_ref().map(Arc::clone) else {
                return false;
            };
            let res = if let Ok(mut doc) = doc_arc.write() {
                editor::edit_jsonl_line(&mut doc, line_idx, &value)
            } else {
                return false;
            };
            apply_edit_result(res, state, window, webview, offset, limit, true);
        }
        IpcRequest::AddJsonlLine {
            doc_version,
            value,
            offset,
            limit,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            let Some(doc_arc) = state.doc.as_ref().map(Arc::clone) else {
                return false;
            };
            let res = if let Ok(mut doc) = doc_arc.write() {
                editor::add_jsonl_line(&mut doc, &value)
            } else {
                return false;
            };
            apply_edit_result(res, state, window, webview, offset, limit, true);
        }
        IpcRequest::InsertJsonlLineAfter {
            doc_version,
            line_idx,
            value,
            offset,
            limit,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            let Some(doc_arc) = state.doc.as_ref().map(Arc::clone) else {
                return false;
            };
            let res = if let Ok(mut doc) = doc_arc.write() {
                editor::insert_jsonl_line_after(&mut doc, line_idx, &value)
            } else {
                return false;
            };
            apply_edit_result(res, state, window, webview, offset, limit, true);
        }
        IpcRequest::DeleteJsonlLine {
            doc_version,
            line_idx,
            offset,
            limit,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            let Some(doc_arc) = state.doc.as_ref().map(Arc::clone) else {
                return false;
            };
            let res = if let Ok(mut doc) = doc_arc.write() {
                editor::delete_jsonl_line(&mut doc, line_idx)
            } else {
                return false;
            };
            apply_edit_result(res, state, window, webview, offset, limit, true);
        }
        IpcRequest::RequestRawText { doc_version } => {
            if doc_version != state.doc_version {
                return false;
            }
            let Some(doc_arc) = &state.doc else {
                return false;
            };
            let raw_opt = doc_arc.read().ok().and_then(|d| {
                let s = d.summary();
                if s.raw_editable {
                    Some(d.raw_text().to_string())
                } else {
                    None
                }
            });
            if let Some(raw) = raw_opt {
                push_raw_text_chunked(webview, doc_version, state.current_edit_gen(), &raw);
            } else {
                emit_toast(
                    webview,
                    state.localizer.t("caeljson.editor.raw_unavailable_toast"),
                );
            }
        }
        IpcRequest::RawSync {
            doc_version,
            edit_seq,
            text,
            apply,
            offset,
            limit,
            after_op,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            return finish_raw_sync(
                doc_version,
                edit_seq,
                text,
                apply,
                offset,
                limit,
                after_op,
                state,
                window,
                webview,
                proxy,
            );
        }
        IpcRequest::RawSyncBegin {
            doc_version,
            edit_seq,
            total_bytes,
            total_chunks,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            match RawSyncAssembler::begin(doc_version, edit_seq, total_bytes, total_chunks) {
                Ok(asm) => state.raw_sync_assembler = Some(asm),
                Err(err) => {
                    state.raw_sync_assembler = None;
                    emit_edit_error(webview, &err.message());
                }
            }
        }
        IpcRequest::RawSyncChunk {
            doc_version,
            edit_seq,
            chunk_idx,
            data,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            if let Some(asm) = state.raw_sync_assembler.as_mut() {
                if let Err(err) = asm.push_chunk(doc_version, edit_seq, chunk_idx, &data) {
                    state.raw_sync_assembler = None;
                    emit_edit_error(webview, &err.message());
                }
            }
        }
        IpcRequest::RawSyncCommit {
            doc_version,
            edit_seq,
            apply,
            offset,
            limit,
            after_op,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            let Some(asm) = state.raw_sync_assembler.take() else {
                return false;
            };
            match asm.commit(doc_version, edit_seq) {
                Ok(text) => {
                    return finish_raw_sync(
                        doc_version,
                        edit_seq,
                        text,
                        apply,
                        offset,
                        limit,
                        after_op,
                        state,
                        window,
                        webview,
                        proxy,
                    );
                }
                Err(err) => {
                    emit_edit_error(webview, &err.message());
                }
            }
        }
        IpcRequest::ResolveExternalConflict {
            doc_version,
            choice,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            match choice.as_str() {
                "reload" => {
                    let current_path = state
                        .doc
                        .as_ref()
                        .and_then(|d| d.read().ok().and_then(|g| g.path.clone()));
                    if let Some(path) = current_path {
                        state.reset_doc_ephemeral_state();
                        start_open_file(path, state, proxy, webview);
                    }
                }
                "keep" => {
                    state.ignored_external_fp = state.pending_external_fp.take();
                    emit_json(webview, "onConflictCleared", &serde_json::json!({}));
                }
                _ => {}
            }
        }
        IpcRequest::GetSlice {
            doc_version,
            offset,
            limit,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            if let Some(doc_arc) = &state.doc {
                if let Ok(doc) = doc_arc.read() {
                    let payload = SlicePayload {
                        doc_version,
                        offset,
                        visible_count: doc.visible_count(),
                        rows: doc.visible_slice(offset, limit),
                        reveal_row_idx: None,
                        reveal_item_id: None,
                    };
                    emit_json(webview, "onSlice", &payload);
                }
            }
        }
        IpcRequest::ToggleExpand {
            doc_version,
            node_id,
            offset,
            limit,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            if let Some(doc_arc) = &state.doc {
                if let Ok(mut doc) = doc_arc.write() {
                    doc.toggle_expand(node_id);
                    let visible_count = doc.visible_count();
                    let clamped_off = offset.min(visible_count.saturating_sub(1));
                    let payload = SlicePayload {
                        doc_version,
                        offset: clamped_off,
                        visible_count,
                        rows: doc.visible_slice(clamped_off, limit),
                        reveal_row_idx: None,
                        reveal_item_id: None,
                    };
                    emit_json(webview, "onSlice", &payload);
                }
            }
        }
        IpcRequest::ExpandShallow {
            doc_version,
            max_depth,
            offset,
            limit,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            if let Some(doc_arc) = &state.doc {
                if let Ok(mut doc) = doc_arc.write() {
                    doc.expand_shallow(max_depth);
                    let payload = SlicePayload {
                        doc_version,
                        offset,
                        visible_count: doc.visible_count(),
                        rows: doc.visible_slice(offset, limit),
                        reveal_row_idx: None,
                        reveal_item_id: None,
                    };
                    emit_json(webview, "onSlice", &payload);
                }
            }
        }
        IpcRequest::CollapseAll {
            doc_version,
            offset,
            limit,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            if let Some(doc_arc) = &state.doc {
                if let Ok(mut doc) = doc_arc.write() {
                    doc.collapse_all();
                    let payload = SlicePayload {
                        doc_version,
                        offset,
                        visible_count: doc.visible_count(),
                        rows: doc.visible_slice(offset, limit),
                        reveal_row_idx: None,
                        reveal_item_id: None,
                    };
                    emit_json(webview, "onSlice", &payload);
                }
            }
        }
        IpcRequest::InspectItem {
            doc_version,
            item_id,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            if let Some(doc_arc) = &state.doc {
                if let Ok(doc) = doc_arc.read() {
                    if let Some(info) = doc.inspect_item(item_id, state.cfg.indent_size as usize) {
                        let payload = InspectPayload { doc_version, info };
                        emit_json(webview, "onInspect", &payload);
                    }
                }
            }
        }
        IpcRequest::Search {
            doc_version,
            query_id,
            query,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            let Some(doc_arc) = state.doc.as_ref().map(Arc::clone) else {
                return false;
            };
            state.last_frontend_query_id = state.last_frontend_query_id.max(query_id);
            let expected_gen = state.search_gen.fetch_add(1, Ordering::AcqRel) + 1;
            let cancel_gen = Arc::clone(&state.search_gen);
            let proxy = proxy.clone();
            let _ = std::thread::Builder::new()
                .name("caeljson-search".to_string())
                .spawn(move || {
                    let result = if let Ok(doc) = doc_arc.read() {
                        doc.search_with_cancel(query_id, &query, || {
                            cancel_gen.load(Ordering::Acquire) != expected_gen
                        })
                    } else {
                        SearchResult {
                            query_id,
                            query,
                            cancelled: true,
                            total_matches: 0,
                            count_capped: false,
                            hits_truncated: false,
                            hits: Vec::new(),
                        }
                    };
                    let _ = proxy.send_event(UserEvent::SearchDone {
                        doc_version,
                        search_gen: expected_gen,
                        result,
                    });
                });
        }
        IpcRequest::CancelSearch {
            doc_version,
            query_id,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            if query_id >= state.last_frontend_query_id {
                state.last_frontend_query_id = query_id;
                state.search_gen.fetch_add(1, Ordering::Release);
            }
        }
        IpcRequest::RevealSearchHit {
            doc_version,
            item_id,
            limit,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            if let Some(doc_arc) = &state.doc {
                if let Ok(mut doc) = doc_arc.write() {
                    if let Some(row_idx) = doc.reveal_item(item_id) {
                        let offset = row_idx.saturating_sub(limit / 2);
                        let payload = SlicePayload {
                            doc_version,
                            offset,
                            visible_count: doc.visible_count(),
                            rows: doc.visible_slice(offset, limit),
                            reveal_row_idx: Some(row_idx),
                            reveal_item_id: Some(item_id),
                        };
                        emit_json(webview, "onSlice", &payload);
                    }
                }
            }
        }
        IpcRequest::CopyItem {
            doc_version,
            item_id,
            mode,
        } => {
            if doc_version != state.doc_version {
                return false;
            }
            let Some(doc_arc) = &state.doc else {
                return false;
            };
            let Ok(doc) = doc_arc.read() else {
                return false;
            };
            let (label, text) = match mode {
                CopyMode::Value => (
                    state.localizer.t("caeljson.toast.label_value"),
                    doc.format_node_value(item_id as usize, false),
                ),
                CopyMode::JsonPath => ("JSONPath", Some(doc.node_json_path(item_id as usize))),
                CopyMode::PrettyJson => (
                    state.localizer.t("caeljson.toast.label_pretty_json"),
                    doc.format_node_value(item_id as usize, true),
                ),
            };
            if let Some(t) = text {
                let payload = serde_json::json!({ "label": label, "text": t });
                emit_json(webview, "onClipboardText", &payload);
            }
        }
        IpcRequest::CopyFilePath { doc_version } => {
            if doc_version != state.doc_version {
                return false;
            }
            let current_path = state
                .doc
                .as_ref()
                .and_then(|d| d.read().ok().and_then(|g| g.path.clone()));
            if let Some(p) = current_path {
                let payload = serde_json::json!({
                    "label": state.localizer.t("caeljson.toast.label_file_path"),
                    "text": p.to_string_lossy().to_string(),
                });
                emit_json(webview, "onClipboardText", &payload);
            }
        }
        IpcRequest::SetThemeMode { mode } => {
            state.cfg.theme_mode = mode;
            save_cfg(state);
            push_theme_update(state, window, webview);
        }
        IpcRequest::CycleThemeMode => {
            state.cfg.theme_mode = match state.cfg.theme_mode {
                ThemeMode::System => ThemeMode::Light,
                ThemeMode::Light => ThemeMode::Dark,
                ThemeMode::Dark => ThemeMode::System,
            };
            save_cfg(state);
            push_theme_update(state, window, webview);
        }
        IpcRequest::SetColorTheme { id } => {
            state.cfg.color_theme = themes::sanitize_theme_id(&id);
            save_cfg(state);
            push_theme_update(state, window, webview);
        }
        IpcRequest::OpenThemesFolder => {
            let dir = APP_META.themes_dir();
            let open_res = cael_core::util::ensure_safe_dir(&dir)
                .and_then(|()| windows_assoc::open_folder(&dir));
            if let Err(err) = open_res {
                emit_toast(webview, &err);
            }
        }
        IpcRequest::ReloadThemes => {
            themes::invalidate_themes_cache();
            let catalog = themes::load_themes(&APP_META);
            let theme_css = themes::render_theme_style_payload(
                &APP_META,
                &state.cfg.color_theme,
                &state.cfg.accent_light,
                &state.cfg.accent_dark,
            );
            push_theme_update(state, window, webview);
            let payload = serde_json::json!({
                "themes": catalog.themes,
                "theme_warnings": catalog.warnings,
                "accent_light": state.cfg.accent_light,
                "accent_dark": state.cfg.accent_dark,
                "theme_css": theme_css,
            });
            emit_json(webview, "onThemesReloaded", &payload);
            emit_toast(webview, state.localizer.t("common.prefs.theme.reloaded"));
        }
        IpcRequest::ExportTheme => {
            let (suggested, css) =
                themes::build_export_theme_css(&APP_META, &state.cfg.color_theme);
            let dir = APP_META.themes_dir();
            let mut dialog = rfd::FileDialog::new()
                .add_filter("CSS", &["css"])
                .set_file_name(&suggested);
            if cael_core::util::ensure_safe_dir(&dir).is_ok() {
                dialog = dialog.set_directory(&dir);
            }
            if let Some(target) = dialog.save_file() {
                match themes::write_exported_theme_atomic(&target, &css) {
                    Ok(()) => {
                        let fname = target
                            .to_string_lossy()
                            .rsplit(['/', '\\'])
                            .next()
                            .map(strip_bidi_controls)
                            .unwrap_or_else(|| suggested.clone());
                        emit_toast(
                            webview,
                            &state
                                .localizer
                                .t_fmt("common.prefs.theme.exported", &[("file", fname.as_str())]),
                        );
                    }
                    Err(err) => {
                        emit_toast(webview, &err);
                    }
                }
            }
        }
        IpcRequest::SetPref { key, value } => {
            match key.as_str() {
                "boost_contrast" => {
                    if let Some(b) = value.as_bool() {
                        state.cfg.boost_contrast = b;
                    }
                }
                "backdrop_blur" => {
                    if let Some(b) = value.as_bool() {
                        state.cfg.backdrop_blur = b;
                    }
                }
                "match_titlebar_color" => {
                    if let Some(b) = value.as_bool() {
                        state.cfg.match_titlebar_color = b;
                    }
                }
                "mica_backdrop" => {
                    if let Some(b) = value.as_bool() {
                        state.cfg.mica_backdrop = b;
                    }
                }
                "gpu_acceleration" => {
                    if let Some(b) = value.as_bool() {
                        state.cfg.gpu_acceleration = b;
                    }
                }
                "show_memory_metrics" => {
                    if let Some(b) = value.as_bool() {
                        state.cfg.show_memory_metrics = b;
                    }
                }
                "show_inspector" => {
                    if let Some(b) = value.as_bool() {
                        state.cfg.show_inspector = b;
                    }
                }
                "font_size" => {
                    if let Some(n) = value.as_u64() {
                        state.cfg.font_size = (n as u32).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
                    }
                }
                "ui_font" => {
                    if let Some(s) = value.as_str() {
                        state.cfg.ui_font = sanitize_font_pref(s);
                    }
                }
                "mono_font" => {
                    if let Some(s) = value.as_str() {
                        state.cfg.mono_font = sanitize_font_pref(s);
                    }
                }
                "accent_light" => {
                    if let Some(s) = value.as_str() {
                        state.cfg.accent_light = themes::sanitize_accent_pref(s);
                    }
                }
                "accent_dark" => {
                    if let Some(s) = value.as_str() {
                        state.cfg.accent_dark = themes::sanitize_accent_pref(s);
                    }
                }
                "zoom_percent" => {
                    if let Some(n) = value.as_u64() {
                        state.cfg.zoom_percent =
                            (n as u32).clamp(MIN_ZOOM_PERCENT, MAX_ZOOM_PERCENT);
                    }
                }
                "indent_size" => {
                    if let Some(n) = value.as_u64() {
                        state.cfg.indent_size = (n as u32).clamp(MIN_INDENT_SIZE, MAX_INDENT_SIZE);
                    }
                }
                "open_format" => {
                    if let Ok(mode) = serde_json::from_value::<JsonFormatMode>(value) {
                        state.cfg.open_format = mode;
                    }
                }
                "save_format" => {
                    if let Ok(mode) = serde_json::from_value::<JsonFormatMode>(value) {
                        state.cfg.save_format = mode;
                    }
                }
                _ => return false,
            }
            save_cfg(state);
            push_theme_update(state, window, webview);
        }
        IpcRequest::ToggleAlwaysOnTop => {
            toggle_always_on_top(window, &mut state.cfg.always_on_top);
            save_cfg(state);
            push_theme_update(state, window, webview);
        }
        IpcRequest::CheckUpdates => {
            use std::sync::atomic::{AtomicBool, Ordering};
            static UPDATE_CHECK_INFLIGHT: AtomicBool = AtomicBool::new(false);
            struct Guard;
            impl Drop for Guard {
                fn drop(&mut self) {
                    UPDATE_CHECK_INFLIGHT.store(false, Ordering::Release);
                }
            }
            if !UPDATE_CHECK_INFLIGHT.swap(true, Ordering::AcqRel) {
                let proxy = proxy.clone();
                let spawned = std::thread::Builder::new()
                    .name("caeljson-updater".to_string())
                    .spawn(move || {
                        let _guard = Guard;
                        let res = updater::check_for_updates(&APP_META, APP_VERSION);
                        let _ = proxy.send_event(UserEvent::UpdateChecked(res));
                    });
                if spawned.is_err() {
                    UPDATE_CHECK_INFLIGHT.store(false, Ordering::Release);
                }
            }
        }
        IpcRequest::RequestMemoryMetrics => {
            if state.cfg.show_memory_metrics {
                let metrics = cael_core::metrics::sample_memory_metrics();
                emit_json(webview, "onMemoryMetrics", &metrics);
            }
        }
        IpcRequest::RegisterAssoc => match windows_assoc::register(&APP_META) {
            Ok(()) => {
                emit_toast(
                    webview,
                    state.localizer.t("caeljson.toast.assoc_registered"),
                );
                push_theme_update(state, window, webview);
            }
            Err(e) => emit_notice(
                webview,
                &state.localizer,
                "error",
                state.localizer.t("caeljson.dialog.reg_failed"),
                &e,
                None,
            ),
        },
        IpcRequest::UnregisterAssoc => match windows_assoc::unregister(&APP_META) {
            Ok(()) => {
                emit_toast(
                    webview,
                    state.localizer.t("caeljson.toast.assoc_unregistered"),
                );
                push_theme_update(state, window, webview);
            }
            Err(e) => emit_notice(
                webview,
                &state.localizer,
                "error",
                state.localizer.t("caeljson.dialog.unreg_failed"),
                &e,
                None,
            ),
        },
        IpcRequest::OpenExternal { url } => {
            let trimmed = url.trim();
            let lower = trimmed.to_ascii_lowercase();
            let allowed_scheme = lower.starts_with("http://")
                || lower.starts_with("https://")
                || lower.starts_with("mailto:");
            if !allowed_scheme
                || trimmed.chars().any(|c| c.is_control())
                || cael_core::util::contains_bidi_control(trimmed)
            {
                emit_notice(
                    webview,
                    &state.localizer,
                    "warning",
                    state.localizer.t("caeljson.dialog.ext_link_blocked"),
                    state.localizer.t("caeljson.dialog.ext_link_refused"),
                    None,
                );
                return false;
            }
            let id = state.pending_dialog.alloc_id();
            state.pending_dialog.set(
                id,
                state.doc_version,
                0,
                PendingDialog::OpenExternal(trimmed.to_string()),
            );
            let spec = AppDialogSpec::confirm_external_link_i18n(&state.localizer, id, trimmed);
            emit_json(webview, "onDialog", &spec);
        }
        IpcRequest::DialogResponse { id, choice } => {
            if let Some(kind) = state
                .pending_dialog
                .take_matching(id, state.doc_version, 0, |_| true)
            {
                match kind {
                    PendingDialog::OpenExternal(url) => {
                        if choice == "open" {
                            if let Err(e) = windows_assoc::open_external_url(&url) {
                                emit_notice(
                                    webview,
                                    &state.localizer,
                                    "warning",
                                    state.localizer.t("caeljson.dialog.ext_link_blocked"),
                                    &e,
                                    None,
                                );
                            }
                        }
                    }
                    PendingDialog::UnsavedChanges(after) => match choice.as_str() {
                        "save" => {
                            if state.raw_dirty_pending {
                                state.pending_after_flush = Some(after);
                                emit_json(
                                    webview,
                                    "onRequestRawFlushForSave",
                                    &serde_json::json!({ "doc_version": state.doc_version }),
                                );
                            } else if save_current_document(state, window, webview, false) {
                                return execute_after_dirty(after, state, window, webview, proxy);
                            }
                        }
                        "discard" => {
                            state.reset_doc_ephemeral_state();
                            return execute_after_dirty(after, state, window, webview, proxy);
                        }
                        _ => {}
                    },
                }
            }
        }
        IpcRequest::RevealCurrentFile => {
            let current = state
                .doc
                .as_ref()
                .and_then(|d| d.read().ok().and_then(|g| g.path.clone()));
            if let Some(p) = current {
                match canonical_local_regular_file(&p) {
                    Ok(clean) => {
                        if let Err(e) = windows_assoc::reveal_in_explorer(&clean) {
                            emit_toast(webview, &e);
                        }
                    }
                    Err(_) => {
                        emit_toast(webview, state.localizer.t("caeljson.toast.reveal_failed"));
                    }
                }
            }
        }
        IpcRequest::OpenConfigFolder => {
            let dir = APP_META.config_dir();
            let base = dir.parent().and_then(Path::parent);
            let open_res = ensure_safe_dir_with_base(base, &dir)
                .and_then(|()| windows_assoc::open_folder(&dir));
            if let Err(e) = open_res {
                emit_toast(webview, &e);
            }
        }
        IpcRequest::ListFonts => {
            let p = proxy.clone();
            let _ = std::thread::Builder::new()
                .name("caeljson-fonts".to_string())
                .spawn(move || {
                    let fonts = list_system_fonts();
                    let _ = p.send_event(UserEvent::FontsListed(fonts));
                });
        }
        IpcRequest::ReloadFonts => {
            let payload = state
                .user_fonts
                .reload(&APP_META.fonts_dir(), &AppMeta::shared_fonts_dir());
            emit_json(webview, "onUserFontsUpdated", &payload);
            emit_toast(webview, state.localizer.t("common.prefs.font.reloaded"));
        }
        IpcRequest::OpenFontsFolder => {
            let dir = APP_META.fonts_dir();
            let open_res = cael_core::util::ensure_safe_dir(&dir)
                .and_then(|()| windows_assoc::open_folder(&dir));
            if let Err(err) = open_res {
                emit_toast(webview, &err);
            }
        }
        IpcRequest::SetLanguage { language } => {
            let next_lang = sanitize_config_language(&language);
            state.cfg.language = next_lang.clone();
            if let Ok(mut guard) = state.shared_language.lock() {
                *guard = next_lang;
            }
            save_cfg(state);
            let (new_localizer, i18n_payload) = load_runtime_i18n(&state.cfg.language);
            let lang_label = i18n_payload
                .available_locales
                .iter()
                .find(|s| s.code == i18n_payload.active_locale)
                .map(|s| s.native_name.clone())
                .unwrap_or_else(|| i18n_payload.active_locale.clone());
            state.localizer = new_localizer;
            emit_json(webview, "onI18nUpdated", &i18n_payload);
            emit_toast(
                webview,
                &state.localizer.t_fmt(
                    "common.prefs.language.changed",
                    &[("language", lang_label.as_str())],
                ),
            );
        }
        IpcRequest::ReloadLocales => {
            let (new_localizer, i18n_payload) = load_runtime_i18n(&state.cfg.language);
            state.localizer = new_localizer;
            emit_json(webview, "onI18nUpdated", &i18n_payload);
            emit_toast(webview, state.localizer.t("common.prefs.language.reloaded"));
        }
        IpcRequest::OpenLocalesFolder => {
            let dir = APP_META.locales_dir();
            let open_res = ensure_safe_dir(&dir).and_then(|()| windows_assoc::open_folder(&dir));
            if let Err(err) = open_res {
                emit_toast(webview, &err);
            }
        }
        IpcRequest::ExportLocaleTemplate { mode } => {
            match build_export_locale_json(&mode, &state.cfg.language) {
                Ok((default_name, json)) => {
                    let title_key = if mode == "english" {
                        "common.prefs.language.export_template"
                    } else {
                        "common.prefs.language.export_current"
                    };
                    let dir = APP_META.locales_dir();
                    let mut dialog = rfd::FileDialog::new()
                        .set_title(state.localizer.t(title_key))
                        .add_filter("JSON", &["json"])
                        .set_file_name(&default_name);
                    if ensure_safe_dir(&dir).is_ok() {
                        dialog = dialog.set_directory(&dir);
                    }
                    if let Some(target) = dialog.save_file() {
                        match write_exported_locale_atomic(&target, &json) {
                            Ok(()) => {
                                let saved = target
                                    .file_name()
                                    .map(|n| strip_bidi_controls(&n.to_string_lossy()))
                                    .unwrap_or_else(|| strip_bidi_controls(&default_name));
                                emit_toast(
                                    webview,
                                    &state
                                        .localizer
                                        .t_fmt("caeljson.toast.saved", &[("name", saved.as_str())]),
                                );
                            }
                            Err(err) => {
                                emit_toast(webview, &err.to_string());
                            }
                        }
                    }
                }
                Err(err) => {
                    emit_toast(webview, &err);
                }
            }
        }
        IpcRequest::ClearRecentFiles => {
            state.cfg.recent_files.clear();
            save_cfg(state);
            emit_json(webview, "onRecentFiles", &state.cfg.recent_files);
            emit_toast(webview, state.localizer.t("caeljson.toast.cleared_recent"));
        }
        IpcRequest::CloseWindow => {
            return guard_or_run(AfterDirtyPrompt::CloseWindow, state, window, webview, proxy);
        }
    }
    false
}

fn capture_window_geometry(window: &Window, state: &mut AppState) {
    if window.is_minimized() {
        return;
    }
    let maximized = window.is_maximized();
    state.cfg.window.maximized = maximized;
    if !maximized {
        let scale = window.scale_factor();
        let inner = window.inner_size().to_logical::<f64>(scale);
        state.cfg.window.width = Some(inner.width.round() as u32);
        state.cfg.window.height = Some(inner.height.round() as u32);
        if let Ok(pos) = window.outer_position() {
            state.cfg.window.x = Some(pos.x);
            state.cfg.window.y = Some(pos.y);
        }
    }
    state.cfg.window.clamp();
    save_cfg(state);
}

fn main() {
    let (new_window, initial_file) = match parse_cli() {
        CliCommand::Help => {
            let (loc, _) = load_runtime_i18n("system");
            println!(
                "{}",
                loc.t_fmt(
                    "caeljson.cli.help",
                    &[
                        ("app", APP_META.display_name),
                        ("description", loc.t("caeljson.app.description")),
                        ("slug", APP_META.slug),
                    ],
                )
            );
            return;
        }
        CliCommand::Version => {
            println!("{} {}", APP_META.display_name, APP_VERSION);
            return;
        }
        CliCommand::Register => {
            if let Err(e) = windows_assoc::register(&APP_META) {
                let (loc, _) = load_runtime_i18n("system");
                eprintln!(
                    "{}",
                    loc.t_fmt("caeljson.cli.register_failed", &[("error", e.as_str())])
                );
                std::process::exit(1);
            }
            return;
        }
        CliCommand::Unregister => {
            if let Err(e) = windows_assoc::unregister(&APP_META) {
                let (loc, _) = load_runtime_i18n("system");
                eprintln!(
                    "{}",
                    loc.t_fmt("caeljson.cli.unregister_failed", &[("error", e.as_str())])
                );
                std::process::exit(1);
            }
            return;
        }
        CliCommand::Run { new_window, file } => (new_window, file),
    };

    let cfg_path = APP_META.config_toml_path();
    let cfg: AppConfig = load_from(&cfg_path);

    // Must run BEFORE spawning any background threads or initializing GTK/EventLoop on Linux.
    init_linux_webkit_env_pre_threads(cfg.gpu_acceleration);

    let pipe_name = single_instance::default_pipe_name(&APP_META);
    if !new_window && single_instance::try_forward_to_existing(&pipe_name, initial_file.as_deref())
    {
        return;
    }

    cleanup_stale_ephemeral_profiles(&APP_META);

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    if !new_window {
        let ipc_proxy = proxy.clone();
        single_instance::start_listener(&APP_META, pipe_name, move |path_opt| {
            let _ = ipc_proxy.send_event(UserEvent::ExternalOpen(path_opt));
        });
    }

    let window = build_zero_flash_window(
        &event_loop,
        &ZeroFlashWindowOptions {
            title: APP_META.display_name,
            default_size: (1180, 760),
            geometry: &cfg.window,
            always_on_top: cfg.always_on_top,
            icon_rgba64: Some(ICON_64_RGBA),
        },
    )
    .expect("create window");

    let system_dark = windows_assoc::is_system_dark_mode();
    let init_bg = apply_window_appearance(
        window_hwnd(&window),
        &APP_META,
        cfg.theme_mode,
        &cfg.color_theme,
        system_dark,
        cfg.match_titlebar_color,
        cfg.mica_backdrop,
    );

    let launch_opts = WebViewLaunchOptions {
        ephemeral: true,
        gpu_acceleration: cfg.gpu_acceleration,
        devtools: cfg!(debug_assertions),
    };
    let (web_context, mut ephemeral_guard) = prepare_web_context(&APP_META, &launch_opts);
    let mut web_context_opt = Some(web_context);

    let origin = app_origin();
    let allowed_origin_prefix = format!("{origin}/");
    let nav_prefix = allowed_origin_prefix.clone();
    let ipc_origin_prefix = allowed_origin_prefix.clone();
    let ipc_origin_exact = origin.clone();

    let cfg_for_proto = cfg.clone();
    let (localizer, _initial_i18n_payload) = load_runtime_i18n(&cfg.language);
    let shared_language = Arc::new(Mutex::new(cfg.language.clone()));
    let proto_language = Arc::clone(&shared_language);
    let user_fonts = Arc::new(UserFontStore::new());
    user_fonts.reload(&APP_META.fonts_dir(), &AppMeta::shared_fonts_dir());
    let proto_user_fonts = Arc::clone(&user_fonts);
    let initial_name = initial_file
        .as_deref()
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
        .map(str::to_string);

    let ipc_proxy = proxy.clone();
    let drop_proxy = proxy.clone();

    let builder = WebViewBuilder::new_with_web_context(web_context_opt.as_mut().unwrap())
        .with_background_color((init_bg.0, init_bg.1, init_bg.2, 255))
        .with_devtools(launch_opts.devtools)
        .with_incognito(launch_opts.ephemeral)
        .with_custom_protocol(APP_META.slug.to_string(), move |_id, req| {
            handle_custom_protocol(
                req.uri().path(),
                &cfg_for_proto,
                &proto_language,
                &proto_user_fonts,
                initial_name.as_deref(),
            )
        })
        .with_navigation_handler(move |uri| uri.starts_with(&nav_prefix))
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .with_ipc_handler(move |req| {
            let uri_lower = req.uri().to_string().to_ascii_lowercase();
            let prefix_lower = ipc_origin_prefix.to_ascii_lowercase();
            let exact_lower = ipc_origin_exact.to_ascii_lowercase();
            let body = req.body();
            if (uri_lower.starts_with(&prefix_lower) || uri_lower == exact_lower)
                && body.len() <= MAX_IPC_BYTES
            {
                let _ = ipc_proxy.send_event(UserEvent::IpcMessage(body.to_string()));
            }
        })
        .with_drag_drop_handler(move |event| {
            if let DragDropEvent::Drop { paths, .. } = event {
                if let Some(first) = paths.into_iter().next() {
                    let _ = drop_proxy.send_event(UserEvent::ExternalOpen(Some(first)));
                }
            }
            false
        })
        .with_url(&allowed_origin_prefix);

    #[cfg(target_os = "windows")]
    let builder = {
        let browser_args = build_webview2_browser_args(cfg.gpu_acceleration);
        builder
            .with_theme(cael_shell::appearance::to_wry_theme(cfg.theme_mode))
            .with_additional_browser_args(&browser_args)
            .with_browser_accelerator_keys(false)
            .with_default_context_menus(false)
    };

    let webview = builder.build(&window).expect("create webview");

    #[cfg(target_os = "windows")]
    cael_shell::webview::tune_webview2_runtime(&webview);

    let mut webview_opt = Some(webview);
    window.set_visible(true);

    let watch_proxy = proxy.clone();
    let watcher = FileWatcher::new(move |path| {
        let _ = watch_proxy.send_event(UserEvent::FileChangedOnDisk(path));
    })
    .ok();

    let mut state = AppState {
        cfg: cfg.clone(),
        cfg_writer: DebouncedConfigWriter::new(cfg_path),
        localizer,
        shared_language,
        user_fonts,
        doc_version: 0,
        doc: None,
        undo: None,
        raw_dirty_pending: false,
        raw_sync_assembler: None,
        raw_validate_gen: Arc::new(AtomicU64::new(0)),
        pending_after_flush: None,
        watcher,
        last_saved_fp: None,
        ignored_external_fp: None,
        pending_external_fp: None,
        auto_reload_toast_pending: false,
        explicit_format_override: None,
        search_gen: Arc::new(AtomicU64::new(0)),
        last_frontend_query_id: 0,
        pending_open_version: Arc::new(AtomicU64::new(0)),
        pending_dialog: PendingDialogGuard::new(),
    };

    if let Some(path) = initial_file {
        if let Some(wv) = webview_opt.as_ref() {
            start_open_file(path, &mut state, &proxy, wv);
        }
    }

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if let Some(wv) = webview_opt.as_ref() {
                    if guard_or_run(
                        AfterDirtyPrompt::CloseWindow,
                        &mut state,
                        &window,
                        wv,
                        &proxy,
                    ) {
                        *control_flow = ControlFlow::Exit;
                    }
                } else {
                    capture_window_geometry(&window, &mut state);
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::WindowEvent {
                event: WindowEvent::ThemeChanged(_),
                ..
            } => {
                if state.cfg.theme_mode == ThemeMode::System {
                    if let Some(wv) = webview_opt.as_ref() {
                        push_theme_update(&state, &window, wv);
                    }
                }
            }
            Event::UserEvent(user_event) => {
                let Some(wv) = webview_opt.as_ref() else {
                    return;
                };
                match user_event {
                    UserEvent::IpcMessage(raw) => {
                        if handle_ipc(&raw, &mut state, &window, wv, &proxy) {
                            *control_flow = ControlFlow::Exit;
                        }
                    }
                    UserEvent::ExternalOpen(path_opt) => {
                        window.set_minimized(false);
                        window.set_focus();
                        if let Some(path) = path_opt {
                            if guard_or_run(
                                AfterDirtyPrompt::OpenPath(path),
                                &mut state,
                                &window,
                                wv,
                                &proxy,
                            ) {
                                *control_flow = ControlFlow::Exit;
                            }
                        }
                    }
                    UserEvent::DocLoaded { doc_version, doc } => {
                        if doc_version != state.doc_version {
                            return;
                        }
                        state.reset_doc_ephemeral_state();
                        state.last_saved_fp = doc.disk_fingerprint;
                        let watch_path = doc.path.clone();
                        if let Some(w) = state.watcher.as_mut() {
                            if let Some(ref wp) = watch_path {
                                let _ = w.watch(wp);
                            } else {
                                w.clear();
                            }
                        }
                        let summary = state.build_summary(&doc);
                        let rows = doc.visible_slice(0, 180);
                        if !summary.file_path.is_empty() {
                            state.cfg.push_recent_file(&summary.file_path);
                            save_cfg(&state);
                        }
                        window.set_title(&format_window_title(&summary.file_name, false));
                        let payload = LoadedPayload {
                            doc_version,
                            edit_gen: 0,
                            summary,
                            offset: 0,
                            rows,
                            recent_files: state.cfg.recent_files.clone(),
                        };
                        state.doc = Some(Arc::new(RwLock::new(*doc)));
                        emit_json(wv, "onConflictCleared", &serde_json::json!({}));
                        emit_json(wv, "onDocumentLoaded", &payload);
                        if state.auto_reload_toast_pending {
                            state.auto_reload_toast_pending = false;
                            emit_toast(wv, state.localizer.t("caeljson.toast.reloaded_disk"));
                        }
                    }
                    UserEvent::FileChangedOnDisk(path) => {
                        let doc_ver = state.doc_version;
                        let matches_current = state.doc.as_ref().is_some_and(|d| {
                            d.read()
                                .ok()
                                .and_then(|g| g.path.as_ref().map(|p| paths_equal(p, &path)))
                                .unwrap_or(false)
                        });
                        if !matches_current {
                            return;
                        }
                        let bg_proxy = proxy.clone();
                        let _ = std::thread::Builder::new()
                            .name("caeljson-fp".to_string())
                            .spawn(move || {
                                if let Ok(fingerprint) = fingerprint_file(&path, MAX_FILE_BYTES) {
                                    let _ = bg_proxy.send_event(
                                        UserEvent::ExternalFingerprintChecked {
                                            doc_version: doc_ver,
                                            path,
                                            fingerprint,
                                        },
                                    );
                                }
                            });
                    }
                    UserEvent::ExternalFingerprintChecked {
                        doc_version,
                        path,
                        fingerprint,
                    } => {
                        if doc_version != state.doc_version {
                            return;
                        }
                        let (matches_path, disk_fp, file_name) = match state.doc.as_ref() {
                            Some(d) => match d.read() {
                                Ok(g) => (
                                    g.path.as_ref().is_some_and(|p| paths_equal(p, &path)),
                                    g.disk_fingerprint,
                                    g.file_name.clone(),
                                ),
                                Err(_) => return,
                            },
                            None => return,
                        };
                        if !matches_path {
                            return;
                        }
                        if is_self_save(state.last_saved_fp, fingerprint)
                            || state.ignored_external_fp == Some(fingerprint)
                            || disk_fp == Some(fingerprint)
                        {
                            return;
                        }
                        if !state.is_dirty() {
                            state.auto_reload_toast_pending = true;
                            start_open_file(path, &mut state, &proxy, wv);
                        } else {
                            state.pending_external_fp = Some(fingerprint);
                            emit_json(
                                wv,
                                "onExternalConflict",
                                &serde_json::json!({
                                    "doc_version": doc_version,
                                    "file_name": file_name,
                                }),
                            );
                        }
                    }
                    UserEvent::RawValidated {
                        doc_version,
                        edit_seq,
                        diagnostics,
                    } => {
                        if doc_version != state.doc_version {
                            return;
                        }
                        emit_json(
                            wv,
                            "onRawDiagnostics",
                            &RawDiagPayload {
                                doc_version,
                                edit_seq,
                                diagnostics,
                            },
                        );
                    }
                    UserEvent::DocLoadFailed {
                        doc_version,
                        headline,
                        detail,
                    } => {
                        if doc_version != state.doc_version {
                            return;
                        }
                        let msg = format!("{headline}: {detail}");
                        let safe = escape_js_string(&strip_bidi_controls(&msg));
                        let _ = wv.evaluate_script(&format!(
                            "window.CaelJsonApp&&window.CaelJsonApp.onLoadError(\"{safe}\");"
                        ));
                        emit_notice(wv, &state.localizer, "error", headline, &detail, None);
                    }
                    UserEvent::SearchDone {
                        doc_version,
                        search_gen,
                        result,
                    } => {
                        if doc_version != state.doc_version
                            || search_gen != state.search_gen.load(Ordering::Acquire)
                        {
                            return;
                        }
                        let payload = SearchPayload {
                            doc_version,
                            result,
                        };
                        emit_json(wv, "onSearchResult", &payload);
                    }
                    UserEvent::UpdateChecked(res) => {
                        emit_json(wv, "onUpdateResult", &res);
                    }
                    UserEvent::FontsListed(fonts) => {
                        emit_json(wv, "onFontsListed", &fonts);
                    }
                }
            }
            Event::LoopDestroyed => {
                state.cfg_writer.flush();
                drop(webview_opt.take());
                drop(web_context_opt.take());
                ephemeral_guard.cleanup_now();
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn try_create_dir_symlink(target: &Path, link: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }

    #[cfg(windows)]
    fn try_create_dir_symlink(target: &Path, link: &Path) -> bool {
        match std::os::windows::fs::symlink_dir(target, link) {
            Ok(()) => true,
            Err(err) if err.raw_os_error() == Some(1314) => {
                eprintln!("Skipping symlink test on Windows without symlink privilege: {err}");
                false
            }
            Err(err) => {
                eprintln!("Skipping symlink test on Windows: {err}");
                false
            }
        }
    }

    #[test]
    fn ensure_safe_dir_rejects_unc_and_device_paths() {
        for bad in [
            r"\\server\share\Cael\CaelJSON\locales",
            r"\\?\UNC\server\share\Cael\CaelJSON\locales",
            r"//server/share/Cael/CaelJSON/locales",
            r"\\.\pipe\caeljson",
        ] {
            let p = Path::new(bad);
            assert!(
                ensure_safe_dir(p).is_err(),
                "expected UNC/device rejection for {bad}"
            );
        }
    }

    #[test]
    fn ensure_safe_dir_rejects_ntfs_ads_colon() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let ads = tmp
            .path()
            .join("Cael")
            .join("CaelJSON")
            .join("locales:stream");
        assert!(ensure_safe_dir(&ads).is_err());
        assert!(ensure_safe_dir(Path::new(r"C:\safe\Cael\CaelJSON\locales:ads")).is_err());
    }

    #[test]
    fn ensure_safe_dir_creates_and_accepts_regular_dir() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let target = tmp.path().join("Cael").join("CaelJSON").join("locales");
        assert!(ensure_safe_dir_with_base(Some(tmp.path()), &target).is_ok());
        assert!(target.is_dir());
        assert!(ensure_safe_dir_with_base(Some(tmp.path()), &target).is_ok());
    }

    #[test]
    fn ensure_safe_dir_rejects_regular_file() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let app_dir = tmp.path().join("Cael").join("CaelJSON");
        std::fs::create_dir_all(&app_dir).expect("create app dir");
        let file_path = app_dir.join("locales");
        std::fs::write(&file_path, b"not a directory").expect("write file");
        assert!(ensure_safe_dir_with_base(Some(tmp.path()), &file_path).is_err());
    }

    #[test]
    fn ensure_safe_dir_rejects_symlink_in_app_owned_tail() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let real_dir = tmp.path().join("outside");
        std::fs::create_dir_all(&real_dir).expect("create real dir");
        let pub_link = tmp.path().join("Cael");
        if !try_create_dir_symlink(&real_dir, &pub_link) {
            return;
        }
        let target = pub_link.join("CaelJSON").join("locales");
        assert!(ensure_safe_dir_with_base(Some(tmp.path()), &target).is_err());
        assert!(
            !real_dir.join("CaelJSON").exists(),
            "create_dir_all must not follow a symlinked publisher dir"
        );
    }

    #[test]
    fn ensure_safe_dir_rejects_symlink_leaf() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let real_dir = tmp.path().join("real_locales");
        std::fs::create_dir_all(&real_dir).expect("create real dir");
        let app_dir = tmp.path().join("Cael").join("CaelJSON");
        std::fs::create_dir_all(&app_dir).expect("create app dir");
        let leaf_link = app_dir.join("locales");
        if !try_create_dir_symlink(&real_dir, &leaf_link) {
            return;
        }
        assert!(ensure_safe_dir_with_base(Some(tmp.path()), &leaf_link).is_err());
    }
}
