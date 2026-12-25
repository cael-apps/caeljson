use cael_shell::appearance::ThemeMode;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum IpcRequest {
    OpenDialog,
    OpenPath {
        path: String,
    },
    Reload {
        doc_version: u64,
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
    SetThemeMode {
        mode: ThemeMode,
    },
    CycleThemeMode,
    SetColorTheme {
        id: String,
    },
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
    RevealInExplorer,
    OpenConfigFolder,
    ClearRecentFiles,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyMode {
    Value,
    JsonPath,
    PrettyJson,
}

pub fn parse_ipc_message(raw: &str) -> Option<IpcRequest> {
    const MAX_IPC_BYTES: usize = 128 * 1024;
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
    }
}
