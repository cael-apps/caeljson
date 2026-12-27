pub mod config;
pub mod editor;
pub mod engine;
pub mod html;
pub mod i18n;
pub mod ipc;

use cael_core::AppMeta;

pub const APP_META: AppMeta = AppMeta {
    display_name: "CaelJSON",
    slug: "caeljson",
    winget_id: "Cael.CaelJSON",
    repo_owner: "cael-apps",
    repo_slug: "caeljson",
    description:
        "Fast, offline JSON, JSONL & NDJSON viewer, editor, tree explorer, and JSONPath inspector.",
    prog_id: "CaelJSON.Document",
    file_type_name: "JSON Document",
    file_extensions: &[".json", ".jsonl", ".ndjson"],
    mime_types: &[
        "application/json",
        "application/x-ndjson",
        "application/jsonl",
    ],
    desktop_categories: "Utility;Viewer;",
};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
