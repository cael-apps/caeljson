use crate::editor::ScalarEditKind;
use cael_shell::appearance::ThemeMode;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RawSyncAfter {
    Save,
    SaveAs,
    Undo,
    Redo,
    Format,
    Minify,
    Close,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum IpcRequest {
    NewDocument,
    OpenDialog,
    OpenPath {
        path: String,
    },
    Save {
        doc_version: u64,
    },
    SaveAs {
        doc_version: u64,
    },
    MarkRawDirty {
        doc_version: u64,
    },
    Reload {
        doc_version: u64,
    },
    Undo {
        doc_version: u64,
        offset: usize,
        limit: usize,
    },
    Redo {
        doc_version: u64,
        offset: usize,
        limit: usize,
    },
    FormatDoc {
        doc_version: u64,
        offset: usize,
        limit: usize,
    },
    MinifyDoc {
        doc_version: u64,
        offset: usize,
        limit: usize,
    },
    EditNodeValue {
        doc_version: u64,
        node_id: u32,
        kind: ScalarEditKind,
        value: String,
        offset: usize,
        limit: usize,
    },
    RenameNodeKey {
        doc_version: u64,
        node_id: u32,
        new_key: String,
        offset: usize,
        limit: usize,
    },
    AddNodeChild {
        doc_version: u64,
        parent_id: u32,
        key: Option<String>,
        kind: ScalarEditKind,
        value: String,
        offset: usize,
        limit: usize,
    },
    DeleteNode {
        doc_version: u64,
        node_id: u32,
        offset: usize,
        limit: usize,
    },
    EditJsonlLine {
        doc_version: u64,
        line_idx: u32,
        value: String,
        offset: usize,
        limit: usize,
    },
    AddJsonlLine {
        doc_version: u64,
        value: String,
        offset: usize,
        limit: usize,
    },
    InsertJsonlLineAfter {
        doc_version: u64,
        line_idx: u32,
        value: String,
        offset: usize,
        limit: usize,
    },
    DeleteJsonlLine {
        doc_version: u64,
        line_idx: u32,
        offset: usize,
        limit: usize,
    },
    RequestRawText {
        doc_version: u64,
    },
    RawSync {
        doc_version: u64,
        edit_seq: u64,
        text: String,
        apply: bool,
        offset: usize,
        limit: usize,
        #[serde(default)]
        after_op: Option<RawSyncAfter>,
    },
    RawSyncBegin {
        doc_version: u64,
        edit_seq: u64,
        total_bytes: usize,
        total_chunks: u32,
    },
    RawSyncChunk {
        doc_version: u64,
        edit_seq: u64,
        chunk_idx: u32,
        data: String,
    },
    RawSyncCommit {
        doc_version: u64,
        edit_seq: u64,
        apply: bool,
        offset: usize,
        limit: usize,
        #[serde(default)]
        after_op: Option<RawSyncAfter>,
    },
    ResolveExternalConflict {
        doc_version: u64,
        choice: String,
    },
    GetSlice {
        doc_version: u64,
        offset: usize,
        limit: usize,
    },
    ToggleExpand {
        doc_version: u64,
        node_id: u32,
        offset: usize,
        limit: usize,
    },
    ExpandShallow {
        doc_version: u64,
        max_depth: usize,
        offset: usize,
        limit: usize,
    },
    CollapseAll {
        doc_version: u64,
        offset: usize,
        limit: usize,
    },
    InspectItem {
        doc_version: u64,
        item_id: u32,
    },
    Search {
        doc_version: u64,
        query_id: u64,
        query: String,
    },
    CancelSearch {
        doc_version: u64,
        query_id: u64,
    },
    RevealSearchHit {
        doc_version: u64,
        item_id: u32,
        limit: usize,
    },
    CopyItem {
        doc_version: u64,
        item_id: u32,
        mode: CopyMode,
    },
    CopyFilePath {
        doc_version: u64,
    },
    SetThemeMode {
        mode: ThemeMode,
    },
    CycleThemeMode,
    SetColorTheme {
        id: String,
    },
    OpenThemesFolder,
    ReloadThemes,
    ExportTheme,
    SetPref {
        key: String,
        value: serde_json::Value,
    },
    ToggleAlwaysOnTop,
    CheckUpdates,
    RequestMemoryMetrics,
    RegisterAssoc,
    UnregisterAssoc,
    OpenExternal {
        url: String,
    },
    DialogResponse {
        id: u64,
        choice: String,
    },
    RevealCurrentFile,
    OpenConfigFolder,
    ListFonts,
    ReloadFonts,
    OpenFontsFolder,
    SetLanguage {
        language: String,
    },
    ReloadLocales,
    OpenLocalesFolder,
    ExportLocaleTemplate {
        mode: String,
    },
    ClearRecentFiles,
    CloseWindow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyMode {
    Value,
    JsonPath,
    PrettyJson,
}

pub const MAX_IPC_BYTES: usize = 128 * 1024;

pub fn parse_ipc_message(raw: &str) -> Option<IpcRequest> {
    if raw.len() > MAX_IPC_BYTES {
        return None;
    }
    serde_json::from_str(raw).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_ipc_rejects_oversized_and_unknown() {
        let huge = "a".repeat(200 * 1024);
        assert!(parse_ipc_message(&huge).is_none());
        assert!(parse_ipc_message("{\"action\":\"nope\"}").is_none());
        assert!(parse_ipc_message("not json").is_none());
    }

    #[test]
    fn test_parse_ipc_valid_requests() {
        let req =
            parse_ipc_message(r#"{"action":"get_slice","doc_version":3,"offset":10,"limit":100}"#)
                .unwrap();
        assert!(matches!(
            req,
            IpcRequest::GetSlice {
                doc_version: 3,
                offset: 10,
                limit: 100
            }
        ));

        let copy = parse_ipc_message(
            r#"{"action":"copy_item","doc_version":1,"item_id":7,"mode":"json_path"}"#,
        )
        .unwrap();
        assert!(matches!(
            copy,
            IpcRequest::CopyItem {
                doc_version: 1,
                item_id: 7,
                mode: CopyMode::JsonPath
            }
        ));

        assert!(matches!(
            parse_ipc_message(r#"{"action":"close_window"}"#),
            Some(IpcRequest::CloseWindow)
        ));
        assert!(matches!(
            parse_ipc_message(r#"{"action":"reveal_current_file"}"#),
            Some(IpcRequest::RevealCurrentFile)
        ));
        assert!(matches!(
            parse_ipc_message(r#"{"action":"copy_file_path","doc_version":2}"#),
            Some(IpcRequest::CopyFilePath { doc_version: 2 })
        ));
        assert!(matches!(
            parse_ipc_message(r#"{"action":"new_document"}"#),
            Some(IpcRequest::NewDocument)
        ));
        assert!(matches!(
            parse_ipc_message(r#"{"action":"save","doc_version":4}"#),
            Some(IpcRequest::Save { doc_version: 4 })
        ));
        assert!(matches!(
            parse_ipc_message(r#"{"action":"save_as","doc_version":4}"#),
            Some(IpcRequest::SaveAs { doc_version: 4 })
        ));
        assert!(matches!(
            parse_ipc_message(
                r#"{"action":"edit_node_value","doc_version":1,"node_id":2,"kind":"string","value":"hi","offset":0,"limit":180}"#
            ),
            Some(IpcRequest::EditNodeValue {
                doc_version: 1,
                node_id: 2,
                kind: ScalarEditKind::String,
                ..
            })
        ));
        assert!(matches!(
            parse_ipc_message(
                r#"{"action":"rename_node_key","doc_version":1,"node_id":2,"new_key":"k","offset":0,"limit":180}"#
            ),
            Some(IpcRequest::RenameNodeKey { .. })
        ));
        assert!(matches!(
            parse_ipc_message(
                r#"{"action":"add_node_child","doc_version":1,"parent_id":0,"key":"x","kind":"number","value":"5","offset":0,"limit":180}"#
            ),
            Some(IpcRequest::AddNodeChild { .. })
        ));
        assert!(matches!(
            parse_ipc_message(
                r#"{"action":"delete_node","doc_version":1,"node_id":2,"offset":0,"limit":180}"#
            ),
            Some(IpcRequest::DeleteNode { .. })
        ));
        assert!(matches!(
            parse_ipc_message(
                r#"{"action":"raw_sync","doc_version":1,"edit_seq":3,"text":"{}","apply":true,"offset":0,"limit":180,"after_op":"save"}"#
            ),
            Some(IpcRequest::RawSync {
                after_op: Some(RawSyncAfter::Save),
                ..
            })
        ));
        assert!(matches!(
            parse_ipc_message(
                r#"{"action":"raw_sync_begin","doc_version":1,"edit_seq":3,"total_bytes":100000,"total_chunks":2}"#
            ),
            Some(IpcRequest::RawSyncBegin { .. })
        ));
        assert!(matches!(
            parse_ipc_message(
                r#"{"action":"raw_sync_chunk","doc_version":1,"edit_seq":3,"chunk_idx":0,"data":"{}"}"#
            ),
            Some(IpcRequest::RawSyncChunk { .. })
        ));
        assert!(matches!(
            parse_ipc_message(
                r#"{"action":"raw_sync_commit","doc_version":1,"edit_seq":3,"apply":true,"offset":0,"limit":180}"#
            ),
            Some(IpcRequest::RawSyncCommit { .. })
        ));
        assert!(matches!(
            parse_ipc_message(
                r#"{"action":"resolve_external_conflict","doc_version":1,"choice":"reload"}"#
            ),
            Some(IpcRequest::ResolveExternalConflict { doc_version: 1, .. })
        ));
        assert!(matches!(
            parse_ipc_message(
                r#"{"action":"insert_jsonl_line_after","doc_version":1,"line_idx":2,"value":"{\"x\":1}","offset":0,"limit":180}"#
            ),
            Some(IpcRequest::InsertJsonlLineAfter {
                doc_version: 1,
                line_idx: 2,
                ..
            })
        ));
    }

    #[test]
    fn test_parse_i18n_ipc_requests() {
        match parse_ipc_message(r#"{"action":"set_language","language":"ar"}"#) {
            Some(IpcRequest::SetLanguage { language }) => assert_eq!(language, "ar"),
            other => panic!("expected SetLanguage, got {other:?}"),
        }
        assert!(matches!(
            parse_ipc_message(r#"{"action":"reload_locales"}"#),
            Some(IpcRequest::ReloadLocales)
        ));
        assert!(matches!(
            parse_ipc_message(r#"{"action":"open_locales_folder"}"#),
            Some(IpcRequest::OpenLocalesFolder)
        ));
        match parse_ipc_message(r#"{"action":"export_locale_template","mode":"english"}"#) {
            Some(IpcRequest::ExportLocaleTemplate { mode }) => assert_eq!(mode, "english"),
            other => panic!("expected ExportLocaleTemplate, got {other:?}"),
        }
    }

    #[test]
    fn test_parse_font_ipc_requests() {
        assert!(matches!(
            parse_ipc_message(r#"{"action":"list_fonts"}"#),
            Some(IpcRequest::ListFonts)
        ));
        assert!(matches!(
            parse_ipc_message(r#"{"action":"reload_fonts"}"#),
            Some(IpcRequest::ReloadFonts)
        ));
        assert!(matches!(
            parse_ipc_message(r#"{"action":"open_fonts_folder"}"#),
            Some(IpcRequest::OpenFontsFolder)
        ));
        assert!(matches!(
            parse_ipc_message(r#"{"action":"open_themes_folder"}"#),
            Some(IpcRequest::OpenThemesFolder)
        ));
        assert!(matches!(
            parse_ipc_message(r#"{"action":"reload_themes"}"#),
            Some(IpcRequest::ReloadThemes)
        ));
        assert!(matches!(
            parse_ipc_message(r#"{"action":"export_theme"}"#),
            Some(IpcRequest::ExportTheme)
        ));
    }
}
