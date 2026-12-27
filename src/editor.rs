use crate::config::JsonFormatMode;
use crate::engine::{
    is_valid_json_number_pub, line_col_at_byte_pub, minify_json_iterative,
    parse_json_iterative_pub, pretty_print_json_iterative, DocMode, IndexedDocument, NodeKind,
    OriginalJsonStyle, ParseDiagnostic, MAX_EDIT_BYTES, MAX_INLINE_EDIT_BYTES,
    MAX_RAW_TEXTAREA_BYTES, MAX_SAFE_DEPTH, NONE_NODE,
};
use cael_core::util::strip_bidi_controls;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fmt;

pub const MAX_UNDO_STEPS: usize = 100;
pub const MAX_UNDO_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_RAW_SYNC_CHUNKS: u32 = 256;
const UNREACHABLE_GEN: u64 = u64::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScalarEditKind {
    String,
    Number,
    Bool,
    Null,
    RawJson,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    ReadOnly(&'static str),
    SyntaxError(String),
    DuplicateKey(String),
    InvalidNumber,
    InvalidBool,
    InvalidJson(String),
    InvalidNode,
    CannotDeleteRoot,
    TooLarge(String),
    NotApplicable(String),
}

impl EditError {
    pub fn message(&self) -> String {
        match self {
            EditError::ReadOnly(reason) => (*reason).to_string(),
            EditError::SyntaxError(msg) => strip_bidi_controls(msg),
            EditError::DuplicateKey(k) => {
                format!("Duplicate key \"{}\".", strip_bidi_controls(k))
            }
            EditError::InvalidNumber => {
                "Invalid JSON number (leading zeros, NaN, and Infinity are disallowed).".to_string()
            }
            EditError::InvalidBool => "Boolean value must be 'true' or 'false'.".to_string(),
            EditError::InvalidJson(msg) => strip_bidi_controls(msg),
            EditError::InvalidNode => "Selected node or line no longer exists.".to_string(),
            EditError::CannotDeleteRoot => "Cannot delete the root JSON value.".to_string(),
            EditError::TooLarge(msg) => msg.clone(),
            EditError::NotApplicable(msg) => msg.clone(),
        }
    }
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for EditError {}

#[derive(Debug, Clone)]
pub struct SpliceRecord {
    pub byte_offset: usize,
    pub removed_text: String,
    pub inserted_text: String,
    pub path_before: Option<String>,
    pub path_after: Option<String>,
}

#[derive(Debug, Clone)]
pub struct EditPatch {
    pub byte_offset: usize,
    pub removed_text: String,
    pub inserted_text: String,
    pub path_before: Option<String>,
    pub path_after: Option<String>,
    pub gen_before: u64,
    pub gen_after: u64,
}

impl EditPatch {
    fn byte_size(&self) -> usize {
        self.removed_text
            .len()
            .saturating_add(self.inserted_text.len())
    }
}

pub struct UndoHistory {
    undo_stack: VecDeque<EditPatch>,
    redo_stack: Vec<EditPatch>,
    total_bytes: usize,
    current_gen: u64,
    saved_gen: u64,
    next_gen: u64,
}

impl Default for UndoHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl UndoHistory {
    pub fn new() -> Self {
        Self {
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            total_bytes: 0,
            current_gen: 0,
            saved_gen: 0,
            next_gen: 1,
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.current_gen != self.saved_gen
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn current_gen(&self) -> u64 {
        self.current_gen
    }

    pub fn mark_saved(&mut self) {
        self.saved_gen = self.current_gen;
    }

    pub fn record(&mut self, splice: SpliceRecord) {
        if splice.removed_text == splice.inserted_text {
            return;
        }
        // Clear redo branch and deduct its byte weight.
        for redo in self.redo_stack.drain(..) {
            self.total_bytes = self.total_bytes.saturating_sub(redo.byte_size());
        }

        let gen_before = self.current_gen;
        let gen_after = self.next_gen;
        self.next_gen = self.next_gen.wrapping_add(1).max(1);
        if self.next_gen == UNREACHABLE_GEN {
            self.next_gen = 1;
        }
        self.current_gen = gen_after;

        let patch = EditPatch {
            byte_offset: splice.byte_offset,
            removed_text: splice.removed_text,
            inserted_text: splice.inserted_text,
            path_before: splice.path_before,
            path_after: splice.path_after,
            gen_before,
            gen_after,
        };
        let weight = patch.byte_size();
        if weight > MAX_UNDO_BYTES {
            self.undo_stack.clear();
            self.total_bytes = 0;
            if self.saved_gen != self.current_gen {
                self.saved_gen = UNREACHABLE_GEN;
            }
            return;
        }

        self.total_bytes = self.total_bytes.saturating_add(weight);
        self.undo_stack.push_back(patch);

        while self.undo_stack.len() > MAX_UNDO_STEPS || self.total_bytes > MAX_UNDO_BYTES {
            if let Some(evicted) = self.undo_stack.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(evicted.byte_size());
                if evicted.gen_before == self.saved_gen {
                    self.saved_gen = UNREACHABLE_GEN;
                }
            } else {
                break;
            }
        }
    }

    pub fn apply_undo(&mut self, doc: &mut IndexedDocument) -> Option<Option<String>> {
        let patch = self.undo_stack.pop_back()?;
        let cur = doc.raw_text();
        let start = patch.byte_offset;
        let end = start.checked_add(patch.inserted_text.len())?;
        if end > cur.len() || !cur.is_char_boundary(start) || !cur.is_char_boundary(end) {
            self.undo_stack.clear();
            self.total_bytes = self.redo_stack.iter().map(EditPatch::byte_size).sum();
            return None;
        }
        let mut next = String::with_capacity(
            cur.len().saturating_sub(patch.inserted_text.len()) + patch.removed_text.len(),
        );
        next.push_str(&cur[..start]);
        next.push_str(&patch.removed_text);
        next.push_str(&cur[end..]);
        doc.replace_text_and_reindex(next, true);
        self.current_gen = patch.gen_before;
        let target_path = patch.path_before.clone();
        self.redo_stack.push(patch);
        Some(target_path)
    }

    pub fn apply_redo(&mut self, doc: &mut IndexedDocument) -> Option<Option<String>> {
        let patch = self.redo_stack.pop()?;
        let cur = doc.raw_text();
        let start = patch.byte_offset;
        let end = start.checked_add(patch.removed_text.len())?;
        if end > cur.len() || !cur.is_char_boundary(start) || !cur.is_char_boundary(end) {
            self.redo_stack.clear();
            self.total_bytes = self.undo_stack.iter().map(EditPatch::byte_size).sum();
            return None;
        }
        let mut next = String::with_capacity(
            cur.len().saturating_sub(patch.removed_text.len()) + patch.inserted_text.len(),
        );
        next.push_str(&cur[..start]);
        next.push_str(&patch.inserted_text);
        next.push_str(&cur[end..]);
        doc.replace_text_and_reindex(next, true);
        self.current_gen = patch.gen_after;
        let target_path = patch.path_after.clone();
        self.undo_stack.push_back(patch);
        Some(target_path)
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }
}

/// Computes a UTF-8 char-boundary-safe minimal splice `(byte_offset, removed, inserted)`.
pub fn compute_minimal_patch(old_text: &str, new_text: &str) -> (usize, String, String) {
    let ob = old_text.as_bytes();
    let nb = new_text.as_bytes();
    let min_len = ob.len().min(nb.len());

    let mut prefix = 0usize;
    while prefix < min_len && ob[prefix] == nb[prefix] {
        prefix += 1;
    }
    while prefix > 0 && (!old_text.is_char_boundary(prefix) || !new_text.is_char_boundary(prefix)) {
        prefix -= 1;
    }

    let mut suffix = 0usize;
    let max_suffix = min_len - prefix;
    while suffix < max_suffix && ob[ob.len() - 1 - suffix] == nb[nb.len() - 1 - suffix] {
        suffix += 1;
    }
    while suffix > 0
        && (!old_text.is_char_boundary(ob.len() - suffix)
            || !new_text.is_char_boundary(nb.len() - suffix))
    {
        suffix -= 1;
    }

    let old_end = ob.len() - suffix;
    let new_end = nb.len() - suffix;
    (
        prefix,
        old_text[prefix..old_end].to_string(),
        new_text[prefix..new_end].to_string(),
    )
}

fn ensure_editable(doc: &IndexedDocument) -> Result<(), EditError> {
    if let Some(reason) = doc.read_only_reason() {
        return Err(EditError::ReadOnly(reason));
    }
    Ok(())
}

fn ensure_json_structured_editable(doc: &IndexedDocument) -> Result<(), EditError> {
    ensure_editable(doc)?;
    if doc.mode != DocMode::Json {
        return Err(EditError::NotApplicable(
            "This action is only available in JSON mode.".to_string(),
        ));
    }
    if doc.has_syntax_errors() {
        return Err(EditError::SyntaxError(
            "Fix JSON syntax errors in Raw mode before applying structured edits.".to_string(),
        ));
    }
    Ok(())
}

fn check_result_size(
    cur_len: usize,
    removed_len: usize,
    inserted_len: usize,
) -> Result<(), EditError> {
    let new_len = cur_len
        .saturating_sub(removed_len)
        .saturating_add(inserted_len) as u64;
    if new_len > MAX_EDIT_BYTES {
        return Err(EditError::TooLarge(format!(
            "Edit would exceed the {} MiB editing limit.",
            MAX_EDIT_BYTES / (1024 * 1024)
        )));
    }
    Ok(())
}

fn apply_splice(
    doc: &mut IndexedDocument,
    byte_offset: usize,
    removed_len: usize,
    inserted: &str,
    path_before: Option<String>,
    path_after: Option<String>,
) -> Result<SpliceRecord, EditError> {
    let cur = doc.raw_text();
    let end = byte_offset
        .checked_add(removed_len)
        .ok_or(EditError::InvalidNode)?;
    if end > cur.len() || !cur.is_char_boundary(byte_offset) || !cur.is_char_boundary(end) {
        return Err(EditError::InvalidNode);
    }
    check_result_size(cur.len(), removed_len, inserted.len())?;

    let removed_text = cur[byte_offset..end].to_string();
    let mut next = String::with_capacity(cur.len().saturating_sub(removed_len) + inserted.len());
    next.push_str(&cur[..byte_offset]);
    next.push_str(inserted);
    next.push_str(&cur[end..]);

    doc.replace_text_and_reindex(next, true);

    Ok(SpliceRecord {
        byte_offset,
        removed_text,
        inserted_text: inserted.to_string(),
        path_before,
        path_after,
    })
}

fn serialize_scalar_or_json(kind: ScalarEditKind, value: &str) -> Result<String, EditError> {
    if value.len() > MAX_INLINE_EDIT_BYTES {
        return Err(EditError::TooLarge(format!(
            "Inline edit value exceeds {} KiB limit.",
            MAX_INLINE_EDIT_BYTES / 1024
        )));
    }
    match kind {
        ScalarEditKind::String => {
            serde_json::to_string(value).map_err(|e| EditError::InvalidJson(e.to_string()))
        }
        ScalarEditKind::Number => {
            let trimmed = value.trim();
            if !is_valid_json_number_pub(trimmed.as_bytes()) {
                return Err(EditError::InvalidNumber);
            }
            Ok(trimmed.to_string())
        }
        ScalarEditKind::Bool => match value.trim() {
            "true" => Ok("true".to_string()),
            "false" => Ok("false".to_string()),
            _ => Err(EditError::InvalidBool),
        },
        ScalarEditKind::Null => Ok("null".to_string()),
        ScalarEditKind::RawJson => {
            let trimmed = value.trim();
            validate_single_json_value(trimmed)?;
            Ok(trimmed.to_string())
        }
    }
}

fn validate_single_json_value(input: &str) -> Result<(), EditError> {
    if input.trim().is_empty() {
        return Err(EditError::InvalidJson("Value cannot be empty.".to_string()));
    }
    let parsed = parse_json_iterative_pub(input);
    if parsed.depth_capped {
        return Err(EditError::InvalidJson(format!(
            "Value nesting exceeds safe depth limit ({MAX_SAFE_DEPTH})."
        )));
    }
    if let Some(err) = parsed.diagnostics.iter().find(|d| d.severity == "error") {
        return Err(EditError::InvalidJson(format!(
            "Line {}, Col {}: {}",
            err.line, err.column, err.message
        )));
    }
    if parsed.nodes.is_empty() {
        return Err(EditError::InvalidJson("Invalid JSON value.".to_string()));
    }
    Ok(())
}

fn is_simple_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn append_key_to_path(parent_path: &str, key: &str) -> String {
    if is_simple_ident(key) {
        format!("{parent_path}.{key}")
    } else {
        format!(
            "{parent_path}[{}]",
            serde_json::to_string(key).unwrap_or_else(|_| "\"\"".to_string())
        )
    }
}

fn has_duplicate_sibling_key(
    doc: &IndexedDocument,
    parent_id: u32,
    candidate_key: &str,
    skip_node_id: Option<u32>,
) -> bool {
    let Some(parent) = doc.nodes.get(parent_id as usize) else {
        return false;
    };
    let mut cur = parent.first_child;
    while cur != NONE_NODE {
        let child = &doc.nodes[cur as usize];
        if skip_node_id != Some(cur)
            && doc.node_key_unescaped_pub(child).as_deref() == Some(candidate_key)
        {
            return true;
        }
        cur = child.next_sibling;
    }
    false
}

fn detect_indent_before(text: &str, byte_offset: usize) -> String {
    let before = &text[..byte_offset.min(text.len())];
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let prefix = &before[line_start..];
    prefix
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

pub fn edit_node_value(
    doc: &mut IndexedDocument,
    node_id: u32,
    kind: ScalarEditKind,
    value: &str,
) -> Result<SpliceRecord, EditError> {
    ensure_json_structured_editable(doc)?;
    let node = doc
        .nodes
        .get(node_id as usize)
        .ok_or(EditError::InvalidNode)?;
    if node.is_opaque_capped {
        return Err(EditError::ReadOnly(
            "Depth-capped subtree cannot be edited directly.",
        ));
    }
    let start = node.value_start as usize;
    let len = node.value_len as usize;
    let path = doc.node_json_path(node_id as usize);
    let replacement = serialize_scalar_or_json(kind, value)?;

    apply_splice(
        doc,
        start,
        len,
        &replacement,
        Some(path.clone()),
        Some(path),
    )
}

pub fn rename_node_key(
    doc: &mut IndexedDocument,
    node_id: u32,
    new_key: &str,
) -> Result<SpliceRecord, EditError> {
    ensure_json_structured_editable(doc)?;
    if new_key.len() > MAX_INLINE_EDIT_BYTES {
        return Err(EditError::TooLarge(format!(
            "Key length exceeds {} KiB limit.",
            MAX_INLINE_EDIT_BYTES / 1024
        )));
    }
    let node = doc
        .nodes
        .get(node_id as usize)
        .ok_or(EditError::InvalidNode)?;
    if !node.has_key || node.parent == NONE_NODE {
        return Err(EditError::NotApplicable(
            "Only object member keys can be renamed.".to_string(),
        ));
    }
    let parent_id = node.parent;
    let parent = doc
        .nodes
        .get(parent_id as usize)
        .ok_or(EditError::InvalidNode)?;
    if parent.kind != NodeKind::Object {
        return Err(EditError::NotApplicable(
            "Parent node is not an object.".to_string(),
        ));
    }
    if has_duplicate_sibling_key(doc, parent_id, new_key, Some(node_id)) {
        return Err(EditError::DuplicateKey(new_key.to_string()));
    }
    let start = node.key_start as usize;
    let len = node.key_len as usize;
    let path_before = doc.node_json_path(node_id as usize);
    let parent_path = doc.node_json_path(parent_id as usize);
    let path_after = append_key_to_path(&parent_path, new_key);
    let encoded_key =
        serde_json::to_string(new_key).map_err(|e| EditError::InvalidJson(e.to_string()))?;

    apply_splice(
        doc,
        start,
        len,
        &encoded_key,
        Some(path_before),
        Some(path_after),
    )
}

pub fn add_node_child(
    doc: &mut IndexedDocument,
    parent_id: u32,
    key: Option<&str>,
    kind: ScalarEditKind,
    value: &str,
    indent_size: usize,
) -> Result<SpliceRecord, EditError> {
    ensure_json_structured_editable(doc)?;
    let parent = doc
        .nodes
        .get(parent_id as usize)
        .ok_or(EditError::InvalidNode)?;
    if !parent.kind.is_container() || parent.is_opaque_capped {
        return Err(EditError::NotApplicable(
            "Children can only be added to non-capped objects or arrays.".to_string(),
        ));
    }
    let parent_kind = parent.kind;
    let parent_start = parent.value_start as usize;
    let parent_end = parent_start.saturating_add(parent.value_len as usize);
    let last_child_id = parent.last_child;
    let child_count = parent.child_count;
    let parent_path = doc.node_json_path(parent_id as usize);

    let formatted_val = serialize_scalar_or_json(kind, value)?;
    let (entry_text, path_after) = match parent_kind {
        NodeKind::Object => {
            let k = key.ok_or_else(|| {
                EditError::NotApplicable("Object child requires a key.".to_string())
            })?;
            if k.len() > MAX_INLINE_EDIT_BYTES {
                return Err(EditError::TooLarge(format!(
                    "Key length exceeds {} KiB limit.",
                    MAX_INLINE_EDIT_BYTES / 1024
                )));
            }
            if has_duplicate_sibling_key(doc, parent_id, k, None) {
                return Err(EditError::DuplicateKey(k.to_string()));
            }
            let enc_key =
                serde_json::to_string(k).map_err(|e| EditError::InvalidJson(e.to_string()))?;
            (
                format!("{enc_key}: {formatted_val}"),
                append_key_to_path(&parent_path, k),
            )
        }
        NodeKind::Array => (formatted_val, format!("{parent_path}[{child_count}]")),
        _ => unreachable!(),
    };

    let raw = doc.raw_text();
    let parent_slice = raw.get(parent_start..parent_end).unwrap_or("");
    let multiline = parent_slice.contains('\n')
        || (child_count == 0 && doc.original_style == OriginalJsonStyle::Pretty);
    let parent_indent = detect_indent_before(raw, parent_start);
    let step = indent_size.clamp(2, 8);
    let child_indent = format!("{parent_indent}{}", " ".repeat(step));

    let (insert_offset, remove_len, insert_text) = if child_count == 0 {
        let inner_start = parent_start + 1;
        let inner_end = parent_end.saturating_sub(1);
        if inner_end < inner_start {
            return Err(EditError::InvalidNode);
        }
        if multiline {
            (
                inner_start,
                inner_end - inner_start,
                format!("\n{child_indent}{entry_text}\n{parent_indent}"),
            )
        } else {
            (inner_start, inner_end - inner_start, entry_text)
        }
    } else {
        let last_child = doc
            .nodes
            .get(last_child_id as usize)
            .ok_or(EditError::InvalidNode)?;
        let last_end = (last_child.value_start + last_child.value_len) as usize;
        if multiline {
            (last_end, 0, format!(",\n{child_indent}{entry_text}"))
        } else {
            (last_end, 0, format!(", {entry_text}"))
        }
    };

    let res = apply_splice(
        doc,
        insert_offset,
        remove_len,
        &insert_text,
        Some(parent_path),
        Some(path_after.clone()),
    )?;
    if let Some(new_id) = doc.find_node_by_json_path(&path_after) {
        let _ = doc.reveal_item(new_id);
    }
    Ok(res)
}

pub fn delete_node(doc: &mut IndexedDocument, node_id: u32) -> Result<SpliceRecord, EditError> {
    ensure_json_structured_editable(doc)?;
    let node = doc
        .nodes
        .get(node_id as usize)
        .ok_or(EditError::InvalidNode)?;
    if node.parent == NONE_NODE {
        return Err(EditError::CannotDeleteRoot);
    }
    let parent_id = node.parent;
    let parent = doc
        .nodes
        .get(parent_id as usize)
        .ok_or(EditError::InvalidNode)?;
    let parent_path = doc.node_json_path(parent_id as usize);
    let node_path = doc.node_json_path(node_id as usize);

    let mut prev_sibling = NONE_NODE;
    let mut cur = parent.first_child;
    while cur != NONE_NODE && cur != node_id {
        prev_sibling = cur;
        cur = doc.nodes[cur as usize].next_sibling;
    }

    let entry_start = if node.has_key {
        node.key_start as usize
    } else {
        node.value_start as usize
    };
    let entry_end = (node.value_start + node.value_len) as usize;
    let next_sibling = node.next_sibling;

    let (del_start, del_end) = if next_sibling != NONE_NODE {
        let nxt = &doc.nodes[next_sibling as usize];
        let nxt_start = if nxt.has_key {
            nxt.key_start as usize
        } else {
            nxt.value_start as usize
        };
        (entry_start, nxt_start)
    } else if prev_sibling != NONE_NODE {
        let prev = &doc.nodes[prev_sibling as usize];
        let prev_end = (prev.value_start + prev.value_len) as usize;
        (prev_end, entry_end)
    } else {
        let p_start = parent.value_start as usize;
        let p_end = (parent.value_start + parent.value_len) as usize;
        (p_start + 1, p_end.saturating_sub(1))
    };

    if del_end < del_start {
        return Err(EditError::InvalidNode);
    }
    apply_splice(
        doc,
        del_start,
        del_end - del_start,
        "",
        Some(node_path),
        Some(parent_path),
    )
}

pub fn edit_jsonl_line(
    doc: &mut IndexedDocument,
    line_idx: u32,
    value: &str,
) -> Result<SpliceRecord, EditError> {
    ensure_editable(doc)?;
    if doc.mode != DocMode::Jsonl {
        return Err(EditError::NotApplicable(
            "This action is only available in JSONL mode.".to_string(),
        ));
    }
    if value.len() > MAX_INLINE_EDIT_BYTES {
        return Err(EditError::TooLarge(format!(
            "Line edit exceeds {} KiB limit.",
            MAX_INLINE_EDIT_BYTES / 1024
        )));
    }
    let &(off, len) = doc
        .lines
        .get(line_idx as usize)
        .ok_or(EditError::InvalidNode)?;
    let trimmed = value.trim();
    validate_single_json_value(trimmed)?;
    let compact = minify_json_iterative(trimmed);
    let path = format!("$[{line_idx}]");
    apply_splice(
        doc,
        off as usize,
        len as usize,
        &compact,
        Some(path.clone()),
        Some(path),
    )
}

pub fn insert_jsonl_line_after(
    doc: &mut IndexedDocument,
    line_idx: u32,
    value: &str,
) -> Result<SpliceRecord, EditError> {
    ensure_editable(doc)?;
    if doc.mode != DocMode::Jsonl {
        return Err(EditError::NotApplicable(
            "This action is only available in JSONL mode.".to_string(),
        ));
    }
    if value.len() > MAX_INLINE_EDIT_BYTES {
        return Err(EditError::TooLarge(format!(
            "Line value exceeds {} KiB limit.",
            MAX_INLINE_EDIT_BYTES / 1024
        )));
    }
    let &(off, len) = doc
        .lines
        .get(line_idx as usize)
        .ok_or(EditError::InvalidNode)?;
    let trimmed = value.trim();
    validate_single_json_value(trimmed)?;
    let compact = minify_json_iterative(trimmed);
    let insert_offset = (off as usize).saturating_add(len as usize);
    let insert_text = format!("\n{compact}");
    let path_after = format!("$[{}]", line_idx as usize + 1);
    apply_splice(doc, insert_offset, 0, &insert_text, None, Some(path_after))
}

/// Computes the exact text to persist to disk based on `save_format`, optional per-document
/// `explicit_override` (set when the user clicks Pretty/Minify explicitly), and `original_style`.
pub fn prepare_save_text(
    doc: &IndexedDocument,
    save_format: JsonFormatMode,
    explicit_override: Option<JsonFormatMode>,
    indent_size: usize,
) -> String {
    if doc.mode != DocMode::Json || doc.has_syntax_errors() || doc.depth_capped {
        return doc.raw_text().to_string();
    }
    let effective = explicit_override.unwrap_or(save_format);
    let raw = doc.raw_text();
    match effective {
        JsonFormatMode::Pretty => {
            let mut out = pretty_print_json_iterative(raw, indent_size.clamp(2, 8));
            if (doc.had_trailing_newline || raw.ends_with('\n')) && !out.ends_with('\n') {
                out.push('\n');
            }
            out
        }
        JsonFormatMode::Minified => {
            let mut out = minify_json_iterative(raw);
            if doc.had_trailing_newline && !out.ends_with('\n') {
                out.push('\n');
            }
            out
        }
        JsonFormatMode::Original => match doc.original_style {
            OriginalJsonStyle::Minified => {
                let mut out = minify_json_iterative(raw);
                if doc.had_trailing_newline && !out.ends_with('\n') {
                    out.push('\n');
                }
                out
            }
            OriginalJsonStyle::Pretty => {
                if raw.trim().contains('\n') {
                    raw.to_string()
                } else {
                    let mut out = pretty_print_json_iterative(raw, indent_size.clamp(2, 8));
                    if doc.had_trailing_newline && !out.ends_with('\n') {
                        out.push('\n');
                    }
                    out
                }
            }
        },
    }
}

pub fn add_jsonl_line(doc: &mut IndexedDocument, value: &str) -> Result<SpliceRecord, EditError> {
    ensure_editable(doc)?;
    if doc.mode != DocMode::Jsonl {
        return Err(EditError::NotApplicable(
            "This action is only available in JSONL mode.".to_string(),
        ));
    }
    if value.len() > MAX_INLINE_EDIT_BYTES {
        return Err(EditError::TooLarge(format!(
            "Line value exceeds {} KiB limit.",
            MAX_INLINE_EDIT_BYTES / 1024
        )));
    }
    let trimmed = value.trim();
    validate_single_json_value(trimmed)?;
    let compact = minify_json_iterative(trimmed);
    let new_idx = doc.lines.len();
    let raw = doc.raw_text();
    let offset = raw.len();
    let insert = if raw.is_empty() || raw.ends_with('\n') {
        compact
    } else {
        format!("\n{compact}")
    };
    let path_after = format!("$[{new_idx}]");
    apply_splice(doc, offset, 0, &insert, None, Some(path_after))
}

pub fn delete_jsonl_line(
    doc: &mut IndexedDocument,
    line_idx: u32,
) -> Result<SpliceRecord, EditError> {
    ensure_editable(doc)?;
    if doc.mode != DocMode::Jsonl {
        return Err(EditError::NotApplicable(
            "This action is only available in JSONL mode.".to_string(),
        ));
    }
    let &(off, len) = doc
        .lines
        .get(line_idx as usize)
        .ok_or(EditError::InvalidNode)?;
    let raw = doc.raw_text();
    let bytes = raw.as_bytes();
    let mut del_start = off as usize;
    let mut del_end = del_start.saturating_add(len as usize).min(bytes.len());

    // Consume trailing CRLF or LF if present; otherwise consume preceding line ending.
    if del_end < bytes.len() && bytes[del_end] == b'\r' && bytes.get(del_end + 1) == Some(&b'\n') {
        del_end += 2;
    } else if del_end < bytes.len() && bytes[del_end] == b'\n' {
        del_end += 1;
    } else if del_start >= 2 && bytes[del_start - 2] == b'\r' && bytes[del_start - 1] == b'\n' {
        del_start -= 2;
    } else if del_start >= 1 && bytes[del_start - 1] == b'\n' {
        del_start -= 1;
    }

    let path_before = format!("$[{line_idx}]");
    let path_after = if doc.lines.len() > 1 {
        let next_idx = (line_idx as usize).min(doc.lines.len() - 2);
        Some(format!("$[{next_idx}]"))
    } else {
        None
    };

    apply_splice(
        doc,
        del_start,
        del_end - del_start,
        "",
        Some(path_before),
        path_after,
    )
}

pub fn format_document(
    doc: &mut IndexedDocument,
    indent_size: usize,
) -> Result<Option<SpliceRecord>, EditError> {
    ensure_editable(doc)?;
    let new_text = match doc.mode {
        DocMode::Json => {
            if doc.has_syntax_errors() {
                return Err(EditError::SyntaxError(
                    "Cannot format JSON with syntax errors.".to_string(),
                ));
            }
            let raw = doc.raw_text();
            let had_trailing_nl = raw.ends_with('\n');
            let mut formatted = pretty_print_json_iterative(raw, indent_size.clamp(2, 8));
            if had_trailing_nl && !formatted.ends_with('\n') {
                formatted.push('\n');
            }
            formatted
        }
        DocMode::Jsonl => compact_jsonl_lines(doc.raw_text())?,
    };
    apply_full_text_change(doc, new_text)
}

pub fn minify_document(doc: &mut IndexedDocument) -> Result<Option<SpliceRecord>, EditError> {
    ensure_editable(doc)?;
    let new_text = match doc.mode {
        DocMode::Json => {
            if doc.has_syntax_errors() {
                return Err(EditError::SyntaxError(
                    "Cannot minify JSON with syntax errors.".to_string(),
                ));
            }
            let raw = doc.raw_text();
            let had_trailing_nl = raw.ends_with('\n');
            let mut minified = minify_json_iterative(raw);
            if had_trailing_nl && !minified.ends_with('\n') {
                minified.push('\n');
            }
            minified
        }
        DocMode::Jsonl => compact_jsonl_lines(doc.raw_text())?,
    };
    apply_full_text_change(doc, new_text)
}

fn compact_jsonl_lines(raw: &str) -> Result<String, EditError> {
    let had_trailing_nl = raw.ends_with('\n');
    let mut out_lines = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Err(e) = validate_single_json_value(trimmed) {
            return Err(EditError::InvalidJson(format!(
                "Line {}: {}",
                idx + 1,
                e.message()
            )));
        }
        out_lines.push(minify_json_iterative(trimmed));
    }
    let mut out = out_lines.join("\n");
    if had_trailing_nl && !out.is_empty() {
        out.push('\n');
    }
    Ok(out)
}

fn apply_full_text_change(
    doc: &mut IndexedDocument,
    new_text: String,
) -> Result<Option<SpliceRecord>, EditError> {
    if new_text.len() as u64 > MAX_EDIT_BYTES {
        return Err(EditError::TooLarge(format!(
            "Result exceeds the {} MiB editing limit.",
            MAX_EDIT_BYTES / (1024 * 1024)
        )));
    }
    if new_text == doc.raw_text() {
        return Ok(None);
    }
    let (byte_offset, removed_text, inserted_text) =
        compute_minimal_patch(doc.raw_text(), &new_text);
    doc.replace_text_and_reindex(new_text, true);
    Ok(Some(SpliceRecord {
        byte_offset,
        removed_text,
        inserted_text,
        path_before: None,
        path_after: None,
    }))
}

pub fn apply_raw_text(
    doc: &mut IndexedDocument,
    new_text: String,
) -> Result<Option<SpliceRecord>, EditError> {
    ensure_editable(doc)?;
    if new_text.len() > MAX_RAW_TEXTAREA_BYTES {
        return Err(EditError::TooLarge(format!(
            "Raw buffer exceeds {} MiB limit.",
            MAX_RAW_TEXTAREA_BYTES / (1024 * 1024)
        )));
    }
    apply_full_text_change(doc, new_text)
}

/// Validates JSON or JSONL raw text without mutating any document (safe on worker threads).
pub fn validate_raw_text(mode: DocMode, text: &str) -> Vec<ParseDiagnostic> {
    match mode {
        DocMode::Json => {
            let parsed = parse_json_iterative_pub(text);
            let mut diags = parsed.diagnostics;
            if parsed.depth_capped && diags.len() < 16 {
                diags.push(ParseDiagnostic {
                    severity: "warning",
                    message: format!(
                        "Nesting depth {} exceeds safe display limit ({MAX_SAFE_DEPTH}).",
                        parsed.max_depth_seen
                    ),
                    byte_offset: 0,
                    line: 1,
                    column: 1,
                });
            }
            diags
        }
        DocMode::Jsonl => {
            let mut diags = Vec::new();
            let bytes = text.as_bytes();
            let mut line_start = 0usize;
            let mut line_no = 1usize;

            while line_start <= bytes.len() && diags.len() < 16 {
                let rel_nl = bytes[line_start..].iter().position(|&b| b == b'\n');
                let line_end_raw = rel_nl.map_or(bytes.len(), |p| line_start + p);
                let mut line_end = line_end_raw;
                if line_end > line_start && bytes[line_end - 1] == b'\r' {
                    line_end -= 1;
                }
                let line_str = &text[line_start..line_end];
                if !line_str.trim().is_empty() {
                    let parsed = parse_json_iterative_pub(line_str);
                    if let Some(d) = parsed.diagnostics.into_iter().next() {
                        let global_off = line_start.saturating_add(d.byte_offset);
                        let (_, col) = line_col_at_byte_pub(bytes, global_off);
                        diags.push(ParseDiagnostic {
                            severity: d.severity,
                            message: strip_bidi_controls(&format!("Line {line_no}: {}", d.message)),
                            byte_offset: global_off,
                            line: line_no,
                            column: col,
                        });
                    } else if parsed.depth_capped {
                        diags.push(ParseDiagnostic {
                            severity: "warning",
                            message: format!(
                                "Line {line_no}: Nesting depth exceeds safe display limit ({MAX_SAFE_DEPTH})."
                            ),
                            byte_offset: line_start,
                            line: line_no,
                            column: 1,
                        });
                    }
                }
                if rel_nl.is_none() {
                    break;
                }
                line_start = line_end_raw + 1;
                line_no += 1;
            }
            diags
        }
    }
}

/// Bounded assembler for chunked Frontend -> Backend raw buffer transfers.
pub struct RawSyncAssembler {
    doc_version: u64,
    edit_seq: u64,
    total_bytes: usize,
    total_chunks: u32,
    received_chunks: u32,
    buf: String,
}

impl RawSyncAssembler {
    pub fn begin(
        doc_version: u64,
        edit_seq: u64,
        total_bytes: usize,
        total_chunks: u32,
    ) -> Result<Self, EditError> {
        if total_bytes > MAX_RAW_TEXTAREA_BYTES {
            return Err(EditError::TooLarge(format!(
                "Raw buffer exceeds {} MiB limit.",
                MAX_RAW_TEXTAREA_BYTES / (1024 * 1024)
            )));
        }
        if total_chunks == 0 || total_chunks > MAX_RAW_SYNC_CHUNKS {
            return Err(EditError::InvalidJson(
                "Invalid raw sync chunk count.".to_string(),
            ));
        }
        Ok(Self {
            doc_version,
            edit_seq,
            total_bytes,
            total_chunks,
            received_chunks: 0,
            buf: String::with_capacity(total_bytes),
        })
    }

    pub fn push_chunk(
        &mut self,
        doc_version: u64,
        edit_seq: u64,
        chunk_idx: u32,
        data: &str,
    ) -> Result<(), EditError> {
        if self.doc_version != doc_version || self.edit_seq != edit_seq {
            return Err(EditError::NotApplicable(
                "Stale raw sync stream.".to_string(),
            ));
        }
        if chunk_idx != self.received_chunks || chunk_idx >= self.total_chunks {
            return Err(EditError::InvalidJson(
                "Out-of-order raw sync chunk.".to_string(),
            ));
        }
        let next_len = self.buf.len().saturating_add(data.len());
        if next_len > self.total_bytes || next_len > MAX_RAW_TEXTAREA_BYTES {
            return Err(EditError::TooLarge(
                "Raw sync chunk exceeded declared byte size.".to_string(),
            ));
        }
        self.buf.push_str(data);
        self.received_chunks += 1;
        Ok(())
    }

    pub fn commit(self, doc_version: u64, edit_seq: u64) -> Result<String, EditError> {
        if self.doc_version != doc_version || self.edit_seq != edit_seq {
            return Err(EditError::NotApplicable(
                "Stale raw sync commit.".to_string(),
            ));
        }
        if self.received_chunks != self.total_chunks || self.buf.len() != self.total_bytes {
            return Err(EditError::InvalidJson(
                "Incomplete raw sync payload.".to_string(),
            ));
        }
        Ok(self.buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scalar_edits_and_validation() {
        let mut doc =
            IndexedDocument::from_bytes(br#"{"s":"hi","n":1,"b":false,"z":null}"#, "t.json", false);
        let s_id = doc.find_node_by_json_path("$.s").unwrap();
        let sp =
            edit_node_value(&mut doc, s_id, ScalarEditKind::String, "café \"🚀\"\nline2").unwrap();
        assert!(doc.diagnostics.is_empty());
        assert_eq!(sp.removed_text, "\"hi\"");
        assert!(doc.raw_text().contains(r#""café \"🚀\"\nline2""#));

        let n_id = doc.find_node_by_json_path("$.n").unwrap();
        edit_node_value(&mut doc, n_id, ScalarEditKind::Number, "-0.5e+2").unwrap();
        assert!(edit_node_value(&mut doc, n_id, ScalarEditKind::Number, "01").is_err());
        assert!(edit_node_value(&mut doc, n_id, ScalarEditKind::Number, "NaN").is_err());
        assert!(edit_node_value(&mut doc, n_id, ScalarEditKind::Number, "1.").is_err());

        let b_id = doc.find_node_by_json_path("$.b").unwrap();
        edit_node_value(&mut doc, b_id, ScalarEditKind::Bool, "true").unwrap();
        assert!(edit_node_value(&mut doc, b_id, ScalarEditKind::Bool, "yes").is_err());

        let z_id = doc.find_node_by_json_path("$.z").unwrap();
        edit_node_value(&mut doc, z_id, ScalarEditKind::Null, "").unwrap();
        assert!(doc.diagnostics.is_empty());
    }

    #[test]
    fn test_rename_key_and_duplicate_rejection() {
        let mut doc = IndexedDocument::from_bytes(br#"{"a":1,"b":2}"#, "r.json", false);
        let a_id = doc.find_node_by_json_path("$.a").unwrap();
        assert!(matches!(
            rename_node_key(&mut doc, a_id, "b"),
            Err(EditError::DuplicateKey(_))
        ));
        let sp = rename_node_key(&mut doc, a_id, "clé \"é\"").unwrap();
        assert_eq!(sp.path_before.as_deref(), Some("$.a"));
        assert_eq!(sp.path_after.as_deref(), Some(r#"$["clé \"é\""]"#));
        assert!(doc.diagnostics.is_empty());
    }

    #[test]
    fn test_add_and_delete_nodes_object_and_array() {
        let mut doc = IndexedDocument::from_bytes(b"{}", "ad.json", false);
        add_node_child(&mut doc, 0, Some("arr"), ScalarEditKind::RawJson, "[]", 2).unwrap();
        assert_eq!(doc.raw_text(), r#"{"arr": []}"#);
        assert!(matches!(
            add_node_child(&mut doc, 0, Some("arr"), ScalarEditKind::Number, "1", 2),
            Err(EditError::DuplicateKey(_))
        ));
        add_node_child(&mut doc, 0, Some("x"), ScalarEditKind::Number, "42", 2).unwrap();
        let arr_id = doc.find_node_by_json_path("$.arr").unwrap();
        add_node_child(&mut doc, arr_id, None, ScalarEditKind::String, "first", 2).unwrap();
        let arr_id = doc.find_node_by_json_path("$.arr").unwrap();
        add_node_child(&mut doc, arr_id, None, ScalarEditKind::Bool, "true", 2).unwrap();
        assert!(doc.diagnostics.is_empty());

        assert!(matches!(
            delete_node(&mut doc, 0),
            Err(EditError::CannotDeleteRoot)
        ));

        let first = doc.find_node_by_json_path("$.arr[0]").unwrap();
        delete_node(&mut doc, first).unwrap();
        assert!(doc.diagnostics.is_empty());
        assert_eq!(doc.raw_text(), r#"{"arr": [true], "x": 42}"#);

        let last_item = doc.find_node_by_json_path("$.arr[0]").unwrap();
        delete_node(&mut doc, last_item).unwrap();
        assert!(doc.diagnostics.is_empty());
        assert_eq!(doc.raw_text(), r#"{"arr": [], "x": 42}"#);

        let x_id = doc.find_node_by_json_path("$.x").unwrap();
        delete_node(&mut doc, x_id).unwrap();
        assert_eq!(doc.raw_text(), r#"{"arr": []}"#);
        assert!(doc.diagnostics.is_empty());

        let arr_id = doc.find_node_by_json_path("$.arr").unwrap();
        delete_node(&mut doc, arr_id).unwrap();
        assert_eq!(doc.raw_text(), "{}");
        assert!(doc.diagnostics.is_empty());
    }

    #[test]
    fn test_jsonl_edits_and_validation() {
        let mut doc = IndexedDocument::from_bytes(b"{\"a\":1}\n{\"b\":2}\n", "events.jsonl", true);
        edit_jsonl_line(
            &mut doc,
            0,
            "{\n  \"a\": \"multi\\nline\",\n  \"ok\": true\n}",
        )
        .unwrap();
        assert_eq!(doc.lines.len(), 2);
        assert_eq!(doc.line_slice(0), Some(r#"{"a":"multi\nline","ok":true}"#));

        add_jsonl_line(&mut doc, "{\n  \"c\": 3\n}").unwrap();
        assert_eq!(doc.lines.len(), 3);
        assert_eq!(doc.line_slice(2), Some(r#"{"c":3}"#));

        delete_jsonl_line(&mut doc, 1).unwrap();
        assert_eq!(doc.lines.len(), 2);
        assert_eq!(doc.line_slice(1), Some(r#"{"c":3}"#));

        let diags = validate_raw_text(DocMode::Jsonl, "{\"ok\":1}\n{bad}\n{\"ok\":2}\n");
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].line, 2);
        assert!(diags[0].message.starts_with("Line 2:"));

        format_document(&mut doc, 2).unwrap();
        assert_eq!(doc.lines.len(), 2);
    }

    #[test]
    fn test_format_and_minify_preserve_strings_and_reject_errors() {
        let mut doc = IndexedDocument::from_bytes(
            br#"{"msg": "keep   spaces { }", "n": [1, 2]}"#,
            "fmt.json",
            false,
        );
        minify_document(&mut doc).unwrap();
        assert_eq!(doc.raw_text(), r#"{"msg":"keep   spaces { }","n":[1,2]}"#);
        format_document(&mut doc, 2).unwrap();
        assert!(doc.raw_text().contains("  \"msg\": \"keep   spaces { }\""));

        let mut broken = IndexedDocument::from_bytes(b"{broken", "bad.json", false);
        assert!(format_document(&mut broken, 2).is_err());
        assert!(minify_document(&mut broken).is_err());
    }

    #[test]
    fn test_undo_redo_dirty_and_bounds() {
        let mut doc = IndexedDocument::from_bytes(br#"{"v":0}"#, "u.json", false);
        let mut history = UndoHistory::new();
        assert!(!history.is_dirty());

        let sp1 = edit_node_value(&mut doc, 1, ScalarEditKind::Number, "1").unwrap();
        history.record(sp1);
        assert!(history.is_dirty());

        let sp2 = edit_node_value(&mut doc, 1, ScalarEditKind::Number, "2").unwrap();
        history.record(sp2);
        assert_eq!(doc.raw_text(), r#"{"v":2}"#);

        history.apply_undo(&mut doc).unwrap();
        assert_eq!(doc.raw_text(), r#"{"v":1}"#);
        assert!(history.is_dirty());

        history.apply_undo(&mut doc).unwrap();
        assert_eq!(doc.raw_text(), r#"{"v":0}"#);
        assert!(!history.is_dirty());

        history.apply_redo(&mut doc).unwrap();
        assert_eq!(doc.raw_text(), r#"{"v":1}"#);
        history.mark_saved();
        assert!(!history.is_dirty());

        // Enforce MAX_UNDO_STEPS bound
        for i in 0..(MAX_UNDO_STEPS + 15) {
            let sp = edit_node_value(&mut doc, 1, ScalarEditKind::Number, &(i + 10).to_string())
                .unwrap();
            history.record(sp);
        }
        assert!(history.undo_len() <= MAX_UNDO_STEPS);
        assert!(history.total_bytes() <= MAX_UNDO_BYTES);
        assert!(history.is_dirty());

        // Oversized single patch clears history safely without panic and keeps dirty state
        let huge = "x".repeat(MAX_UNDO_BYTES + 1);
        history.record(SpliceRecord {
            byte_offset: 0,
            removed_text: String::new(),
            inserted_text: huge,
            path_before: None,
            path_after: None,
        });
        assert_eq!(history.undo_len(), 0);
        assert_eq!(history.total_bytes(), 0);
        assert!(history.is_dirty());
    }

    #[test]
    fn test_compute_minimal_patch_utf8_boundaries() {
        let old = "héllo 🌍 world";
        let new = "héllo 🚀 world";
        let (off, rem, ins) = compute_minimal_patch(old, new);
        assert!(old.is_char_boundary(off));
        assert!(old.is_char_boundary(off + rem.len()));
        assert_eq!(rem, "🌍");
        assert_eq!(ins, "🚀");
    }

    #[test]
    fn test_raw_sync_assembler_bounds_and_utf8() {
        let payload = "café-🚀-end";
        let mid = payload.find('-').unwrap() + 1;
        let p1 = &payload[..mid];
        let p2 = &payload[mid..];
        let mut asm = RawSyncAssembler::begin(2, 5, payload.len(), 2).unwrap();
        assert!(asm.push_chunk(2, 5, 1, p2).is_err());
        assert!(asm.push_chunk(1, 5, 0, p1).is_err());
        asm.push_chunk(2, 5, 0, p1).unwrap();
        asm.push_chunk(2, 5, 1, p2).unwrap();
        assert_eq!(asm.commit(2, 5).unwrap(), payload);

        assert!(RawSyncAssembler::begin(1, 1, MAX_RAW_TEXTAREA_BYTES + 1, 1).is_err());
        assert!(RawSyncAssembler::begin(1, 1, 10, 0).is_err());
        assert!(RawSyncAssembler::begin(1, 1, 10, MAX_RAW_SYNC_CHUNKS + 1).is_err());

        let mut incomplete = RawSyncAssembler::begin(1, 1, 10, 2).unwrap();
        incomplete.push_chunk(1, 1, 0, "12345").unwrap();
        assert!(incomplete.commit(1, 1).is_err());
    }

    #[test]
    fn test_open_format_and_prepare_save_text_modes() {
        // Default: open as Pretty, save as Original on a minified file.
        let mut min_doc = IndexedDocument::from_bytes(br#"{"a":1,"b":[2,3]}"#, "m.json", false);
        assert_eq!(min_doc.original_style, OriginalJsonStyle::Minified);
        let orig_fp = min_doc.disk_fingerprint;
        min_doc.apply_open_format(JsonFormatMode::Pretty, 2);
        assert!(min_doc.raw_text().contains("{\n  \"a\": 1,"));
        assert_eq!(min_doc.original_style, OriginalJsonStyle::Minified);
        assert_eq!(min_doc.disk_fingerprint, orig_fp);
        assert_eq!(
            prepare_save_text(&min_doc, JsonFormatMode::Original, None, 2),
            r#"{"a":1,"b":[2,3]}"#
        );
        assert!(prepare_save_text(&min_doc, JsonFormatMode::Pretty, None, 2).contains('\n'));
        // Explicit override beats save_format=Original.
        assert!(prepare_save_text(
            &min_doc,
            JsonFormatMode::Original,
            Some(JsonFormatMode::Pretty),
            2
        )
        .contains('\n'));

        // Already-pretty 4-space indented file keeps its exact 4-space indent.
        let four_space = "{\n    \"x\": 1\n}\n";
        let mut p_doc = IndexedDocument::from_bytes(four_space.as_bytes(), "p.json", false);
        p_doc.apply_open_format(JsonFormatMode::Pretty, 2);
        assert_eq!(p_doc.raw_text(), four_space);
        assert_eq!(
            prepare_save_text(&p_doc, JsonFormatMode::Original, None, 2),
            four_space
        );
        assert_eq!(
            prepare_save_text(&p_doc, JsonFormatMode::Minified, None, 2),
            "{\"x\":1}\n"
        );

        // Open as Minified, save as Original restores pretty.
        p_doc.apply_open_format(JsonFormatMode::Minified, 2);
        assert_eq!(p_doc.raw_text(), "{\"x\":1}\n");
        assert!(prepare_save_text(&p_doc, JsonFormatMode::Original, None, 2).contains('\n'));

        // Broken JSON saved verbatim.
        let broken = IndexedDocument::from_bytes(b"{bad", "bad.json", false);
        assert_eq!(
            prepare_save_text(&broken, JsonFormatMode::Pretty, None, 2),
            "{bad"
        );
    }

    #[test]
    fn test_insert_jsonl_line_after_and_untitled_pretty_add() {
        let mut jl = IndexedDocument::from_bytes(b"{\"a\":1}\n{\"c\":3}\n", "ins.jsonl", true);
        let mut hist = UndoHistory::new();
        let sp = insert_jsonl_line_after(&mut jl, 0, "{\n  \"b\": \"café 🚀\"\n}").unwrap();
        hist.record(sp);
        assert_eq!(jl.lines.len(), 3);
        assert_eq!(jl.line_slice(0), Some(r#"{"a":1}"#));
        assert_eq!(jl.line_slice(1), Some("{\"b\":\"café 🚀\"}"));
        assert_eq!(jl.line_slice(2), Some(r#"{"c":3}"#));
        hist.apply_undo(&mut jl).unwrap();
        assert_eq!(jl.lines.len(), 2);

        let mut untitled = IndexedDocument::new_untitled();
        add_node_child(
            &mut untitled,
            0,
            Some("port"),
            ScalarEditKind::Number,
            "8080",
            2,
        )
        .unwrap();
        assert_eq!(untitled.raw_text(), "{\n  \"port\": 8080\n}\n");
    }
}
