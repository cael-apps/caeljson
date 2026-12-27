use cael_core::storage::{
    atomic_write_text, compute_fingerprint, fingerprint_file, normalize_save_as_path, LineEnding,
};
use cael_core::watcher::is_self_save;
use cael_shell::dialog::PendingDialogGuard;
use caeljson::editor::{
    add_node_child, apply_raw_text, delete_jsonl_line, edit_jsonl_line, edit_node_value,
    format_document, rename_node_key, validate_raw_text, EditError, RawSyncAssembler,
    ScalarEditKind, UndoHistory,
};
use caeljson::engine::{DocMode, IndexedDocument, LineEndingKind, MAX_EDIT_BYTES};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn fixture_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("generated")
        .join(rel)
}

#[test]
fn test_large_50mb_opens_read_only_and_rejects_edits() {
    let path = fixture_path("large-50mb.json");
    let mut doc = IndexedDocument::open_file(&path).expect("open large-50mb.json");
    assert!(doc.read_only_reason().is_some());
    let summary = doc.summary();
    assert!(summary.read_only);
    assert!(!summary.raw_editable);
    assert!(summary.read_only_reason.is_some());
    assert!(doc.disk_fingerprint.is_some());

    assert!(matches!(
        edit_node_value(&mut doc, 0, ScalarEditKind::Null, ""),
        Err(EditError::ReadOnly(_))
    ));
    assert!(matches!(
        format_document(&mut doc, 2),
        Err(EditError::ReadOnly(_))
    ));
    assert!(matches!(
        apply_raw_text(&mut doc, "{}".to_string()),
        Err(EditError::ReadOnly(_))
    ));
}

#[test]
fn test_hostile_deep_nesting_and_invalid_utf8_are_read_only() {
    let mut deep =
        IndexedDocument::open_file(&fixture_path("hostile/deep-nesting.json")).expect("deep");
    assert!(deep.summary().read_only);
    assert!(!deep.summary().raw_editable);
    assert!(matches!(
        edit_node_value(&mut deep, 0, ScalarEditKind::Null, ""),
        Err(EditError::ReadOnly(_))
    ));

    let mut invalid =
        IndexedDocument::open_file(&fixture_path("hostile/malformed-and-invalid-utf8.json"))
            .expect("invalid utf8");
    assert!(invalid.had_invalid_utf8);
    assert!(invalid.summary().read_only);
    assert!(!invalid.summary().raw_editable);
    assert!(matches!(
        apply_raw_text(&mut invalid, "{}".to_string()),
        Err(EditError::ReadOnly(_))
    ));
}

#[test]
fn test_atomic_save_preserves_bom_crlf_and_self_save_fingerprint() {
    let dir = TempDir::new().expect("tempdir");
    let target = dir.path().join("bom_crlf.json");
    let initial = b"\xEF\xBB\xBF{\r\n  \"greeting\": \"hello\"\r\n}\r\n";
    std::fs::write(&target, initial).expect("write initial");

    let mut doc = IndexedDocument::open_file(&target).expect("open");
    assert!(doc.has_bom);
    assert_eq!(doc.line_ending, LineEndingKind::CrLf);
    assert!(!doc.summary().read_only);
    assert!(doc.summary().raw_editable);
    assert_eq!(doc.disk_fingerprint, Some(compute_fingerprint(initial)));

    edit_node_value(&mut doc, 1, ScalarEditKind::String, "café 🚀").expect("edit value");
    let canon_dir = std::fs::canonicalize(dir.path()).expect("canonicalize tempdir");
    let (_, saved_fp) = atomic_write_text(
        &target,
        Some(&canon_dir),
        doc.raw_text(),
        LineEnding::CrLf,
        doc.has_bom,
        MAX_EDIT_BYTES,
    )
    .expect("atomic save");

    let disk_bytes = std::fs::read(&target).expect("read back");
    assert!(disk_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    let text_after_bom = std::str::from_utf8(&disk_bytes[3..]).expect("utf8");
    assert!(text_after_bom.contains("\r\n"));
    assert!(text_after_bom.contains("café 🚀"));

    let disk_fp = fingerprint_file(&target, MAX_EDIT_BYTES).expect("fingerprint");
    assert!(is_self_save(Some(saved_fp), disk_fp));
    assert!(!is_self_save(doc.disk_fingerprint, disk_fp));
}

#[test]
fn test_atomic_save_rejects_hostile_paths_and_symlinks() {
    assert!(
        normalize_save_as_path(Path::new(r"\\server\share\a.json"), Some(".json"), None).is_err()
    );
    assert!(normalize_save_as_path(Path::new(r"\\.\PhysicalDrive0"), Some(".json"), None).is_err());
    assert!(normalize_save_as_path(Path::new("data.json:hidden"), Some(".json"), None).is_err());
    assert!(normalize_save_as_path(Path::new("CON.json"), Some(".json"), None).is_err());
    assert!(normalize_save_as_path(Path::new("NUL"), Some(".json"), None).is_err());

    let dir = TempDir::new().expect("tempdir");
    let outside = TempDir::new().expect("outside tempdir");
    let real_file = outside.path().join("real.json");
    std::fs::write(&real_file, b"{}").expect("write real");
    let link_path = dir.path().join("link.json");

    #[cfg(unix)]
    let link_created = std::os::unix::fs::symlink(&real_file, &link_path).is_ok();
    #[cfg(windows)]
    let link_created = std::os::windows::fs::symlink_file(&real_file, &link_path).is_ok();

    if link_created {
        let res = atomic_write_text(
            &link_path,
            None,
            "{\"pwned\":true}",
            LineEnding::Lf,
            false,
            MAX_EDIT_BYTES,
        );
        assert!(
            res.is_err(),
            "saving through a cross-directory symlink must be rejected"
        );
        assert_eq!(std::fs::read(&real_file).unwrap(), b"{}");
    }

    // Also assert same-directory symlink rejection whenever the OS reports it as a symlink.
    let local_file = dir.path().join("local.json");
    std::fs::write(&local_file, b"{}").expect("write local");
    let same_dir_link = dir.path().join("same_link.json");

    #[cfg(unix)]
    let same_created = std::os::unix::fs::symlink(&local_file, &same_dir_link).is_ok();
    #[cfg(windows)]
    let same_created = std::os::windows::fs::symlink_file(&local_file, &same_dir_link).is_ok();

    if same_created
        && std::fs::symlink_metadata(&same_dir_link).is_ok_and(|m| m.file_type().is_symlink())
    {
        let res = atomic_write_text(
            &same_dir_link,
            None,
            "{\"pwned\":true}",
            LineEnding::Lf,
            false,
            MAX_EDIT_BYTES,
        );
        assert!(
            res.is_err(),
            "saving through a same-directory symlink must be rejected"
        );
        assert_eq!(std::fs::read(&local_file).unwrap(), b"{}");
    }
}

#[test]
fn test_malformed_json_recovery_in_raw_mode() {
    let mut doc = IndexedDocument::from_bytes(br#"{"a": 1,}"#, "broken.json", false);
    assert!(!doc.summary().read_only);
    assert!(doc.summary().raw_editable);
    assert!(doc.has_syntax_errors());

    // Structured edits blocked while broken.
    assert!(matches!(
        add_node_child(&mut doc, 0, Some("b"), ScalarEditKind::Number, "2", 2),
        Err(EditError::SyntaxError(_))
    ));
    assert!(!validate_raw_text(DocMode::Json, doc.raw_text()).is_empty());

    // Repair via raw apply -> re-indexes cleanly and unlocks structured editing.
    let mut history = UndoHistory::new();
    let sp = apply_raw_text(&mut doc, r#"{"a": 1}"#.to_string())
        .expect("apply repair")
        .expect("changed");
    history.record(sp);
    assert!(!doc.has_syntax_errors());
    assert!(history.is_dirty());

    let sp2 = rename_node_key(&mut doc, 1, "alpha").expect("rename after repair");
    history.record(sp2);
    assert_eq!(doc.raw_text(), r#"{"alpha": 1}"#);
    assert!(doc.diagnostics.is_empty());

    history.apply_undo(&mut doc).expect("undo rename");
    assert_eq!(doc.raw_text(), r#"{"a": 1}"#);
}

#[test]
fn test_jsonl_multibyte_edit_delete_and_undo_roundtrip() {
    let mut doc = IndexedDocument::from_bytes(
        "{\"msg\":\"héllo\"}\r\n{\"msg\":\"🌍\"}\r\n".as_bytes(),
        "log.ndjson",
        true,
    );
    let mut history = UndoHistory::new();

    let sp1 = edit_jsonl_line(&mut doc, 1, "{\n  \"msg\": \"🚀 updated\"\n}").expect("edit line");
    history.record(sp1);
    assert_eq!(doc.lines.len(), 2);
    assert_eq!(doc.line_slice(1), Some("{\"msg\":\"🚀 updated\"}"));

    let sp2 = delete_jsonl_line(&mut doc, 0).expect("delete line 0");
    history.record(sp2);
    assert_eq!(doc.lines.len(), 1);

    history.apply_undo(&mut doc).expect("undo delete");
    assert_eq!(doc.lines.len(), 2);
    history.apply_undo(&mut doc).expect("undo edit");
    assert!(!history.is_dirty());
    assert_eq!(doc.line_slice(1), Some("{\"msg\":\"🌍\"}"));
}

#[test]
fn test_stale_doc_version_rejected_for_raw_sync_and_dialog_guard() {
    let mut asm = RawSyncAssembler::begin(2, 1, 2, 1).expect("begin");
    assert!(asm.push_chunk(1, 1, 0, "{}").is_err());
    asm.push_chunk(2, 1, 0, "{}").expect("push");
    assert!(asm.commit(3, 1).is_err());

    let mut guard = PendingDialogGuard::new();
    let id = guard.alloc_id();
    guard.set(id, 5, 0, "unsaved");
    assert_eq!(guard.take_matching(id, 4, 0, |_| true), None);
    assert!(!guard.is_active());
}

#[test]
fn test_open_format_skips_large_hostile_and_jsonl_fixtures() {
    use caeljson::config::JsonFormatMode;

    let mut large = IndexedDocument::open_file(&fixture_path("large-50mb.json")).expect("large");
    let before_len = large.file_size;
    large.apply_open_format(JsonFormatMode::Pretty, 2);
    assert_eq!(large.file_size, before_len);

    let mut deep =
        IndexedDocument::open_file(&fixture_path("hostile/deep-nesting.json")).expect("deep");
    let deep_len = deep.file_size;
    deep.apply_open_format(JsonFormatMode::Pretty, 2);
    assert_eq!(deep.file_size, deep_len);

    let mut invalid =
        IndexedDocument::open_file(&fixture_path("hostile/malformed-and-invalid-utf8.json"))
            .expect("invalid");
    let inv_len = invalid.file_size;
    invalid.apply_open_format(JsonFormatMode::Pretty, 2);
    assert_eq!(invalid.file_size, inv_len);

    let mut jsonl = IndexedDocument::open_file(&fixture_path("stream-100k.jsonl")).expect("jsonl");
    let jl_len = jsonl.file_size;
    jsonl.apply_open_format(JsonFormatMode::Pretty, 2);
    assert_eq!(jsonl.file_size, jl_len);
}
