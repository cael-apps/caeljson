#!/usr/bin/env python3
"""Tier 2 Playwright UI conformance harness for CaelJSON."""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts" / "ci"))

import cael_ui_conformance as conf  # noqa: E402


def emit_shell(out_dir: Path) -> None:
    env = dict(os.environ)
    empty_cfg = out_dir.parent / f"{out_dir.name}-cfg"
    empty_cfg.mkdir(parents=True, exist_ok=True)
    env["APPDATA"] = str(empty_cfg)
    env["XDG_CONFIG_HOME"] = str(empty_cfg)
    subprocess.run(
        ["cargo", "run", "--quiet", "--example", "emit_ui_shell", "--", str(out_dir)],
        cwd=str(ROOT),
        env=env,
        check=True,
    )


def run_suite(shell_dir: Path) -> int:
    all_locales = json.loads((shell_dir / "all_locales.json").read_text(encoding="utf-8"))
    themes = json.loads((shell_dir / "themes.json").read_text(encoding="utf-8"))
    fixtures = json.loads((shell_dir / "fixtures.json").read_text(encoding="utf-8"))
    mock_js = (ROOT / "ui-test" / "mock.js").read_text(encoding="utf-8")

    init_data = (
        "window.__MOCK_LOCALES = " + json.dumps(all_locales, ensure_ascii=False) + ";\n"
        + "window.__MOCK_THEMES = " + json.dumps(themes, ensure_ascii=False) + ";\n"
        + "window.__MOCK_FIXTURE = " + json.dumps(fixtures, ensure_ascii=False) + ";\n"
    )

    with conf.LocalAssetServer(shell_dir) as srv:
        with conf.UiConformanceSession(
            "caeljson",
            srv.base_url,
            viewport=(1280, 800),
            init_scripts=[init_data, mock_js],
        ) as sess:
            page = sess.page
            page.goto(f"{srv.base_url}/")
            sess.wait_js(page, "() => Boolean(window.CaelUI && window.CaelI18n && window.CaelJsonApp && window.__MOCK)")

            sess.step("boot empty state under strict CSP and verify Atkinson fonts")
            assert page.locator("#empty-state").is_visible()
            assert page.locator("#view-split").evaluate("el => el.classList.contains('hidden')")
            conf.assert_atkinson_fonts_loaded(page, ui_selector="#toolbar", expect_mono=False)
            conf.assert_no_raw_i18n_leaks(page, extra_prefixes=("caeljson",))

            sess.step("load JSON document, virtualized tree render, auto-inspect")
            page.evaluate("() => window.__MOCK.loadDocument()")
            sess.wait_js(page, "() => !document.getElementById('view-split').classList.contains('hidden')")
            assert page.locator("#viewport-rows .cj-row").count() >= 5
            sess.wait_js(page, "() => !document.getElementById('inspector-content').classList.contains('hidden')")
            conf.assert_atkinson_fonts_loaded(page, ui_selector="#toolbar", mono_selector="#insp-preview", expect_mono=True)
            conf.assert_standard_toolbar(page, expect_standard_actions=True, expect_zoom=True, expect_save_absent=True)

            sess.step("expand tree, switch to Split/Raw mode, stream raw text, diagnostics")
            page.click("#btn-expand-all")
            sess.wait_js(page, "() => document.querySelectorAll('#viewport-rows .cj-row').length >= 8")
            page.click("#btn-mode-split")
            sess.wait_js(page, "() => Boolean(document.getElementById('raw-editor'))")
            sess.wait_js(page, "() => document.getElementById('raw-editor').value.includes('12345.67')")
            page.evaluate(
                "() => window.CaelJsonApp.onRawDiagnostics({ doc_version: 1, edit_seq: 0, diagnostics: [{ severity: 'error', message: 'Syntax error', byte_offset: 10, line: 2, column: 3 }] })"
            )
            sess.wait_js(page, "() => document.getElementById('raw-diag-bar').classList.contains('has-error')")

            sess.step("RTL (ar/fa/ur) chrome + LTR structured panes + unlocalized RFC 8259 literals")
            page.keyboard.press("Control+,")
            sess.wait_js(page, "() => !document.getElementById('prefs-modal').classList.contains('hidden')")
            conf.assert_prefs_categories_sorted(page)
            page.click('[data-prefs-tab="language"]')
            sess.wait_js(page, "() => Boolean(document.getElementById('pref-language-select'))")
            conf.assert_66_locale_selector(page)
            page.locator("#pref-language-select").focus()
            page.select_option("#pref-language-select", "ar")
            sess.wait_js(page, "() => document.documentElement.lang === 'ar' && document.documentElement.dir === 'rtl'")
            assert page.evaluate("() => document.activeElement && document.activeElement.id === 'pref-language-select'")
            conf.assert_prefs_categories_sorted(page)
            conf.assert_66_locale_selector(page)
            conf.assert_rtl_chrome_and_ltr_isolates(
                page,
                ltr_selectors=["#view-split", "#viewport", "#raw-editor", "#insp-key", "#insp-path", "#insp-preview"],
                expected_lang="ar",
            )
            page.select_option("#pref-language-select", "ur")
            sess.wait_js(page, "() => document.documentElement.lang === 'ur' && document.documentElement.dir === 'rtl'")
            conf.assert_rtl_chrome_and_ltr_isolates(
                page,
                ltr_selectors=["#view-split", "#viewport", "#raw-editor", "#insp-key", "#insp-path", "#insp-preview"],
                expected_lang="ur",
            )
            page.select_option("#pref-language-select", "ar")
            sess.wait_js(page, "() => document.documentElement.lang === 'ar' && document.documentElement.dir === 'rtl'")
            assert page.locator("#raw-diag-bar").get_attribute("dir") == "rtl"
            chev_transform = page.evaluate(
                "() => { const el = document.querySelector('.cj-viewport .cael-icon-directional'); return el ? getComputedStyle(el).transform : 'none'; }"
            )
            assert chev_transform == "none", f"tree chevron flipped in RTL: {chev_transform}"
            # Verify RFC 8259 literals remain unlocalized in Arabic.
            assert page.locator(".cj-val-bool", has_text="true").count() >= 1
            assert page.locator(".cj-val-bool", has_text="false").count() >= 1
            assert page.locator(".cj-val-null", has_text="null").count() >= 1
            assert page.locator(".cj-val-number", has_text="12345.67").count() >= 1

            def switch_locale(code: str) -> None:
                page.select_option("#pref-language-select", code)
                sess.wait_js(page, "(c) => document.documentElement.lang === c", arg=code)

            conf.assert_cldr_plurals(page, "caeljson.count.nodes", switch_locale)
            switch_locale("de-CH")
            conf.assert_prefs_categories_sorted(page)
            conf.assert_66_locale_selector(page)
            conf.assert_de_ch_zero_eszett(page, all_locales["de-CH"]["strings"])
            switch_locale("en-GB")
            assert page.evaluate("() => window.CaelI18n.t('caeljson.prefs.color_theme')") == "Colour Theme"
            page.select_option("#pref-language-select", "system")
            sess.wait_js(page, "() => document.documentElement.lang === 'en-US' && document.documentElement.dir === 'ltr'")

            sess.step("12 themes, onThemesReloaded regression test, BiDi warnings, fonts, forced-colors/reduced-motion")
            page.click('[data-prefs-tab="appearance"]')
            conf.assert_12_themes_and_localized_names(page, "#pref-color-theme", expect_localized_default_diff=False)
            page.evaluate("""() => {
                window.__MOCK.themeWarnings = [{ file: 'shared/bad\\u202E.css', message: 'Skipped.' }];
            }""")
            # Regression check for caeljson/assets/app.js onThemesReloaded undeclared UI bug!
            page.click("#btn-themes-reload")
            sess.wait_js(page, "() => document.getElementById('pref-themes-warnings').innerText.includes('shared/bad.css')")
            conf.assert_no_bidi_override_leaks(page)
            page.select_option("#pref-color-theme", "nord")
            sess.wait_js(page, "() => window.__MOCK.calls.some(c => c.action === 'set_color_theme' && c.id === 'nord')")
            sess.wait_js(page, "() => Array.from(document.querySelectorAll('#pref-ui-font option')).some(o => o.value === 'Arial')")
            page.select_option("#pref-ui-font", "Arial")
            sess.wait_js(page, "() => document.documentElement.style.getPropertyValue('--ui-font').includes('Arial')")
            page.select_option("#pref-ui-font", "default")
            sess.wait_js(page, "() => document.documentElement.style.getPropertyValue('--ui-font') === ''")
            conf.assert_forced_colors_and_reduced_motion(page)
            page.keyboard.press("Escape")
            sess.wait_js(page, "() => document.getElementById('prefs-modal').classList.contains('hidden')")

            sess.step("localized search bar, inspector toggle, zoom, conflict banner")
            page.keyboard.press("Control+f")
            sess.wait_js(page, "() => !document.getElementById('find-bar').classList.contains('hidden')")
            page.fill("#find-input", "alpha")
            sess.wait_js(page, "() => (document.getElementById('find-count').textContent || '').includes('25')")
            page.keyboard.press("Escape")
            page.click("#btn-zoom-in")
            sess.wait_js(page, "() => document.documentElement.style.getPropertyValue('--zoom-scale') === '1.1'")
            page.evaluate("() => window.CaelJsonApp.onExternalConflict({ doc_version: 1, file_name: 'demo.json' })")
            sess.wait_js(page, "() => !document.getElementById('conflict-banner').classList.contains('hidden')")
            page.evaluate("() => window.CaelJsonApp.onConflictCleared({})")
            sess.wait_js(page, "() => document.getElementById('conflict-banner').classList.contains('hidden')")

            sess.step("About modal (v0.6.0) and Command Palette focus trap")
            page.click("#btn-menu-about")
            sess.wait_js(page, "() => !document.getElementById('about-modal').classList.contains('hidden')")
            assert "0.6.0" in page.locator("#about-modal").inner_text()
            page.keyboard.press("Escape")
            sess.wait_js(page, "() => document.getElementById('about-modal').classList.contains('hidden')")

            page.locator("#btn-menu-commands").focus()
            page.keyboard.press("Control+k")
            sess.wait_js(page, "() => !document.getElementById('palette-modal').classList.contains('hidden')")
            page.fill("#palette-input", "@dracula")
            assert "Dracula" in page.locator(".palette-item").first.inner_text()
            conf.assert_modal_a11y_and_focus_trap(
                page,
                "#palette-modal",
                "#workspace",
                trigger_selector="#btn-menu-commands",
                expected_role="dialog",
                press_escape_to_close=True,
            )

            conf.assert_no_raw_i18n_leaks(page, extra_prefixes=("caeljson",))
            conf.assert_no_bidi_override_leaks(page)
            conf.assert_zero_errors(sess, page)

    print("CAELJSON TIER 2 UI CHECKS PASSED", flush=True)
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--shell-dir", type=Path, default=None)
    args = ap.parse_args()
    if args.shell_dir is not None:
        return run_suite(args.shell_dir)
    with tempfile.TemporaryDirectory(prefix="caeljson-ui-shell-") as td:
        out = Path(td)
        emit_shell(out)
        return run_suite(out)


if __name__ == "__main__":
    sys.exit(main())
