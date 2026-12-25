use cael_core::themes;
use cael_core::util::contains_bidi_control;
use cael_shell::csp::generate_nonce;
use caeljson::config::AppConfig;
use caeljson::engine::{DocMode, IndexedDocument, LineEndingKind};
use caeljson::html::{build_boot_payload, render_shell_html};
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;

fn fixture_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("generated")
        .join(rel)
}

#[test]
fn test_fixture_large_50mb_json() {
    let path = fixture_path("large-50mb.json");
    let doc = IndexedDocument::open_file(&path).expect("open large-50mb.json");
    assert_eq!(doc.mode, DocMode::Json);
    assert!(doc.file_size >= 52_428_800);
    assert!(
        doc.diagnostics.is_empty(),
        "unexpected diags: {:?}",
        doc.diagnostics
    );
    assert!(!doc.depth_capped);

    let slice = doc.visible_slice(0, 20);
    assert!(!slice.is_empty());
    assert_eq!(slice[0].key_label, "$");

    // Expand `records` array (node 3) and inspect first record's JSONPath
    let records_id = doc
        .nodes
        .iter()
        .position(|n| doc.node_json_path(n.id as usize) == "$.records[0].service")
        .expect("find $.records[0].service");
    assert_eq!(doc.node_json_path(records_id), "$.records[0].service");

    let gen = AtomicU64::new(1);
    let res = doc.search(1, "Synthetic event record #0", &gen);
    assert!(!res.cancelled);
    assert!(res.total_matches >= 1);
    assert!(!res.hits.is_empty());
}

#[test]
fn test_fixture_stream_100k_jsonl() {
    let path = fixture_path("stream-100k.jsonl");
    let doc = IndexedDocument::open_file(&path).expect("open stream-100k.jsonl");
    assert_eq!(doc.mode, DocMode::Jsonl);
    assert_eq!(doc.lines.len(), 100_000);
    assert!(doc.diagnostics.is_empty());

    let first = doc.visible_slice(0, 1);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].id, 0);
    assert!(first[0].value_preview.contains("\"seq\":0"));

    let last = doc.visible_slice(99_999, 1);
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].id, 99_999);
    assert!(last[0].value_preview.contains("\"seq\":99999"));

    let insp = doc.inspect_item(99_999, 2).expect("inspect last line");
    assert_eq!(insp.json_path, "$[99999]");
    assert!(insp.preview.contains("stream-entry-99999"));
}

#[test]
fn test_fixture_hostile_deep_nesting() {
    let path = fixture_path("hostile/deep-nesting.json");
    let doc = IndexedDocument::open_file(&path).expect("open deep-nesting.json");
    assert!(doc.depth_capped);
    assert!(
        doc.max_depth_seen >= 5000,
        "expected max_depth_seen >= 5000, got {}",
        doc.max_depth_seen
    );
    assert!(doc.nodes.iter().any(|n| n.is_opaque_capped));
    assert!(doc.diagnostics.iter().any(|d| d.severity == "warning"));
}

#[test]
fn test_fixture_hostile_bidi_spoof() {
    let path = fixture_path("hostile/bidi-spoof.json");
    let doc = IndexedDocument::open_file(&path).expect("open bidi-spoof.json");
    assert!(doc.has_bidi_controls);

    let rows = doc.visible_slice(0, 50);
    assert!(!rows.is_empty());
    for row in &rows {
        assert!(
            !contains_bidi_control(&row.key_label),
            "BiDi leaked in key_label: {:?}",
            row.key_label
        );
        assert!(
            !contains_bidi_control(&row.value_preview),
            "BiDi leaked in value_preview: {:?}",
            row.value_preview
        );
    }
    for diag in &doc.diagnostics {
        assert!(!contains_bidi_control(&diag.message));
    }

    // Raw text still retains the escaped/original data safely for inspection
    let full = doc.format_node_value(0, false).unwrap();
    assert!(full.contains("bidi-spoof"));
}

#[test]
fn test_fixture_hostile_script_breakout() {
    let path = fixture_path("hostile/script-breakout.json");
    let doc = IndexedDocument::open_file(&path).expect("open script-breakout.json");
    assert!(doc.diagnostics.is_empty());

    let raw_val = doc.format_node_value(0, false).unwrap();
    assert!(raw_val.contains("</script>"));

    let cfg = AppConfig::default();
    let boot = build_boot_payload(
        &cfg,
        true,
        themes::list_themes_with_dir(path.parent().unwrap()),
        false,
        Some(&raw_val),
    );
    let html = render_shell_html(&cfg, &boot, "", "");
    let head = html.split("</head>").next().unwrap();
    assert!(!head.contains("</script><script>alert(1)</script>"));
    assert!(!head.contains("</style><img"));
    assert!(!head.contains('\u{2028}'));
    assert!(!head.contains('\u{2029}'));
    assert!(head.contains(r"\u003c/script\u003e"));
}

#[test]
fn test_fixture_hostile_crlf_bom() {
    let path = fixture_path("hostile/crlf-bom.json");
    let doc = IndexedDocument::open_file(&path).expect("open crlf-bom.json");
    assert!(doc.has_bom);
    assert_eq!(doc.line_ending, LineEndingKind::CrLf);
    assert!(doc.diagnostics.is_empty());
    assert!(doc.nodes.len() >= 6);
}

#[test]
fn test_fixture_hostile_malformed_and_invalid_utf8() {
    let path = fixture_path("hostile/malformed-and-invalid-utf8.json");
    let doc = IndexedDocument::open_file(&path).expect("open malformed-and-invalid-utf8.json");
    assert!(doc.had_invalid_utf8);
    assert!(
        !doc.diagnostics.is_empty(),
        "expected structured warning/error diagnostics"
    );
    assert!(doc.diagnostics.iter().any(|d| d.severity == "warning"));
    assert!(doc.diagnostics.iter().any(|d| d.severity == "error"));
    // Must not panic when slicing or inspecting partial nodes
    let _ = doc.visible_slice(0, 50);
    if !doc.nodes.is_empty() {
        let _ = doc.inspect_item(0, 2);
    }
}

#[test]
fn test_app_css_zero_hardcoded_hex_colors() {
    let css = include_str!("../assets/app.css");
    let mut no_comments = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        no_comments.push_str(&rest[..start]);
        if let Some(end) = rest[start + 2..].find("*/") {
            rest = &rest[start + 2 + end + 2..];
        } else {
            rest = "";
            break;
        }
    }
    no_comments.push_str(rest);

    let bytes = no_comments.as_bytes();
    let mut brace_depth = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                brace_depth += 1;
                i += 1;
            }
            b'}' => {
                brace_depth = brace_depth.saturating_sub(1);
                i += 1;
            }
            b'#' if brace_depth > 0 => {
                let mut hex_len = 0usize;
                while i + 1 + hex_len < bytes.len() && bytes[i + 1 + hex_len].is_ascii_hexdigit() {
                    hex_len += 1;
                }
                let next_is_ident = i + 1 + hex_len < bytes.len()
                    && (bytes[i + 1 + hex_len].is_ascii_alphanumeric()
                        || bytes[i + 1 + hex_len] == b'-'
                        || bytes[i + 1 + hex_len] == b'_');
                if (3..=8).contains(&hex_len) && !next_is_ident {
                    let slice_before = &no_comments[..i];
                    let last_delim = slice_before.rfind(['{', ';', '}']).unwrap_or(0);
                    if slice_before[last_delim..].contains(':') {
                        panic!(
                            "Hardcoded hex color found in app.css: {}",
                            &no_comments[i..i + 1 + hex_len]
                        );
                    }
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
}

#[test]
fn test_csp_nonce_generation_in_rendered_html() {
    let cfg = AppConfig::default();
    let boot = build_boot_payload(&cfg, false, Vec::new(), false, None);
    let h1 = render_shell_html(&cfg, &boot, "", "");
    let h2 = render_shell_html(&cfg, &boot, "", "");
    assert!(h1.contains("script-src 'nonce-"));
    assert!(h1.contains("default-src 'none';"));
    assert_ne!(h1, h2, "each render must use a fresh 128-bit CSP nonce");
    let n1 = generate_nonce();
    let n2 = generate_nonce();
    assert_ne!(n1, n2);
    assert!(n1.len() >= 20);
}
