use cael_core::fonts::UserFontsPayload;
use cael_core::i18n::{build_boot_payload, build_localizer, BUILTIN_COMMON_LOCALES};
use cael_core::themes::{ThemeInfo, BUILTIN_THEMES};
use cael_ui::get_asset;
use caeljson::config::AppConfig;
use caeljson::engine::IndexedDocument;
use caeljson::html::{build_boot_payload as build_html_boot, render_shell_html};
use caeljson::i18n::BUILTIN_APP_LOCALES;
use caeljson::APP_META;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out_dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .ok_or("usage: emit_ui_shell <out_dir>")?,
    );
    fs::create_dir_all(out_dir.join("cael").join("fonts"))?;

    let empty = BTreeMap::new();
    let cfg = AppConfig::default();
    let user_fonts = UserFontsPayload::default();

    let en_loc = build_localizer(
        "en-US",
        "en-US",
        BUILTIN_APP_LOCALES,
        BUILTIN_COMMON_LOCALES,
        &empty,
        &empty,
    )
    .0;
    let en_i18n = build_boot_payload(
        &APP_META,
        "system",
        "en-US",
        BUILTIN_APP_LOCALES,
        BUILTIN_COMMON_LOCALES,
        &empty,
        &empty,
        Vec::new(),
    );

    let themes_meta: Vec<ThemeInfo> = BUILTIN_THEMES
        .iter()
        .map(|(id, name, _)| ThemeInfo {
            id: (*id).to_string(),
            name: (*name).to_string(),
            is_user: false,
        })
        .collect();
    let default_css = BUILTIN_THEMES
        .iter()
        .find(|(id, _, _)| *id == "default")
        .map(|(_, _, css)| *css)
        .unwrap_or("");

    let boot = build_html_boot(
        &cfg,
        false,
        themes_meta,
        Vec::new(),
        false,
        None,
        &en_loc,
        en_i18n,
        &user_fonts,
    );
    let html = render_shell_html(&cfg, &boot, default_css, "", &en_loc);
    fs::write(out_dir.join("index.html"), html)?;

    for path in [
        "/cael/base-tokens.css",
        "/cael/fonts.css",
        "/cael/chrome.css",
        "/cael/chrome.js",
        "/cael/i18n.js",
        "/cael/fonts/AtkinsonHyperlegibleNext-Variable.woff2",
        "/cael/fonts/AtkinsonHyperlegibleNext-Italic-Variable.woff2",
        "/cael/fonts/AtkinsonHyperlegibleMono-Variable.woff2",
        "/cael/fonts/AtkinsonHyperlegibleMono-Italic-Variable.woff2",
        "/cael/fonts/OFL.txt",
    ] {
        let asset = get_asset(path).ok_or_else(|| format!("missing asset {path}"))?;
        fs::write(out_dir.join(path.trim_start_matches('/')), asset.bytes)?;
    }

    fs::write(out_dir.join("app.css"), include_str!("../assets/app.css"))?;
    fs::write(out_dir.join("app.js"), include_str!("../assets/app.js"))?;
    fs::write(
        out_dir.join("icon-128.png"),
        include_bytes!("../assets/icon-128.png"),
    )?;

    let themes_json: Vec<serde_json::Value> = BUILTIN_THEMES
        .iter()
        .map(|(id, name, css)| {
            serde_json::json!({
                "id": id,
                "name": name,
                "is_user": false,
                "css": css,
            })
        })
        .collect();
    fs::write(
        out_dir.join("themes.json"),
        serde_json::to_vec(&themes_json)?,
    )?;

    let mut all_locales = serde_json::Map::new();
    for entry in BUILTIN_APP_LOCALES {
        let payload = build_boot_payload(
            &APP_META,
            entry.code,
            "en-US",
            BUILTIN_APP_LOCALES,
            BUILTIN_COMMON_LOCALES,
            &empty,
            &empty,
            Vec::new(),
        );
        all_locales.insert(entry.code.to_string(), serde_json::to_value(payload)?);
    }
    fs::write(
        out_dir.join("all_locales.json"),
        serde_json::to_vec(&all_locales)?,
    )?;

    let sample_json = br#"{
  "name": "CaelJSON Demo",
  "amount": 12345.67,
  "enabled": true,
  "deprecated": false,
  "empty": null,
  "meta": {
    "greeting": "hello",
    "items": ["alpha", "beta", "gamma"]
  }
}"#;
    let mut doc = IndexedDocument::from_bytes(sample_json, "demo.json", false);
    doc.expand_shallow(1);
    let summary = doc.summary();
    let rows = doc.visible_slice(0, 200);
    let raw_text = doc.raw_text().to_string();

    let mut inspections = serde_json::Map::new();
    for r in &rows {
        if let Some(insp) = doc.inspect_item(r.id, 2) {
            inspections.insert(r.id.to_string(), serde_json::to_value(insp)?);
        }
    }

    let cancel = AtomicU64::new(1);
    let search_result = doc.search(1, "alpha", &cancel);

    let mut expanded_doc = IndexedDocument::from_bytes(sample_json, "demo.json", false);
    expanded_doc.expand_shallow(4);
    let expanded_rows = expanded_doc.visible_slice(0, 200);
    let expanded_summary = expanded_doc.summary();
    for r in &expanded_rows {
        if let Some(insp) = expanded_doc.inspect_item(r.id, 2) {
            inspections.insert(r.id.to_string(), serde_json::to_value(insp)?);
        }
    }

    let fixtures = serde_json::json!({
        "summary": summary,
        "rows": rows,
        "expanded_summary": expanded_summary,
        "expanded_rows": expanded_rows,
        "inspections": inspections,
        "raw_text": raw_text,
        "search_result": search_result,
    });
    fs::write(
        out_dir.join("fixtures.json"),
        serde_json::to_vec(&fixtures)?,
    )?;

    Ok(())
}
