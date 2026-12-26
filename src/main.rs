#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

use cael_core::single_instance;
use cael_core::themes;
use cael_core::updater;
use cael_core::util::{canonical_local_regular_file, escape_js_string, strip_bidi_controls};
use cael_core::windows_assoc;
use cael_shell::appearance::{apply_window_appearance, effective_theme_str, ThemeMode};
use cael_shell::config_store::{load_from, DebouncedConfigWriter};
use cael_shell::dialog::{AppDialogSpec, PendingDialogGuard};
#[cfg(target_os = "windows")]
use cael_shell::webview::build_webview2_browser_args;
use cael_shell::webview::{
    cleanup_stale_ephemeral_profiles, init_linux_webkit_env_pre_threads, prepare_web_context,
    WebViewLaunchOptions,
};
use cael_shell::window::{
    build_zero_flash_window, toggle_always_on_top, window_hwnd, ZeroFlashWindowOptions,
};
use cael_ui::get_asset;
use caeljson::config::{
    AppConfig, MAX_FONT_SIZE, MAX_INDENT_SIZE, MAX_ZOOM_PERCENT, MIN_FONT_SIZE, MIN_INDENT_SIZE,
    MIN_ZOOM_PERCENT,
};
use caeljson::engine::{DocumentSummary, IndexedDocument, SearchResult};
use caeljson::html::{app_origin, build_boot_payload, render_shell_html};
use caeljson::ipc::{parse_ipc_message, CopyMode, IpcRequest, MAX_IPC_BYTES};
use caeljson::{APP_META, APP_VERSION};
use serde::Serialize;
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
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

const HELP_TEXT: &str = "\
CaelJSON - Fast, offline JSON, JSONL & NDJSON viewer, tree explorer, and JSONPath inspector.

USAGE:
  caeljson [OPTIONS] [FILE]

OPTIONS:
  -h, --help         Show this help text and exit
  -V, --version      Show version information and exit
      --register     Register .json, .jsonl, and .ndjson file associations for current user
      --unregister   Remove per-user file associations
      --new-window   Open a new window instead of forwarding to an existing instance
";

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
    UpdateChecked(updater::UpdateCheckResult),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PendingDialog {
    OpenExternal(String),
}

struct AppState {
    cfg: AppConfig,
    cfg_writer: DebouncedConfigWriter<AppConfig>,
    doc_version: u64,
    doc: Option<Arc<RwLock<IndexedDocument>>>,
    /// Strictly monotonic server-side search generation (never overwritten with frontend `query_id`).
    search_gen: Arc<AtomicU64>,
    last_frontend_query_id: u64,
    pending_open_version: Arc<AtomicU64>,
    pending_dialog: PendingDialogGuard<PendingDialog>,
}

#[derive(Serialize)]
struct LoadedPayload {
    doc_version: u64,
    summary: DocumentSummary,
    offset: usize,
    rows: Vec<caeljson::engine::ViewportRow>,
    recent_files: Vec<String>,
}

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
    level: &'static str,
    title: &str,
    message: &str,
    detail: Option<String>,
) {
    let spec = AppDialogSpec::notice(level, title, message, detail);
    emit_json(webview, "onDialog", &spec);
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
    initial_name: Option<&str>,
) -> Response<Cow<'static, [u8]>> {
    let clean = path.split('?').next().unwrap_or("/");
    if let Some(asset) = get_asset(clean) {
        return build_response(StatusCode::OK, asset.mime, Cow::Borrowed(asset.bytes));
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
            let sys_dark = windows_assoc::is_system_dark_mode();
            let themes_list = themes::list_themes(&APP_META);
            let is_reg = windows_assoc::is_registered(&APP_META);
            let boot =
                build_boot_payload(cfg_snapshot, sys_dark, themes_list, is_reg, initial_name);
            let theme_css = themes::resolve_theme_css(&APP_META, &cfg_snapshot.color_theme);
            let custom_css = themes::load_custom_css(&APP_META);
            let html = render_shell_html(cfg_snapshot, &boot, &theme_css, &custom_css);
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
    let _ = std::thread::Builder::new()
        .name("caeljson-indexer".to_string())
        .spawn(move || match IndexedDocument::open_file(&path) {
            Ok(doc) => {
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
    let theme_css = themes::resolve_theme_css(&APP_META, &state.cfg.color_theme);
    let payload = ThemeUpdatePayload {
        effective_theme: effective_theme_str(state.cfg.theme_mode, sys_dark),
        theme_mode: state.cfg.theme_mode,
        color_theme: state.cfg.color_theme.clone(),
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
        IpcRequest::OpenDialog => {
            let picked = rfd::FileDialog::new()
                .set_title("Open JSON or JSONL file")
                .add_filter("JSON / JSONL", &["json", "jsonl", "ndjson"])
                .add_filter("All Files", &["*"])
                .pick_file();
            if let Some(path) = picked {
                start_open_file(path, state, proxy, webview);
            }
        }
        IpcRequest::OpenPath { path } => {
            start_open_file(PathBuf::from(path), state, proxy, webview);
        }
        IpcRequest::Reload { doc_version } => {
            if doc_version != state.doc_version {
                return false;
            }
            let current_path = state
                .doc
                .as_ref()
                .and_then(|d| d.read().ok().and_then(|g| g.path.clone()));
            if let Some(path) = current_path {
                start_open_file(path, state, proxy, webview);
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
                CopyMode::Value => ("Value", doc.format_node_value(item_id as usize, false)),
                CopyMode::JsonPath => ("JSONPath", Some(doc.node_json_path(item_id as usize))),
                CopyMode::PrettyJson => {
                    ("Pretty JSON", doc.format_node_value(item_id as usize, true))
                }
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
                    "label": "File path",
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
                emit_toast(webview, "Registered per-user file associations.");
                push_theme_update(state, window, webview);
            }
            Err(e) => emit_notice(webview, "error", "Registration Failed", &e, None),
        },
        IpcRequest::UnregisterAssoc => match windows_assoc::unregister(&APP_META) {
            Ok(()) => {
                emit_toast(webview, "Removed per-user file associations.");
                push_theme_update(state, window, webview);
            }
            Err(e) => emit_notice(webview, "error", "Unregister Failed", &e, None),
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
                    "warning",
                    "External Link Blocked",
                    "Refused unsafe external URL.",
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
            let spec = AppDialogSpec::confirm_external_link(id, trimmed);
            emit_json(webview, "onDialog", &spec);
        }
        IpcRequest::DialogResponse { id, choice } => {
            if let Some(PendingDialog::OpenExternal(url)) =
                state
                    .pending_dialog
                    .take_matching(id, state.doc_version, 0, |_| true)
            {
                if choice == "open" {
                    if let Err(e) = windows_assoc::open_external_url(&url) {
                        emit_notice(webview, "warning", "External Link Blocked", &e, None);
                    }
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
                        emit_toast(
                            webview,
                            "Unable to reveal file: path is unavailable or blocked.",
                        );
                    }
                }
            }
        }
        IpcRequest::OpenConfigFolder => {
            let dir = APP_META.config_dir();
            let _ = std::fs::create_dir_all(&dir);
            if let Err(e) = windows_assoc::open_folder(&dir) {
                emit_toast(webview, &e);
            }
        }
        IpcRequest::ClearRecentFiles => {
            state.cfg.recent_files.clear();
            save_cfg(state);
            emit_json(webview, "onRecentFiles", &state.cfg.recent_files);
            emit_toast(webview, "Cleared recent files.");
        }
        IpcRequest::CloseWindow => {
            capture_window_geometry(window, state);
            return true;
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
            println!("{HELP_TEXT}");
            return;
        }
        CliCommand::Version => {
            println!("{} {}", APP_META.display_name, APP_VERSION);
            return;
        }
        CliCommand::Register => {
            if let Err(e) = windows_assoc::register(&APP_META) {
                eprintln!("Failed to register file associations: {e}");
                std::process::exit(1);
            }
            return;
        }
        CliCommand::Unregister => {
            if let Err(e) = windows_assoc::unregister(&APP_META) {
                eprintln!("Failed to unregister file associations: {e}");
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
            handle_custom_protocol(req.uri().path(), &cfg_for_proto, initial_name.as_deref())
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

    let mut state = AppState {
        cfg: cfg.clone(),
        cfg_writer: DebouncedConfigWriter::new(cfg_path),
        doc_version: 0,
        doc: None,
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
                capture_window_geometry(&window, &mut state);
                *control_flow = ControlFlow::Exit;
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
                            start_open_file(path, &mut state, &proxy, wv);
                        }
                    }
                    UserEvent::DocLoaded { doc_version, doc } => {
                        if doc_version != state.doc_version {
                            return;
                        }
                        let summary = doc.summary();
                        let rows = doc.visible_slice(0, 180);
                        if !summary.file_path.is_empty() {
                            state.cfg.push_recent_file(&summary.file_path);
                            save_cfg(&state);
                        }
                        let clean_name: String = strip_bidi_controls(&summary.file_name)
                            .chars()
                            .filter(|c| !c.is_control() && !matches!(*c, '\u{2028}' | '\u{2029}'))
                            .collect();
                        let clean_name = clean_name.trim();
                        let title = if clean_name.is_empty() {
                            APP_META.display_name.to_string()
                        } else {
                            format!("{} - {clean_name}", APP_META.display_name)
                        };
                        window.set_title(&title);
                        let payload = LoadedPayload {
                            doc_version,
                            summary,
                            offset: 0,
                            rows,
                            recent_files: state.cfg.recent_files.clone(),
                        };
                        state.doc = Some(Arc::new(RwLock::new(*doc)));
                        emit_json(wv, "onDocumentLoaded", &payload);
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
                        emit_notice(wv, "error", headline, &detail, None);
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
