use crate::config::JsonFormatMode;
use cael_core::storage::{compute_fingerprint, ContentFingerprint};
use cael_core::util::{
    canonical_local_regular_file, contains_bidi_control, open_nofollow, strip_bidi_controls,
    LocalFileError,
};
use serde::Serialize;
use std::borrow::Cow;
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_EDIT_BYTES: u64 = 25 * 1024 * 1024;
pub const MAX_RAW_TEXTAREA_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_INLINE_EDIT_BYTES: usize = 64 * 1024;
pub const MAX_SAFE_DEPTH: usize = 512;
pub const MAX_NODES: usize = 4_000_000;
const MAX_RESTORE_EXPANDED_PATHS: usize = 2_000;
const SEARCH_CHUNK_BYTES: usize = 64 * 1024;
pub const MAX_SEARCH_RESULTS: usize = 500;
pub const MAX_SEARCH_COUNT: usize = 50_000;
pub const MAX_PREVIEW_CHARS: usize = 160;
pub const MAX_INSPECTOR_BYTES: usize = 256 * 1024;
pub const NONE_NODE: u32 = u32::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DocMode {
    Json,
    Jsonl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LineEndingKind {
    Lf,
    CrLf,
    Mixed,
    None,
}

impl LineEndingKind {
    pub fn label(self) -> &'static str {
        match self {
            LineEndingKind::Lf => "LF",
            LineEndingKind::CrLf => "CRLF",
            LineEndingKind::Mixed => "Mixed EOL",
            LineEndingKind::None => "Single line",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Object,
    Array,
    String,
    Number,
    Bool,
    Null,
    OpaqueCapped,
    RawError,
}

impl NodeKind {
    pub fn label(self) -> &'static str {
        match self {
            NodeKind::Object => "object",
            NodeKind::Array => "array",
            NodeKind::String => "string",
            NodeKind::Number => "number",
            NodeKind::Bool => "boolean",
            NodeKind::Null => "null",
            NodeKind::OpaqueCapped => "capped",
            NodeKind::RawError => "error",
        }
    }

    pub fn is_container(self) -> bool {
        matches!(self, NodeKind::Object | NodeKind::Array)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ParseDiagnostic {
    pub severity: &'static str,
    pub message: String,
    pub byte_offset: usize,
    pub line: usize,
    pub column: usize,
}

#[derive(Debug, Clone)]
pub struct JsonNode {
    pub id: u32,
    pub parent: u32,
    pub depth: u16,
    pub kind: NodeKind,
    pub key_start: u32,
    pub key_len: u32,
    pub array_index: u32,
    pub value_start: u64,
    pub value_len: u64,
    pub first_child: u32,
    pub last_child: u32,
    pub child_count: u32,
    pub next_sibling: u32,
    pub is_opaque_capped: bool,
    pub has_key: bool,
    pub is_array_elem: bool,
    pub expanded: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OriginalJsonStyle {
    Pretty,
    Minified,
}

#[derive(Debug, Clone, Serialize)]
pub struct ViewportRow {
    pub id: u32,
    pub depth: u16,
    pub kind: NodeKind,
    pub key_label: String,
    pub value_preview: String,
    pub child_count: u32,
    pub expandable: bool,
    pub expanded: bool,
    pub is_opaque_capped: bool,
    pub has_bidi: bool,
    pub parent_id: Option<u32>,
    pub parent_kind: Option<NodeKind>,
    pub has_key: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DocumentSummary {
    pub mode: DocMode,
    pub file_path: String,
    pub file_name: String,
    pub file_size: u64,
    pub node_count: usize,
    pub line_count: usize,
    pub visible_count: usize,
    pub has_bom: bool,
    pub line_ending: LineEndingKind,
    pub line_ending_label: &'static str,
    pub had_invalid_utf8: bool,
    pub has_bidi_controls: bool,
    pub depth_capped: bool,
    pub max_depth_seen: usize,
    pub read_only: bool,
    pub read_only_reason: Option<String>,
    pub raw_editable: bool,
    pub has_syntax_errors: bool,
    pub is_untitled: bool,
    pub dirty: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub diagnostics: Vec<ParseDiagnostic>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NodeInspection {
    pub id: u32,
    pub kind: NodeKind,
    pub kind_label: &'static str,
    pub key_display: String,
    pub raw_key: Option<String>,
    pub edit_value: Option<String>,
    pub json_path: String,
    pub byte_size: u64,
    pub child_count: u32,
    pub is_opaque_capped: bool,
    pub has_bidi: bool,
    pub truncated: bool,
    pub can_rename: bool,
    pub can_edit_value: bool,
    pub can_add_child: bool,
    pub can_delete: bool,
    pub is_root: bool,
    pub preview: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub item_id: u32,
    pub json_path: String,
    pub label: String,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchResult {
    pub query_id: u64,
    pub query: String,
    pub cancelled: bool,
    pub total_matches: usize,
    pub count_capped: bool,
    pub hits_truncated: bool,
    pub hits: Vec<SearchHit>,
}

#[derive(Debug, Clone)]
pub enum LoadError {
    UncBlocked(String),
    SymlinkBlocked(String),
    NotFound(String),
    NotAFile(String),
    TooLarge(u64),
    Io(String),
}

impl LoadError {
    pub fn headline(&self) -> &'static str {
        match self {
            LoadError::UncBlocked(_) => "Network / Device Path Blocked",
            LoadError::SymlinkBlocked(_) => "Symbolic Link Blocked",
            LoadError::NotFound(_) => "File Not Found",
            LoadError::NotAFile(_) => "Not a Regular File",
            LoadError::TooLarge(_) => "File Exceeds Size Limit",
            LoadError::Io(_) => "Could Not Read File",
        }
    }

    pub fn detail(&self) -> String {
        let raw = match self {
            LoadError::UncBlocked(p) => format!("Refused UNC or device path: {p}"),
            LoadError::SymlinkBlocked(p) => {
                format!("Refused symlink or disallowed reparse point: {p}")
            }
            LoadError::NotFound(p) => format!("File does not exist: {p}"),
            LoadError::NotAFile(p) => format!("Path is not a regular file: {p}"),
            LoadError::TooLarge(sz) => format!(
                "File size ({} bytes) exceeds maximum limit of {} MiB.",
                sz,
                MAX_FILE_BYTES / (1024 * 1024)
            ),
            LoadError::Io(e) => e.clone(),
        };
        strip_bidi_controls(&raw)
    }
}

pub struct IndexedDocument {
    pub path: Option<PathBuf>,
    pub file_name: String,
    pub file_size: u64,
    pub mode: DocMode,
    pub has_bom: bool,
    pub line_ending: LineEndingKind,
    pub had_invalid_utf8: bool,
    pub has_bidi_controls: bool,
    pub depth_capped: bool,
    pub node_limit_hit: bool,
    pub max_depth_seen: usize,
    pub original_style: OriginalJsonStyle,
    pub had_trailing_newline: bool,
    pub disk_fingerprint: Option<ContentFingerprint>,
    pub diagnostics: Vec<ParseDiagnostic>,
    /// Always valid UTF-8 (lossily converted once if source had invalid UTF-8 bytes),
    /// with any leading UTF-8 BOM stripped so byte offsets start at logical offset 0.
    text: String,
    pub nodes: Vec<JsonNode>,
    visible: Vec<u32>,
    /// `(offset, len)` byte ranges inside `text` for JSONL/NDJSON lines.
    pub lines: Vec<(u64, u64)>,
}

impl IndexedDocument {
    pub fn new_untitled() -> Self {
        let mut doc = Self::from_bytes(b"{}\n", "Untitled.json", false);
        doc.path = None;
        doc.disk_fingerprint = None;
        doc.original_style = OriginalJsonStyle::Pretty;
        doc.had_trailing_newline = true;
        doc
    }

    pub fn open_file(path: &Path) -> Result<Self, LoadError> {
        let clean = canonical_local_regular_file(path).map_err(|err| match err {
            LocalFileError::UncBlocked(p) => {
                LoadError::UncBlocked(p.to_string_lossy().into_owned())
            }
            LocalFileError::SymlinkBlocked(p) => {
                LoadError::SymlinkBlocked(p.to_string_lossy().into_owned())
            }
            LocalFileError::NotFound(p) => LoadError::NotFound(p.to_string_lossy().into_owned()),
            LocalFileError::NotAFile(p) => LoadError::NotAFile(p.to_string_lossy().into_owned()),
            LocalFileError::Io(msg) => LoadError::Io(msg),
        })?;

        let meta = std::fs::symlink_metadata(&clean).map_err(|e| LoadError::Io(e.to_string()))?;
        if meta.len() > MAX_FILE_BYTES {
            return Err(LoadError::TooLarge(meta.len()));
        }

        let file = open_nofollow(&clean).map_err(|e| LoadError::Io(e.to_string()))?;
        let mut raw = Vec::with_capacity(meta.len().min(64 * 1024 * 1024) as usize);
        file.take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut raw)
            .map_err(|e| LoadError::Io(e.to_string()))?;
        if (raw.len() as u64) > MAX_FILE_BYTES {
            return Err(LoadError::TooLarge(raw.len() as u64));
        }

        let disk_fingerprint = Some(compute_fingerprint(&raw));
        let file_name = clean
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("document.json")
            .to_string();
        let force_jsonl = is_jsonl_extension(&clean);
        let mut doc = Self::from_bytes(&raw, &file_name, force_jsonl);
        doc.path = Some(clean);
        doc.disk_fingerprint = disk_fingerprint;
        Ok(doc)
    }

    pub fn from_bytes(raw: &[u8], file_name: &str, force_jsonl: bool) -> Self {
        let file_size = raw.len() as u64;
        let (has_bom, after_bom) = if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
            (true, &raw[3..])
        } else {
            (false, raw)
        };
        let line_ending = detect_line_ending(after_bom);

        let mut diagnostics = Vec::new();
        let (text, had_invalid_utf8) = match std::str::from_utf8(after_bom) {
            Ok(valid) => (valid.to_string(), false),
            Err(err) => {
                let off = err.valid_up_to();
                let (line, col) = line_col_at_byte(after_bom, off);
                diagnostics.push(ParseDiagnostic {
                    severity: "warning",
                    message: format!(
                        "Invalid UTF-8 byte sequence at offset {off} (replaced with U+FFFD)."
                    ),
                    byte_offset: off,
                    line,
                    column: col,
                });
                (String::from_utf8_lossy(after_bom).into_owned(), true)
            }
        };

        let has_bidi_controls = contains_bidi_control(&text);
        let had_trailing_newline = text.ends_with('\n');
        let original_style = if text.trim().contains('\n') {
            OriginalJsonStyle::Pretty
        } else {
            OriginalJsonStyle::Minified
        };
        let mode = if force_jsonl {
            DocMode::Jsonl
        } else {
            DocMode::Json
        };

        let mut doc = Self {
            path: None,
            file_name: strip_bidi_controls(file_name),
            file_size,
            mode,
            has_bom,
            line_ending,
            had_invalid_utf8,
            has_bidi_controls,
            depth_capped: false,
            node_limit_hit: false,
            max_depth_seen: 0,
            original_style,
            had_trailing_newline,
            disk_fingerprint: None,
            diagnostics,
            text,
            nodes: Vec::new(),
            visible: Vec::new(),
            lines: Vec::new(),
        };

        match mode {
            DocMode::Jsonl => doc.index_jsonl(),
            DocMode::Json => doc.index_json(),
        }
        doc
    }

    pub fn apply_open_format(&mut self, open_format: JsonFormatMode, indent_size: usize) {
        if self.mode != DocMode::Json
            || self.read_only_reason().is_some()
            || self.has_syntax_errors()
            || open_format == JsonFormatMode::Original
        {
            return;
        }
        match open_format {
            JsonFormatMode::Original => {}
            JsonFormatMode::Pretty => {
                if self.original_style == OriginalJsonStyle::Pretty {
                    return;
                }
                let mut formatted =
                    pretty_print_json_iterative(&self.text, indent_size.clamp(2, 8));
                if self.had_trailing_newline && !formatted.ends_with('\n') {
                    formatted.push('\n');
                }
                if formatted != self.text && (formatted.len() as u64) <= MAX_EDIT_BYTES {
                    let orig_style = self.original_style;
                    let orig_fp = self.disk_fingerprint;
                    self.replace_text_and_reindex(formatted, false);
                    self.original_style = orig_style;
                    self.disk_fingerprint = orig_fp;
                }
            }
            JsonFormatMode::Minified => {
                if self.original_style == OriginalJsonStyle::Minified {
                    return;
                }
                let mut minified = minify_json_iterative(&self.text);
                if self.had_trailing_newline && !minified.ends_with('\n') {
                    minified.push('\n');
                }
                if minified != self.text && (minified.len() as u64) <= MAX_EDIT_BYTES {
                    let orig_style = self.original_style;
                    let orig_fp = self.disk_fingerprint;
                    self.replace_text_and_reindex(minified, false);
                    self.original_style = orig_style;
                    self.disk_fingerprint = orig_fp;
                }
            }
        }
    }

    pub fn read_only_reason(&self) -> Option<&'static str> {
        if self.file_size > MAX_EDIT_BYTES {
            Some("File exceeds 25 MiB editing limit (read-only fast mode).")
        } else if self.had_invalid_utf8 {
            Some("File contains invalid UTF-8 bytes (read-only to prevent data loss).")
        } else if self.depth_capped {
            Some("Nesting depth exceeds 512 levels (read-only to protect deep subtrees).")
        } else if self.node_limit_hit {
            Some("Node count exceeds 4,000,000 limit (read-only).")
        } else {
            None
        }
    }

    pub fn has_syntax_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.severity == "error")
    }

    pub fn set_mode_and_reindex(&mut self, mode: DocMode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        let text = std::mem::take(&mut self.text);
        self.replace_text_and_reindex(text, false);
    }

    pub(crate) fn replace_text_and_reindex(&mut self, new_text: String, preserve_expanded: bool) {
        let expanded_paths = if preserve_expanded && self.mode == DocMode::Json {
            self.snapshot_expanded_paths(MAX_RESTORE_EXPANDED_PATHS)
        } else {
            HashSet::new()
        };

        self.text = new_text;
        self.file_size = self.text.len() as u64;
        self.has_bidi_controls = contains_bidi_control(&self.text);
        self.nodes.clear();
        self.visible.clear();
        self.lines.clear();
        self.diagnostics.clear();
        self.depth_capped = false;
        self.node_limit_hit = false;
        self.max_depth_seen = 0;

        match self.mode {
            DocMode::Jsonl => self.index_jsonl(),
            DocMode::Json => {
                self.index_json();
                if !expanded_paths.is_empty() && !self.nodes.is_empty() {
                    self.restore_expanded_paths(&expanded_paths);
                }
            }
        }
    }

    fn snapshot_expanded_paths(&self, cap: usize) -> HashSet<String> {
        let mut out = HashSet::new();
        if self.nodes.is_empty() {
            return out;
        }
        let mut stack = vec![0u32];
        while let Some(id) = stack.pop() {
            let node = &self.nodes[id as usize];
            if !node.kind.is_container() || !node.expanded {
                continue;
            }
            if out.len() >= cap {
                break;
            }
            out.insert(self.node_json_path(id as usize));
            let mut cur = node.first_child;
            while cur != NONE_NODE {
                if self.nodes[cur as usize].expanded {
                    stack.push(cur);
                }
                cur = self.nodes[cur as usize].next_sibling;
            }
        }
        out
    }

    fn restore_expanded_paths(&mut self, paths: &HashSet<String>) {
        if self.nodes.is_empty() {
            return;
        }
        let mut changed = false;
        let mut stack = vec![0u32];
        while let Some(id) = stack.pop() {
            let node_kind = self.nodes[id as usize].kind;
            if !node_kind.is_container() {
                continue;
            }
            let p = self.node_json_path(id as usize);
            if paths.contains(&p) {
                if !self.nodes[id as usize].expanded {
                    self.nodes[id as usize].expanded = true;
                    changed = true;
                }
                let mut cur = self.nodes[id as usize].first_child;
                while cur != NONE_NODE {
                    if self.nodes[cur as usize].kind.is_container() {
                        stack.push(cur);
                    }
                    cur = self.nodes[cur as usize].next_sibling;
                }
            }
        }
        if changed {
            self.rebuild_visible();
        }
    }

    pub fn find_node_by_json_path(&self, path: &str) -> Option<u32> {
        match self.mode {
            DocMode::Jsonl => {
                let idx_str = path.strip_prefix("$[")?.strip_suffix(']')?;
                let idx = idx_str.parse::<usize>().ok()?;
                (idx < self.lines.len()).then_some(idx as u32)
            }
            DocMode::Json => {
                if self.nodes.is_empty() {
                    return None;
                }
                let segs = parse_json_path_segments(path)?;
                let mut cur = 0u32;
                for seg in segs {
                    let parent = &self.nodes[cur as usize];
                    match seg {
                        PathSegment::Index(target_idx) => {
                            if parent.kind != NodeKind::Array {
                                return None;
                            }
                            let mut child = parent.first_child;
                            let mut found = None;
                            while child != NONE_NODE {
                                if self.nodes[child as usize].array_index == target_idx {
                                    found = Some(child);
                                    break;
                                }
                                child = self.nodes[child as usize].next_sibling;
                            }
                            cur = found?;
                        }
                        PathSegment::Key(ref target_key) => {
                            if parent.kind != NodeKind::Object {
                                return None;
                            }
                            let mut child = parent.first_child;
                            let mut found = None;
                            while child != NONE_NODE {
                                if self
                                    .node_key_unescaped(&self.nodes[child as usize])
                                    .as_deref()
                                    == Some(target_key.as_str())
                                {
                                    found = Some(child);
                                    break;
                                }
                                child = self.nodes[child as usize].next_sibling;
                            }
                            cur = found?;
                        }
                    }
                }
                Some(cur)
            }
        }
    }

    pub(crate) fn node_key_unescaped_pub(&self, node: &JsonNode) -> Option<Cow<'_, str>> {
        self.node_key_unescaped(node)
    }

    pub fn summary(&self) -> DocumentSummary {
        let ro_reason = self.read_only_reason();
        let read_only = ro_reason.is_some();
        DocumentSummary {
            mode: self.mode,
            file_path: self
                .path
                .as_ref()
                .map(|p| strip_bidi_controls(&p.to_string_lossy()))
                .unwrap_or_default(),
            file_name: self.file_name.clone(),
            file_size: self.file_size,
            node_count: self.nodes.len(),
            line_count: self.lines.len(),
            visible_count: self.visible_count(),
            has_bom: self.has_bom,
            line_ending: self.line_ending,
            line_ending_label: self.line_ending.label(),
            had_invalid_utf8: self.had_invalid_utf8,
            has_bidi_controls: self.has_bidi_controls,
            depth_capped: self.depth_capped,
            max_depth_seen: self.max_depth_seen,
            read_only,
            read_only_reason: ro_reason.map(str::to_string),
            raw_editable: !read_only && self.text.len() <= MAX_RAW_TEXTAREA_BYTES,
            has_syntax_errors: self.has_syntax_errors(),
            is_untitled: self.path.is_none(),
            dirty: false,
            can_undo: false,
            can_redo: false,
            diagnostics: self.diagnostics.clone(),
        }
    }

    pub fn visible_count(&self) -> usize {
        match self.mode {
            DocMode::Json => self.visible.len(),
            DocMode::Jsonl => self.lines.len(),
        }
    }

    pub fn raw_text(&self) -> &str {
        &self.text
    }

    fn index_jsonl(&mut self) {
        let bytes = self.text.as_bytes();
        let mut start = 0usize;
        let len = bytes.len();
        self.lines.reserve((len / 80).min(200_000));
        let mut i = 0usize;
        while i < len {
            if bytes[i] == b'\n' {
                let mut end = i;
                if end > start && bytes[end - 1] == b'\r' {
                    end -= 1;
                }
                if end > start && !bytes[start..end].iter().all(|b| b.is_ascii_whitespace()) {
                    self.lines.push((start as u64, (end - start) as u64));
                }
                start = i + 1;
            }
            i += 1;
        }
        if start < len {
            let mut end = len;
            if end > start && bytes[end - 1] == b'\r' {
                end -= 1;
            }
            if end > start && !bytes[start..end].iter().all(|b| b.is_ascii_whitespace()) {
                self.lines.push((start as u64, (end - start) as u64));
            }
        }
    }

    fn index_json(&mut self) {
        let parsed = parse_json_iterative(&self.text);
        self.nodes = parsed.nodes;
        self.depth_capped = parsed.depth_capped;
        self.node_limit_hit = parsed.node_limit_hit;
        self.max_depth_seen = parsed.max_depth_seen;
        self.diagnostics.extend(parsed.diagnostics);
        if self.depth_capped {
            self.diagnostics.push(ParseDiagnostic {
                severity: "warning",
                message: format!(
                    "Nesting depth {} exceeds safe display limit ({}); deeper subtrees were summarized as opaque nodes.",
                    self.max_depth_seen, MAX_SAFE_DEPTH
                ),
                byte_offset: 0,
                line: 1,
                column: 1,
            });
        }
        if !self.nodes.is_empty() {
            // Expand root and top-level containers minimally so large files open instantly.
            self.nodes[0].expanded = self.nodes[0].kind.is_container();
            self.rebuild_visible();
        }
    }

    pub fn rebuild_visible(&mut self) {
        if self.mode != DocMode::Json || self.nodes.is_empty() {
            self.visible.clear();
            return;
        }
        self.visible.clear();
        let mut stack = vec![0u32];
        while let Some(id) = stack.pop() {
            self.visible.push(id);
            let node = &self.nodes[id as usize];
            if node.expanded && node.first_child != NONE_NODE {
                let children_start = stack.len();
                let mut cur = node.first_child;
                while cur != NONE_NODE {
                    stack.push(cur);
                    cur = self.nodes[cur as usize].next_sibling;
                }
                // Reverse appended range so first child is popped first (pre-order).
                let end = stack.len();
                if end > children_start {
                    stack[children_start..end].reverse();
                }
            }
        }
    }

    pub fn expand_shallow(&mut self, max_depth: usize) {
        if self.mode != DocMode::Json {
            return;
        }
        let capped = max_depth.min(MAX_SAFE_DEPTH);
        for node in &mut self.nodes {
            if node.kind.is_container() {
                node.expanded = (node.depth as usize) < capped;
            }
        }
        self.rebuild_visible();
    }

    pub fn collapse_all(&mut self) {
        if self.mode != DocMode::Json {
            return;
        }
        for node in &mut self.nodes {
            node.expanded = false;
        }
        if let Some(root) = self.nodes.first_mut() {
            root.expanded = root.kind.is_container();
        }
        self.rebuild_visible();
    }

    pub fn toggle_expand(&mut self, node_id: u32) -> bool {
        if self.mode != DocMode::Json {
            return false;
        }
        let idx = node_id as usize;
        if idx >= self.nodes.len() || !self.nodes[idx].kind.is_container() {
            return false;
        }
        let new_expanded = !self.nodes[idx].expanded;
        self.nodes[idx].expanded = new_expanded;

        // Fast splice when the node is currently visible; otherwise rebuild.
        if let Some(pos) = self.visible.iter().position(|&v| v == node_id) {
            if !new_expanded {
                let base_depth = self.nodes[idx].depth;
                let mut end = pos + 1;
                while end < self.visible.len()
                    && self.nodes[self.visible[end] as usize].depth > base_depth
                {
                    end += 1;
                }
                self.visible.drain(pos + 1..end);
            } else {
                let mut inserted = Vec::new();
                let mut stack = Vec::new();
                let mut cur = self.nodes[idx].first_child;
                while cur != NONE_NODE {
                    stack.push(cur);
                    cur = self.nodes[cur as usize].next_sibling;
                }
                stack.reverse();
                while let Some(cid) = stack.pop() {
                    inserted.push(cid);
                    let cn = &self.nodes[cid as usize];
                    if cn.expanded && cn.first_child != NONE_NODE {
                        let start = stack.len();
                        let mut gc = cn.first_child;
                        while gc != NONE_NODE {
                            stack.push(gc);
                            gc = self.nodes[gc as usize].next_sibling;
                        }
                        stack[start..].reverse();
                    }
                }
                self.visible.splice(pos + 1..pos + 1, inserted);
            }
        } else {
            self.rebuild_visible();
        }
        new_expanded
    }

    /// Expands all ancestors of `item_id` (JSON mode) and returns its row index in the visible list.
    pub fn reveal_item(&mut self, item_id: u32) -> Option<usize> {
        match self.mode {
            DocMode::Jsonl => {
                let idx = item_id as usize;
                (idx < self.lines.len()).then_some(idx)
            }
            DocMode::Json => {
                let idx = item_id as usize;
                if idx >= self.nodes.len() {
                    return None;
                }
                let mut cur = self.nodes[idx].parent;
                let mut changed = false;
                while cur != NONE_NODE {
                    let cn = &mut self.nodes[cur as usize];
                    if !cn.expanded {
                        cn.expanded = true;
                        changed = true;
                    }
                    cur = cn.parent;
                }
                if changed {
                    self.rebuild_visible();
                }
                self.visible.iter().position(|&id| id == item_id)
            }
        }
    }

    pub fn visible_slice(&self, offset: usize, limit: usize) -> Vec<ViewportRow> {
        let clamped_limit = limit.min(500);
        match self.mode {
            DocMode::Json => {
                let total = self.visible.len();
                if offset >= total || clamped_limit == 0 {
                    return Vec::new();
                }
                let end = (offset + clamped_limit).min(total);
                let mut out = Vec::with_capacity(end - offset);
                for &node_id in &self.visible[offset..end] {
                    out.push(self.build_json_row(node_id));
                }
                out
            }
            DocMode::Jsonl => {
                let total = self.lines.len();
                if offset >= total || clamped_limit == 0 {
                    return Vec::new();
                }
                let end = (offset + clamped_limit).min(total);
                let mut out = Vec::with_capacity(end - offset);
                for idx in offset..end {
                    let slice = self.line_slice(idx).unwrap_or("");
                    let has_bidi = contains_bidi_control(slice);
                    let preview = sanitize_preview(slice, MAX_PREVIEW_CHARS);
                    let kind = infer_quick_kind(slice);
                    out.push(ViewportRow {
                        id: idx as u32,
                        depth: 0,
                        kind,
                        key_label: format!("[{idx}]"),
                        value_preview: preview,
                        child_count: 0,
                        expandable: false,
                        expanded: false,
                        is_opaque_capped: false,
                        has_bidi,
                        parent_id: None,
                        parent_kind: None,
                        has_key: false,
                    });
                }
                out
            }
        }
    }

    fn build_json_row(&self, node_id: u32) -> ViewportRow {
        let node = &self.nodes[node_id as usize];
        let raw_key = self.node_key_unescaped(node);
        let key_label = if let Some(ref k) = raw_key {
            strip_bidi_controls(k)
        } else if node.is_array_elem {
            format!("[{}]", node.array_index)
        } else {
            "$".to_string()
        };
        let key_has_bidi = raw_key.as_deref().is_some_and(contains_bidi_control);

        let raw_val = self.node_value_slice(node);
        let val_has_bidi = contains_bidi_control(raw_val);
        let value_preview = match node.kind {
            NodeKind::Object => {
                if node.child_count == 1 {
                    "{ 1 key }".to_string()
                } else {
                    format!("{{ {} keys }}", node.child_count)
                }
            }
            NodeKind::Array => {
                if node.child_count == 1 {
                    "[ 1 item ]".to_string()
                } else {
                    format!("[ {} items ]", node.child_count)
                }
            }
            NodeKind::OpaqueCapped => {
                format!("<depth capped subtree: {} bytes>", node.value_len)
            }
            _ => sanitize_preview(raw_val, MAX_PREVIEW_CHARS),
        };

        let (parent_id, parent_kind) = if node.parent != NONE_NODE {
            (
                Some(node.parent),
                self.nodes.get(node.parent as usize).map(|p| p.kind),
            )
        } else {
            (None, None)
        };

        ViewportRow {
            id: node.id,
            depth: node.depth,
            kind: node.kind,
            key_label,
            value_preview,
            child_count: node.child_count,
            expandable: node.kind.is_container() && node.child_count > 0,
            expanded: node.expanded,
            is_opaque_capped: node.is_opaque_capped,
            has_bidi: key_has_bidi || val_has_bidi,
            parent_id,
            parent_kind,
            has_key: node.has_key,
        }
    }

    pub fn line_slice(&self, line_idx: usize) -> Option<&str> {
        let &(off, len) = self.lines.get(line_idx)?;
        let start = off as usize;
        let end = start.saturating_add(len as usize).min(self.text.len());
        self.text.get(start..end)
    }

    fn node_key_raw_slice<'a>(&'a self, node: &JsonNode) -> Option<&'a str> {
        if !node.has_key {
            return None;
        }
        let start = node.key_start as usize;
        let end = start.saturating_add(node.key_len as usize);
        self.text.get(start..end)
    }

    fn node_key_unescaped(&self, node: &JsonNode) -> Option<Cow<'_, str>> {
        let raw = self.node_key_raw_slice(node)?;
        Some(decode_json_string_if_escaped(raw))
    }

    fn node_value_slice<'a>(&'a self, node: &JsonNode) -> &'a str {
        let start = node.value_start as usize;
        let end = start
            .saturating_add(node.value_len as usize)
            .min(self.text.len());
        self.text.get(start..end).unwrap_or("")
    }

    pub fn node_json_path(&self, id: usize) -> String {
        match self.mode {
            DocMode::Jsonl => format!("$[{id}]"),
            DocMode::Json => {
                if id >= self.nodes.len() {
                    return "$".to_string();
                }
                let mut segments = Vec::new();
                let mut cur = id as u32;
                while cur != NONE_NODE {
                    let node = &self.nodes[cur as usize];
                    if node.has_key {
                        let key = self.node_key_unescaped(node).unwrap_or(Cow::Borrowed(""));
                        segments.push(PathSegment::Key(key.into_owned()));
                    } else if node.is_array_elem {
                        segments.push(PathSegment::Index(node.array_index));
                    }
                    cur = node.parent;
                }
                let mut out = String::from("$");
                for seg in segments.into_iter().rev() {
                    match seg {
                        PathSegment::Index(i) => {
                            use std::fmt::Write;
                            let _ = write!(&mut out, "[{i}]");
                        }
                        PathSegment::Key(k) => {
                            if is_simple_json_ident(&k) {
                                out.push('.');
                                out.push_str(&k);
                            } else {
                                out.push('[');
                                out.push_str(
                                    &serde_json::to_string(&k)
                                        .unwrap_or_else(|_| "\"\"".to_string()),
                                );
                                out.push(']');
                            }
                        }
                    }
                }
                out
            }
        }
    }

    pub fn format_node_value(&self, id: usize, pretty: bool) -> Option<String> {
        let (raw, is_capped) = match self.mode {
            DocMode::Jsonl => (self.line_slice(id)?, false),
            DocMode::Json => {
                let node = self.nodes.get(id)?;
                (self.node_value_slice(node), node.is_opaque_capped)
            }
        };
        if raw.len() > MAX_INSPECTOR_BYTES {
            let truncated = truncate_utf8_bytes(raw, MAX_INSPECTOR_BYTES);
            return Some(format!(
                "{truncated}\n\n… (truncated; showing first {} KiB of {} bytes)",
                MAX_INSPECTOR_BYTES / 1024,
                raw.len()
            ));
        }
        if !pretty || is_capped {
            return Some(raw.to_string());
        }
        Some(pretty_print_json_iterative(raw, 2))
    }

    pub fn inspect_item(&self, id: u32, indent_size: usize) -> Option<NodeInspection> {
        let read_only = self.read_only_reason().is_some();
        let has_syntax_errors = self.has_syntax_errors();
        match self.mode {
            DocMode::Jsonl => {
                let raw = self.line_slice(id as usize)?;
                let has_bidi = contains_bidi_control(raw);
                let parsed = parse_json_iterative(raw);
                let kind = parsed
                    .nodes
                    .first()
                    .map(|n| n.kind)
                    .unwrap_or(NodeKind::RawError);
                let truncated = raw.len() > MAX_INSPECTOR_BYTES;
                let source = if truncated {
                    truncate_utf8_bytes(raw, MAX_INSPECTOR_BYTES)
                } else {
                    raw
                };
                let preview = if parsed.depth_capped || kind == NodeKind::RawError {
                    source.to_string()
                } else {
                    pretty_print_json_iterative(source, indent_size.clamp(2, 8))
                };
                let can_edit_value = !read_only && raw.len() <= MAX_INLINE_EDIT_BYTES;
                let edit_value = can_edit_value.then(|| preview.clone());
                Some(NodeInspection {
                    id,
                    kind,
                    kind_label: kind.label(),
                    key_display: format!("Line {id}"),
                    raw_key: None,
                    edit_value,
                    json_path: format!("$[{id}]"),
                    byte_size: raw.len() as u64,
                    child_count: parsed.nodes.first().map(|n| n.child_count).unwrap_or(0),
                    is_opaque_capped: parsed.depth_capped,
                    has_bidi,
                    truncated,
                    can_rename: false,
                    can_edit_value,
                    can_add_child: !read_only,
                    can_delete: !read_only,
                    is_root: false,
                    preview,
                })
            }
            DocMode::Json => {
                let node = self.nodes.get(id as usize)?;
                let raw_key = self.node_key_unescaped(node);
                let key_display = if let Some(ref k) = raw_key {
                    strip_bidi_controls(k)
                } else if node.is_array_elem {
                    format!("[{}]", node.array_index)
                } else {
                    "$ (root)".to_string()
                };
                let raw_val = self.node_value_slice(node);
                let has_bidi = raw_key.as_deref().is_some_and(contains_bidi_control)
                    || contains_bidi_control(raw_val);
                let truncated = raw_val.len() > MAX_INSPECTOR_BYTES;
                let source = if truncated {
                    truncate_utf8_bytes(raw_val, MAX_INSPECTOR_BYTES)
                } else {
                    raw_val
                };
                let preview = if node.is_opaque_capped {
                    source.to_string()
                } else {
                    pretty_print_json_iterative(source, indent_size.clamp(2, 8))
                };
                let json_path = strip_bidi_controls(&self.node_json_path(id as usize));
                let is_root = node.parent == NONE_NODE;
                let editable = !read_only && !has_syntax_errors;
                let can_rename = editable && node.has_key;
                let is_scalar = matches!(
                    node.kind,
                    NodeKind::String | NodeKind::Number | NodeKind::Bool | NodeKind::Null
                );
                let can_edit_value = editable
                    && !node.is_opaque_capped
                    && is_scalar
                    && raw_val.len() <= MAX_INLINE_EDIT_BYTES;
                let edit_value = if can_edit_value {
                    if node.kind == NodeKind::String {
                        Some(decode_json_string_if_escaped(raw_val).into_owned())
                    } else {
                        Some(raw_val.to_string())
                    }
                } else {
                    None
                };
                let can_add_child = editable && node.kind.is_container() && !node.is_opaque_capped;
                let can_delete = editable && !is_root;
                Some(NodeInspection {
                    id: node.id,
                    kind: node.kind,
                    kind_label: node.kind.label(),
                    key_display,
                    raw_key: raw_key.map(Cow::into_owned),
                    edit_value,
                    json_path,
                    byte_size: node.value_len,
                    child_count: node.child_count,
                    is_opaque_capped: node.is_opaque_capped,
                    has_bidi,
                    truncated,
                    can_rename,
                    can_edit_value,
                    can_add_child,
                    can_delete,
                    is_root,
                    preview,
                })
            }
        }
    }

    pub fn search(&self, query_id: u64, query: &str, cancel_gen: &AtomicU64) -> SearchResult {
        self.search_with_cancel(query_id, query, || {
            cancel_gen.load(Ordering::Acquire) != query_id
        })
    }

    pub fn search_with_cancel(
        &self,
        query_id: u64,
        query: &str,
        is_cancelled: impl Fn() -> bool,
    ) -> SearchResult {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return SearchResult {
                query_id,
                query: String::new(),
                cancelled: false,
                total_matches: 0,
                count_capped: false,
                hits_truncated: false,
                hits: Vec::new(),
            };
        }

        let needle_lower = trimmed.to_lowercase();
        let needle_ascii_lower = needle_lower.is_ascii().then_some(needle_lower.as_bytes());
        let check_path = trimmed.contains('$')
            || trimmed.contains('.')
            || trimmed.contains('[')
            || trimmed.contains(']');

        let mut hits = Vec::new();
        let mut total_matches = 0usize;
        let mut count_capped = false;
        let mut cancelled = false;

        match self.mode {
            DocMode::Jsonl => {
                for idx in 0..self.lines.len() {
                    if idx & 0x7FF == 0 && is_cancelled() {
                        cancelled = true;
                        break;
                    }
                    let line = self.line_slice(idx).unwrap_or("");
                    let matched = match contains_ci_cancellable(
                        line,
                        &needle_lower,
                        needle_ascii_lower,
                        &is_cancelled,
                    ) {
                        Some(m) => m,
                        None => {
                            cancelled = true;
                            break;
                        }
                    };
                    let matched = if matched {
                        true
                    } else if check_path {
                        match contains_ci_cancellable(
                            &format!("$[{idx}]"),
                            &needle_lower,
                            needle_ascii_lower,
                            &is_cancelled,
                        ) {
                            Some(m) => m,
                            None => {
                                cancelled = true;
                                break;
                            }
                        }
                    } else {
                        false
                    };
                    if matched {
                        total_matches += 1;
                        if hits.len() < MAX_SEARCH_RESULTS {
                            hits.push(SearchHit {
                                item_id: idx as u32,
                                json_path: format!("$[{idx}]"),
                                label: format!("Line {idx}"),
                                snippet: sanitize_preview(line, 120),
                            });
                        }
                        if total_matches >= MAX_SEARCH_COUNT {
                            count_capped = true;
                            break;
                        }
                    }
                }
            }
            DocMode::Json => {
                for (idx, node) in self.nodes.iter().enumerate() {
                    if idx & 0x7FF == 0 && is_cancelled() {
                        cancelled = true;
                        break;
                    }
                    let mut matched = false;
                    if let Some(raw_key) = self.node_key_raw_slice(node) {
                        match contains_ci_cancellable(
                            raw_key,
                            &needle_lower,
                            needle_ascii_lower,
                            &is_cancelled,
                        ) {
                            Some(m) => matched = m,
                            None => {
                                cancelled = true;
                                break;
                            }
                        }
                    }
                    if !matched && !node.kind.is_container() && !node.is_opaque_capped {
                        let val = self.node_value_slice(node);
                        match contains_ci_cancellable(
                            val,
                            &needle_lower,
                            needle_ascii_lower,
                            &is_cancelled,
                        ) {
                            Some(m) => matched = m,
                            None => {
                                cancelled = true;
                                break;
                            }
                        }
                    }
                    let mut computed_path: Option<String> = None;
                    if !matched && check_path {
                        let p = self.node_json_path(idx);
                        match contains_ci_cancellable(
                            &p,
                            &needle_lower,
                            needle_ascii_lower,
                            &is_cancelled,
                        ) {
                            Some(m) => matched = m,
                            None => {
                                cancelled = true;
                                break;
                            }
                        }
                        computed_path = Some(p);
                    }
                    if matched {
                        total_matches += 1;
                        if hits.len() < MAX_SEARCH_RESULTS {
                            let p = computed_path.unwrap_or_else(|| self.node_json_path(idx));
                            let label = if let Some(k) = self.node_key_unescaped(node) {
                                strip_bidi_controls(&k)
                            } else if node.is_array_elem {
                                format!("[{}]", node.array_index)
                            } else {
                                "$".to_string()
                            };
                            let snippet = if node.kind.is_container() {
                                format!("{} ({})", node.kind.label(), node.child_count)
                            } else {
                                sanitize_preview(self.node_value_slice(node), 120)
                            };
                            hits.push(SearchHit {
                                item_id: node.id,
                                json_path: strip_bidi_controls(&p),
                                label,
                                snippet,
                            });
                        }
                        if total_matches >= MAX_SEARCH_COUNT {
                            count_capped = true;
                            break;
                        }
                    }
                }
            }
        }

        SearchResult {
            query_id,
            query: strip_bidi_controls(trimmed),
            cancelled,
            total_matches,
            count_capped,
            hits_truncated: total_matches > hits.len(),
            hits,
        }
    }
}

enum PathSegment {
    Key(String),
    Index(u32),
}

fn is_jsonl_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("jsonl") || e.eq_ignore_ascii_case("ndjson"))
}

pub fn is_jsonl_path(path: &Path) -> bool {
    is_jsonl_extension(path)
}

fn parse_json_path_segments(path: &str) -> Option<Vec<PathSegment>> {
    let rest = path.strip_prefix('$')?;
    let mut segs = Vec::new();
    let bytes = rest.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'.' => {
                i += 1;
                let start = i;
                while i < bytes.len() && bytes[i] != b'.' && bytes[i] != b'[' {
                    i += 1;
                }
                if i == start {
                    return None;
                }
                let key = rest.get(start..i)?;
                segs.push(PathSegment::Key(key.to_string()));
            }
            b'[' => {
                i += 1;
                if i >= bytes.len() {
                    return None;
                }
                if bytes[i] == b'"' {
                    let (end, ok) = scan_json_string(bytes, i);
                    if !ok {
                        return None;
                    }
                    let raw_q = rest.get(i..end)?;
                    let decoded: String = serde_json::from_str(raw_q).ok()?;
                    if end >= bytes.len() || bytes[end] != b']' {
                        return None;
                    }
                    segs.push(PathSegment::Key(decoded));
                    i = end + 1;
                } else {
                    let start = i;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                    if i == start || i >= bytes.len() || bytes[i] != b']' {
                        return None;
                    }
                    let idx: u32 = rest.get(start..i)?.parse().ok()?;
                    segs.push(PathSegment::Index(idx));
                    i += 1;
                }
            }
            _ => return None,
        }
    }
    Some(segs)
}

fn detect_line_ending(bytes: &[u8]) -> LineEndingKind {
    let mut crlf = 0usize;
    let mut lf = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
            crlf += 1;
            i += 2;
        } else if bytes[i] == b'\n' {
            lf += 1;
            i += 1;
        } else {
            i += 1;
        }
    }
    match (crlf, lf) {
        (0, 0) => LineEndingKind::None,
        (_, 0) => LineEndingKind::CrLf,
        (0, _) => LineEndingKind::Lf,
        _ => LineEndingKind::Mixed,
    }
}

fn line_col_at_byte(bytes: &[u8], offset: usize) -> (usize, usize) {
    let capped = offset.min(bytes.len());
    let mut line = 1usize;
    let mut col = 1usize;
    for &b in &bytes[..capped] {
        if b == b'\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

fn is_simple_json_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn decode_json_string_if_escaped(raw_quoted: &str) -> Cow<'_, str> {
    let inner = raw_quoted
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(raw_quoted);
    if !inner.contains('\\') {
        return Cow::Borrowed(inner);
    }
    if let Ok(decoded) = serde_json::from_str::<String>(raw_quoted) {
        Cow::Owned(decoded)
    } else {
        Cow::Borrowed(inner)
    }
}

fn truncate_utf8_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let mut out = String::with_capacity(s.len().min(max_chars.saturating_mul(2)));
    for _ in 0..max_chars {
        match chars.next() {
            Some(ch) => out.push(ch),
            None => return out,
        }
    }
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn sanitize_preview(raw: &str, max_chars: usize) -> String {
    let stripped = strip_bidi_controls(raw);
    let collapsed = if stripped.contains(['\n', '\r', '\t']) {
        let mut s = String::with_capacity(stripped.len().min(max_chars * 4));
        for ch in stripped.chars() {
            match ch {
                '\n' | '\r' | '\t' => s.push(' '),
                _ => s.push(ch),
            }
            if s.chars().count() > max_chars + 1 {
                break;
            }
        }
        s
    } else {
        stripped
    };
    truncate_utf8_chars(&collapsed, max_chars)
}

fn infer_quick_kind(raw: &str) -> NodeKind {
    let b = raw.trim_start().as_bytes();
    match b.first() {
        Some(b'{') => NodeKind::Object,
        Some(b'[') => NodeKind::Array,
        Some(b'"') => NodeKind::String,
        Some(b't') | Some(b'f') => NodeKind::Bool,
        Some(b'n') => NodeKind::Null,
        Some(b'-') | Some(b'0'..=b'9') => NodeKind::Number,
        _ => NodeKind::RawError,
    }
}

fn contains_ci_cancellable(
    hay: &str,
    needle_lower: &str,
    needle_ascii_lower: Option<&[u8]>,
    is_cancelled: &impl Fn() -> bool,
) -> Option<bool> {
    if let Some(nb) = needle_ascii_lower {
        let hb = hay.as_bytes();
        if nb.is_empty() {
            return Some(true);
        }
        if nb.len() > hb.len() {
            return Some(false);
        }
        let first = nb[0];
        let limit = hb.len() - nb.len();
        let mut i = 0usize;
        while i <= limit {
            if i & 0xFFFF == 0 && i > 0 && is_cancelled() {
                return None;
            }
            if hb[i].to_ascii_lowercase() == first {
                let mut ok = true;
                for j in 1..nb.len() {
                    if hb[i + j].to_ascii_lowercase() != nb[j] {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    return Some(true);
                }
            }
            i += 1;
        }
        Some(false)
    } else {
        if needle_lower.is_empty() {
            return Some(true);
        }
        if hay.len() <= SEARCH_CHUNK_BYTES {
            return Some(hay.to_lowercase().contains(needle_lower));
        }
        // Stream non-ASCII haystacks in bounded UTF-8 chunks with char-level overlap so
        // per-node lowercase allocation stays capped and large strings remain cancellable.
        let overlap_chars = needle_lower.chars().count().max(1);
        let mut start = 0usize;
        while start < hay.len() {
            if is_cancelled() {
                return None;
            }
            let raw_end = start.saturating_add(SEARCH_CHUNK_BYTES).min(hay.len());
            let mut end = raw_end;
            while end > start && !hay.is_char_boundary(end) {
                end -= 1;
            }
            if end == start {
                let ch = hay[start..].chars().next()?;
                end = start + ch.len_utf8();
            }
            if hay[start..end].to_lowercase().contains(needle_lower) {
                return Some(true);
            }
            if end >= hay.len() {
                break;
            }
            // Back up by `overlap_chars` Unicode scalars so matches spanning a chunk boundary match.
            let mut next_start = end;
            for (count, (idx, _)) in hay[start..end].char_indices().rev().enumerate() {
                next_start = start + idx;
                if count + 1 >= overlap_chars {
                    break;
                }
            }
            start = if next_start <= start { end } else { next_start };
        }
        Some(false)
    }
}

pub(crate) struct ParseResult {
    pub(crate) nodes: Vec<JsonNode>,
    pub(crate) depth_capped: bool,
    pub(crate) node_limit_hit: bool,
    pub(crate) max_depth_seen: usize,
    pub(crate) diagnostics: Vec<ParseDiagnostic>,
}

#[derive(Clone, Copy)]
enum ContainerKind {
    Object,
    Array,
}

#[derive(Clone, Copy)]
enum ExpectState {
    FirstOrEnd,
    KeyOrEnd,
    KeyAfterComma,
    Colon,
    Value,
    CommaOrEnd,
}

struct ParseFrame {
    node_id: u32,
    kind: ContainerKind,
    state: ExpectState,
    depth: usize,
    pending_key: Option<(u32, u32)>,
    next_index: u32,
}

struct NodeSpec {
    parent: u32,
    depth: usize,
    kind: NodeKind,
    key: Option<(u32, u32)>,
    is_array_elem: bool,
    array_index: u32,
    value_start: usize,
    value_len: usize,
}

fn push_node(nodes: &mut Vec<JsonNode>, spec: NodeSpec) -> Option<u32> {
    if nodes.len() >= MAX_NODES {
        return None;
    }
    let id = nodes.len() as u32;
    let (has_key, key_start, key_len) = match spec.key {
        Some((s, l)) => (true, s, l),
        None => (false, 0, 0),
    };
    nodes.push(JsonNode {
        id,
        parent: spec.parent,
        depth: spec.depth.min(u16::MAX as usize) as u16,
        kind: spec.kind,
        key_start,
        key_len,
        array_index: spec.array_index,
        value_start: spec.value_start as u64,
        value_len: spec.value_len as u64,
        first_child: NONE_NODE,
        last_child: NONE_NODE,
        child_count: 0,
        next_sibling: NONE_NODE,
        is_opaque_capped: spec.kind == NodeKind::OpaqueCapped,
        has_key,
        is_array_elem: spec.is_array_elem,
        expanded: false,
    });
    if spec.parent != NONE_NODE {
        let p = &mut nodes[spec.parent as usize];
        if p.first_child == NONE_NODE {
            p.first_child = id;
            p.last_child = id;
        } else {
            let prev_last = p.last_child;
            p.last_child = id;
            nodes[prev_last as usize].next_sibling = id;
        }
        nodes[spec.parent as usize].child_count =
            nodes[spec.parent as usize].child_count.saturating_add(1);
    }
    Some(id)
}

#[inline]
fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    i
}

/// Scans a JSON string starting at `start` (where `bytes[start] == b'"'`).
/// Returns `(end_exclusive, terminated)`.
fn scan_json_string(bytes: &[u8], start: usize) -> (usize, bool) {
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 2;
            }
            b'"' => {
                return (i + 1, true);
            }
            _ => {
                i += 1;
            }
        }
    }
    (bytes.len(), false)
}

/// Scans a JSON scalar token (number, bool, null) starting at `start`.
fn scan_json_scalar(bytes: &[u8], start: usize) -> (usize, NodeKind, bool) {
    let mut i = start;
    while i < bytes.len()
        && !matches!(
            bytes[i],
            b' ' | b'\t' | b'\r' | b'\n' | b',' | b'}' | b']' | b':'
        )
    {
        i += 1;
    }
    let tok = &bytes[start..i];
    if tok == b"true" || tok == b"false" {
        (i, NodeKind::Bool, true)
    } else if tok == b"null" {
        (i, NodeKind::Null, true)
    } else if is_valid_json_number(tok) {
        (i, NodeKind::Number, true)
    } else {
        (i, NodeKind::RawError, false)
    }
}

pub(crate) fn is_valid_json_number_pub(tok: &[u8]) -> bool {
    is_valid_json_number(tok)
}

fn is_valid_json_number(tok: &[u8]) -> bool {
    if tok.is_empty() {
        return false;
    }
    let mut i = 0;
    if tok[i] == b'-' {
        i += 1;
        if i >= tok.len() {
            return false;
        }
    }
    if tok[i] == b'0' {
        i += 1;
    } else if tok[i].is_ascii_digit() {
        while i < tok.len() && tok[i].is_ascii_digit() {
            i += 1;
        }
    } else {
        return false;
    }
    if i < tok.len() && tok[i] == b'.' {
        i += 1;
        if i >= tok.len() || !tok[i].is_ascii_digit() {
            return false;
        }
        while i < tok.len() && tok[i].is_ascii_digit() {
            i += 1;
        }
    }
    if i < tok.len() && (tok[i] == b'e' || tok[i] == b'E') {
        i += 1;
        if i < tok.len() && (tok[i] == b'+' || tok[i] == b'-') {
            i += 1;
        }
        if i >= tok.len() || !tok[i].is_ascii_digit() {
            return false;
        }
        while i < tok.len() && tok[i].is_ascii_digit() {
            i += 1;
        }
    }
    i == tok.len()
}

/// Iteratively skips a nested JSON container starting at `start` (`{` or `[`) using
/// `O(1)` stack space. Returns `(end_exclusive, max_depth_delta, balanced)`.
fn skip_deep_container(bytes: &[u8], start: usize) -> (usize, usize, bool) {
    let mut i = start;
    let mut depth = 0usize;
    let mut max_depth = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                let (end, ok) = scan_json_string(bytes, i);
                i = end;
                if !ok {
                    return (i, max_depth, false);
                }
            }
            b'{' | b'[' => {
                depth += 1;
                if depth > max_depth {
                    max_depth = depth;
                }
                i += 1;
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                i += 1;
                if depth == 0 {
                    return (i, max_depth, true);
                }
            }
            _ => {
                i += 1;
            }
        }
    }
    (bytes.len(), max_depth, false)
}

fn push_diag(diags: &mut Vec<ParseDiagnostic>, bytes: &[u8], offset: usize, message: String) {
    if diags.len() >= 16 {
        return;
    }
    let (line, col) = line_col_at_byte(bytes, offset);
    diags.push(ParseDiagnostic {
        severity: "error",
        message: strip_bidi_controls(&message),
        byte_offset: offset,
        line,
        column: col,
    });
}

pub(crate) fn line_col_at_byte_pub(bytes: &[u8], offset: usize) -> (usize, usize) {
    line_col_at_byte(bytes, offset)
}

pub(crate) fn parse_json_iterative_pub(input: &str) -> ParseResult {
    parse_json_iterative(input)
}

fn parse_json_iterative(input: &str) -> ParseResult {
    let bytes = input.as_bytes();
    let mut nodes: Vec<JsonNode> = Vec::with_capacity((bytes.len() / 24).min(1_000_000));
    let mut frames: Vec<ParseFrame> = Vec::with_capacity(64);
    let mut diagnostics = Vec::new();
    let mut depth_capped = false;
    let mut max_depth_seen = 0usize;
    let mut node_limit_hit = false;

    let mut i = skip_ws(bytes, 0);
    if i >= bytes.len() {
        push_diag(
            &mut diagnostics,
            bytes,
            0,
            "Empty JSON document.".to_string(),
        );
        return ParseResult {
            nodes,
            depth_capped,
            node_limit_hit,
            max_depth_seen,
            diagnostics,
        };
    }

    let mut parse_value_now = true;

    loop {
        i = skip_ws(bytes, i);
        if parse_value_now {
            let (parent_id, depth, pending_key, is_array_elem, array_index) =
                if let Some(top) = frames.last_mut() {
                    let is_arr = matches!(top.kind, ContainerKind::Array);
                    let idx = if is_arr {
                        let cur = top.next_index;
                        top.next_index = top.next_index.saturating_add(1);
                        cur
                    } else {
                        0
                    };
                    (
                        top.node_id,
                        top.depth + 1,
                        top.pending_key.take(),
                        is_arr,
                        idx,
                    )
                } else {
                    (NONE_NODE, 0, None, false, 0)
                };

            if depth > max_depth_seen {
                max_depth_seen = depth;
            }

            if i >= bytes.len() {
                push_diag(
                    &mut diagnostics,
                    bytes,
                    i,
                    "Unexpected end of JSON input while expecting value.".to_string(),
                );
                break;
            }

            match bytes[i] {
                b'{' | b'[' => {
                    let is_obj = bytes[i] == b'{';
                    if frames.len() >= MAX_SAFE_DEPTH {
                        depth_capped = true;
                        let start = i;
                        let (end, delta, balanced) = skip_deep_container(bytes, i);
                        let seen = depth.saturating_add(delta);
                        if seen > max_depth_seen {
                            max_depth_seen = seen;
                        }
                        let _ = push_node(
                            &mut nodes,
                            NodeSpec {
                                parent: parent_id,
                                depth,
                                kind: NodeKind::OpaqueCapped,
                                key: pending_key,
                                is_array_elem,
                                array_index,
                                value_start: start,
                                value_len: end.saturating_sub(start),
                            },
                        );
                        if !balanced {
                            push_diag(
                                &mut diagnostics,
                                bytes,
                                end,
                                "Unterminated container inside depth-capped subtree.".to_string(),
                            );
                        }
                        i = end;
                        parse_value_now = false;
                        if let Some(top) = frames.last_mut() {
                            top.state = ExpectState::CommaOrEnd;
                        } else {
                            break;
                        }
                    } else {
                        let kind = if is_obj {
                            NodeKind::Object
                        } else {
                            NodeKind::Array
                        };
                        let Some(new_id) = push_node(
                            &mut nodes,
                            NodeSpec {
                                parent: parent_id,
                                depth,
                                kind,
                                key: pending_key,
                                is_array_elem,
                                array_index,
                                value_start: i,
                                value_len: 0,
                            },
                        ) else {
                            node_limit_hit = true;
                            push_diag(
                                &mut diagnostics,
                                bytes,
                                i,
                                format!(
                                    "Node limit ({MAX_NODES}) reached; remaining content skipped."
                                ),
                            );
                            break;
                        };
                        frames.push(ParseFrame {
                            node_id: new_id,
                            kind: if is_obj {
                                ContainerKind::Object
                            } else {
                                ContainerKind::Array
                            },
                            state: if is_obj {
                                ExpectState::KeyOrEnd
                            } else {
                                ExpectState::FirstOrEnd
                            },
                            depth,
                            pending_key: None,
                            next_index: 0,
                        });
                        i += 1;
                        parse_value_now = false;
                    }
                }
                b'"' => {
                    let start = i;
                    let (end, ok) = scan_json_string(bytes, i);
                    let _ = push_node(
                        &mut nodes,
                        NodeSpec {
                            parent: parent_id,
                            depth,
                            kind: NodeKind::String,
                            key: pending_key,
                            is_array_elem,
                            array_index,
                            value_start: start,
                            value_len: end.saturating_sub(start),
                        },
                    );
                    if !ok {
                        push_diag(
                            &mut diagnostics,
                            bytes,
                            end,
                            "Unterminated JSON string.".to_string(),
                        );
                        break;
                    }
                    i = end;
                    parse_value_now = false;
                    if let Some(top) = frames.last_mut() {
                        top.state = ExpectState::CommaOrEnd;
                    } else {
                        break;
                    }
                }
                _ => {
                    let start = i;
                    let (end, kind, valid) = scan_json_scalar(bytes, i);
                    if end == start {
                        push_diag(
                            &mut diagnostics,
                            bytes,
                            i,
                            format!("Unexpected byte 0x{:02X} while expecting value.", bytes[i]),
                        );
                        break;
                    }
                    let _ = push_node(
                        &mut nodes,
                        NodeSpec {
                            parent: parent_id,
                            depth,
                            kind,
                            key: pending_key,
                            is_array_elem,
                            array_index,
                            value_start: start,
                            value_len: end.saturating_sub(start),
                        },
                    );
                    if !valid {
                        push_diag(
                            &mut diagnostics,
                            bytes,
                            start,
                            "Invalid JSON literal or number token.".to_string(),
                        );
                    }
                    i = end;
                    parse_value_now = false;
                    if let Some(top) = frames.last_mut() {
                        top.state = ExpectState::CommaOrEnd;
                    } else {
                        break;
                    }
                }
            }
            continue;
        }

        let Some(top) = frames.last_mut() else {
            break;
        };

        if i >= bytes.len() {
            push_diag(
                &mut diagnostics,
                bytes,
                i,
                "Unexpected end of JSON input (unclosed container).".to_string(),
            );
            break;
        }

        let close_byte = match top.kind {
            ContainerKind::Object => b'}',
            ContainerKind::Array => b']',
        };

        match (top.kind, top.state) {
            (ContainerKind::Object, ExpectState::KeyOrEnd | ExpectState::KeyAfterComma) => {
                if bytes[i] == b'}' && matches!(top.state, ExpectState::KeyOrEnd) {
                    let nid = top.node_id as usize;
                    let start = nodes[nid].value_start as usize;
                    nodes[nid].value_len = (i + 1).saturating_sub(start) as u64;
                    frames.pop();
                    i += 1;
                    if let Some(parent) = frames.last_mut() {
                        parent.state = ExpectState::CommaOrEnd;
                    } else {
                        break;
                    }
                } else if bytes[i] == b'"' {
                    let start = i;
                    let (end, ok) = scan_json_string(bytes, i);
                    if !ok {
                        push_diag(
                            &mut diagnostics,
                            bytes,
                            end,
                            "Unterminated object key string.".to_string(),
                        );
                        break;
                    }
                    top.pending_key = Some((start as u32, (end - start) as u32));
                    top.state = ExpectState::Colon;
                    i = end;
                } else {
                    let msg = if matches!(top.state, ExpectState::KeyAfterComma) && bytes[i] == b'}'
                    {
                        "Trailing comma is not allowed in JSON objects."
                    } else {
                        "Expected object key string or '}'."
                    };
                    push_diag(&mut diagnostics, bytes, i, msg.to_string());
                    break;
                }
            }
            (ContainerKind::Object, ExpectState::Colon) => {
                if bytes[i] == b':' {
                    top.state = ExpectState::Value;
                    i += 1;
                    parse_value_now = true;
                } else {
                    push_diag(
                        &mut diagnostics,
                        bytes,
                        i,
                        "Expected ':' after object key.".to_string(),
                    );
                    break;
                }
            }
            (ContainerKind::Array, ExpectState::FirstOrEnd) => {
                if bytes[i] == b']' {
                    let nid = top.node_id as usize;
                    let start = nodes[nid].value_start as usize;
                    nodes[nid].value_len = (i + 1).saturating_sub(start) as u64;
                    frames.pop();
                    i += 1;
                    if let Some(parent) = frames.last_mut() {
                        parent.state = ExpectState::CommaOrEnd;
                    } else {
                        break;
                    }
                } else {
                    parse_value_now = true;
                }
            }
            (_, ExpectState::CommaOrEnd) => {
                if bytes[i] == b',' {
                    i += 1;
                    match top.kind {
                        ContainerKind::Object => {
                            top.state = ExpectState::KeyAfterComma;
                        }
                        ContainerKind::Array => {
                            parse_value_now = true;
                        }
                    }
                } else if bytes[i] == close_byte {
                    let nid = top.node_id as usize;
                    let start = nodes[nid].value_start as usize;
                    nodes[nid].value_len = (i + 1).saturating_sub(start) as u64;
                    frames.pop();
                    i += 1;
                    if let Some(parent) = frames.last_mut() {
                        parent.state = ExpectState::CommaOrEnd;
                    } else {
                        break;
                    }
                } else {
                    push_diag(
                        &mut diagnostics,
                        bytes,
                        i,
                        format!("Expected ',' or '{}' inside container.", close_byte as char),
                    );
                    break;
                }
            }
            _ => {
                parse_value_now = true;
            }
        }
    }

    // Finalize byte spans for any unclosed containers on malformed input.
    if !frames.is_empty() && !node_limit_hit {
        while let Some(frame) = frames.pop() {
            let nid = frame.node_id as usize;
            let start = nodes[nid].value_start as usize;
            nodes[nid].value_len = bytes.len().saturating_sub(start) as u64;
        }
    }

    if node_limit_hit {
        while let Some(frame) = frames.pop() {
            let nid = frame.node_id as usize;
            let start = nodes[nid].value_start as usize;
            nodes[nid].value_len = i.saturating_sub(start) as u64;
        }
    }

    let trailing = skip_ws(bytes, i);
    if diagnostics.is_empty() && trailing < bytes.len() {
        push_diag(
            &mut diagnostics,
            bytes,
            trailing,
            "Unexpected trailing content after root JSON value.".to_string(),
        );
    }

    ParseResult {
        nodes,
        depth_capped,
        node_limit_hit,
        max_depth_seen,
        diagnostics,
    }
}

/// Iterative JSON minifier with zero call-stack recursion.
pub fn minify_json_iterative(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_string = false;
    let mut escaped = false;

    for ch in raw.chars() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            ' ' | '\t' | '\r' | '\n' => {}
            '"' => {
                in_string = true;
                out.push('"');
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Iterative JSON pretty-printer with zero call-stack recursion.
pub fn pretty_print_json_iterative(raw: &str, indent_size: usize) -> String {
    let indent_step = indent_size.clamp(1, 8);
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len() + raw.len() / 4);
    let mut i = 0usize;
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;

    while i < bytes.len() {
        let ch = raw[i..].chars().next().unwrap();
        let ch_len = ch.len_utf8();
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += ch_len;
            continue;
        }

        match ch {
            ' ' | '\t' | '\r' | '\n' => {}
            '"' => {
                in_string = true;
                out.push('"');
            }
            '{' | '[' => {
                out.push(ch);
                let next = skip_ws(bytes, i + 1);
                let close = if ch == '{' { b'}' } else { b']' };
                if next < bytes.len() && bytes[next] == close {
                    out.push(close as char);
                    i = next + 1;
                    continue;
                }
                depth += 1;
                push_indent(&mut out, depth.min(MAX_SAFE_DEPTH), indent_step);
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                push_indent(&mut out, depth.min(MAX_SAFE_DEPTH), indent_step);
                out.push(ch);
            }
            ',' => {
                out.push(',');
                push_indent(&mut out, depth.min(MAX_SAFE_DEPTH), indent_step);
            }
            ':' => {
                out.push_str(": ");
            }
            _ => {
                out.push(ch);
            }
        }
        i += ch_len;
    }

    out
}

fn push_indent(out: &mut String, depth: usize, step: usize) {
    out.push('\n');
    let spaces = depth.saturating_mul(step).min(256);
    for _ in 0..spaces {
        out.push(' ');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_unc_device_ads_path_rejection() {
        assert!(matches!(
            IndexedDocument::open_file(Path::new(r"\\server\share\data.json")),
            Err(LoadError::UncBlocked(_))
        ));
        assert!(matches!(
            IndexedDocument::open_file(Path::new(r"\\?\GLOBALROOT\Device\Mup\a.json")),
            Err(LoadError::UncBlocked(_))
        ));
        assert!(matches!(
            IndexedDocument::open_file(Path::new(r"\\.\PhysicalDrive0")),
            Err(LoadError::UncBlocked(_))
        ));
        assert!(IndexedDocument::open_file(Path::new("file.json:hidden")).is_err());
    }

    #[test]
    fn test_json_path_escaping_and_pretty_printer() {
        let raw = br#"{"simple":{"a b":[1,true,null],"q\"k":"caf\u00e9"}}"#;
        let doc = IndexedDocument::from_bytes(raw, "test.json", false);
        assert!(doc.diagnostics.is_empty());
        assert!(!doc.depth_capped);

        let paths: Vec<String> = (0..doc.nodes.len())
            .map(|i| doc.node_json_path(i))
            .collect();
        assert!(paths.contains(&"$".to_string()));
        assert!(paths.contains(&"$.simple".to_string()));
        assert!(paths.contains(&r#"$.simple["a b"][0]"#.to_string()));
        assert!(paths.contains(&r#"$.simple["a b"][1]"#.to_string()));
        assert!(paths.contains(&r#"$.simple["a b"][2]"#.to_string()));
        assert!(paths.contains(&r#"$.simple["q\"k"]"#.to_string()));

        let pretty = pretty_print_json_iterative(std::str::from_utf8(raw).unwrap(), 2);
        assert!(pretty.contains("{\n  \"simple\": {"));
    }

    #[test]
    fn test_utf8_multibyte_truncation_safety() {
        let s = "héllo 🌍🔥🚀 world";
        assert_eq!(truncate_utf8_chars(s, 7), "héllo 🌍…");
        assert!(s.is_char_boundary(truncate_utf8_bytes(s, 10).len()));
    }

    #[test]
    fn test_search_cancellation_respected() {
        let raw = br#"[{"a":"needle"},{"a":"needle"},{"a":"needle"}]"#;
        let doc = IndexedDocument::from_bytes(raw, "s.json", false);
        let gen = AtomicU64::new(99);
        let res = doc.search(1, "needle", &gen);
        assert!(res.cancelled);
    }

    #[test]
    fn test_jsonl_skips_blank_and_whitespace_lines() {
        let raw = b"{\"a\":1}\r\n   \r\n\t \n\n{\"b\":2}\r\n   ";
        let doc = IndexedDocument::from_bytes(raw, "ws.jsonl", true);
        assert_eq!(doc.lines.len(), 2);
        assert_eq!(doc.line_slice(0), Some("{\"a\":1}"));
        assert_eq!(doc.line_slice(1), Some("{\"b\":2}"));
    }

    #[test]
    fn test_contains_ci_cancellable_non_ascii_chunk_boundary_and_cancel() {
        // Place a multi-byte non-ASCII match literally straddling the chunk boundary.
        let mut big = String::with_capacity(SEARCH_CHUNK_BYTES * 2 + 32);
        let pad_chars = SEARCH_CHUNK_BYTES / 2 - 1;
        for _ in 0..pad_chars {
            big.push('é');
        }
        big.push_str("ÜBER");
        for _ in 0..pad_chars {
            big.push('é');
        }
        assert_eq!(
            contains_ci_cancellable(&big, "über", None, &|| false),
            Some(true)
        );
        assert_eq!(
            contains_ci_cancellable(&big, "missing", None, &|| false),
            Some(false)
        );
        assert_eq!(contains_ci_cancellable(&big, "über", None, &|| true), None);
        // Check ASCII cancellation mid-string.
        let calls = std::cell::Cell::new(0usize);
        let ascii_big = "a".repeat(SEARCH_CHUNK_BYTES * 3);
        let cancelled = contains_ci_cancellable(&ascii_big, "zzz", Some(b"zzz"), &|| {
            let c = calls.get() + 1;
            calls.set(c);
            c >= 2
        });
        assert_eq!(cancelled, None);
    }

    #[test]
    fn test_deep_nesting_key_with_u32_limit_safe() {
        let mut raw = String::new();
        for _ in 0..600 {
            raw.push_str(r#"{"a":"#);
        }
        raw.push('1');
        for _ in 0..600 {
            raw.push('}');
        }
        let doc = IndexedDocument::from_bytes(raw.as_bytes(), "deep.json", false);
        assert!(doc.depth_capped);
        assert!(doc.max_depth_seen >= 600);
        assert!(doc.nodes.iter().any(|n| n.is_opaque_capped));
    }

    #[test]
    fn test_trailing_comma_rejected_in_objects_and_arrays() {
        let obj = IndexedDocument::from_bytes(br#"{"a": 1,}"#, "tc_obj.json", false);
        assert!(obj.has_syntax_errors());
        let arr = IndexedDocument::from_bytes(br#"[1,]"#, "tc_arr.json", false);
        assert!(arr.has_syntax_errors());
        let empty = IndexedDocument::from_bytes(br#"{}"#, "ok_empty.json", false);
        assert!(!empty.has_syntax_errors());
    }
}
