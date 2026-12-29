(() => {
  "use strict";

  const BASE_ROW_HEIGHT = 26;
  const OVERSCAN_ROWS = 18;
  const SLICE_LIMIT = 180;
  const MAX_RAW_TEXTAREA_BYTES = 2 * 1024 * 1024;
  const MAX_RAW_FAST_BYTES = 64 * 1024;
  const MAX_RAW_CHUNK_BYTES = 52 * 1024;
  const MAX_IPC_JSON_LEN = 120 * 1024;
  const MAX_RAW_SYNC_CHUNKS = 256;
  const MIN_ZOOM_PERCENT = 50;
  const MAX_ZOOM_PERCENT = 250;
  const ZOOM_STEP = 10;
  const textEncoder = typeof TextEncoder === "function" ? new TextEncoder() : null;

  const boot = {
    accent_light: "default",
    accent_dark: "default",
    ...(window.__BOOT__ || {}),
  };
  const I18n = window.CaelI18n;

  function formatNumber(n, opts) {
    if (I18n && typeof I18n.formatNumber === "function") {
      return I18n.formatNumber(n, opts);
    }
    const num = Number(n);
    return Number.isFinite(num) ? String(num) : "";
  }

  function tStr(key, fallback, vars) {
    if (I18n && typeof I18n.t === "function") {
      const res = I18n.t(key, vars);
      if (res !== key) return res;
    }
    if (typeof fallback === "string") {
      if (vars && typeof vars === "object") {
        return fallback.replace(/\{([A-Za-z0-9_]+)\}/g, (match, name) => {
          if (!Object.hasOwn(vars, name)) return match;
          const val = vars[name];
          if (name === "count" && typeof val === "number" && Number.isFinite(val)) {
            return formatNumber(val);
          }
          return val === null || val === undefined ? "" : String(val);
        });
      }
      return fallback;
    }
    return key;
  }

  function getActiveDir() {
    if (I18n && typeof I18n.getDir === "function") {
      return I18n.getDir() === "rtl" ? "rtl" : "ltr";
    }
    return boot.i18n?.dir === "rtl" ? "rtl" : "ltr";
  }

  function makeLtrBdi(text, extraClass = "") {
    const bdi = document.createElement("bdi");
    bdi.className = extraClass ? `${extraClass} cael-ltr-isolate` : "cael-ltr-isolate";
    bdi.textContent = String(text ?? "");
    return bdi;
  }

  function appendTextWithLtrExtIsolates(parent, text) {
    const str = String(text || "");
    const re = /(\.[A-Za-z0-9]+)/g;
    let lastIdx = 0;
    let match = re.exec(str);
    while (match !== null) {
      if (match.index > lastIdx) {
        parent.appendChild(document.createTextNode(str.slice(lastIdx, match.index)));
      }
      parent.appendChild(makeLtrBdi(match[0]));
      lastIdx = match.index + match[0].length;
      match = re.exec(str);
    }
    if (lastIdx < str.length) {
      parent.appendChild(document.createTextNode(str.slice(lastIdx)));
    }
  }

  if (I18n && typeof I18n.init === "function") {
    I18n.init(boot.i18n);
  }

  const state = {
    boot,
    docVersion: 0,
    editGen: 0,
    summary: null,
    rows: [],
    sliceOffset: 0,
    selectedItemId: null,
    selectedRowIdx: -1,
    currentInspect: null,
    viewMode: "tree",
    rawMounted: false,
    rawEditSeq: 0,
    rawDirtyLocal: false,
    rawMarkSent: false,
    rawDebounceTimer: 0,
    rawIncomingChunks: null,
    rawLoadedEditGen: -1,
    rawFirstError: null,
    rawLastDiagnostics: [],
    rawDiagHasEditError: false,
    rawEditErrorText: "",
    progressActive: false,
    progressKind: "working",
    progressArg: "",
    conflictFileName: "",
    searchQueryId: 0,
    searchHits: [],
    searchHitIdx: -1,
    searchTotal: 0,
    searchCountCapped: false,
    searchTimer: 0,
    scrollRaf: 0,
    scrollEndTimer: 0,
    lastSliceReqOffset: -1,
    memoryTimer: 0,
    lastMemoryMetrics: null,
    lastMetricsText: "",
    lastMetricsTitle: "",
    inspectVersion: 0,
    inlineEdit: null,
    pendingInlineEdit: null,
    insertBarTarget: null,
    contextMenuEl: null,
    contextMenuOutside: null,
    contextMenuKey: null,
    systemFonts: null,
    loadingSystemFonts: false,
    userFonts: boot.user_fonts || { generation: 0, families: [], faces: [], warnings: [] },
    themeWarnings: Array.isArray(boot.theme_warnings) ? boot.theme_warnings : [],
    activeFontPrefsApi: null,
    activeThemeActionsApi: null,
    activeAccentPrefsApi: null,
  };

  function isDocDirty() {
    return Boolean(state.rawDirtyLocal || state.summary?.dirty);
  }

  function utf8ByteLength(str) {
    if (textEncoder) return textEncoder.encode(str).byteLength;
    let bytes = 0;
    for (let i = 0; i < str.length; i += 1) {
      const code = str.charCodeAt(i);
      if (code < 0x80) bytes += 1;
      else if (code < 0x800) bytes += 2;
      else if (code >= 0xd800 && code <= 0xdbff) {
        bytes += 4;
        i += 1;
      } else bytes += 3;
    }
    return bytes;
  }

  function chunkStringUtf8(str, docVersion, editSeq) {
    const chunks = [];
    let pos = 0;
    while (pos < str.length) {
      let end = pos;
      let bytes = 0;
      while (end < str.length) {
        const code = str.charCodeAt(end);
        let charLen = 1;
        let byteLen = 1;
        if (code >= 0xd800 && code <= 0xdbff && end + 1 < str.length) {
          charLen = 2;
          byteLen = 4;
        } else if (code >= 0x800) {
          byteLen = 3;
        } else if (code >= 0x80) {
          byteLen = 2;
        }
        if (bytes + byteLen > MAX_RAW_CHUNK_BYTES && end > pos) break;
        end += charLen;
        bytes += byteLen;
      }
      let slice = str.slice(pos, end);
      while (
        slice.length > 0 &&
        JSON.stringify({
          action: "raw_sync_chunk",
          doc_version: docVersion,
          edit_seq: editSeq,
          chunk_idx: chunks.length,
          data: slice,
        }).length > MAX_IPC_JSON_LEN
      ) {
        let cut = Math.max(1, Math.floor(slice.length / 2));
        const prev = slice.charCodeAt(cut - 1);
        if (prev >= 0xd800 && prev <= 0xdbff && cut > 1) cut -= 1;
        slice = slice.slice(0, cut);
      }
      chunks.push(slice);
      pos += slice.length;
    }
    return chunks;
  }

  function getZoomPercent() {
    const raw = Number(state.boot.zoom_percent);
    if (!Number.isFinite(raw)) return 100;
    return Math.max(MIN_ZOOM_PERCENT, Math.min(MAX_ZOOM_PERCENT, Math.round(raw)));
  }

  function getRowHeight() {
    return Math.max(20, Math.round(BASE_ROW_HEIGHT * (getZoomPercent() / 100)));
  }

  function applyZoomVars() {
    const pct = getZoomPercent();
    document.documentElement.style.setProperty("--zoom-scale", String(pct / 100));
    document.documentElement.style.setProperty("--cj-row-height", `${getRowHeight()}px`);
  }

  function setZoomPercent(nextPct) {
    const clamped = Math.max(MIN_ZOOM_PERCENT, Math.min(MAX_ZOOM_PERCENT, Math.round(nextPct)));
    state.boot.zoom_percent = clamped;
    applyZoomVars();
    renderToolbar();
    if (state.summary) renderViewport();
    postIpc("set_pref", { key: "zoom_percent", value: clamped });
  }

  function isInspectorVisible() {
    return state.boot.show_inspector !== false;
  }

  function syncInspectorVisibility() {
    const panel = el("inspector");
    if (panel) panel.classList.toggle("hidden", !isInspectorVisible());
  }

  function toggleInspector() {
    const next = !isInspectorVisible();
    state.boot.show_inspector = next;
    syncInspectorVisibility();
    renderToolbar();
    postIpc("set_pref", { key: "show_inspector", value: next });
  }

  function revealLabel() {
    return state.boot.is_windows
      ? tStr("caeljson.menu.reveal_explorer", "Reveal in Explorer")
      : tStr("caeljson.menu.reveal_file_manager", "Reveal in File Manager");
  }

  function baseFileName(fp) {
    const s = String(fp || "");
    const parts = s.split(/[\\/]/);
    return parts[parts.length - 1] || s;
  }

  function syncDocumentTitle() {
    const appName = state.boot.app_name || "CaelJSON";
    const fileName = state.summary?.file_name || state.boot.initial_file_name || "";
    const prefix = isDocDirty() ? "● " : "";
    document.title = fileName ? `${appName} - ${prefix}${fileName}` : appName;
  }

  function postIpc(action, payload = {}) {
    if (window.ipc && typeof window.ipc.postMessage === "function") {
      window.ipc.postMessage(JSON.stringify({ action, ...payload }));
    }
  }

  function el(id) {
    return document.getElementById(id);
  }

  function formatBytes(bytes) {
    if (I18n && typeof I18n.formatBytes === "function") {
      return I18n.formatBytes(bytes);
    }
    const n = Number(bytes) || 0;
    if (n < 1024) return `${n} B`;
    if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
    if (n < 1024 * 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(2)} MB`;
    return `${(n / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  }

  function renderRecentFiles() {
    const wrap = el("recent-files-wrap");
    const list = el("recent-files-list");
    if (!wrap || !list) return;
    const files = Array.isArray(state.boot.recent_files) ? state.boot.recent_files : [];
    list.replaceChildren();
    if (files.length === 0) {
      wrap.classList.add("hidden");
      return;
    }
    wrap.classList.remove("hidden");
    files.forEach((fp) => {
      const fpStr = String(fp);
      const li = document.createElement("li");
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "cj-recent-btn";
      btn.appendChild(makeLtrBdi(fpStr));
      btn.title = fpStr;
      btn.addEventListener("click", () => {
        postIpc("open_path", { path: fpStr });
      });
      li.appendChild(btn);
      list.appendChild(li);
    });
  }

  function progressLabelForState(kind, arg) {
    if (kind === "indexing") {
      return arg
        ? tStr("caeljson.progress.indexing", "Indexing {name}…", { name: arg })
        : tStr("caeljson.progress.working", "Working…");
    }
    if (kind === "searching") {
      return tStr("caeljson.progress.searching", "Searching for “{query}”…", {
        query: arg || "",
      });
    }
    return tStr("caeljson.progress.working", "Working…");
  }

  function setProgress(active, kindOrLabel = "working", arg = "") {
    const wrap = el("progress-bar-wrap");
    const text = el("work-progress-label");
    if (!wrap) return;
    state.progressActive = Boolean(active);
    if (active) {
      if (kindOrLabel === "working" || kindOrLabel === "indexing" || kindOrLabel === "searching") {
        state.progressKind = kindOrLabel;
        state.progressArg = arg;
        if (text) text.textContent = progressLabelForState(kindOrLabel, arg);
      } else {
        state.progressKind = "custom";
        state.progressArg = String(kindOrLabel || "");
        if (text) text.textContent = state.progressArg;
      }
      wrap.classList.remove("hidden");
    } else {
      wrap.classList.add("hidden");
    }
  }

  function showBanner(text, isError = false) {
    const banner = el("diagnostic-banner");
    const msg = el("diagnostic-banner-text");
    if (!banner || !msg) return;
    msg.textContent = String(text || "");
    banner.classList.toggle("cj-banner-error", Boolean(isError));
    banner.classList.remove("hidden");
  }

  function hideBanner() {
    const banner = el("diagnostic-banner");
    if (banner) banner.classList.add("hidden");
  }

  function showConflictBanner(fileName) {
    const banner = el("conflict-banner");
    const text = el("conflict-banner-text");
    if (!banner) return;
    state.conflictFileName = fileName ? String(fileName) : "";
    if (text) {
      text.textContent = state.conflictFileName
        ? tStr(
            "caeljson.banner.conflict_file",
            '"{name}" changed on disk. You have unsaved edits.',
            { name: state.conflictFileName },
          )
        : tStr(
            "caeljson.banner.conflict_generic",
            "This file changed on disk. You have unsaved edits.",
          );
    }
    banner.classList.remove("hidden");
  }

  function hideConflictBanner() {
    state.conflictFileName = "";
    const banner = el("conflict-banner");
    if (banner) banner.classList.add("hidden");
  }

  function showEditError(msg) {
    const message = String(msg || "");
    const box = el("insp-edit-error");
    if (box) {
      box.textContent = message;
      box.classList.remove("hidden");
    }
    const barErr = el("cj-insert-bar-err");
    if (barErr && state.insertBarTarget) {
      barErr.textContent = message;
      barErr.classList.remove("hidden");
    }
    const rawMsg = el("raw-diag-msg");
    const rawBar = el("raw-diag-bar");
    if (state.rawMounted && state.viewMode !== "tree" && rawMsg && rawBar) {
      state.rawDiagHasEditError = true;
      state.rawEditErrorText = message;
      rawMsg.textContent = message;
      rawBar.classList.add("has-error");
      rawBar.classList.remove("is-ok");
    }
    const inspector = el("inspector");
    if ((!inspector || inspector.classList.contains("hidden")) && window.CaelUI) {
      window.CaelUI.showToast(message);
    }
  }

  function clearEditError() {
    state.rawDiagHasEditError = false;
    state.rawEditErrorText = "";
    const box = el("insp-edit-error");
    if (box) {
      box.textContent = "";
      box.classList.add("hidden");
    }
  }

  function updateRawDiagBar(diagnostics) {
    const bar = el("raw-diag-bar");
    const msg = el("raw-diag-msg");
    const jumpBtn = el("btn-raw-jump-err");
    if (!bar || !msg) return;
    const list = Array.isArray(diagnostics) ? diagnostics : [];
    state.rawLastDiagnostics = list;
    state.rawDiagHasEditError = false;
    state.rawEditErrorText = "";
    const firstErr = list.find((d) => d.severity === "error");
    const firstWarn = list.find((d) => d.severity === "warning");
    state.rawFirstError = firstErr || firstWarn || null;
    if (firstErr) {
      bar.classList.add("has-error");
      bar.classList.remove("is-ok");
      msg.textContent = tStr("caeljson.editor.raw_line_col", "Line {line}, Col {col}: {message}", {
        line: formatNumber(firstErr.line),
        col: formatNumber(firstErr.column),
        message: firstErr.message,
      });
      if (jumpBtn) jumpBtn.classList.remove("hidden");
    } else if (firstWarn) {
      bar.classList.remove("has-error", "is-ok");
      msg.textContent = firstWarn.message;
      if (jumpBtn) jumpBtn.classList.add("hidden");
    } else {
      bar.classList.remove("has-error");
      bar.classList.add("is-ok");
      msg.textContent = tStr("caeljson.editor.raw_valid", "Valid syntax");
      if (jumpBtn) jumpBtn.classList.add("hidden");
    }
  }

  function jumpToRawError() {
    const editor = el("raw-editor");
    const err = state.rawFirstError;
    if (!editor || !err) return;
    const targetLine = Math.max(1, Number(err.line) || 1);
    const targetCol = Math.max(1, Number(err.column) || 1);
    const lines = editor.value.split("\n");
    let pos = 0;
    for (let i = 0; i < targetLine - 1 && i < lines.length; i += 1) {
      pos += lines[i].length + 1;
    }
    const colOffset = Math.min(targetCol - 1, (lines[targetLine - 1] || "").length);
    const idx = Math.min(editor.value.length, pos + colOffset);
    editor.focus();
    editor.setSelectionRange(idx, Math.min(editor.value.length, idx + 1));
  }

  function sendRawSync(apply, thenAction = null) {
    if (state.rawDebounceTimer) {
      clearTimeout(state.rawDebounceTimer);
      state.rawDebounceTimer = 0;
    }
    const editor = el("raw-editor");
    if (!editor || !state.summary) return false;
    const text = editor.value;
    const byteLen = utf8ByteLength(text);
    if (byteLen > MAX_RAW_TEXTAREA_BYTES) {
      showEditError(
        tStr(
          "caeljson.editor.raw_buffer_limit",
          "Raw buffer exceeds 2 MiB limit. Undo or trim content before applying.",
        ),
      );
      return false;
    }
    state.rawEditSeq += 1;
    const editSeq = state.rawEditSeq;
    const fastPayload = {
      doc_version: state.docVersion,
      edit_seq: editSeq,
      text,
      apply: Boolean(apply),
      offset: state.sliceOffset,
      limit: SLICE_LIMIT,
    };
    if (thenAction) fastPayload.after_op = thenAction;

    if (byteLen <= MAX_RAW_FAST_BYTES) {
      const encoded = JSON.stringify({ action: "raw_sync", ...fastPayload });
      if (encoded.length <= MAX_IPC_JSON_LEN) {
        postIpc("raw_sync", fastPayload);
        return true;
      }
    }

    const chunks = chunkStringUtf8(text, state.docVersion, editSeq);
    if (chunks.length === 0 || chunks.length > MAX_RAW_SYNC_CHUNKS) {
      showEditError(
        tStr(
          "caeljson.editor.raw_too_many_chunks",
          "Raw text requires too many chunks to sync safely.",
        ),
      );
      return false;
    }
    postIpc("raw_sync_begin", {
      doc_version: state.docVersion,
      edit_seq: editSeq,
      total_bytes: byteLen,
      total_chunks: chunks.length,
    });
    for (let i = 0; i < chunks.length; i += 1) {
      postIpc("raw_sync_chunk", {
        doc_version: state.docVersion,
        edit_seq: editSeq,
        chunk_idx: i,
        data: chunks[i],
      });
    }
    const commitPayload = {
      doc_version: state.docVersion,
      edit_seq: editSeq,
      apply: Boolean(apply),
      offset: state.sliceOffset,
      limit: SLICE_LIMIT,
    };
    if (thenAction) commitPayload.after_op = thenAction;
    postIpc("raw_sync_commit", commitPayload);
    return true;
  }

  function ensureRawPaneMounted() {
    if (state.rawMounted) return;
    const split = el("view-split");
    if (!split) return;
    const pane = document.createElement("div");
    pane.id = "raw-pane";
    pane.className = "cj-raw-pane";

    const textarea = document.createElement("textarea");
    textarea.id = "raw-editor";
    textarea.className = "cj-raw-textarea";
    textarea.dir = "ltr";
    textarea.spellcheck = false;
    textarea.autocomplete = "off";
    textarea.setAttribute("aria-label", tStr("caeljson.a11y.raw_editor", "Raw JSON editor"));

    const diagBar = document.createElement("div");
    diagBar.id = "raw-diag-bar";
    diagBar.className = "cj-raw-diag-bar";
    diagBar.dir = getActiveDir();

    const diagMsg = document.createElement("span");
    diagMsg.id = "raw-diag-msg";
    diagMsg.className = "cj-raw-diag-msg";
    diagMsg.textContent = tStr("common.status.ready", "Ready");

    const diagActions = document.createElement("div");
    diagActions.className = "cj-raw-diag-actions";

    const jumpBtn = document.createElement("button");
    jumpBtn.id = "btn-raw-jump-err";
    jumpBtn.type = "button";
    jumpBtn.className = "about-btn hidden";
    jumpBtn.textContent = tStr("caeljson.editor.raw_go_to_error", "Go to Error");
    jumpBtn.addEventListener("click", () => jumpToRawError());

    const applyBtn = document.createElement("button");
    applyBtn.id = "btn-raw-apply";
    applyBtn.type = "button";
    applyBtn.className = "about-btn about-btn-primary";
    applyBtn.textContent = tStr("caeljson.editor.raw_apply_tree", "Apply to Tree");
    applyBtn.addEventListener("click", () => sendRawSync(true));

    diagActions.appendChild(jumpBtn);
    diagActions.appendChild(applyBtn);
    diagBar.appendChild(diagMsg);
    diagBar.appendChild(diagActions);
    pane.appendChild(textarea);
    pane.appendChild(diagBar);
    split.appendChild(pane);

    textarea.addEventListener("input", () => {
      if (!state.summary) return;
      state.rawDirtyLocal = true;
      syncDocumentTitle();
      updateStatusBar();
      if (!state.rawMarkSent) {
        state.rawMarkSent = true;
        postIpc("mark_raw_dirty", { doc_version: state.docVersion });
      }
      if (state.rawDebounceTimer) clearTimeout(state.rawDebounceTimer);
      state.rawDebounceTimer = setTimeout(() => {
        state.rawDebounceTimer = 0;
        sendRawSync(false);
      }, 200);
    });

    textarea.addEventListener("keydown", (e) => {
      if (e.key === "Tab" && !e.ctrlKey && !e.altKey && !e.metaKey) {
        e.preventDefault();
        const start = textarea.selectionStart;
        const end = textarea.selectionEnd;
        const val = textarea.value;
        textarea.value = val.slice(0, start) + "  " + val.slice(end);
        textarea.setSelectionRange(start + 2, start + 2);
        textarea.dispatchEvent(new Event("input", { bubbles: true }));
      }
    });

    state.rawMounted = true;
  }

  function applyViewModeClasses() {
    const split = el("view-split");
    if (!split) return;
    split.classList.remove("mode-tree", "mode-split", "mode-raw");
    split.classList.add(`mode-${state.viewMode}`);
  }

  function setViewMode(mode) {
    if (!["tree", "split", "raw"].includes(mode)) return;
    if (mode !== "tree") {
      if (!state.summary) return;
      if (!state.summary.raw_editable) {
        const reason =
          state.summary.read_only_reason ||
          tStr(
            "caeljson.editor.raw_limit_toast",
            "Raw editor is limited to files ≤ 2 MiB (Inspector editing remains available).",
          );
        if (window.CaelUI) window.CaelUI.showToast(reason);
        return;
      }
    }
    if (state.viewMode !== "tree" && mode === "tree" && state.rawDirtyLocal) {
      sendRawSync(true);
    }
    state.viewMode = mode;
    if (mode !== "tree") {
      ensureRawPaneMounted();
      applyViewModeClasses();
      if (state.rawLoadedEditGen !== state.editGen) {
        postIpc("request_raw_text", { doc_version: state.docVersion });
      }
      const editor = el("raw-editor");
      if (editor) editor.focus({ preventScroll: true });
    } else {
      applyViewModeClasses();
      const vp = el("viewport");
      if (vp) vp.focus({ preventScroll: true });
    }
    renderToolbar();
  }

  function requestSave(forceSaveAs = false) {
    if (!state.summary) return;
    if (state.rawDirtyLocal && state.rawMounted) {
      sendRawSync(true, forceSaveAs ? "save_as" : "save");
      return;
    }
    postIpc(forceSaveAs ? "save_as" : "save", { doc_version: state.docVersion });
  }

  function requestUndo() {
    if (!state.summary) return;
    if (state.rawDirtyLocal && state.rawMounted) {
      sendRawSync(true, "undo");
      return;
    }
    postIpc("undo", {
      doc_version: state.docVersion,
      offset: state.sliceOffset,
      limit: SLICE_LIMIT,
    });
  }

  function requestRedo() {
    if (!state.summary) return;
    if (state.rawDirtyLocal && state.rawMounted) {
      sendRawSync(true, "redo");
      return;
    }
    postIpc("redo", {
      doc_version: state.docVersion,
      offset: state.sliceOffset,
      limit: SLICE_LIMIT,
    });
  }

  function requestFormat(minify = false) {
    if (!state.summary) return;
    if (state.rawDirtyLocal && state.rawMounted) {
      sendRawSync(true, minify ? "minify" : "format");
      return;
    }
    postIpc(minify ? "minify_doc" : "format_doc", {
      doc_version: state.docVersion,
      offset: state.sliceOffset,
      limit: SLICE_LIMIT,
    });
  }

  function openToolbarMenu(kind, anchorId, focusFirst = true) {
    if (!window.CaelUI) return;
    const hasDoc = Boolean(state.summary);
    const isJson = hasDoc && state.summary.mode === "json";
    const hasSelection = hasDoc && state.selectedItemId !== null;
    const recent = Array.isArray(state.boot.recent_files) ? state.boot.recent_files : [];
    const mode = state.boot.theme_mode || "system";

    if (kind === "file") {
      const canSave = hasDoc && !state.summary.read_only;
      const items = [
        {
          label: tStr("caeljson.menu.new_file", "New File"),
          shortcut: "Ctrl+N",
          shortcutAria: "Control+N",
          onClick: () => postIpc("new_document"),
        },
        {
          label: tStr("caeljson.menu.open_file_ellipsis", "Open File…"),
          shortcut: "Ctrl+O",
          shortcutAria: "Control+O",
          onClick: () => postIpc("open_dialog"),
        },
        {
          label: tStr("caeljson.menu.save", "Save"),
          shortcut: "Ctrl+S",
          shortcutAria: "Control+S",
          disabled: !canSave,
          onClick: () => requestSave(false),
        },
        {
          label: tStr("caeljson.menu.save_as_ellipsis", "Save As…"),
          shortcut: "Ctrl+Shift+S",
          shortcutAria: "Control+Shift+S",
          disabled: !canSave,
          onClick: () => requestSave(true),
        },
        { type: "divider" },
        {
          label: tStr("caeljson.menu.reload", "Reload"),
          shortcut: "Ctrl+R",
          shortcutAria: "Control+R",
          disabled: !hasDoc || Boolean(state.summary.is_untitled),
          onClick: () => {
            if (state.summary) postIpc("reload", { doc_version: state.docVersion });
          },
        },
        {
          label: revealLabel(),
          disabled: !hasDoc || Boolean(state.summary.is_untitled),
          onClick: () => postIpc("reveal_current_file"),
        },
        { type: "divider" },
        { type: "section", label: tStr("caeljson.menu.recent_files", "Recent Files") },
      ];
      if (recent.length === 0) {
        items.push({
          label: tStr("caeljson.menu.no_recent_files", "(No recent files)"),
          disabled: true,
        });
      } else {
        recent.forEach((fp) => {
          const full = String(fp);
          items.push({
            label: baseFileName(full),
            title: full,
            onClick: () => postIpc("open_path", { path: full }),
          });
        });
      }
      items.push(
        {
          label: tStr("caeljson.menu.clear_recent", "Clear Recent Files"),
          disabled: recent.length === 0,
          onClick: () => postIpc("clear_recent_files"),
        },
        { type: "divider" },
        {
          label: tStr("caeljson.menu.preferences", "Preferences…"),
          shortcut: "Ctrl+,",
          shortcutAria: "Control+,",
          onClick: () => openPreferences(),
        },
        { type: "divider" },
        {
          label: tStr("caeljson.menu.exit", "Exit"),
          shortcut: "Alt+F4",
          shortcutAria: "Alt+F4",
          restoreFocus: false,
          onClick: () => postIpc("close_window"),
        },
      );
      window.CaelUI.openMenuPopover({
        kind,
        anchorId,
        ariaLabel: tStr("caeljson.menu.file_aria", "File menu"),
        focusFirst,
        items,
      });
      return;
    }

    if (kind === "edit") {
      const canEdit = hasDoc && !state.summary.read_only;
      const canUndo = hasDoc && (state.summary.can_undo || state.rawDirtyLocal);
      const canRedo = hasDoc && state.summary.can_redo;
      window.CaelUI.openMenuPopover({
        kind,
        anchorId,
        ariaLabel: tStr("caeljson.menu.edit_aria", "Edit menu"),
        focusFirst,
        items: [
          {
            label: tStr("caeljson.menu.undo", "Undo"),
            shortcut: "Ctrl+Z",
            shortcutAria: "Control+Z",
            disabled: !canUndo,
            onClick: () => requestUndo(),
          },
          {
            label: tStr("caeljson.menu.redo", "Redo"),
            shortcut: "Ctrl+Y",
            shortcutAria: "Control+Y",
            disabled: !canRedo,
            onClick: () => requestRedo(),
          },
          { type: "divider" },
          {
            label: isJson
              ? tStr("caeljson.menu.pretty_json", "Pretty JSON")
              : tStr("caeljson.menu.compact_lines", "Compact Lines"),
            disabled: !canEdit,
            onClick: () => requestFormat(false),
          },
          {
            label: tStr("caeljson.menu.minify_json", "Minify JSON"),
            disabled: !canEdit || !isJson,
            onClick: () => requestFormat(true),
          },
          { type: "divider" },
          {
            label: tStr("caeljson.menu.copy_value", "Copy Value"),
            disabled: !hasSelection,
            onClick: () => {
              if (state.summary && state.selectedItemId !== null) {
                postIpc("copy_item", {
                  doc_version: state.docVersion,
                  item_id: state.selectedItemId,
                  mode: "value",
                });
              }
            },
          },
          {
            label: tStr("caeljson.menu.copy_jsonpath", "Copy JSONPath"),
            disabled: !hasSelection,
            onClick: () => {
              if (state.summary && state.selectedItemId !== null) {
                postIpc("copy_item", {
                  doc_version: state.docVersion,
                  item_id: state.selectedItemId,
                  mode: "json_path",
                });
              }
            },
          },
          {
            label: tStr("caeljson.menu.copy_pretty_json", "Copy Pretty JSON"),
            disabled: !hasSelection,
            onClick: () => {
              if (state.summary && state.selectedItemId !== null) {
                postIpc("copy_item", {
                  doc_version: state.docVersion,
                  item_id: state.selectedItemId,
                  mode: "pretty_json",
                });
              }
            },
          },
          {
            label: tStr("caeljson.menu.copy_file_path", "Copy File Path"),
            disabled: !hasDoc,
            onClick: () => {
              if (state.summary) {
                postIpc("copy_file_path", { doc_version: state.docVersion });
              }
            },
          },
          { type: "divider" },
          {
            label: tStr("caeljson.menu.find_ellipsis", "Find…"),
            shortcut: "Ctrl+F",
            shortcutAria: "Control+F",
            disabled: !hasDoc,
            onClick: () => openFindBar(),
          },
        ],
      });
      return;
    }

    if (kind === "view") {
      window.CaelUI.openMenuPopover({
        kind,
        anchorId,
        ariaLabel: tStr("caeljson.menu.view_aria", "View menu"),
        focusFirst,
        items: [
          {
            label: tStr("caeljson.menu.command_palette", "Command Palette…"),
            shortcut: "Ctrl+K",
            shortcutAria: "Control+K",
            onClick: () => openPalette(),
          },
          { type: "divider" },
          {
            label: tStr("caeljson.menu.inspector_panel", "Inspector Panel"),
            role: "menuitemcheckbox",
            checked: isInspectorVisible(),
            onClick: () => toggleInspector(),
          },
          {
            label: tStr("caeljson.menu.expand_all", "Expand All"),
            disabled: !isJson,
            onClick: () => {
              if (state.summary && state.summary.mode === "json") {
                postIpc("expand_shallow", {
                  doc_version: state.docVersion,
                  max_depth: 512,
                  offset: 0,
                  limit: SLICE_LIMIT,
                });
              }
            },
          },
          {
            label: tStr("caeljson.menu.collapse_all", "Collapse All"),
            disabled: !isJson,
            onClick: () => {
              if (state.summary && state.summary.mode === "json") {
                postIpc("collapse_all", {
                  doc_version: state.docVersion,
                  offset: 0,
                  limit: SLICE_LIMIT,
                });
              }
            },
          },
          { type: "divider" },
          {
            label: tStr("caeljson.menu.zoom_in", "Zoom In"),
            shortcut: "Ctrl+=",
            shortcutAria: "Control+=",
            onClick: () => setZoomPercent(getZoomPercent() + ZOOM_STEP),
          },
          {
            label: tStr("caeljson.menu.zoom_out", "Zoom Out"),
            shortcut: "Ctrl+-",
            shortcutAria: "Control+-",
            onClick: () => setZoomPercent(getZoomPercent() - ZOOM_STEP),
          },
          {
            label: tStr("caeljson.menu.reset_zoom", "Reset Zoom"),
            shortcut: "Ctrl+0",
            shortcutAria: "Control+0",
            onClick: () => setZoomPercent(100),
          },
          { type: "divider" },
          { type: "section", label: tStr("caeljson.menu.theme_mode", "Theme Mode") },
          {
            label: tStr("common.toolbar.theme_system", "System"),
            role: "menuitemradio",
            checked: mode === "system",
            onClick: () => postIpc("set_theme_mode", { mode: "system" }),
          },
          {
            label: tStr("common.toolbar.theme_light", "Light"),
            role: "menuitemradio",
            checked: mode === "light",
            onClick: () => postIpc("set_theme_mode", { mode: "light" }),
          },
          {
            label: tStr("common.toolbar.theme_dark", "Dark"),
            role: "menuitemradio",
            checked: mode === "dark",
            onClick: () => postIpc("set_theme_mode", { mode: "dark" }),
          },
          { type: "divider" },
          {
            label: tStr("caeljson.menu.always_on_top", "Always on Top"),
            role: "menuitemcheckbox",
            checked: Boolean(state.boot.always_on_top),
            shortcut: "Ctrl+Shift+P",
            shortcutAria: "Control+Shift+P",
            onClick: () => postIpc("toggle_always_on_top"),
          },
          {
            label: tStr("caeljson.menu.show_memory_metrics", "Show Memory Metrics"),
            role: "menuitemcheckbox",
            checked: Boolean(state.boot.show_memory_metrics),
            onClick: () =>
              postIpc("set_pref", {
                key: "show_memory_metrics",
                value: !state.boot.show_memory_metrics,
              }),
          },
        ],
      });
    }
  }

  function renderToolbar() {
    const toolbarEl = el("toolbar");
    if (!toolbarEl || !window.CaelUI) return;
    const hasDoc = Boolean(state.summary);
    const isJson = hasDoc && state.summary.mode === "json";
    const rightControls = [];

    if (hasDoc) {
      const seg = document.createElement("div");
      seg.className = "cj-mode-seg";
      seg.setAttribute("role", "group");
      seg.setAttribute("aria-label", tStr("caeljson.a11y.view_mode", "View mode"));
      const rawOk = Boolean(state.summary.raw_editable);
      const rawTitle = rawOk
        ? ""
        : state.summary.read_only_reason ||
          tStr("caeljson.toolbar.raw_limit_title", "Raw editor limited to files ≤ 2 MiB");
      [
        {
          id: "tree",
          label: tStr("caeljson.toolbar.mode_tree", "Tree"),
          title: tStr("caeljson.toolbar.mode_tree_title", "Structured tree view"),
        },
        {
          id: "split",
          label: tStr("caeljson.toolbar.mode_split", "Split"),
          title:
            rawTitle || tStr("caeljson.toolbar.mode_split_title", "Side-by-side tree & raw editor"),
        },
        {
          id: "raw",
          label: tStr("caeljson.toolbar.mode_raw", "Raw"),
          title: rawTitle || tStr("caeljson.toolbar.mode_raw_title", "Raw JSON/JSONL text editor"),
        },
      ].forEach((m) => {
        const b = document.createElement("button");
        b.type = "button";
        b.id = `btn-mode-${m.id}`;
        const active = state.viewMode === m.id;
        b.className = active ? "seg-btn active cael-active" : "seg-btn";
        b.textContent = m.label;
        b.title = m.title;
        b.setAttribute("aria-pressed", active ? "true" : "false");
        if (m.id !== "tree" && !rawOk) b.disabled = true;
        b.addEventListener("click", () => setViewMode(m.id));
        seg.appendChild(b);
      });
      rightControls.push(seg);

      if (!state.summary.read_only) {
        rightControls.push({
          id: "btn-format-doc",
          label: isJson
            ? tStr("caeljson.toolbar.pretty", "Pretty")
            : tStr("caeljson.toolbar.compact", "Compact"),
          title: isJson
            ? tStr("caeljson.toolbar.pretty_title", "Pretty-print JSON")
            : tStr("caeljson.toolbar.compact_title", "Compact each JSONL record to one line"),
          ariaLabel: isJson
            ? tStr("caeljson.toolbar.pretty_title", "Pretty-print JSON")
            : tStr("caeljson.toolbar.compact_aria", "Compact JSONL lines"),
          onClick: () => requestFormat(false),
        });
        if (isJson) {
          rightControls.push({
            id: "btn-minify-doc",
            label: tStr("caeljson.toolbar.minify", "Minify"),
            title: tStr("caeljson.toolbar.minify_title", "Minify JSON"),
            ariaLabel: tStr("caeljson.toolbar.minify_title", "Minify JSON"),
            onClick: () => requestFormat(true),
          });
        }
      }
    }

    if (isJson) {
      rightControls.push({
        id: "btn-expand-all",
        label: tStr("caeljson.toolbar.expand", "Expand"),
        title: tStr("caeljson.toolbar.expand_title", "Expand level (2 levels)"),
        ariaLabel: tStr("caeljson.toolbar.expand_aria", "Expand level"),
        onClick: () => {
          postIpc("expand_shallow", {
            doc_version: state.docVersion,
            max_depth: 2,
            offset: 0,
            limit: SLICE_LIMIT,
          });
        },
      });
      rightControls.push({
        id: "btn-collapse-all",
        label: tStr("caeljson.toolbar.collapse", "Collapse"),
        title: tStr("caeljson.toolbar.collapse_title", "Collapse all"),
        ariaLabel: tStr("caeljson.toolbar.collapse_title", "Collapse all"),
        onClick: () => {
          postIpc("collapse_all", {
            doc_version: state.docVersion,
            offset: 0,
            limit: SLICE_LIMIT,
          });
        },
      });
    }

    window.CaelUI.renderStandardToolbar(toolbarEl, {
      menus: [
        {
          id: "file",
          kind: "file",
          label: tStr("caeljson.menu.file", "File"),
          title: tStr("caeljson.menu.file_aria", "File menu"),
        },
        {
          id: "edit",
          kind: "edit",
          label: tStr("caeljson.menu.edit", "Edit"),
          title: tStr("caeljson.menu.edit_aria", "Edit menu"),
        },
        {
          id: "view",
          kind: "view",
          label: tStr("caeljson.menu.view", "View"),
          title: tStr("caeljson.menu.view_aria", "View menu"),
        },
      ],
      onOpenMenu: (kind, anchorId, focusFirst) => openToolbarMenu(kind, anchorId, focusFirst),
      onCommands: () => openPalette(),
      onAbout: () => openAbout(),
      standardActions: {
        reload: {
          id: "btn-reload",
          icon: "reload",
          title: tStr("caeljson.toolbar.reload_title", "Reload File (Ctrl+R / F5)"),
          ariaLabel: tStr("caeljson.toolbar.reload_aria", "Reload file"),
          disabled: !hasDoc,
          onClick: (e) => {
            if (!state.summary) return;
            window.CaelUI.spinIconButton(e.currentTarget);
            postIpc("reload", { doc_version: state.docVersion });
          },
        },
        sidebar: {
          id: "btn-inspector",
          icon: "toc",
          title: tStr("caeljson.toolbar.inspector_title", "Toggle Inspector Panel"),
          ariaLabel: tStr("caeljson.menu.inspector_panel", "Inspector Panel"),
          ariaPressed: isInspectorVisible(),
          active: isInspectorVisible(),
          onClick: () => toggleInspector(),
        },
        find: {
          id: "btn-find",
          icon: "search",
          title: tStr("caeljson.toolbar.find_title", "Find keys, paths, or values (Ctrl+F)"),
          ariaLabel: tStr("caeljson.toolbar.find_aria", "Find"),
          disabled: !hasDoc,
          onClick: () => openFindBar(),
        },
      },
      rightControls,
      zoom: {
        percent: getZoomPercent(),
        onOut: () => setZoomPercent(getZoomPercent() - ZOOM_STEP),
        onReset: () => setZoomPercent(100),
        onIn: () => setZoomPercent(getZoomPercent() + ZOOM_STEP),
      },
      theme: {
        mode: state.boot.theme_mode || "system",
        onCycle: () => postIpc("cycle_theme_mode"),
      },
      pin: {
        active: Boolean(state.boot.always_on_top),
        onToggle: () => postIpc("toggle_always_on_top"),
      },
    });
  }

  function updateStatusBar() {
    const barEl = el("status-bar");
    if (!barEl || !window.CaelUI) return;
    const s = state.summary;
    const showMetrics = Boolean(state.boot.show_memory_metrics);
    const leftItems = [];
    const rightItems = [];

    if (!s) {
      leftItems.push({ text: tStr("common.status.ready", "Ready"), sepBefore: showMetrics });
    } else {
      let sepFirst = showMetrics;
      if (isDocDirty()) {
        leftItems.push({
          text: tStr("caeljson.status.modified", "● Modified"),
          extraClass: "cj-sb-dirty",
          sepBefore: sepFirst,
        });
        sepFirst = true;
      }
      if (s.read_only) {
        leftItems.push({
          text: tStr("caeljson.status.read_only", "Read-Only"),
          extraClass: "cj-sb-ro",
          sepBefore: sepFirst,
        });
        sepFirst = true;
      }
      const encText = s.has_bom ? "UTF-8 BOM" : "UTF-8";
      leftItems.push({
        text: s.had_invalid_utf8
          ? tStr("caeljson.status.lossy_utf8", "{encoding} · lossy UTF-8", { encoding: encText })
          : encText,
        sepBefore: sepFirst,
      });
      if (s.line_ending_label) {
        leftItems.push({ text: s.line_ending_label, sepBefore: true });
      }
      leftItems.push({
        text: s.mode === "jsonl" ? "JSONL" : "JSON",
        sepBefore: true,
      });

      const flags = [];
      if (s.depth_capped) {
        flags.push(
          tStr("caeljson.status.depth_capped", "Depth capped (max {depth})", {
            depth: formatNumber(s.max_depth_seen),
          }),
        );
      }
      if (s.has_bidi_controls) {
        flags.push(tStr("caeljson.status.bidi_controls", "BiDi controls"));
      }
      if (Array.isArray(s.diagnostics) && s.diagnostics.length > 0 && !s.depth_capped) {
        flags.push(
          tStr("caeljson.count.diagnostics", "{count} diagnostics", {
            count: Number(s.diagnostics.length),
          }),
        );
      }
      if (flags.length > 0) {
        leftItems.push({
          text: flags.join(" · "),
          extraClass: "cj-sb-warn",
          sepBefore: true,
        });
      }

      const countText =
        s.mode === "jsonl"
          ? tStr("caeljson.count.lines", "{count} lines", { count: Number(s.line_count) })
          : tStr("caeljson.count.nodes", "{count} nodes", { count: Number(s.node_count) });
      const rightSpan = document.createElement("span");
      rightSpan.className = "sb-item sb-mono";
      rightSpan.appendChild(document.createTextNode(`${countText} · `));
      rightSpan.appendChild(makeLtrBdi(formatBytes(s.file_size)));
      rightItems.push(rightSpan);
    }

    window.CaelUI.renderStandardStatusBar(barEl, {
      showMetrics,
      metricsText: state.lastMetricsText,
      leftItems,
      rightItems,
    });

    if (showMetrics) {
      const mEl = el("sb-metrics");
      if (mEl && state.lastMemoryMetrics) {
        renderMetricsElement(mEl, state.lastMemoryMetrics);
      } else if (mEl && state.lastMetricsTitle) {
        mEl.title = state.lastMetricsTitle;
      }
    }
  }

  function renderMetricsElement(memEl, m) {
    if (!memEl || !m) return;
    const totalStr = formatBytes(m.total_bytes);
    const labelTpl = tStr("caeljson.status.ram_label", "RAM {total}", { total: totalStr });
    memEl.replaceChildren();
    const idx = labelTpl.indexOf(totalStr);
    if (idx >= 0 && totalStr) {
      if (idx > 0) memEl.appendChild(document.createTextNode(labelTpl.slice(0, idx)));
      memEl.appendChild(makeLtrBdi(totalStr));
      const rest = labelTpl.slice(idx + totalStr.length);
      if (rest) memEl.appendChild(document.createTextNode(rest));
    } else {
      memEl.textContent = labelTpl;
    }
    memEl.title = tStr(
      "caeljson.status.ram_tooltip",
      "Host: {app} · WebView: {webview} ({procs} procs)",
      {
        app: formatBytes(m.app_bytes),
        webview: formatBytes(m.webview_bytes),
        procs: formatNumber(m.webview_processes),
      },
    );
  }

  function clearInspector() {
    state.currentInspect = null;
    clearEditError();
    const empty = el("inspector-empty");
    const content = el("inspector-content");
    const badge = el("inspector-kind");
    if (empty) empty.classList.remove("hidden");
    if (content) content.classList.add("hidden");
    if (badge) badge.classList.add("hidden");
    const sel = el("sb-selection");
    if (sel) sel.textContent = "";
  }

  function syncInspectorValueTypeControl() {
    const typeSel = el("insp-type-select");
    const valInput = el("insp-val-input");
    const boolSel = el("insp-bool-select");
    if (!typeSel || !valInput || !boolSel) return;
    const isJsonl = state.summary?.mode === "jsonl";
    const t = isJsonl ? "string" : typeSel.value;
    valInput.classList.toggle("hidden", t === "bool" || t === "null");
    boolSel.classList.toggle("hidden", t !== "bool");
  }

  function syncInspectorAddTypeControl() {
    const typeSel = el("insp-add-type");
    const valInput = el("insp-add-val");
    const boolSel = el("insp-add-bool");
    if (!typeSel || !valInput || !boolSel) return;
    const t = typeSel.value;
    const needsText = t === "string" || t === "number";
    valInput.classList.toggle("hidden", !needsText);
    boolSel.classList.toggle("hidden", t !== "bool");
  }

  function renderInspector(info) {
    if (!info || info.doc_version !== state.docVersion) return;
    state.currentInspect = info;
    clearEditError();
    const empty = el("inspector-empty");
    const content = el("inspector-content");
    const badge = el("inspector-kind");
    if (empty) empty.classList.add("hidden");
    if (content) content.classList.remove("hidden");
    if (badge) {
      badge.textContent = String(info.kind_label || "");
      badge.classList.remove("hidden");
    }
    const keyEl = el("insp-key");
    const pathEl = el("insp-path");
    const typeEl = el("insp-type");
    const sizeEl = el("insp-size");
    const bidiEl = el("insp-bidi");
    const capEl = el("insp-capped");
    const previewEl = el("insp-preview");
    const selEl = el("sb-selection");

    if (keyEl) keyEl.textContent = String(info.key_display || "");
    if (pathEl) pathEl.textContent = String(info.json_path || "$");
    if (typeEl) {
      const childCount = Number(info.child_count);
      const children =
        childCount > 0
          ? ` (${tStr("caeljson.count.items", "{count} items", { count: childCount })})`
          : "";
      typeEl.textContent = `${info.kind_label || "value"}${children}`;
    }
    if (sizeEl) sizeEl.replaceChildren(makeLtrBdi(formatBytes(info.byte_size)));
    if (bidiEl) bidiEl.classList.toggle("hidden", !info.has_bidi);
    if (capEl) capEl.classList.toggle("hidden", !info.is_opaque_capped);
    if (previewEl) {
      previewEl.textContent = info.truncated
        ? `${info.preview}\n\n${tStr("caeljson.inspector.truncated", "… (truncated for display)")}`
        : String(info.preview || "");
    }
    if (selEl) selEl.textContent = String(info.json_path || "");

    const isJsonl = state.summary?.mode === "jsonl";
    const keyWrap = el("insp-edit-key-wrap");
    const keyInput = el("insp-key-input");
    if (keyWrap && keyInput) {
      keyWrap.classList.toggle("hidden", !info.can_rename);
      if (info.can_rename) keyInput.value = String(info.raw_key ?? "");
    }

    const valWrap = el("insp-edit-value-wrap");
    const typeSel = el("insp-type-select");
    const valInput = el("insp-val-input");
    const boolSel = el("insp-bool-select");
    if (valWrap && typeSel && valInput && boolSel) {
      valWrap.classList.toggle("hidden", !info.can_edit_value);
      typeSel.classList.toggle("hidden", isJsonl);
      if (info.can_edit_value) {
        if (isJsonl) {
          valInput.value = String(info.edit_value ?? "");
        } else {
          const kindMap = {
            string: "string",
            number: "number",
            bool: "bool",
            null: "null",
          };
          typeSel.value = kindMap[info.kind] || "string";
          if (info.kind === "bool") {
            boolSel.value = String(info.edit_value) === "false" ? "false" : "true";
            valInput.value = "";
          } else if (info.kind === "null") {
            valInput.value = "";
          } else {
            valInput.value = String(info.edit_value ?? "");
          }
        }
        syncInspectorValueTypeControl();
      }
    }

    const addWrap = el("insp-add-child-wrap");
    const addKey = el("insp-add-key");
    const addLabel = el("insp-add-label");
    if (addWrap && addKey && addLabel) {
      const showAdd = !isJsonl && Boolean(info.can_add_child);
      addWrap.classList.toggle("hidden", !showAdd);
      if (showAdd) {
        const isObj = info.kind === "object";
        addLabel.textContent = isObj
          ? tStr("caeljson.inspector.add_object_property", "Add Object Property")
          : tStr("caeljson.inspector.append_array_item", "Append Array Item");
        addKey.classList.toggle("hidden", !isObj);
        addKey.value = "";
        syncInspectorAddTypeControl();
      }
    }

    const jsonlActions = el("insp-jsonl-actions");
    if (jsonlActions) {
      jsonlActions.classList.toggle("hidden", !isJsonl || Boolean(state.summary?.read_only));
    }

    const dangerWrap = el("insp-node-danger-wrap");
    if (dangerWrap) {
      dangerWrap.classList.toggle("hidden", isJsonl || !info.can_delete);
    }

    if (state.pendingInlineEdit && state.pendingInlineEdit.itemId === info.id) {
      const reqMode = state.pendingInlineEdit.mode;
      state.pendingInlineEdit = null;
      const row = state.rows.find((r) => r.id === info.id);
      if (row) openInlineTreeEditor(row, info, reqMode);
    }
  }

  function closeInlineTreeEditor(rerender = false, restoreFocus = true) {
    if (!state.inlineEdit) return false;
    const prev = state.inlineEdit;
    state.inlineEdit = null;
    if (typeof prev.cleanup === "function") prev.cleanup();
    if (rerender && state.summary) {
      renderViewport();
      if (restoreFocus) {
        const vp = el("viewport");
        if (vp) vp.focus({ preventScroll: true });
      }
    }
    return true;
  }

  function requestInlineEdit(row, mode) {
    if (!row || !state.summary) return;
    if (state.summary.read_only) {
      if (window.CaelUI) {
        window.CaelUI.showToast(
          state.summary.read_only_reason ||
            tStr("caeljson.editor.err_doc_readonly", "Document is read-only."),
        );
      }
      return;
    }
    if (state.summary.mode === "json" && state.summary.has_syntax_errors) {
      if (window.CaelUI) {
        window.CaelUI.showToast(
          tStr(
            "caeljson.editor.err_fix_syntax",
            "Fix JSON syntax errors in Raw mode before editing.",
          ),
        );
      }
      return;
    }
    if (row.is_opaque_capped) {
      if (window.CaelUI) {
        window.CaelUI.showToast(
          tStr(
            "caeljson.editor.err_capped_subtree",
            "Depth-capped subtree cannot be edited inline.",
          ),
        );
      }
      return;
    }
    if (state.rawDirtyLocal) {
      showEditError(
        tStr(
          "caeljson.editor.err_apply_raw_tree",
          "Apply pending Raw editor changes before editing in the Tree.",
        ),
      );
      return;
    }
    if (state.currentInspect && state.currentInspect.id === row.id) {
      openInlineTreeEditor(row, state.currentInspect, mode);
    } else {
      state.pendingInlineEdit = { itemId: row.id, mode };
      const localIdx = state.rows.findIndex((r) => r.id === row.id);
      const globalIdx = localIdx >= 0 ? state.sliceOffset + localIdx : state.selectedRowIdx;
      selectRow(row.id, globalIdx, false);
    }
  }

  function openInlineTreeEditor(row, info, mode) {
    if (!row || !info) return;
    const isJsonl = state.summary?.mode === "jsonl";
    if (mode === "key" && !info.can_rename) return;
    if (mode === "value" && !info.can_edit_value) return;

    closeInlineTreeEditor(false);
    const rowsEl = el("viewport-rows");
    if (!rowsEl) return;
    const rowEl = rowsEl.querySelector(`.cj-row[data-item-id="${row.id}"]`);
    if (!rowEl) return;

    const targetSpan =
      mode === "key" ? rowEl.querySelector(".cj-key") : rowEl.querySelector(".cj-val");
    if (!targetSpan) return;

    state.inlineEdit = { itemId: row.id, mode, cleanup: null };

    const wrap = document.createElement("span");
    wrap.className =
      mode === "key" ? "cj-inline-edit-wrap cj-inline-edit-key" : "cj-inline-edit-wrap";
    wrap.addEventListener("click", (e) => e.stopPropagation());
    wrap.addEventListener("dblclick", (e) => e.stopPropagation());
    wrap.addEventListener("keydown", (e) => e.stopPropagation());

    let focusTarget = null;
    let commitFn = () => {};
    let isChanged = () => false;
    let finished = false;

    if (mode === "key") {
      const initialKey = String(info.raw_key ?? "");
      const input = document.createElement("input");
      input.type = "text";
      input.className = "cj-inline-input cj-mono";
      input.value = initialKey;
      input.setAttribute("aria-label", tStr("caeljson.a11y.edit_object_key", "Edit object key"));
      wrap.appendChild(input);
      focusTarget = input;
      isChanged = () => input.value !== initialKey;
      commitFn = (restoreFocus) => {
        postIpc("rename_node_key", {
          doc_version: state.docVersion,
          node_id: row.id,
          new_key: input.value,
          offset: state.sliceOffset,
          limit: SLICE_LIMIT,
        });
        closeInlineTreeEditor(true, restoreFocus);
      };
    } else if (isJsonl) {
      const initialJsonl = String(info.edit_value ?? "")
        .replace(/\s*\r?\n\s*/g, " ")
        .trim();
      const input = document.createElement("input");
      input.type = "text";
      input.className = "cj-inline-input cj-mono";
      input.value = initialJsonl;
      input.setAttribute("aria-label", tStr("caeljson.a11y.edit_jsonl_line", "Edit JSONL line"));
      wrap.appendChild(input);
      focusTarget = input;
      isChanged = () => input.value !== initialJsonl;
      commitFn = (restoreFocus) => {
        postIpc("edit_jsonl_line", {
          doc_version: state.docVersion,
          line_idx: row.id,
          value: input.value,
          offset: state.sliceOffset,
          limit: SLICE_LIMIT,
        });
        closeInlineTreeEditor(true, restoreFocus);
      };
    } else {
      const typeSel = document.createElement("select");
      typeSel.className = "cj-inline-select";
      typeSel.setAttribute("aria-label", tStr("caeljson.a11y.value_type", "Value type"));
      [
        ["string", "str"],
        ["number", "num"],
        ["bool", "bool"],
        ["null", "null"],
      ].forEach(([val, lbl]) => {
        const opt = document.createElement("option");
        opt.value = val;
        opt.textContent = lbl;
        typeSel.appendChild(opt);
      });
      const kindMap = { string: "string", number: "number", bool: "bool", null: "null" };
      const initialKind = kindMap[info.kind] || "string";
      typeSel.value = initialKind;

      const valInput = document.createElement("input");
      valInput.type = "text";
      valInput.className = "cj-inline-input cj-mono";
      valInput.setAttribute("aria-label", tStr("caeljson.a11y.edit_value", "Edit value"));
      const initialTextVal =
        info.kind === "string" || info.kind === "number" ? String(info.edit_value ?? "") : "";
      valInput.value = initialTextVal;

      const boolSel = document.createElement("select");
      boolSel.className = "cj-inline-select";
      boolSel.setAttribute("aria-label", tStr("caeljson.a11y.bool_value", "Boolean value"));
      ["true", "false"].forEach((v) => {
        const opt = document.createElement("option");
        opt.value = v;
        opt.textContent = v;
        boolSel.appendChild(opt);
      });
      const initialBoolVal = String(info.edit_value) === "false" ? "false" : "true";
      boolSel.value = initialBoolVal;
      const initialVal =
        initialKind === "bool" ? initialBoolVal : initialKind === "null" ? "" : initialTextVal;

      const syncInlineType = () => {
        const t = typeSel.value;
        valInput.classList.toggle("hidden", t === "bool" || t === "null");
        boolSel.classList.toggle("hidden", t !== "bool");
      };
      typeSel.addEventListener("change", syncInlineType);
      syncInlineType();

      wrap.appendChild(typeSel);
      wrap.appendChild(valInput);
      wrap.appendChild(boolSel);
      focusTarget =
        typeSel.value === "bool" ? boolSel : typeSel.value === "null" ? typeSel : valInput;
      isChanged = () => {
        const k = typeSel.value;
        const v = k === "bool" ? boolSel.value : k === "null" ? "" : valInput.value;
        return k !== initialKind || v !== initialVal;
      };
      commitFn = (restoreFocus) => {
        const k = typeSel.value;
        const v = k === "bool" ? boolSel.value : k === "null" ? "" : valInput.value;
        postIpc("edit_node_value", {
          doc_version: state.docVersion,
          node_id: row.id,
          kind: k,
          value: v,
          offset: state.sliceOffset,
          limit: SLICE_LIMIT,
        });
        closeInlineTreeEditor(true, restoreFocus);
      };
    }

    const commitIfChanged = (restoreFocus) => {
      if (finished) return;
      finished = true;
      if (!isChanged()) {
        closeInlineTreeEditor(true, restoreFocus);
        return;
      }
      commitFn(restoreFocus);
    };

    const onOutsideMouseDown = (e) => {
      if (finished || wrap.contains(e.target)) return;
      commitIfChanged(false);
    };
    const onFocusOut = (e) => {
      if (finished) return;
      if (e.relatedTarget && wrap.contains(e.relatedTarget)) return;
      setTimeout(() => {
        if (!finished && !wrap.contains(document.activeElement)) {
          commitIfChanged(false);
        }
      }, 0);
    };
    const onKey = (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        e.stopPropagation();
        commitIfChanged(true);
      } else if (e.key === "Escape") {
        finished = true;
        e.preventDefault();
        e.stopPropagation();
        closeInlineTreeEditor(true, true);
      }
    };
    wrap.addEventListener("keydown", onKey);
    wrap.addEventListener("focusout", onFocusOut);
    document.addEventListener("mousedown", onOutsideMouseDown, true);
    state.inlineEdit.cleanup = () => {
      document.removeEventListener("mousedown", onOutsideMouseDown, true);
    };
    targetSpan.replaceWith(wrap);
    if (focusTarget) {
      focusTarget.focus();
      if (typeof focusTarget.select === "function") focusTarget.select();
    }
  }

  function closeInsertBar() {
    const bar = el("cj-insert-bar");
    if (!bar || bar.classList.contains("hidden")) {
      state.insertBarTarget = null;
      return false;
    }
    bar.classList.add("hidden");
    state.insertBarTarget = null;
    const err = el("cj-insert-bar-err");
    if (err) {
      err.textContent = "";
      err.classList.add("hidden");
    }
    const vp = el("viewport");
    if (vp) vp.focus({ preventScroll: true });
    return true;
  }

  function ensureInsertBarMounted() {
    let bar = el("cj-insert-bar");
    if (bar) return bar;
    const pane = el("main-pane");
    const split = el("view-split");
    if (!pane || !split) return null;

    bar = document.createElement("div");
    bar.id = "cj-insert-bar";
    bar.className = "cj-insert-bar hidden";
    bar.setAttribute("role", "form");
    bar.setAttribute("aria-label", tStr("caeljson.a11y.insert_item", "Insert item"));

    const row = document.createElement("div");
    row.className = "cj-insert-bar-row";

    const title = document.createElement("span");
    title.id = "cj-insert-bar-title";
    title.className = "cj-insert-bar-title";

    const keyInput = document.createElement("input");
    keyInput.id = "cj-insert-key";
    keyInput.type = "text";
    keyInput.className = "cj-input cj-mono";
    keyInput.dir = "ltr";
    keyInput.placeholder = tStr("caeljson.inspector.key_name_placeholder", "Key name");
    keyInput.autocomplete = "off";
    keyInput.spellcheck = false;
    keyInput.setAttribute("aria-label", tStr("caeljson.a11y.new_property_key", "New property key"));

    const typeSel = document.createElement("select");
    typeSel.id = "cj-insert-type";
    typeSel.className = "cj-select";
    typeSel.setAttribute("aria-label", tStr("caeljson.a11y.new_item_type", "New item type"));
    [
      ["string", tStr("caeljson.inspector.type_string", "string")],
      ["number", tStr("caeljson.inspector.type_number", "number")],
      ["bool", tStr("caeljson.inspector.type_boolean", "boolean")],
      ["null", tStr("caeljson.inspector.type_null", "null")],
      ["object", tStr("caeljson.inspector.type_object", "object {}")],
      ["array", tStr("caeljson.inspector.type_array", "array []")],
    ].forEach(([val, lbl]) => {
      const opt = document.createElement("option");
      opt.value = val;
      opt.textContent = lbl;
      typeSel.appendChild(opt);
    });

    const valInput = document.createElement("input");
    valInput.id = "cj-insert-val";
    valInput.type = "text";
    valInput.className = "cj-input cj-mono";
    valInput.dir = "ltr";
    valInput.placeholder = tStr("caeljson.inspector.value_placeholder", "Value");
    valInput.autocomplete = "off";
    valInput.spellcheck = false;
    valInput.setAttribute("aria-label", tStr("caeljson.a11y.new_item_value", "New item value"));

    const boolSel = document.createElement("select");
    boolSel.id = "cj-insert-bool";
    boolSel.className = "cj-select hidden";
    boolSel.setAttribute("aria-label", tStr("caeljson.a11y.bool_value", "Boolean value"));
    ["true", "false"].forEach((v) => {
      const opt = document.createElement("option");
      opt.value = v;
      opt.textContent = v;
      boolSel.appendChild(opt);
    });

    const submitBtn = document.createElement("button");
    submitBtn.id = "cj-insert-submit";
    submitBtn.type = "button";
    submitBtn.className = "about-btn about-btn-primary";
    submitBtn.textContent = tStr("caeljson.editor.insert", "Insert");

    const cancelBtn = document.createElement("button");
    cancelBtn.id = "cj-insert-cancel";
    cancelBtn.type = "button";
    cancelBtn.className = "about-btn";
    cancelBtn.textContent = tStr("common.dialog.cancel", "Cancel");

    const err = document.createElement("div");
    err.id = "cj-insert-bar-err";
    err.className = "cj-insert-bar-err hidden";
    err.setAttribute("role", "alert");

    const syncBarType = () => {
      const target = state.insertBarTarget;
      const isJsonl = target && target.mode !== "json";
      if (isJsonl) {
        typeSel.classList.add("hidden");
        valInput.classList.remove("hidden");
        boolSel.classList.add("hidden");
        return;
      }
      typeSel.classList.remove("hidden");
      const t = typeSel.value;
      valInput.classList.toggle("hidden", t !== "string" && t !== "number");
      boolSel.classList.toggle("hidden", t !== "bool");
    };

    const doSubmit = () => {
      const t = state.insertBarTarget;
      if (!t || !state.summary) return;
      if (state.rawDirtyLocal) {
        showEditError(
          tStr(
            "caeljson.editor.err_apply_raw_insert",
            "Apply pending Raw editor changes before inserting.",
          ),
        );
        return;
      }
      if (t.mode === "jsonl_after") {
        postIpc("insert_jsonl_line_after", {
          doc_version: state.docVersion,
          line_idx: t.lineIdx,
          value: valInput.value,
          offset: state.sliceOffset,
          limit: SLICE_LIMIT,
        });
        return;
      }
      if (t.mode === "jsonl_append") {
        postIpc("add_jsonl_line", {
          doc_version: state.docVersion,
          value: valInput.value,
          offset: state.sliceOffset,
          limit: SLICE_LIMIT,
        });
        return;
      }
      const uiType = typeSel.value;
      let kind = uiType;
      let value = "";
      if (uiType === "object") {
        kind = "raw_json";
        value = "{}";
      } else if (uiType === "array") {
        kind = "raw_json";
        value = "[]";
      } else if (uiType === "bool") {
        value = boolSel.value;
      } else if (uiType === "null") {
        value = "";
      } else {
        value = valInput.value;
      }
      postIpc("add_node_child", {
        doc_version: state.docVersion,
        parent_id: t.parentId,
        key: t.parentKind === "object" ? keyInput.value : null,
        kind,
        value,
        offset: state.sliceOffset,
        limit: SLICE_LIMIT,
      });
    };

    typeSel.addEventListener("change", syncBarType);
    submitBtn.addEventListener("click", doSubmit);
    cancelBtn.addEventListener("click", () => closeInsertBar());
    bar.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        doSubmit();
      } else if (e.key === "Escape") {
        e.preventDefault();
        closeInsertBar();
      }
    });

    row.appendChild(title);
    row.appendChild(keyInput);
    row.appendChild(typeSel);
    row.appendChild(valInput);
    row.appendChild(boolSel);
    row.appendChild(submitBtn);
    row.appendChild(cancelBtn);
    bar.appendChild(row);
    bar.appendChild(err);
    pane.insertBefore(bar, split);
    return bar;
  }

  function updateInsertBarTitle(target) {
    const title = el("cj-insert-bar-title");
    if (!title || !target) return;
    if (target.mode === "jsonl_after") {
      title.textContent = tStr("caeljson.editor.insert_line_after", "Insert line after [{index}]", {
        index: formatNumber(target.lineIdx),
      });
    } else if (target.mode === "jsonl_append") {
      title.textContent = tStr("caeljson.editor.append_jsonl_line", "Append JSONL line");
    } else {
      const isObj = target.parentKind === "object";
      title.textContent = isObj
        ? tStr("caeljson.editor.insert_into", "Insert into {label}", {
            label: target.label || tStr("caeljson.context.object_fallback", "object"),
          })
        : tStr("caeljson.editor.append_to", "Append to {label}", {
            label: target.label || tStr("caeljson.context.array_fallback", "array"),
          });
    }
  }

  function refreshInsertBarLocale() {
    const bar = el("cj-insert-bar");
    if (!bar) return;
    bar.setAttribute("aria-label", tStr("caeljson.a11y.insert_item", "Insert item"));
    const keyInput = el("cj-insert-key");
    if (keyInput) {
      keyInput.placeholder = tStr("caeljson.inspector.key_name_placeholder", "Key name");
      keyInput.setAttribute(
        "aria-label",
        tStr("caeljson.a11y.new_property_key", "New property key"),
      );
    }
    const typeSel = el("cj-insert-type");
    if (typeSel) {
      typeSel.setAttribute("aria-label", tStr("caeljson.a11y.new_item_type", "New item type"));
      const typeLabels = {
        string: tStr("caeljson.inspector.type_string", "string"),
        number: tStr("caeljson.inspector.type_number", "number"),
        bool: tStr("caeljson.inspector.type_boolean", "boolean"),
        null: tStr("caeljson.inspector.type_null", "null"),
        object: tStr("caeljson.inspector.type_object", "object {}"),
        array: tStr("caeljson.inspector.type_array", "array []"),
      };
      Array.from(typeSel.options).forEach((opt) => {
        if (Object.hasOwn(typeLabels, opt.value)) opt.textContent = typeLabels[opt.value];
      });
    }
    const valInput = el("cj-insert-val");
    if (valInput) {
      valInput.setAttribute("aria-label", tStr("caeljson.a11y.new_item_value", "New item value"));
      if (state.insertBarTarget && state.insertBarTarget.mode === "json") {
        valInput.placeholder = tStr("caeljson.inspector.value_placeholder", "Value");
      }
    }
    const boolSel = el("cj-insert-bool");
    if (boolSel) {
      boolSel.setAttribute("aria-label", tStr("caeljson.a11y.bool_value", "Boolean value"));
    }
    const submitBtn = el("cj-insert-submit");
    if (submitBtn) submitBtn.textContent = tStr("caeljson.editor.insert", "Insert");
    const cancelBtn = el("cj-insert-cancel");
    if (cancelBtn) cancelBtn.textContent = tStr("common.dialog.cancel", "Cancel");
    if (state.insertBarTarget) updateInsertBarTitle(state.insertBarTarget);
  }

  function openInsertBar(target) {
    if (!target || !state.summary) return;
    if (state.rawDirtyLocal) {
      showEditError(
        tStr(
          "caeljson.editor.err_apply_raw_insert",
          "Apply pending Raw editor changes before inserting.",
        ),
      );
      return;
    }
    const bar = ensureInsertBarMounted();
    if (!bar) return;
    state.insertBarTarget = target;

    const keyInput = el("cj-insert-key");
    const typeSel = el("cj-insert-type");
    const valInput = el("cj-insert-val");
    const boolSel = el("cj-insert-bool");
    const err = el("cj-insert-bar-err");
    if (err) {
      err.textContent = "";
      err.classList.add("hidden");
    }

    updateInsertBarTitle(target);

    if (target.mode === "jsonl_after" || target.mode === "jsonl_append") {
      if (keyInput) keyInput.classList.add("hidden");
      if (typeSel) typeSel.classList.add("hidden");
      if (boolSel) boolSel.classList.add("hidden");
      if (valInput) {
        valInput.classList.remove("hidden");
        valInput.placeholder = '{"key": "value"}';
        valInput.value = "";
      }
      bar.classList.remove("hidden");
      valInput?.focus();
    } else {
      const isObj = target.parentKind === "object";
      if (keyInput) {
        keyInput.classList.toggle("hidden", !isObj);
        keyInput.value = "";
      }
      if (typeSel) {
        typeSel.classList.remove("hidden");
        typeSel.value = "string";
      }
      if (boolSel) boolSel.classList.add("hidden");
      if (valInput) {
        valInput.classList.remove("hidden");
        valInput.placeholder = tStr("caeljson.inspector.value_placeholder", "Value");
        valInput.value = "";
      }
      bar.classList.remove("hidden");
      (isObj ? keyInput : valInput)?.focus();
    }
  }

  function closeContextMenu() {
    if (state.contextMenuOutside) {
      document.removeEventListener("mousedown", state.contextMenuOutside, true);
      state.contextMenuOutside = null;
    }
    if (state.contextMenuKey) {
      document.removeEventListener("keydown", state.contextMenuKey, true);
      state.contextMenuKey = null;
    }
    if (state.contextMenuEl) {
      state.contextMenuEl.remove();
      state.contextMenuEl = null;
      return true;
    }
    return false;
  }

  function openRowContextMenu(row, clientX, clientY) {
    if (!row || !state.summary) return;
    closeContextMenu();
    if (window.CaelUI && window.CaelUI.getActivePopover()) {
      window.CaelUI.closeMenuPopover(false);
    }

    const root = el("popover-root") || document.body;
    const pop = document.createElement("div");
    pop.className = "cael-popover popover cael-menu-popover cj-context-menu";
    pop.setAttribute("role", "menu");
    pop.setAttribute("aria-label", tStr("caeljson.a11y.node_actions", "Node actions"));

    const isJsonl = state.summary.mode === "jsonl";
    const editable =
      !state.summary.read_only &&
      (isJsonl || !state.summary.has_syntax_errors) &&
      !row.is_opaque_capped;
    const items = [];

    if (isJsonl) {
      if (editable) {
        items.push({
          label: tStr("caeljson.context.edit_line", "Edit Line"),
          onClick: () => requestInlineEdit(row, "value"),
        });
        items.push({
          label: tStr("caeljson.context.insert_line_below", "Insert Line Below…"),
          onClick: () => openInsertBar({ mode: "jsonl_after", lineIdx: row.id }),
        });
        items.push({
          label: tStr("caeljson.context.append_line", "Append Line…"),
          onClick: () => openInsertBar({ mode: "jsonl_append" }),
        });
        items.push({
          label: tStr("caeljson.context.delete_line", "Delete Line"),
          onClick: () => {
            if (state.rawDirtyLocal) {
              showEditError(
                tStr(
                  "caeljson.editor.err_apply_raw_delete",
                  "Apply pending Raw editor changes before deleting.",
                ),
              );
              return;
            }
            postIpc("delete_jsonl_line", {
              doc_version: state.docVersion,
              line_idx: row.id,
              offset: state.sliceOffset,
              limit: SLICE_LIMIT,
            });
          },
        });
        items.push({ type: "divider" });
      }
    } else {
      if (editable && (row.kind === "object" || row.kind === "array")) {
        items.push({
          label:
            row.kind === "object"
              ? tStr("caeljson.context.insert_property", "Insert Property…")
              : tStr("caeljson.context.append_item", "Append Item…"),
          onClick: () =>
            openInsertBar({
              mode: "json",
              parentId: row.id,
              parentKind: row.kind,
              label: row.key_label,
            }),
        });
      }
      if (editable && row.parent_id !== null && row.parent_id !== undefined) {
        items.push({
          label:
            row.parent_kind === "object"
              ? tStr("caeljson.context.insert_sibling_property", "Insert Sibling Property…")
              : tStr("caeljson.context.append_sibling_item", "Append Sibling Item…"),
          onClick: () =>
            openInsertBar({
              mode: "json",
              parentId: row.parent_id,
              parentKind: row.parent_kind,
              label: tStr("caeljson.context.parent_fallback", "parent"),
            }),
        });
      }
      if (editable && row.kind !== "object" && row.kind !== "array") {
        items.push({
          label: tStr("caeljson.context.edit_value", "Edit Value"),
          onClick: () => requestInlineEdit(row, "value"),
        });
      }
      if (editable && row.has_key) {
        items.push({
          label: tStr("caeljson.context.rename_key", "Rename Key"),
          onClick: () => requestInlineEdit(row, "key"),
        });
      }
      if (editable && row.parent_id !== null && row.parent_id !== undefined) {
        items.push({
          label: tStr("caeljson.context.delete_node", "Delete Node"),
          onClick: () => {
            if (state.rawDirtyLocal) {
              showEditError(
                tStr(
                  "caeljson.editor.err_apply_raw_delete",
                  "Apply pending Raw editor changes before deleting.",
                ),
              );
              return;
            }
            postIpc("delete_node", {
              doc_version: state.docVersion,
              node_id: row.id,
              offset: state.sliceOffset,
              limit: SLICE_LIMIT,
            });
          },
        });
      }
      if (items.length > 0) items.push({ type: "divider" });
    }

    items.push({
      label: tStr("caeljson.menu.copy_value", "Copy Value"),
      onClick: () =>
        postIpc("copy_item", {
          doc_version: state.docVersion,
          item_id: row.id,
          mode: "value",
        }),
    });
    items.push({
      label: tStr("caeljson.menu.copy_jsonpath", "Copy JSONPath"),
      onClick: () =>
        postIpc("copy_item", {
          doc_version: state.docVersion,
          item_id: row.id,
          mode: "json_path",
        }),
    });
    items.push({
      label: tStr("caeljson.menu.copy_pretty_json", "Copy Pretty JSON"),
      onClick: () =>
        postIpc("copy_item", {
          doc_version: state.docVersion,
          item_id: row.id,
          mode: "pretty_json",
        }),
    });

    const buttons = [];
    items.forEach((entry) => {
      if (entry.type === "divider") {
        const div = document.createElement("div");
        div.className = "menu-divider";
        div.setAttribute("role", "separator");
        pop.appendChild(div);
        return;
      }
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "menu-item";
      btn.setAttribute("role", "menuitem");
      btn.textContent = entry.label;
      btn.addEventListener("click", () => {
        closeContextMenu();
        entry.onClick();
      });
      pop.appendChild(btn);
      buttons.push(btn);
    });

    pop.style.left = `${Math.max(4, clientX)}px`;
    pop.style.top = `${Math.max(4, clientY)}px`;
    root.appendChild(pop);

    // Clamp inside viewport after layout measurement
    const rect = pop.getBoundingClientRect();
    const clampedX = Math.max(4, Math.min(window.innerWidth - rect.width - 4, clientX));
    const clampedY = Math.max(4, Math.min(window.innerHeight - rect.height - 4, clientY));
    pop.style.left = `${clampedX}px`;
    pop.style.top = `${clampedY}px`;

    state.contextMenuEl = pop;
    state.contextMenuOutside = (e) => {
      if (!pop.contains(e.target)) closeContextMenu();
    };
    state.contextMenuKey = (e) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        closeContextMenu();
        return;
      }
      const idx = buttons.indexOf(document.activeElement);
      if (e.key === "ArrowDown") {
        e.preventDefault();
        buttons[(idx + 1 + buttons.length) % buttons.length]?.focus();
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        buttons[(idx - 1 + buttons.length) % buttons.length]?.focus();
      } else if (e.key === "Home") {
        e.preventDefault();
        buttons[0]?.focus();
      } else if (e.key === "End") {
        e.preventDefault();
        buttons[buttons.length - 1]?.focus();
      }
    };
    document.addEventListener("mousedown", state.contextMenuOutside, true);
    document.addEventListener("keydown", state.contextMenuKey, true);
    buttons[0]?.focus({ preventScroll: true });
  }

  function selectRow(itemId, rowIdx, focusRow = false) {
    state.selectedItemId = itemId;
    state.selectedRowIdx = rowIdx;
    const container = el("viewport-rows");
    if (container) {
      container.querySelectorAll(".cj-row").forEach((r) => {
        const isSel = Number(r.getAttribute("data-item-id")) === itemId;
        r.classList.toggle("selected", isSel);
        r.setAttribute("aria-selected", isSel ? "true" : "false");
        r.setAttribute("tabindex", isSel ? "0" : "-1");
        if (isSel && focusRow) r.focus({ preventScroll: true });
      });
    }
    if (state.summary) {
      postIpc("inspect_item", {
        doc_version: state.docVersion,
        item_id: itemId,
      });
    }
  }

  function renderViewport() {
    const vp = el("viewport");
    const spacer = el("viewport-spacer");
    const rowsEl = el("viewport-rows");
    if (!vp || !spacer || !rowsEl || !state.summary) return;

    const total = Math.max(0, Number(state.summary.visible_count) || 0);
    const rh = getRowHeight();
    spacer.style.height = `${total * rh}px`;
    rowsEl.style.transform = `translateY(${state.sliceOffset * rh}px)`;

    const frag = document.createDocumentFragment();
    state.rows.forEach((row, i) => {
      const globalIdx = state.sliceOffset + i;
      const div = document.createElement("div");
      const isSelected = row.id === state.selectedItemId;
      div.className = isSelected ? "cj-row selected" : "cj-row";
      div.setAttribute("role", "row");
      div.setAttribute("aria-rowindex", String(globalIdx + 1));
      div.setAttribute("aria-level", String((Number(row.depth) || 0) + 1));
      div.setAttribute("aria-selected", isSelected ? "true" : "false");
      div.setAttribute("data-item-id", String(row.id));
      div.setAttribute("data-row-idx", String(globalIdx));
      div.setAttribute("tabindex", isSelected ? "0" : "-1");
      if (row.expandable) {
        div.setAttribute("aria-expanded", row.expanded ? "true" : "false");
      }
      div.style.setProperty("--row-indent", String(Math.min(Number(row.depth) || 0, 48)));

      if (row.expandable) {
        const tw = document.createElement("button");
        tw.type = "button";
        tw.className = "cj-twist";
        tw.tabIndex = -1;
        tw.setAttribute(
          "aria-label",
          row.expanded
            ? tStr("caeljson.a11y.collapse_node", "Collapse node")
            : tStr("caeljson.a11y.expand_node", "Expand node"),
        );
        tw.setAttribute("aria-expanded", row.expanded ? "true" : "false");
        const icons = window.CaelUI?.ICONS;
        if (icons) {
          tw.innerHTML = row.expanded ? icons.chevronDown : icons.chevronRight;
        } else {
          tw.textContent = row.expanded ? "▾" : "▸";
        }
        tw.addEventListener("click", (e) => {
          e.stopPropagation();
          postIpc("toggle_expand", {
            doc_version: state.docVersion,
            node_id: row.id,
            offset: state.sliceOffset,
            limit: SLICE_LIMIT,
          });
        });
        div.appendChild(tw);
      } else {
        const ph = document.createElement("span");
        ph.className = "cj-twist-placeholder";
        ph.setAttribute("aria-hidden", "true");
        div.appendChild(ph);
      }

      const keySpan = document.createElement("span");
      keySpan.className = "cj-key";
      keySpan.textContent = String(row.key_label || "");
      keySpan.title = String(row.key_label || "");
      div.appendChild(keySpan);

      const colon = document.createElement("span");
      colon.className = "cj-colon";
      colon.setAttribute("aria-hidden", "true");
      colon.textContent = state.summary.mode === "jsonl" ? " " : ":";
      div.appendChild(colon);

      const valSpan = document.createElement("span");
      valSpan.className = `cj-val cj-val-${row.kind || "string"}`;
      valSpan.textContent = String(row.value_preview || "");
      div.appendChild(valSpan);

      if (row.is_opaque_capped) {
        const b = document.createElement("span");
        b.className = "cj-badge cj-badge-warn";
        b.textContent = tStr("caeljson.inspector.badge_capped", "capped");
        div.appendChild(b);
      } else if (row.has_bidi) {
        const b = document.createElement("span");
        b.className = "cj-badge cj-badge-warn";
        b.textContent = tStr("caeljson.inspector.badge_bidi", "BiDi");
        div.appendChild(b);
      }

      div.addEventListener("click", () => {
        selectRow(row.id, globalIdx, true);
      });
      div.addEventListener("dblclick", (e) => {
        const clickedKey = Boolean(e.target instanceof Element && e.target.closest(".cj-key"));
        const isJsonl = state.summary?.mode === "jsonl";
        if (clickedKey && !isJsonl && row.has_key) {
          e.stopPropagation();
          requestInlineEdit(row, "key");
          return;
        }
        if (row.expandable) {
          postIpc("toggle_expand", {
            doc_version: state.docVersion,
            node_id: row.id,
            offset: state.sliceOffset,
            limit: SLICE_LIMIT,
          });
          return;
        }
        if (isJsonl || (row.kind !== "object" && row.kind !== "array")) {
          e.stopPropagation();
          requestInlineEdit(row, "value");
        }
      });

      frag.appendChild(div);
    });

    rowsEl.replaceChildren(frag);
  }

  function requestSliceForScroll() {
    const vp = el("viewport");
    if (!vp || !state.summary) return;
    const total = Math.max(0, Number(state.summary.visible_count) || 0);
    if (total === 0) return;
    const topIdx = Math.floor(vp.scrollTop / getRowHeight());
    const maxOffset = Math.max(0, total - SLICE_LIMIT);
    const offset = Math.max(0, Math.min(maxOffset, topIdx - OVERSCAN_ROWS));
    if (offset === state.lastSliceReqOffset && state.rows.length > 0) return;
    state.lastSliceReqOffset = offset;
    postIpc("get_slice", {
      doc_version: state.docVersion,
      offset,
      limit: SLICE_LIMIT,
    });
  }

  function handleViewportKeydown(e) {
    if (!state.summary || state.rows.length === 0) return;
    const total = Number(state.summary.visible_count) || 0;
    if (total === 0) return;
    const curGlobal = state.selectedRowIdx >= 0 ? state.selectedRowIdx : state.sliceOffset;
    const localIdx = curGlobal - state.sliceOffset;
    const curRow = localIdx >= 0 && localIdx < state.rows.length ? state.rows[localIdx] : null;
    const vp = el("viewport");

    const moveTo = (targetIdx) => {
      const clamped = Math.max(0, Math.min(total - 1, targetIdx));
      if (vp) {
        const rh = getRowHeight();
        const top = clamped * rh;
        const bot = top + rh;
        if (top < vp.scrollTop) vp.scrollTop = top;
        else if (bot > vp.scrollTop + vp.clientHeight) {
          vp.scrollTop = bot - vp.clientHeight;
        }
      }
      const nextLocal = clamped - state.sliceOffset;
      if (nextLocal >= 0 && nextLocal < state.rows.length) {
        selectRow(state.rows[nextLocal].id, clamped, true);
      } else {
        state.selectedRowIdx = clamped;
        const offset = Math.max(0, clamped - OVERSCAN_ROWS);
        state.lastSliceReqOffset = offset;
        postIpc("get_slice", {
          doc_version: state.docVersion,
          offset,
          limit: SLICE_LIMIT,
        });
      }
    };

    if (e.key === "ArrowDown") {
      e.preventDefault();
      moveTo(curGlobal + 1);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      moveTo(curGlobal - 1);
    } else if (e.key === "PageDown") {
      e.preventDefault();
      moveTo(curGlobal + 20);
    } else if (e.key === "PageUp") {
      e.preventDefault();
      moveTo(curGlobal - 20);
    } else if (e.key === "Home") {
      e.preventDefault();
      moveTo(0);
    } else if (e.key === "End") {
      e.preventDefault();
      moveTo(total - 1);
    } else if (e.key === "Enter" || e.key === " ") {
      if (curRow && curRow.expandable) {
        e.preventDefault();
        postIpc("toggle_expand", {
          doc_version: state.docVersion,
          node_id: curRow.id,
          offset: state.sliceOffset,
          limit: SLICE_LIMIT,
        });
      }
    } else if (e.key === "ArrowRight") {
      if (curRow && curRow.expandable && !curRow.expanded) {
        e.preventDefault();
        postIpc("toggle_expand", {
          doc_version: state.docVersion,
          node_id: curRow.id,
          offset: state.sliceOffset,
          limit: SLICE_LIMIT,
        });
      }
    } else if (e.key === "ArrowLeft") {
      if (curRow && curRow.expandable && curRow.expanded) {
        e.preventDefault();
        postIpc("toggle_expand", {
          doc_version: state.docVersion,
          node_id: curRow.id,
          offset: state.sliceOffset,
          limit: SLICE_LIMIT,
        });
      }
    }
  }

  function openFindBar() {
    const bar = el("find-bar");
    const input = el("find-input");
    if (!bar || !input) return;
    bar.classList.remove("hidden");
    input.focus();
    input.select();
  }

  function closeFindBar() {
    const bar = el("find-bar");
    if (!bar || bar.classList.contains("hidden")) return false;
    bar.classList.add("hidden");
    if (state.searchQueryId > 0) {
      postIpc("cancel_search", {
        doc_version: state.docVersion,
        query_id: state.searchQueryId,
      });
    }
    setProgress(false);
    const vp = el("viewport");
    if (vp && !vp.classList.contains("hidden")) vp.focus({ preventScroll: true });
    return true;
  }

  function updateFindStatus() {
    const cnt = el("find-count");
    const prevBtn = el("find-prev");
    const nextBtn = el("find-next");
    if (!cnt) return;
    const total = state.searchHits.length;
    if (total === 0) {
      cnt.textContent = el("find-input")?.value.trim()
        ? `${formatNumber(0)}/${formatNumber(0)}`
        : "";
      if (prevBtn) prevBtn.disabled = true;
      if (nextBtn) nextBtn.disabled = true;
      return;
    }
    const currentStr = formatNumber(state.searchHitIdx + 1);
    const visibleStr = formatNumber(total);
    if (state.searchCountCapped) {
      cnt.textContent = tStr("caeljson.find.of_total_capped", "{current}/{visible} of {total}+", {
        current: currentStr,
        visible: visibleStr,
        total: formatNumber(state.searchTotal),
      });
    } else if (state.searchTotal > total) {
      cnt.textContent = tStr("caeljson.find.of_total", "{current}/{visible} of {total}", {
        current: currentStr,
        visible: visibleStr,
        total: formatNumber(state.searchTotal),
      });
    } else {
      cnt.textContent = `${currentStr}/${visibleStr}`;
    }
    if (prevBtn) prevBtn.disabled = false;
    if (nextBtn) nextBtn.disabled = false;
  }

  function jumpToSearchHit(delta) {
    if (state.searchHits.length === 0 || !state.summary) return;
    const len = state.searchHits.length;
    state.searchHitIdx = (((state.searchHitIdx + delta) % len) + len) % len;
    updateFindStatus();
    const hit = state.searchHits[state.searchHitIdx];
    postIpc("reveal_search_hit", {
      doc_version: state.docVersion,
      item_id: hit.item_id,
      limit: SLICE_LIMIT,
    });
  }

  function triggerSearch() {
    const input = el("find-input");
    if (!input || !state.summary) return;
    const query = input.value;
    state.searchQueryId += 1;
    const qid = state.searchQueryId;
    if (!query.trim()) {
      state.searchHits = [];
      state.searchHitIdx = -1;
      state.searchTotal = 0;
      state.searchCountCapped = false;
      updateFindStatus();
      setProgress(false);
      postIpc("cancel_search", {
        doc_version: state.docVersion,
        query_id: qid,
      });
      return;
    }
    setProgress(true, "searching", query.trim());
    postIpc("search", {
      doc_version: state.docVersion,
      query_id: qid,
      query,
    });
  }

  function applyThemePayload(payload) {
    if (!payload) return;
    if (payload.effective_theme) {
      document.documentElement.setAttribute("data-theme", payload.effective_theme);
      state.boot.effective_theme = payload.effective_theme;
    }
    if (payload.theme_mode) {
      document.documentElement.setAttribute("data-theme-mode", payload.theme_mode);
      state.boot.theme_mode = payload.theme_mode;
    }
    if (typeof payload.color_theme === "string") {
      state.boot.color_theme = payload.color_theme;
    }
    if (typeof payload.accent_light === "string") {
      state.boot.accent_light = payload.accent_light;
    }
    if (typeof payload.accent_dark === "string") {
      state.boot.accent_dark = payload.accent_dark;
    }
    if (typeof payload.theme_css === "string") {
      const styleEl = document.getElementById("cael-theme-style");
      if (styleEl) styleEl.textContent = payload.theme_css;
      window.CaelUI?.clearAccentPreviewCss?.();
    }
    state.activeAccentPrefsApi?.sync({
      accentLight: state.boot.accent_light || "default",
      accentDark: state.boot.accent_dark || "default",
      effectiveTheme:
        document.documentElement.getAttribute("data-theme") ||
        state.boot.effective_theme ||
        "light",
    });
    if (typeof payload.boost_contrast === "boolean") {
      state.boot.boost_contrast = payload.boost_contrast;
      document.documentElement.setAttribute(
        "data-contrast",
        payload.boost_contrast ? "high" : "standard",
      );
    }
    if (typeof payload.backdrop_blur === "boolean") {
      state.boot.backdrop_blur = payload.backdrop_blur;
      document.documentElement.setAttribute(
        "data-backdrop-blur",
        payload.backdrop_blur ? "on" : "off",
      );
    }
    if (typeof payload.font_size === "number") {
      state.boot.font_size = payload.font_size;
      document.documentElement.style.setProperty("--viewer-font-size", `${payload.font_size}px`);
    }
    if (typeof payload.ui_font === "string") {
      state.boot.ui_font = payload.ui_font;
    }
    if (typeof payload.mono_font === "string") {
      state.boot.mono_font = payload.mono_font;
    }
    if (window.CaelUI?.applyFontPreferences) {
      window.CaelUI.applyFontPreferences({
        uiFont: state.boot.ui_font,
        monoFont: state.boot.mono_font,
      });
    }
    state.activeFontPrefsApi?.updateLists({
      uiFont: state.boot.ui_font,
      monoFont: state.boot.mono_font,
    });
    if (typeof payload.zoom_percent === "number") {
      state.boot.zoom_percent = payload.zoom_percent;
      applyZoomVars();
      if (state.summary) renderViewport();
    }
    if (typeof payload.show_inspector === "boolean") {
      state.boot.show_inspector = payload.show_inspector;
      syncInspectorVisibility();
    }
    if (typeof payload.indent_size === "number") {
      state.boot.indent_size = payload.indent_size;
    }
    if (typeof payload.open_format === "string") {
      state.boot.open_format = payload.open_format;
    }
    if (typeof payload.save_format === "string") {
      state.boot.save_format = payload.save_format;
    }
    if (typeof payload.always_on_top === "boolean") {
      state.boot.always_on_top = payload.always_on_top;
    }
    if (typeof payload.match_titlebar_color === "boolean") {
      state.boot.match_titlebar_color = payload.match_titlebar_color;
    }
    if (typeof payload.mica_backdrop === "boolean") {
      state.boot.mica_backdrop = payload.mica_backdrop;
    }
    if (typeof payload.gpu_acceleration === "boolean") {
      state.boot.gpu_acceleration = payload.gpu_acceleration;
    }
    if (typeof payload.show_memory_metrics === "boolean") {
      state.boot.show_memory_metrics = payload.show_memory_metrics;
      syncMemoryPolling();
    }
    if (typeof payload.is_registered === "boolean") {
      state.boot.is_registered = payload.is_registered;
    }
    renderToolbar();
    updateStatusBar();
  }

  function syncMemoryPolling() {
    if (state.memoryTimer) {
      clearInterval(state.memoryTimer);
      state.memoryTimer = 0;
    }
    if (!state.boot.show_memory_metrics) {
      state.lastMetricsText = "";
      state.lastMetricsTitle = "";
      updateStatusBar();
      return;
    }
    updateStatusBar();
    postIpc("request_memory_metrics");
    state.memoryTimer = setInterval(() => {
      postIpc("request_memory_metrics");
    }, 5000);
  }

  function makePrefRow(labelText, controlEl, labelForId = "") {
    const row = document.createElement("div");
    row.className = "pop-row";
    if (labelText) {
      const lbl = labelForId ? document.createElement("label") : document.createElement("div");
      lbl.className = "pop-label";
      if (labelForId) lbl.setAttribute("for", labelForId);
      lbl.textContent = labelText;
      row.appendChild(lbl);
    }
    if (controlEl) row.appendChild(controlEl);
    return row;
  }

  function makePrefCheck(id, checked, labelText, onChange) {
    const lbl = document.createElement("label");
    lbl.className = "pop-check";
    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.id = id;
    cb.checked = Boolean(checked);
    cb.addEventListener("change", () => onChange(cb.checked));
    const span = document.createElement("span");
    span.textContent = labelText;
    lbl.appendChild(cb);
    lbl.appendChild(span);
    return lbl;
  }

  function openPreferences(activeTab, preserveFocus) {
    if (!window.CaelUI) return;
    const UI = window.CaelUI;
    const i18nPayload =
      (I18n && typeof I18n.getPayload === "function" ? I18n.getPayload() : null) ||
      state.boot.i18n ||
      {};
    const themes = Array.isArray(state.boot.themes) ? state.boot.themes : [];

    const categories = [
      {
        id: "appearance",
        label: tStr("caeljson.prefs.cat_appearance", "Appearance"),
        render: (panel, ctx) => {
          panel.textContent = "";

          const seg = document.createElement("div");
          seg.className = "seg-group three";
          [
            ["system", tStr("common.toolbar.theme_system", "System")],
            ["light", tStr("common.toolbar.theme_light", "Light")],
            ["dark", tStr("common.toolbar.theme_dark", "Dark")],
          ].forEach(([modeId, modeLabel]) => {
            const btn = document.createElement("button");
            btn.type = "button";
            btn.className =
              state.boot.theme_mode === modeId ? "seg-btn active cael-active" : "seg-btn";
            btn.setAttribute("data-pref-mode", modeId);
            btn.textContent = modeLabel;
            btn.addEventListener("click", () => {
              postIpc("set_theme_mode", { mode: modeId });
              state.boot.theme_mode = modeId;
              ctx.rerender();
            });
            seg.appendChild(btn);
          });
          panel.appendChild(makePrefRow(tStr("caeljson.prefs.theme_mode", "Theme Mode"), seg));

          const themeSel = document.createElement("select");
          themeSel.className = "pop-select";
          themeSel.id = "pref-color-theme";
          const orderedThemes =
            typeof UI.orderThemes === "function" ? UI.orderThemes(themes) : themes;
          orderedThemes.forEach((t) => {
            const opt = document.createElement("option");
            opt.value = t.id;
            const label =
              typeof UI.themeDisplayName === "function"
                ? UI.themeDisplayName(t)
                : String(t.name || t.id || "");
            opt.textContent = t.is_user
              ? tStr("caeljson.prefs.user_theme_suffix", "{name} (User)", { name: label })
              : label;
            if (t.id === state.boot.color_theme) opt.selected = true;
            themeSel.appendChild(opt);
          });
          themeSel.addEventListener("change", (e) => {
            postIpc("set_color_theme", { id: e.target.value });
          });
          panel.appendChild(
            makePrefRow(
              tStr("caeljson.prefs.color_theme", "Color Theme"),
              themeSel,
              "pref-color-theme",
            ),
          );

          state.activeAccentPrefsApi = UI.buildAccentPrefsSection({
            accentLight: state.boot.accent_light || "default",
            accentDark: state.boot.accent_dark || "default",
            effectiveTheme:
              document.documentElement.getAttribute("data-theme") ||
              state.boot.effective_theme ||
              "light",
            onChange: (mode, value) => {
              const key = mode === "dark" ? "accent_dark" : "accent_light";
              state.boot[key] = value;
              postIpc("set_pref", { key, value });
            },
          });
          panel.appendChild(state.activeAccentPrefsApi.element);

          state.activeThemeActionsApi = UI.buildThemeActionsSection({
            deferReloadStatus: true,
            warnings: state.themeWarnings,
            onOpenFolder: () => postIpc("open_themes_folder", {}),
            onExportCurrent: () => postIpc("export_theme", {}),
            onReload: () => postIpc("reload_themes", {}),
          });
          panel.appendChild(state.activeThemeActionsApi.element);

          const checksRow = document.createElement("div");
          checksRow.className = "pop-row";
          checksRow.appendChild(
            makePrefCheck(
              "pref-boost-contrast",
              state.boot.boost_contrast,
              tStr("caeljson.prefs.boost_contrast", "Boost UI contrast (WCAG 2.1 AA)"),
              (checked) => postIpc("set_pref", { key: "boost_contrast", value: checked }),
            ),
          );
          checksRow.appendChild(
            makePrefCheck(
              "pref-backdrop-blur",
              state.boot.backdrop_blur,
              tStr("caeljson.prefs.backdrop_blur", "Enable modal backdrop blur"),
              (checked) => postIpc("set_pref", { key: "backdrop_blur", value: checked }),
            ),
          );
          if (state.boot.is_windows) {
            checksRow.appendChild(
              makePrefCheck(
                "pref-titlebar-color",
                state.boot.match_titlebar_color,
                tStr("caeljson.prefs.match_titlebar", "Match window titlebar color"),
                (checked) => postIpc("set_pref", { key: "match_titlebar_color", value: checked }),
              ),
            );
            checksRow.appendChild(
              makePrefCheck(
                "pref-mica",
                state.boot.mica_backdrop,
                tStr("caeljson.prefs.mica_backdrop", "Enable Windows Mica backdrop"),
                (checked) => postIpc("set_pref", { key: "mica_backdrop", value: checked }),
              ),
            );
          }
          panel.appendChild(checksRow);

          const fontInput = document.createElement("input");
          fontInput.id = "pref-font-size";
          fontInput.type = "range";
          fontInput.min = "10";
          fontInput.max = "24";
          fontInput.step = "1";
          fontInput.value = String(state.boot.font_size);
          fontInput.addEventListener("change", (e) => {
            postIpc("set_pref", { key: "font_size", value: Number(e.target.value) });
          });
          panel.appendChild(
            makePrefRow(
              tStr("caeljson.prefs.font_size", "Viewer Font Size ({size}px)", {
                size: formatNumber(state.boot.font_size),
              }),
              fontInput,
              "pref-font-size",
            ),
          );

          const indentInput = document.createElement("input");
          indentInput.id = "pref-indent-size";
          indentInput.type = "range";
          indentInput.min = "2";
          indentInput.max = "8";
          indentInput.step = "2";
          indentInput.value = String(state.boot.indent_size);
          indentInput.addEventListener("change", (e) => {
            postIpc("set_pref", { key: "indent_size", value: Number(e.target.value) });
          });
          panel.appendChild(
            makePrefRow(
              tStr("caeljson.prefs.indent_size", "Pretty JSON Indent ({size} spaces)", {
                size: formatNumber(state.boot.indent_size),
              }),
              indentInput,
              "pref-indent-size",
            ),
          );

          if (!state.systemFonts && !state.loadingSystemFonts) {
            state.loadingSystemFonts = true;
            postIpc("list_fonts", {});
          }
          state.activeFontPrefsApi = UI.buildFontPrefsSection({
            uiFont: state.boot.ui_font || "default",
            monoFont: state.boot.mono_font || "default",
            systemFonts: state.systemFonts,
            userFonts: state.userFonts,
            loadingSystemFonts: state.loadingSystemFonts,
            onUiFontChange: (value) => postIpc("set_pref", { key: "ui_font", value }),
            onMonoFontChange: (value) => postIpc("set_pref", { key: "mono_font", value }),
            onOpenFontsFolder: () => postIpc("open_fonts_folder", {}),
            onReloadFonts: () => postIpc("reload_fonts", {}),
          });
          panel.appendChild(state.activeFontPrefsApi.element);
        },
      },
      UI.buildLanguagePrefsCategory({
        configLanguage: i18nPayload.config_language,
        activeLocale: i18nPayload.active_locale,
        systemLocale: i18nPayload.system_locale,
        availableLocales: i18nPayload.available_locales,
        localesDirDisplay: i18nPayload.locales_dir_display,
        sharedLocalesDirDisplay: i18nPayload.shared_locales_dir_display,
        loadWarnings: i18nPayload.load_warnings,
        onChange: (language) => postIpc("set_language", { language }),
        onReload: () => postIpc("reload_locales"),
        onOpenFolder: () => postIpc("open_locales_folder"),
        onExportTemplate: () => postIpc("export_locale_template", { mode: "english" }),
        onExportCurrent: () => postIpc("export_locale_template", { mode: "current" }),
      }),
      {
        id: "formatting",
        label: tStr("caeljson.prefs.cat_formatting", "Formatting"),
        render: (panel) => {
          panel.textContent = "";

          const openSel = document.createElement("select");
          openSel.className = "pop-select";
          openSel.id = "pref-open-format";
          const curOpen = state.boot.open_format || "pretty";
          [
            ["pretty", tStr("caeljson.prefs.format_pretty_default", "Pretty (Default)")],
            ["original", tStr("caeljson.prefs.format_original", "Original")],
            ["minified", tStr("caeljson.prefs.format_minified", "Minified")],
          ].forEach(([val, lbl]) => {
            const opt = document.createElement("option");
            opt.value = val;
            opt.textContent = lbl;
            if (curOpen === val) opt.selected = true;
            openSel.appendChild(opt);
          });
          openSel.addEventListener("change", (e) => {
            state.boot.open_format = e.target.value;
            postIpc("set_pref", { key: "open_format", value: e.target.value });
          });
          panel.appendChild(
            makePrefRow(
              tStr("caeljson.prefs.open_format", "Open JSON As"),
              openSel,
              "pref-open-format",
            ),
          );

          const saveSel = document.createElement("select");
          saveSel.className = "pop-select";
          saveSel.id = "pref-save-format";
          const curSave = state.boot.save_format || "original";
          [
            ["original", tStr("caeljson.prefs.format_original_default", "Original (Default)")],
            ["pretty", tStr("caeljson.prefs.format_pretty", "Pretty")],
            ["minified", tStr("caeljson.prefs.format_minified", "Minified")],
          ].forEach(([val, lbl]) => {
            const opt = document.createElement("option");
            opt.value = val;
            opt.textContent = lbl;
            if (curSave === val) opt.selected = true;
            saveSel.appendChild(opt);
          });
          saveSel.addEventListener("change", (e) => {
            state.boot.save_format = e.target.value;
            postIpc("set_pref", { key: "save_format", value: e.target.value });
          });
          panel.appendChild(
            makePrefRow(
              tStr("caeljson.prefs.save_format", "Save JSON As"),
              saveSel,
              "pref-save-format",
            ),
          );

          const noteRow = document.createElement("div");
          noteRow.className = "pop-row";
          const note = document.createElement("p");
          note.className = "menu-caption";
          note.textContent = tStr(
            "caeljson.prefs.format_note",
            "Applies to editable JSON files (≤ 25 MiB). Large, read-only, malformed, and JSONL files always open untouched. Clicking Pretty or Minify explicitly overrides the Save format for the current document until saved.",
          );
          noteRow.appendChild(note);
          panel.appendChild(noteRow);
        },
      },
      {
        id: "performance",
        label: tStr("caeljson.prefs.cat_performance", "Performance"),
        render: (panel) => {
          panel.textContent = "";
          const checksRow = document.createElement("div");
          checksRow.className = "pop-row";
          checksRow.appendChild(
            makePrefCheck(
              "pref-ram",
              state.boot.show_memory_metrics,
              tStr("caeljson.prefs.show_ram", "Show RAM usage in status bar (opt-in)"),
              (checked) => postIpc("set_pref", { key: "show_memory_metrics", value: checked }),
            ),
          );
          checksRow.appendChild(
            makePrefCheck(
              "pref-gpu",
              state.boot.gpu_acceleration,
              tStr("caeljson.prefs.gpu_accel", "Enable GPU acceleration (applies on restart)"),
              (checked) => postIpc("set_pref", { key: "gpu_acceleration", value: checked }),
            ),
          );
          panel.appendChild(checksRow);
        },
      },
      {
        id: "desktop",
        label: tStr("caeljson.prefs.cat_desktop", "Desktop"),
        render: (panel) => {
          panel.textContent = "";

          const assocRow = document.createElement("div");
          assocRow.className = "pop-row";
          const assocLabel = document.createElement("div");
          assocLabel.className = "pop-label";
          appendTextWithLtrExtIsolates(
            assocLabel,
            tStr("caeljson.prefs.file_assoc", "File Associations (.json, .jsonl, .ndjson)"),
          );
          assocRow.appendChild(assocLabel);
          const assocBtns = document.createElement("div");
          assocBtns.className = "cj-copy-actions";
          const regBtn = document.createElement("button");
          regBtn.type = "button";
          regBtn.className = "about-btn";
          regBtn.id = "pref-register";
          regBtn.textContent = tStr("caeljson.prefs.register_per_user", "Register Per-User");
          regBtn.addEventListener("click", () => postIpc("register_assoc"));
          const unregBtn = document.createElement("button");
          unregBtn.type = "button";
          unregBtn.className = "about-btn";
          unregBtn.id = "pref-unregister";
          unregBtn.textContent = tStr("caeljson.prefs.unregister", "Unregister");
          unregBtn.addEventListener("click", () => postIpc("unregister_assoc"));
          assocBtns.appendChild(regBtn);
          assocBtns.appendChild(unregBtn);
          assocRow.appendChild(assocBtns);
          panel.appendChild(assocRow);

          const storageRow = document.createElement("div");
          storageRow.className = "pop-row";
          const storageLabel = document.createElement("div");
          storageLabel.className = "pop-label";
          storageLabel.textContent = tStr("caeljson.prefs.storage_history", "Storage & History");
          storageRow.appendChild(storageLabel);
          const storageBtns = document.createElement("div");
          storageBtns.className = "cj-copy-actions";
          const cfgBtn = document.createElement("button");
          cfgBtn.type = "button";
          cfgBtn.className = "about-btn";
          cfgBtn.id = "pref-open-config";
          cfgBtn.textContent = tStr("caeljson.prefs.open_config_folder", "Open Config Folder");
          cfgBtn.addEventListener("click", () => postIpc("open_config_folder"));
          const clearBtn = document.createElement("button");
          clearBtn.type = "button";
          clearBtn.className = "about-btn";
          clearBtn.id = "pref-clear-recent";
          clearBtn.textContent = tStr("caeljson.menu.clear_recent", "Clear Recent Files");
          clearBtn.addEventListener("click", () => postIpc("clear_recent_files"));
          storageBtns.appendChild(cfgBtn);
          storageBtns.appendChild(clearBtn);
          storageRow.appendChild(storageBtns);
          panel.appendChild(storageRow);
        },
      },
    ];

    UI.openPrefsModal({
      title: tStr("common.prefs.title", "Preferences"),
      categories,
      activeTab,
      preserveFocus: preserveFocus === true,
      onClose: () => {
        window.CaelUI?.clearAccentPreviewCss?.();
        state.activeFontPrefsApi = null;
        state.activeThemeActionsApi = null;
        state.activeAccentPrefsApi = null;
      },
    });
  }

  function openAbout() {
    if (!window.CaelUI) return;
    window.CaelUI.openAboutModal({
      name: state.boot.app_name || "CaelJSON",
      version: state.boot.version || "0.6.0",
      description: tStr("caeljson.app.description", state.boot.description || ""),
      repoUrl: state.boot.repo_url,
      licenseUrl: state.boot.license_url,
      iconUrl: "/icon-128.png",
      onCheckUpdates: () => {
        postIpc("check_updates");
      },
      onOpenUrl: (url) => {
        postIpc("open_external", { url });
      },
    });
  }

  function openPalette() {
    if (!window.CaelUI) return;
    const UI = window.CaelUI;
    const cmdBadge = tStr("common.palette.badge_cmd", "Cmd");
    const themeBadge = tStr("caeljson.palette.badge_theme", "Theme");
    const items = [
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.menu.new_file", "New File"),
        sub: "Ctrl+N",
        run: () => postIpc("new_document"),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.menu.open_file_ellipsis", "Open File…"),
        sub: "Ctrl+O",
        run: () => postIpc("open_dialog"),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.menu.save", "Save"),
        sub: "Ctrl+S",
        run: () => requestSave(false),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.menu.save_as_ellipsis", "Save As…"),
        sub: "Ctrl+Shift+S",
        run: () => requestSave(true),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.menu.undo", "Undo"),
        sub: "Ctrl+Z",
        run: () => requestUndo(),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.menu.redo", "Redo"),
        sub: "Ctrl+Y",
        run: () => requestRedo(),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.palette.pretty_or_compact", "Pretty JSON / Compact JSONL Lines"),
        sub: tStr("caeljson.palette.sub_edit", "Edit"),
        run: () => requestFormat(false),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.menu.minify_json", "Minify JSON"),
        sub: tStr("caeljson.palette.sub_edit", "Edit"),
        run: () => requestFormat(true),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.palette.switch_tree", "Switch to Tree View"),
        sub: tStr("caeljson.palette.sub_view", "View"),
        run: () => setViewMode("tree"),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.palette.switch_split", "Switch to Split View"),
        sub: tStr("caeljson.palette.sub_view", "View"),
        run: () => setViewMode("split"),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.palette.switch_raw", "Switch to Raw Editor View"),
        sub: tStr("caeljson.palette.sub_view", "View"),
        run: () => setViewMode("raw"),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.palette.reload_file", "Reload File"),
        sub: "Ctrl+R / F5",
        run: () => {
          if (state.summary) postIpc("reload", { doc_version: state.docVersion });
        },
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.palette.find_keys", "Find Keys, Paths, or Values"),
        sub: "Ctrl+F",
        run: () => openFindBar(),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.palette.toggle_inspector", "Toggle Inspector Panel"),
        sub: tStr("caeljson.palette.sub_view", "View"),
        run: () => toggleInspector(),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.menu.expand_all", "Expand All"),
        sub: tStr("caeljson.palette.sub_json_mode", "JSON mode"),
        run: () => {
          if (state.summary && state.summary.mode === "json") {
            postIpc("expand_shallow", {
              doc_version: state.docVersion,
              max_depth: 512,
              offset: 0,
              limit: SLICE_LIMIT,
            });
          }
        },
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.palette.expand_shallow", "Expand Shallow (2 levels)"),
        sub: tStr("caeljson.palette.sub_json_mode", "JSON mode"),
        run: () => {
          if (state.summary && state.summary.mode === "json") {
            postIpc("expand_shallow", {
              doc_version: state.docVersion,
              max_depth: 2,
              offset: 0,
              limit: SLICE_LIMIT,
            });
          }
        },
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.menu.collapse_all", "Collapse All"),
        sub: tStr("caeljson.palette.sub_json_mode", "JSON mode"),
        run: () => {
          if (state.summary && state.summary.mode === "json") {
            postIpc("collapse_all", {
              doc_version: state.docVersion,
              offset: 0,
              limit: SLICE_LIMIT,
            });
          }
        },
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.menu.zoom_in", "Zoom In"),
        sub: "Ctrl+=",
        run: () => setZoomPercent(getZoomPercent() + ZOOM_STEP),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.menu.zoom_out", "Zoom Out"),
        sub: "Ctrl+-",
        run: () => setZoomPercent(getZoomPercent() - ZOOM_STEP),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.palette.reset_zoom_100", "Reset Zoom (100%)"),
        sub: "Ctrl+0",
        run: () => setZoomPercent(100),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.palette.cycle_theme", "Cycle Theme Mode (System / Light / Dark)"),
        sub: "Ctrl+Shift+T",
        run: () => postIpc("cycle_theme_mode"),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.palette.toggle_pin", "Toggle Always on Top"),
        sub: "Ctrl+Shift+P",
        run: () => postIpc("toggle_always_on_top"),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.menu.copy_file_path", "Copy File Path"),
        sub: tStr("caeljson.palette.sub_current_file", "Current file"),
        run: () => {
          if (state.summary) postIpc("copy_file_path", { doc_version: state.docVersion });
        },
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: revealLabel(),
        sub: tStr("caeljson.palette.sub_current_file", "Current file"),
        run: () => postIpc("reveal_current_file"),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.menu.preferences", "Preferences…"),
        sub: "Ctrl+,",
        run: () => openPreferences(),
      },
      {
        badge: cmdBadge,
        mode: "commands",
        title: tStr("caeljson.palette.about", "About CaelJSON"),
        sub: tStr("caeljson.palette.sub_version_updates", "Version & updates"),
        run: () => openAbout(),
      },
    ];

    const themes = Array.isArray(state.boot.themes) ? state.boot.themes : [];
    const orderedThemes = typeof UI.orderThemes === "function" ? UI.orderThemes(themes) : themes;
    orderedThemes.forEach((t) => {
      const baseLabel =
        typeof UI.themeDisplayName === "function"
          ? UI.themeDisplayName(t)
          : String(t.name || t.id || "");
      const displayLabel = t.is_user
        ? tStr("caeljson.prefs.user_theme_suffix", "{name} (User)", { name: baseLabel })
        : baseLabel;
      items.push({
        badge: themeBadge,
        mode: "themes",
        title: displayLabel,
        sub: t.id,
        run: () => postIpc("set_color_theme", { id: t.id }),
      });
    });

    UI.openCommandPalette({
      placeholder: tStr("caeljson.palette.placeholder", "Type to search commands or themes…"),
      hints: [
        { prefix: ">", label: tStr("common.palette.hint_commands", "commands") },
        { prefix: "@", label: tStr("common.palette.hint_themes", "themes") },
      ],
      getItems: () => items,
    });
  }

  function copyTextToClipboard(text, label) {
    const value = String(text ?? "");
    const notify = () => {
      if (window.CaelUI) {
        window.CaelUI.showToast(tStr("caeljson.toast.copied", "{label} copied", { label }));
      }
    };
    if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
      navigator.clipboard.writeText(value).then(notify, () => fallbackCopy(value, notify));
      return;
    }
    fallbackCopy(value, notify);
  }

  function fallbackCopy(value, onDone) {
    const ta = document.createElement("textarea");
    ta.value = value;
    ta.setAttribute("readonly", "");
    ta.style.position = "fixed";
    ta.style.left = "-9999px";
    document.body.appendChild(ta);
    ta.select();
    try {
      document.execCommand("copy");
      onDone();
    } catch (_err) {
      if (window.CaelUI) {
        window.CaelUI.showToast(tStr("caeljson.toast.copy_failed", "Copy failed"));
      }
    }
    document.body.removeChild(ta);
  }

  function refreshRawPaneLocale() {
    if (!state.rawMounted) return;
    const editor = el("raw-editor");
    if (editor) {
      editor.setAttribute("aria-label", tStr("caeljson.a11y.raw_editor", "Raw JSON editor"));
    }
    const diagBar = el("raw-diag-bar");
    if (diagBar) {
      diagBar.dir = getActiveDir();
    }
    const jumpBtn = el("btn-raw-jump-err");
    if (jumpBtn) {
      jumpBtn.textContent = tStr("caeljson.editor.raw_go_to_error", "Go to Error");
    }
    const applyBtn = el("btn-raw-apply");
    if (applyBtn) {
      applyBtn.textContent = tStr("caeljson.editor.raw_apply_tree", "Apply to Tree");
    }
    if (!state.rawDiagHasEditError) {
      updateRawDiagBar(state.rawLastDiagnostics);
    }
  }

  function refreshInspectorLocale() {
    const info = state.currentInspect;
    if (!info || info.doc_version !== state.docVersion) return;
    const typeEl = el("insp-type");
    if (typeEl) {
      const childCount = Number(info.child_count);
      const children =
        childCount > 0
          ? ` (${tStr("caeljson.count.items", "{count} items", { count: childCount })})`
          : "";
      typeEl.textContent = `${info.kind_label || "value"}${children}`;
    }
    const sizeEl = el("insp-size");
    if (sizeEl) sizeEl.replaceChildren(makeLtrBdi(formatBytes(info.byte_size)));
    const previewEl = el("insp-preview");
    if (previewEl && info.truncated) {
      previewEl.textContent = `${info.preview}\n\n${tStr("caeljson.inspector.truncated", "… (truncated for display)")}`;
    }
    const isJsonl = state.summary?.mode === "jsonl";
    const addLabel = el("insp-add-label");
    if (addLabel && !isJsonl && info.can_add_child) {
      addLabel.textContent =
        info.kind === "object"
          ? tStr("caeljson.inspector.add_object_property", "Add Object Property")
          : tStr("caeljson.inspector.append_array_item", "Append Array Item");
    }
  }

  function handleI18nUpdated(payload) {
    if (!payload || typeof payload !== "object") return;
    state.boot.i18n = payload;
    if (I18n && typeof I18n.init === "function") {
      I18n.init(payload);
    }

    state.boot.description = tStr("caeljson.app.description", state.boot.description || "");
    syncDocumentTitle();
    renderToolbar();
    renderRecentFiles();
    updateFindStatus();

    if (state.progressActive) {
      const text = el("work-progress-label");
      if (text) {
        text.textContent =
          state.progressKind === "custom"
            ? state.progressArg
            : progressLabelForState(state.progressKind, state.progressArg);
      }
    }

    const conflictBanner = el("conflict-banner");
    if (conflictBanner && !conflictBanner.classList.contains("hidden")) {
      showConflictBanner(state.conflictFileName);
    }

    refreshRawPaneLocale();
    refreshInsertBarLocale();

    if (state.summary) {
      renderViewport();
    }
    if (state.currentInspect) {
      refreshInspectorLocale();
    }
    if (state.boot.show_memory_metrics && state.lastMemoryMetrics) {
      const totalStr = formatBytes(state.lastMemoryMetrics.total_bytes);
      state.lastMetricsText = tStr("caeljson.status.ram_label", "RAM {total}", {
        total: totalStr,
      });
      state.lastMetricsTitle = tStr(
        "caeljson.status.ram_tooltip",
        "Host: {app} · WebView: {webview} ({procs} procs)",
        {
          app: formatBytes(state.lastMemoryMetrics.app_bytes),
          webview: formatBytes(state.lastMemoryMetrics.webview_bytes),
          procs: formatNumber(state.lastMemoryMetrics.webview_processes),
        },
      );
    }
    updateStatusBar();

    const prefsModal = el("prefs-modal");
    if (prefsModal && !prefsModal.classList.contains("hidden")) {
      const activeTabBtn = prefsModal.querySelector(
        ".prefs-nav-btn[aria-current='page'], .prefs-nav-btn.active",
      );
      const activeTab = activeTabBtn?.getAttribute("data-prefs-tab") || "language";
      openPreferences(activeTab, true);
    }
  }

  window.onI18nUpdated = handleI18nUpdated;

  // Public backend -> frontend event sink
  window.CaelJsonApp = {
    onFontsListed: (fonts) => {
      if (!fonts || typeof fonts !== "object") return;
      state.systemFonts = fonts;
      state.loadingSystemFonts = false;
      state.activeFontPrefsApi?.updateLists({
        systemFonts: state.systemFonts,
        loadingSystemFonts: false,
      });
    },
    onUserFontsUpdated: (payload) => {
      if (!payload || typeof payload !== "object") return;
      state.userFonts = payload;
      window.CaelUI?.syncUserFontFaces(state.userFonts.faces);
      state.activeFontPrefsApi?.updateLists({
        userFonts: state.userFonts,
      });
    },
    onThemesReloaded: (payload) => {
      if (!payload || typeof payload !== "object") return;
      if (Array.isArray(payload.themes)) state.boot.themes = payload.themes;
      if (Array.isArray(payload.theme_warnings)) state.themeWarnings = payload.theme_warnings;
      if (typeof payload.accent_light === "string") {
        state.boot.accent_light = payload.accent_light;
      }
      if (typeof payload.accent_dark === "string") {
        state.boot.accent_dark = payload.accent_dark;
      }
      if (typeof payload.theme_css === "string") {
        const themeStyle = document.getElementById("cael-theme-style");
        if (themeStyle) themeStyle.textContent = payload.theme_css;
        window.CaelUI?.clearAccentPreviewCss?.();
      }
      state.activeAccentPrefsApi?.sync({
        accentLight: state.boot.accent_light || "default",
        accentDark: state.boot.accent_dark || "default",
        effectiveTheme:
          document.documentElement.getAttribute("data-theme") ||
          state.boot.effective_theme ||
          "light",
      });
      const themeSel = document.getElementById("pref-color-theme");
      if (themeSel) {
        const UI = window.CaelUI;
        const current = state.boot.color_theme || "default";
        themeSel.textContent = "";
        const ordered =
          UI && typeof UI.orderThemes === "function"
            ? UI.orderThemes(state.boot.themes || [])
            : state.boot.themes || [];
        ordered.forEach((t) => {
          const opt = document.createElement("option");
          opt.value = t.id;
          const label =
            UI && typeof UI.themeDisplayName === "function"
              ? UI.themeDisplayName(t)
              : String(t.name || t.id || "");
          opt.textContent = t.is_user
            ? tStr("caeljson.prefs.user_theme_suffix", "{name} (User)", { name: label })
            : label;
          themeSel.appendChild(opt);
        });
        themeSel.value = ordered.some((t) => t.id === current) ? current : "default";
      }
      state.activeThemeActionsApi?.updateWarnings(
        state.themeWarnings,
        tStr("common.prefs.theme.reloaded", "Themes reloaded."),
      );
    },
    onLoading: (fileName) => {
      setProgress(true, "indexing", fileName || "");
    },
    onDocumentLoaded: (payload) => {
      setProgress(false);
      if (!payload || typeof payload.doc_version !== "number") return;
      if (payload.doc_version < state.docVersion) return;
      if (state.rawDebounceTimer) {
        clearTimeout(state.rawDebounceTimer);
        state.rawDebounceTimer = 0;
      }
      state.docVersion = payload.doc_version;
      state.editGen = Number(payload.edit_gen) || 0;
      state.summary = payload.summary;
      state.rows = Array.isArray(payload.rows) ? payload.rows : [];
      state.sliceOffset = Number(payload.offset) || 0;
      state.lastSliceReqOffset = state.sliceOffset;
      state.selectedItemId = null;
      state.selectedRowIdx = -1;
      state.viewMode = "tree";
      state.rawDirtyLocal = false;
      state.rawMarkSent = false;
      state.rawIncomingChunks = null;
      state.rawLoadedEditGen = -1;
      state.rawFirstError = null;
      state.rawLastDiagnostics = [];
      state.rawDiagHasEditError = false;
      state.rawEditErrorText = "";
      if (state.rawMounted) {
        updateRawDiagBar(payload.summary?.diagnostics || []);
      }
      state.searchQueryId = 0;
      state.searchHits = [];
      state.searchHitIdx = -1;
      state.searchTotal = 0;
      state.searchCountCapped = false;
      updateFindStatus();
      clearInspector();
      closeInlineTreeEditor(false);
      closeInsertBar();
      closeContextMenu();
      hideConflictBanner();

      if (Array.isArray(payload.recent_files)) {
        state.boot.recent_files = payload.recent_files;
        renderRecentFiles();
      }

      const empty = el("empty-state");
      const split = el("view-split");
      const vp = el("viewport");
      if (empty) empty.classList.add("hidden");
      if (split) split.classList.remove("hidden");
      applyViewModeClasses();
      if (vp) vp.scrollTop = 0;

      syncDocumentTitle();
      renderToolbar();
      updateStatusBar();
      renderViewport();

      if (payload.summary.read_only && payload.summary.read_only_reason) {
        showBanner(payload.summary.read_only_reason, false);
      } else if (payload.summary.diagnostics && payload.summary.diagnostics.length > 0) {
        const first = payload.summary.diagnostics[0];
        showBanner(first.message, first.severity === "error");
      } else {
        hideBanner();
      }

      if (state.rows.length > 0) {
        selectRow(state.rows[0].id, 0, false);
      }
      if (window.CaelUI) {
        window.CaelUI.announce(
          tStr("caeljson.status.loaded_announce", "Loaded {name} ({mode})", {
            name: payload.summary.file_name,
            mode: payload.summary.mode.toUpperCase(),
          }),
        );
      }
    },
    onDocUpdated: (payload) => {
      if (!payload || payload.doc_version !== state.docVersion || !state.summary) return;
      state.editGen = Number(payload.edit_gen) || 0;
      state.summary = payload.summary;
      state.rows = Array.isArray(payload.rows) ? payload.rows : [];
      state.sliceOffset = Number(payload.offset) || 0;
      state.lastSliceReqOffset = state.sliceOffset;
      state.rawDirtyLocal = false;
      state.rawMarkSent = false;
      clearEditError();
      closeInlineTreeEditor(false);
      closeInsertBar();

      if (typeof payload.selected_item_id === "number") {
        state.selectedItemId = payload.selected_item_id;
      }
      if (typeof payload.selected_row_idx === "number") {
        state.selectedRowIdx = payload.selected_row_idx;
      }

      syncDocumentTitle();
      renderToolbar();
      updateStatusBar();
      renderViewport();

      if (payload.summary.diagnostics && payload.summary.diagnostics.length > 0) {
        const first = payload.summary.diagnostics[0];
        showBanner(first.message, first.severity === "error");
      } else if (payload.summary.read_only && payload.summary.read_only_reason) {
        showBanner(payload.summary.read_only_reason, false);
      } else {
        hideBanner();
      }

      if (state.rawMounted) {
        updateRawDiagBar(payload.summary.diagnostics);
        if (payload.sync_raw && state.viewMode !== "tree" && state.summary.raw_editable) {
          postIpc("request_raw_text", { doc_version: state.docVersion });
        } else if (!payload.sync_raw) {
          state.rawLoadedEditGen = state.editGen;
        }
      }

      if (payload.inspection) {
        renderInspector({ doc_version: payload.doc_version, ...payload.inspection });
      } else if (state.selectedItemId !== null) {
        postIpc("inspect_item", {
          doc_version: state.docVersion,
          item_id: state.selectedItemId,
        });
      }
    },
    onRawBegin: (payload) => {
      if (!payload || payload.doc_version !== state.docVersion) return;
      state.rawIncomingChunks = {
        editGen: Number(payload.edit_gen) || 0,
        parts: [],
      };
    },
    onRawChunk: (payload) => {
      if (!payload || payload.doc_version !== state.docVersion || !state.rawIncomingChunks) return;
      if ((Number(payload.edit_gen) || 0) !== state.rawIncomingChunks.editGen) return;
      state.rawIncomingChunks.parts.push(String(payload.data || ""));
    },
    onRawEnd: (payload) => {
      if (!payload || payload.doc_version !== state.docVersion || !state.rawIncomingChunks) return;
      if ((Number(payload.edit_gen) || 0) !== state.rawIncomingChunks.editGen) return;
      const fullText = state.rawIncomingChunks.parts.join("");
      const editGen = state.rawIncomingChunks.editGen;
      state.rawIncomingChunks = null;
      if (!state.rawMounted) return;
      const editor = el("raw-editor");
      if (editor) {
        editor.value = fullText;
        state.rawLoadedEditGen = editGen;
        state.rawDirtyLocal = false;
        state.rawMarkSent = false;
        updateRawDiagBar(state.summary?.diagnostics || []);
      }
    },
    onRawDiagnostics: (payload) => {
      if (
        !payload ||
        payload.doc_version !== state.docVersion ||
        payload.edit_seq !== state.rawEditSeq
      ) {
        return;
      }
      if (state.rawMounted) updateRawDiagBar(payload.diagnostics);
    },
    onRequestRawFlushForSave: (payload) => {
      if (!payload || payload.doc_version !== state.docVersion) return;
      sendRawSync(true, "save");
    },
    onEditError: (msg) => {
      showEditError(msg);
    },
    onExternalConflict: (payload) => {
      if (!payload || payload.doc_version !== state.docVersion) return;
      showConflictBanner(payload.file_name);
    },
    onConflictCleared: () => {
      hideConflictBanner();
    },
    onSummaryUpdated: (payload) => {
      if (!payload || payload.doc_version !== state.docVersion || !state.summary) return;
      state.editGen = Number(payload.edit_gen) || 0;
      state.summary = payload.summary;
      state.rawDirtyLocal = false;
      state.rawMarkSent = false;
      state.rawLoadedEditGen = state.editGen;
      syncDocumentTitle();
      renderToolbar();
      updateStatusBar();
    },
    onSlice: (payload) => {
      if (!payload || payload.doc_version !== state.docVersion || !state.summary) return;
      state.rows = Array.isArray(payload.rows) ? payload.rows : [];
      state.sliceOffset = Number(payload.offset) || 0;
      if (typeof payload.visible_count === "number") {
        state.summary.visible_count = payload.visible_count;
        updateStatusBar();
      }
      renderViewport();
      if (typeof payload.reveal_row_idx === "number") {
        const vp = el("viewport");
        if (vp) {
          const targetTop = payload.reveal_row_idx * getRowHeight();
          vp.scrollTop = Math.max(0, targetTop - Math.floor(vp.clientHeight / 2));
        }
        if (typeof payload.reveal_item_id === "number") {
          selectRow(payload.reveal_item_id, payload.reveal_row_idx, false);
        }
      }
    },
    onInspect: (payload) => {
      renderInspector(payload);
    },
    onSearchResult: (payload) => {
      if (
        !payload ||
        payload.doc_version !== state.docVersion ||
        payload.query_id !== state.searchQueryId
      ) {
        return;
      }
      setProgress(false);
      if (payload.cancelled) return;
      state.searchHits = Array.isArray(payload.hits) ? payload.hits : [];
      state.searchTotal = Number(payload.total_matches) || 0;
      state.searchCountCapped = Boolean(payload.count_capped);
      state.searchHitIdx = state.searchHits.length > 0 ? 0 : -1;
      updateFindStatus();
      if (state.searchHits.length > 0) {
        const hit = state.searchHits[0];
        postIpc("reveal_search_hit", {
          doc_version: state.docVersion,
          item_id: hit.item_id,
          limit: SLICE_LIMIT,
        });
      }
    },
    onClipboardText: (payload) => {
      if (!payload) return;
      copyTextToClipboard(
        payload.text,
        payload.label || tStr("caeljson.toast.label_value", "Value"),
      );
    },
    onThemeUpdated: (payload) => {
      applyThemePayload(payload);
    },
    onI18nUpdated: handleI18nUpdated,
    onRecentFiles: (files) => {
      state.boot.recent_files = Array.isArray(files) ? files : [];
      renderRecentFiles();
    },
    onMemoryMetrics: (m) => {
      if (!m || !state.boot.show_memory_metrics) return;
      state.lastMemoryMetrics = m;
      const totalStr = formatBytes(m.total_bytes);
      const text = tStr("caeljson.status.ram_label", "RAM {total}", { total: totalStr });
      const title = tStr(
        "caeljson.status.ram_tooltip",
        "Host: {app} · WebView: {webview} ({procs} procs)",
        {
          app: formatBytes(m.app_bytes),
          webview: formatBytes(m.webview_bytes),
          procs: formatNumber(m.webview_processes),
        },
      );
      state.lastMetricsText = text;
      state.lastMetricsTitle = title;
      const memEl = el("sb-metrics");
      if (memEl) {
        renderMetricsElement(memEl, m);
      } else {
        updateStatusBar();
      }
    },
    onUpdateResult: (res) => {
      if (window.CaelUI) window.CaelUI.setUpdateResult(res);
    },
    onDialog: (spec) => {
      setProgress(false);
      if (window.CaelUI) {
        window.CaelUI.openAppDialog(spec, (choice) => {
          if (spec && spec.id > 0) {
            postIpc("dialog_response", { id: spec.id, choice });
          }
        });
      }
    },
    onToast: (message) => {
      if (window.CaelUI) window.CaelUI.showToast(message);
    },
    onLoadError: (msg) => {
      setProgress(false);
      showBanner(msg, true);
    },
  };

  function wireDomEvents() {
    el("btn-empty-open")?.addEventListener("click", () => postIpc("open_dialog"));
    el("btn-empty-new")?.addEventListener("click", () => postIpc("new_document"));
    el("diagnostic-banner-close")?.addEventListener("click", () => hideBanner());
    el("btn-conflict-reload")?.addEventListener("click", () => {
      postIpc("resolve_external_conflict", {
        doc_version: state.docVersion,
        choice: "reload",
      });
    });
    el("btn-conflict-keep")?.addEventListener("click", () => {
      postIpc("resolve_external_conflict", {
        doc_version: state.docVersion,
        choice: "keep",
      });
    });

    el("insp-type-select")?.addEventListener("change", syncInspectorValueTypeControl);
    el("insp-add-type")?.addEventListener("change", syncInspectorAddTypeControl);

    el("btn-rename-key")?.addEventListener("click", () => {
      if (!state.summary || state.selectedItemId === null) return;
      if (state.rawDirtyLocal) {
        showEditError(
          tStr(
            "caeljson.editor.err_apply_raw_inspector",
            "Apply pending Raw editor changes before editing in the Inspector.",
          ),
        );
        return;
      }
      const keyInput = el("insp-key-input");
      if (!keyInput) return;
      postIpc("rename_node_key", {
        doc_version: state.docVersion,
        node_id: state.selectedItemId,
        new_key: keyInput.value,
        offset: state.sliceOffset,
        limit: SLICE_LIMIT,
      });
    });

    el("btn-apply-val")?.addEventListener("click", () => {
      if (!state.summary || state.selectedItemId === null) return;
      if (state.rawDirtyLocal) {
        showEditError(
          tStr(
            "caeljson.editor.err_apply_raw_inspector",
            "Apply pending Raw editor changes before editing in the Inspector.",
          ),
        );
        return;
      }
      const isJsonl = state.summary.mode === "jsonl";
      const valInput = el("insp-val-input");
      if (isJsonl) {
        postIpc("edit_jsonl_line", {
          doc_version: state.docVersion,
          line_idx: state.selectedItemId,
          value: valInput ? valInput.value : "",
          offset: state.sliceOffset,
          limit: SLICE_LIMIT,
        });
        return;
      }
      const typeSel = el("insp-type-select");
      const boolSel = el("insp-bool-select");
      const kind = typeSel ? typeSel.value : "string";
      const value =
        kind === "bool" ? boolSel?.value || "true" : kind === "null" ? "" : valInput?.value || "";
      postIpc("edit_node_value", {
        doc_version: state.docVersion,
        node_id: state.selectedItemId,
        kind,
        value,
        offset: state.sliceOffset,
        limit: SLICE_LIMIT,
      });
    });

    el("btn-add-child")?.addEventListener("click", () => {
      if (!state.summary || state.selectedItemId === null || !state.currentInspect) return;
      if (state.rawDirtyLocal) {
        showEditError(
          tStr(
            "caeljson.editor.err_apply_raw_inspector",
            "Apply pending Raw editor changes before editing in the Inspector.",
          ),
        );
        return;
      }
      const isObj = state.currentInspect.kind === "object";
      const keyEl = el("insp-add-key");
      const typeSel = el("insp-add-type");
      const valInput = el("insp-add-val");
      const boolSel = el("insp-add-bool");
      const uiType = typeSel ? typeSel.value : "string";
      let kind = uiType;
      let value = "";
      if (uiType === "object") {
        kind = "raw_json";
        value = "{}";
      } else if (uiType === "array") {
        kind = "raw_json";
        value = "[]";
      } else if (uiType === "bool") {
        value = boolSel?.value || "true";
      } else if (uiType === "null") {
        value = "";
      } else {
        value = valInput?.value || "";
      }
      postIpc("add_node_child", {
        doc_version: state.docVersion,
        parent_id: state.selectedItemId,
        key: isObj ? (keyEl?.value ?? "") : null,
        kind,
        value,
        offset: state.sliceOffset,
        limit: SLICE_LIMIT,
      });
    });

    el("btn-delete-node")?.addEventListener("click", () => {
      if (!state.summary || state.selectedItemId === null) return;
      if (state.rawDirtyLocal) {
        showEditError(
          tStr(
            "caeljson.editor.err_apply_raw_inspector",
            "Apply pending Raw editor changes before editing in the Inspector.",
          ),
        );
        return;
      }
      postIpc("delete_node", {
        doc_version: state.docVersion,
        node_id: state.selectedItemId,
        offset: state.sliceOffset,
        limit: SLICE_LIMIT,
      });
    });

    el("btn-jsonl-add-line")?.addEventListener("click", () => {
      if (!state.summary) return;
      if (state.rawDirtyLocal) {
        showEditError(
          tStr(
            "caeljson.editor.err_apply_raw_inspector",
            "Apply pending Raw editor changes before editing in the Inspector.",
          ),
        );
        return;
      }
      const input = el("insp-jsonl-add-val");
      postIpc("add_jsonl_line", {
        doc_version: state.docVersion,
        value: input ? input.value : "{}",
        offset: state.sliceOffset,
        limit: SLICE_LIMIT,
      });
      if (input) input.value = "";
    });

    el("btn-jsonl-delete-line")?.addEventListener("click", () => {
      if (!state.summary || state.selectedItemId === null) return;
      if (state.rawDirtyLocal) {
        showEditError(
          tStr(
            "caeljson.editor.err_apply_raw_inspector",
            "Apply pending Raw editor changes before editing in the Inspector.",
          ),
        );
        return;
      }
      postIpc("delete_jsonl_line", {
        doc_version: state.docVersion,
        line_idx: state.selectedItemId,
        offset: state.sliceOffset,
        limit: SLICE_LIMIT,
      });
    });

    el("btn-copy-value")?.addEventListener("click", () => {
      if (state.summary && state.selectedItemId !== null) {
        postIpc("copy_item", {
          doc_version: state.docVersion,
          item_id: state.selectedItemId,
          mode: "value",
        });
      }
    });
    el("btn-copy-path")?.addEventListener("click", () => {
      if (state.summary && state.selectedItemId !== null) {
        postIpc("copy_item", {
          doc_version: state.docVersion,
          item_id: state.selectedItemId,
          mode: "json_path",
        });
      }
    });
    el("btn-copy-pretty")?.addEventListener("click", () => {
      if (state.summary && state.selectedItemId !== null) {
        postIpc("copy_item", {
          doc_version: state.docVersion,
          item_id: state.selectedItemId,
          mode: "pretty_json",
        });
      }
    });

    const findInput = el("find-input");
    findInput?.addEventListener("input", () => {
      if (state.searchTimer) clearTimeout(state.searchTimer);
      state.searchTimer = setTimeout(triggerSearch, 140);
    });
    findInput?.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        if (state.searchHits.length > 0 && !state.searchTimer) {
          jumpToSearchHit(e.shiftKey ? -1 : 1);
        } else {
          if (state.searchTimer) {
            clearTimeout(state.searchTimer);
            state.searchTimer = 0;
          }
          triggerSearch();
        }
      } else if (e.key === "Escape") {
        e.preventDefault();
        closeFindBar();
      }
    });
    el("find-prev")?.addEventListener("click", () => jumpToSearchHit(-1));
    el("find-next")?.addEventListener("click", () => jumpToSearchHit(1));
    el("find-close")?.addEventListener("click", () => closeFindBar());

    const vp = el("viewport");
    if (vp) {
      vp.addEventListener("keydown", handleViewportKeydown);
      vp.addEventListener("contextmenu", (e) => {
        if (!state.summary) return;
        const rowEl = e.target instanceof Element ? e.target.closest(".cj-row") : null;
        if (!rowEl) return;
        e.preventDefault();
        const itemId = Number(rowEl.getAttribute("data-item-id"));
        const rowIdx = Number(rowEl.getAttribute("data-row-idx"));
        const row = state.rows.find((r) => r.id === itemId);
        if (!row) return;
        selectRow(itemId, rowIdx, false);
        openRowContextMenu(row, e.clientX, e.clientY);
      });
      vp.addEventListener(
        "scroll",
        () => {
          if (!state.scrollRaf) {
            state.scrollRaf = requestAnimationFrame(() => {
              state.scrollRaf = 0;
              requestSliceForScroll();
            });
          }
          if (!("onscrollend" in window)) {
            if (state.scrollEndTimer) clearTimeout(state.scrollEndTimer);
            state.scrollEndTimer = setTimeout(() => {
              state.scrollEndTimer = 0;
              requestSliceForScroll();
            }, 100);
          }
        },
        { passive: true },
      );
      if ("onscrollend" in window) {
        vp.addEventListener("scrollend", () => requestSliceForScroll(), { passive: true });
      }
    }

    document.addEventListener("keydown", (e) => {
      if (e.altKey || e.metaKey || !e.ctrlKey) return;
      const key = e.key.toLowerCase();
      if (key !== "z" && key !== "y") return;
      if (document.querySelector('[aria-modal="true"]:not(.hidden)')) return;
      const tgt = e.target instanceof HTMLElement ? e.target : null;
      const allowNative =
        tgt &&
        tgt.id !== "raw-editor" &&
        tgt.closest('input, textarea, select, [contenteditable="true"], [contenteditable=""]');
      if (allowNative) return;
      if (!state.summary) return;
      e.preventDefault();
      if (key === "y" || (key === "z" && e.shiftKey)) {
        requestRedo();
      } else {
        requestUndo();
      }
    });

    if (window.CaelUI) {
      window.CaelUI.wireGlobalShortcuts({
        onNew: () => postIpc("new_document"),
        onOpen: () => postIpc("open_dialog"),
        onSave: () => requestSave(false),
        onSaveAs: () => requestSave(true),
        onReload: () => {
          if (state.summary) postIpc("reload", { doc_version: state.docVersion });
        },
        onFind: () => openFindBar(),
        onCommandPalette: () => openPalette(),
        onPreferences: () => openPreferences(),
        onCycleTheme: () => postIpc("cycle_theme_mode"),
        onAlwaysOnTop: () => postIpc("toggle_always_on_top"),
        onZoomIn: () => setZoomPercent(getZoomPercent() + ZOOM_STEP),
        onZoomOut: () => setZoomPercent(getZoomPercent() - ZOOM_STEP),
        onZoomReset: () => setZoomPercent(100),
        onContextMenu: () => {
          if (!state.summary || state.selectedItemId === null) return;
          const row = state.rows.find((r) => r.id === state.selectedItemId);
          if (!row) return;
          const rowEl = el("viewport-rows")?.querySelector(`.cj-row[data-item-id="${row.id}"]`);
          if (!rowEl) return;
          const rect = rowEl.getBoundingClientRect();
          openRowContextMenu(row, rect.left + 40, rect.bottom);
        },
        onEscape: () => {
          if (closeContextMenu()) return true;
          if (window.CaelUI.getActivePopover()) {
            window.CaelUI.closeMenuPopover(true);
            return true;
          }
          if (closeInlineTreeEditor(true)) return true;
          if (closeInsertBar()) return true;
          return closeFindBar();
        },
      });
    }
  }

  window.CaelUI?.syncUserFontFaces(state.userFonts.faces);
  window.CaelUI?.applyFontPreferences({
    uiFont: state.boot.ui_font || "default",
    monoFont: state.boot.mono_font || "default",
  });
  applyZoomVars();
  syncInspectorVisibility();
  syncDocumentTitle();
  renderRecentFiles();
  renderToolbar();
  updateStatusBar();
  wireDomEvents();
  syncMemoryPolling();
})();
