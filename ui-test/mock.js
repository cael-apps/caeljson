(() => {
  "use strict";

  const ALL_LOCALES = window.__MOCK_LOCALES || {};
  const THEMES = Array.isArray(window.__MOCK_THEMES) ? window.__MOCK_THEMES : [];
  const FIXTURE = window.__MOCK_FIXTURE || {};

  const M = {
    calls: [],
    docVersion: 1,
    expanded: false,
    config: {
      theme_mode: "system",
      color_theme: "default",
      accent_light: "default",
      accent_dark: "default",
      ui_font: "default",
      mono_font: "default",
      boost_contrast: false,
      backdrop_blur: false,
      match_titlebar_color: true,
      mica_backdrop: false,
      always_on_top: false,
      gpu_acceleration: false,
      show_memory_metrics: false,
      show_inspector: true,
      font_size: 13,
      zoom_percent: 100,
      indent_size: 2,
      open_format: "preserve",
      save_format: "preserve",
      language: "system",
    },
    themes: THEMES.map((t) => ({ id: t.id, name: t.name, is_user: Boolean(t.is_user) })),
    themeWarnings: [],
    systemFonts: { all: ["Arial", "Georgia", "Segoe UI"], monospace: ["Consolas", "Courier New"] },
    userFonts: { generation: 1, families: [], faces: [], warnings: [] },
    systemDark: false,
  };
  window.__MOCK = M;

  function themeCssFor(id) {
    const found = THEMES.find((t) => t.id === id) || THEMES[0];
    const base = found && typeof found.css === "string" ? found.css : "";
    const accent = window.CaelUI?.renderAccentOverrideCss?.(
      M.config.accent_light,
      M.config.accent_dark,
    );
    return accent ? `${base}\n/* accent overrides */\n${accent}` : base;
  }

  function effectiveTheme() {
    if (M.config.theme_mode === "dark") return "dark";
    if (M.config.theme_mode === "light") return "light";
    return M.systemDark ? "dark" : "light";
  }

  function emitTheme() {
    setTimeout(() => {
      window.CaelJsonApp?.onThemeUpdated?.({
        ...M.config,
        effective_theme: effectiveTheme(),
        theme_css: themeCssFor(M.config.color_theme),
        is_registered: false,
      });
    }, 0);
  }

  function localePayloadFor(lang) {
    const code = !lang || lang === "system" ? "en-US" : lang;
    const base = ALL_LOCALES[code] || ALL_LOCALES["en-US"];
    if (!base) return null;
    return { ...base, config_language: lang || "system" };
  }

  M.loadDocument = () => {
    M.expanded = false;
    window.CaelJsonApp?.onDocumentLoaded?.({
      doc_version: M.docVersion,
      edit_gen: 1,
      summary: FIXTURE.summary,
      offset: 0,
      rows: FIXTURE.rows,
      recent_files: [],
    });
  };

  window.ipc = {
    postMessage: (raw) => {
      let msg = null;
      try {
        msg = JSON.parse(raw);
      } catch (_err) {
        return;
      }
      if (!msg || typeof msg.action !== "string") return;
      M.calls.push(msg);

      switch (msg.action) {
        case "inspect_item": {
          const insp = (FIXTURE.inspections || {})[String(msg.item_id)];
          if (insp) {
            setTimeout(() => {
              window.CaelJsonApp?.onInspect?.({ doc_version: M.docVersion, ...insp });
            }, 0);
          }
          break;
        }
        case "toggle_expand":
        case "expand_shallow": {
          M.expanded = true;
          const rows = FIXTURE.expanded_rows || FIXTURE.rows || [];
          setTimeout(() => {
            window.CaelJsonApp?.onSlice?.({
              doc_version: M.docVersion,
              offset: 0,
              visible_count: rows.length,
              rows,
            });
          }, 0);
          break;
        }
        case "collapse_all": {
          M.expanded = false;
          const rows = FIXTURE.rows || [];
          setTimeout(() => {
            window.CaelJsonApp?.onSlice?.({
              doc_version: M.docVersion,
              offset: 0,
              visible_count: rows.length,
              rows,
            });
          }, 0);
          break;
        }
        case "get_slice": {
          const rows = M.expanded ? FIXTURE.expanded_rows || FIXTURE.rows : FIXTURE.rows;
          setTimeout(() => {
            window.CaelJsonApp?.onSlice?.({
              doc_version: M.docVersion,
              offset: 0,
              visible_count: (rows || []).length,
              rows: rows || [],
            });
          }, 0);
          break;
        }
        case "request_raw_text": {
          const text = String(FIXTURE.raw_text || "{}");
          setTimeout(() => {
            window.CaelJsonApp?.onRawBegin?.({
              doc_version: M.docVersion,
              edit_gen: 1,
              total_bytes: text.length,
            });
            window.CaelJsonApp?.onRawChunk?.({
              doc_version: M.docVersion,
              edit_gen: 1,
              data: text,
            });
            window.CaelJsonApp?.onRawEnd?.({ doc_version: M.docVersion, edit_gen: 1 });
          }, 0);
          break;
        }
        case "search": {
          const base = FIXTURE.search_result || { hits: [] };
          setTimeout(() => {
            window.CaelJsonApp?.onSearchResult?.({
              doc_version: msg.doc_version,
              query_id: msg.query_id,
              query: msg.query,
              cancelled: false,
              total_matches: Math.max(25, (base.hits || []).length),
              count_capped: true,
              hits_truncated: false,
              hits: base.hits || [],
            });
          }, 0);
          break;
        }
        case "set_language": {
          M.config.language = msg.language || "system";
          const i18n = localePayloadFor(M.config.language);
          if (i18n) {
            setTimeout(() => {
              window.CaelJsonApp?.onI18nUpdated?.(i18n);
            }, 0);
          }
          break;
        }
        case "set_theme_mode": {
          M.config.theme_mode = msg.mode || "system";
          emitTheme();
          break;
        }
        case "cycle_theme_mode": {
          M.config.theme_mode =
            M.config.theme_mode === "system"
              ? "light"
              : M.config.theme_mode === "light"
                ? "dark"
                : "system";
          emitTheme();
          break;
        }
        case "set_color_theme": {
          M.config.color_theme = msg.id || "default";
          emitTheme();
          break;
        }
        case "set_pref": {
          M.config[msg.key] = msg.value;
          emitTheme();
          break;
        }
        case "reload_themes": {
          setTimeout(() => {
            window.CaelJsonApp?.onThemesReloaded?.({
              themes: M.themes.map((t) => ({ ...t })),
              theme_warnings: M.themeWarnings.map((w) => ({ ...w })),
              accent_light: M.config.accent_light,
              accent_dark: M.config.accent_dark,
              theme_css: themeCssFor(M.config.color_theme),
            });
          }, 0);
          break;
        }
        case "list_fonts": {
          setTimeout(() => {
            window.CaelJsonApp?.onFontsListed?.(M.systemFonts);
          }, 0);
          break;
        }
        case "reload_fonts": {
          setTimeout(() => {
            window.CaelJsonApp?.onUserFontsUpdated?.(M.userFonts);
          }, 0);
          break;
        }
        case "check_updates": {
          setTimeout(() => {
            window.CaelJsonApp?.onUpdateResult?.({
              status: "up_to_date",
              message: "You are up to date (v0.5.0).",
              retry_after_secs: 30,
            });
          }, 0);
          break;
        }
        default:
          break;
      }
    },
  };
})();
