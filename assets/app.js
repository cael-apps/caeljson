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

  const boot = window.__BOOT__ || {};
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
    lastMetricsText: "",
    lastMetricsTitle: "",
    inspectVersion: 0,
    inlineEdit: null,
    pendingInlineEdit: null,
    insertBarTarget: null,
    contextMenuEl: null,
    contextMenuOutside: null,
    contextMenuKey: null,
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
    return state.boot.is_windows ? "Reveal in Explorer" : "Reveal in File Manager";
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
    const n = Number(bytes) || 0;
    if (n < 1024) return `${n} B`;
    if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KiB`;
    if (n < 1024 * 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(2)} MiB`;
    return `${(n / (1024 * 1024 * 1024)).toFixed(2)} GiB`;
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
      const li = document.createElement("li");
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "cj-recent-btn";
      btn.textContent = String(fp);
      btn.title = String(fp);
      btn.addEventListener("click", () => {
        postIpc("open_path", { path: String(fp) });
      });
      li.appendChild(btn);
      list.appendChild(li);
    });
  }

  function setProgress(active, label = "Working…") {
    const wrap = el("progress-bar-wrap");
    const text = el("work-progress-label");
    if (!wrap) return;
    if (active) {
      if (text) text.textContent = label;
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
    if (text) {
      text.textContent = fileName
        ? `"${fileName}" changed on disk. You have unsaved edits.`
        : "This file changed on disk. You have unsaved edits.";
    }
    banner.classList.remove("hidden");
  }

  function hideConflictBanner() {
    const banner = el("conflict-banner");
    if (banner) banner.classList.add("hidden");
  }

  function showEditError(msg) {
    const box = el("insp-edit-error");
    if (box) {
      box.textContent = String(msg || "");
      box.classList.remove("hidden");
    }
    const barErr = el("cj-insert-bar-err");
    if (barErr && state.insertBarTarget) {
      barErr.textContent = String(msg || "");
      barErr.classList.remove("hidden");
    }
    const rawMsg = el("raw-diag-msg");
    const rawBar = el("raw-diag-bar");
    if (state.rawMounted && state.viewMode !== "tree" && rawMsg && rawBar) {
      rawMsg.textContent = String(msg || "");
      rawBar.classList.add("has-error");
      rawBar.classList.remove("is-ok");
    }
    const inspector = el("inspector");
    if ((!inspector || inspector.classList.contains("hidden")) && window.CaelUI) {
      window.CaelUI.showToast(String(msg || ""));
    }
  }

  function clearEditError() {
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
    const firstErr = list.find((d) => d.severity === "error");
    const firstWarn = list.find((d) => d.severity === "warning");
    state.rawFirstError = firstErr || firstWarn || null;
    if (firstErr) {
      bar.classList.add("has-error");
      bar.classList.remove("is-ok");
      msg.textContent = `Line ${firstErr.line}, Col ${firstErr.column}: ${firstErr.message}`;
      if (jumpBtn) jumpBtn.classList.remove("hidden");
    } else if (firstWarn) {
      bar.classList.remove("has-error", "is-ok");
      msg.textContent = firstWarn.message;
      if (jumpBtn) jumpBtn.classList.add("hidden");
    } else {
      bar.classList.remove("has-error");
      bar.classList.add("is-ok");
      msg.textContent = "Valid syntax";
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
      showEditError("Raw buffer exceeds 2 MiB limit. Undo or trim content before applying.");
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
      showEditError("Raw text requires too many chunks to sync safely.");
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
    textarea.spellcheck = false;
    textarea.autocomplete = "off";
    textarea.setAttribute("aria-label", "Raw JSON editor");

    const diagBar = document.createElement("div");
    diagBar.id = "raw-diag-bar";
    diagBar.className = "cj-raw-diag-bar";

    const diagMsg = document.createElement("span");
    diagMsg.id = "raw-diag-msg";
    diagMsg.className = "cj-raw-diag-msg";
    diagMsg.textContent = "Ready";

    const diagActions = document.createElement("div");
    diagActions.className = "cj-raw-diag-actions";

    const jumpBtn = document.createElement("button");
    jumpBtn.id = "btn-raw-jump-err";
    jumpBtn.type = "button";
    jumpBtn.className = "about-btn hidden";
    jumpBtn.textContent = "Go to Error";
    jumpBtn.addEventListener("click", () => jumpToRawError());

    const applyBtn = document.createElement("button");
    applyBtn.id = "btn-raw-apply";
    applyBtn.type = "button";
    applyBtn.className = "about-btn about-btn-primary";
    applyBtn.textContent = "Apply to Tree";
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
          "Raw editor is limited to files ≤ 2 MiB (Inspector editing remains available).";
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
          label: "New File",
          shortcut: "Ctrl+N",
          shortcutAria: "Control+N",
          onClick: () => postIpc("new_document"),
        },
        {
          label: "Open File…",
          shortcut: "Ctrl+O",
          shortcutAria: "Control+O",
          onClick: () => postIpc("open_dialog"),
        },
        {
          label: "Save",
          shortcut: "Ctrl+S",
          shortcutAria: "Control+S",
          disabled: !canSave,
          onClick: () => requestSave(false),
        },
        {
          label: "Save As…",
          shortcut: "Ctrl+Shift+S",
          shortcutAria: "Control+Shift+S",
          disabled: !canSave,
          onClick: () => requestSave(true),
        },
        { type: "divider" },
        {
          label: "Reload",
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
        { type: "section", label: "Recent Files" },
      ];
      if (recent.length === 0) {
        items.push({ label: "(No recent files)", disabled: true });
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
          label: "Clear Recent Files",
          disabled: recent.length === 0,
          onClick: () => postIpc("clear_recent_files"),
        },
        { type: "divider" },
        {
          label: "Preferences…",
          shortcut: "Ctrl+,",
          shortcutAria: "Control+,",
          onClick: () => openPreferences(),
        },
        { type: "divider" },
        {
          label: "Exit",
          shortcut: "Alt+F4",
          shortcutAria: "Alt+F4",
          restoreFocus: false,
          onClick: () => postIpc("close_window"),
        },
      );
      window.CaelUI.openMenuPopover({
        kind,
        anchorId,
        ariaLabel: "File menu",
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
        ariaLabel: "Edit menu",
        focusFirst,
        items: [
          {
            label: "Undo",
            shortcut: "Ctrl+Z",
            shortcutAria: "Control+Z",
            disabled: !canUndo,
            onClick: () => requestUndo(),
          },
          {
            label: "Redo",
            shortcut: "Ctrl+Y",
            shortcutAria: "Control+Y",
            disabled: !canRedo,
            onClick: () => requestRedo(),
          },
          { type: "divider" },
          {
            label: isJson ? "Pretty JSON" : "Compact Lines",
            disabled: !canEdit,
            onClick: () => requestFormat(false),
          },
          {
            label: "Minify JSON",
            disabled: !canEdit || !isJson,
            onClick: () => requestFormat(true),
          },
          { type: "divider" },
          {
            label: "Copy Value",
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
            label: "Copy JSONPath",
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
            label: "Copy Pretty JSON",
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
            label: "Copy File Path",
            disabled: !hasDoc,
            onClick: () => {
              if (state.summary) {
                postIpc("copy_file_path", { doc_version: state.docVersion });
              }
            },
          },
          { type: "divider" },
          {
            label: "Find…",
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
        ariaLabel: "View menu",
        focusFirst,
        items: [
          {
            label: "Command Palette…",
            shortcut: "Ctrl+K",
            shortcutAria: "Control+K",
            onClick: () => openPalette(),
          },
          { type: "divider" },
          {
            label: "Inspector Panel",
            role: "menuitemcheckbox",
            checked: isInspectorVisible(),
            onClick: () => toggleInspector(),
          },
          {
            label: "Expand All",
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
            label: "Collapse All",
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
            label: "Zoom In",
            shortcut: "Ctrl+=",
            shortcutAria: "Control+=",
            onClick: () => setZoomPercent(getZoomPercent() + ZOOM_STEP),
          },
          {
            label: "Zoom Out",
            shortcut: "Ctrl+-",
            shortcutAria: "Control+-",
            onClick: () => setZoomPercent(getZoomPercent() - ZOOM_STEP),
          },
          {
            label: "Reset Zoom",
            shortcut: "Ctrl+0",
            shortcutAria: "Control+0",
            onClick: () => setZoomPercent(100),
          },
          { type: "divider" },
          { type: "section", label: "Theme Mode" },
          {
            label: "System",
            role: "menuitemradio",
            checked: mode === "system",
            onClick: () => postIpc("set_theme_mode", { mode: "system" }),
          },
          {
            label: "Light",
            role: "menuitemradio",
            checked: mode === "light",
            onClick: () => postIpc("set_theme_mode", { mode: "light" }),
          },
          {
            label: "Dark",
            role: "menuitemradio",
            checked: mode === "dark",
            onClick: () => postIpc("set_theme_mode", { mode: "dark" }),
          },
          { type: "divider" },
          {
            label: "Always on Top",
            role: "menuitemcheckbox",
            checked: Boolean(state.boot.always_on_top),
            shortcut: "Ctrl+Shift+P",
            shortcutAria: "Control+Shift+P",
            onClick: () => postIpc("toggle_always_on_top"),
          },
          {
            label: "Show Memory Metrics",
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
      seg.setAttribute("aria-label", "View mode");
      const rawOk = Boolean(state.summary.raw_editable);
      const rawTitle = rawOk
        ? ""
        : state.summary.read_only_reason || "Raw editor limited to files ≤ 2 MiB";
      [
        { id: "tree", label: "Tree", title: "Structured tree view" },
        { id: "split", label: "Split", title: rawTitle || "Side-by-side tree & raw editor" },
        { id: "raw", label: "Raw", title: rawTitle || "Raw JSON/JSONL text editor" },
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
          label: isJson ? "Pretty" : "Compact",
          title: isJson ? "Pretty-print JSON" : "Compact each JSONL record to one line",
          ariaLabel: isJson ? "Pretty-print JSON" : "Compact JSONL lines",
          onClick: () => requestFormat(false),
        });
        if (isJson) {
          rightControls.push({
            id: "btn-minify-doc",
            label: "Minify",
            title: "Minify JSON",
            ariaLabel: "Minify JSON",
            onClick: () => requestFormat(true),
          });
        }
      }
    }

    if (isJson) {
      rightControls.push({
        id: "btn-expand-all",
        label: "Expand",
        title: "Expand level (2 levels)",
        ariaLabel: "Expand level",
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
        label: "Collapse",
        title: "Collapse all",
        ariaLabel: "Collapse all",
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
        { id: "file", kind: "file", label: "File", title: "File menu" },
        { id: "edit", kind: "edit", label: "Edit", title: "Edit menu" },
        { id: "view", kind: "view", label: "View", title: "View menu" },
      ],
      onOpenMenu: (kind, anchorId, focusFirst) => openToolbarMenu(kind, anchorId, focusFirst),
      onCommands: () => openPalette(),
      onAbout: () => openAbout(),
      quickActions: [
        {
          id: "btn-reload",
          icon: "reload",
          title: "Reload File (Ctrl+R / F5)",
          ariaLabel: "Reload file",
          disabled: !hasDoc,
          onClick: (e) => {
            if (!state.summary) return;
            window.CaelUI.spinIconButton(e.currentTarget);
            postIpc("reload", { doc_version: state.docVersion });
          },
        },
        {
          id: "btn-inspector",
          icon: "toc",
          title: "Toggle Inspector Panel",
          ariaLabel: "Inspector panel",
          ariaPressed: isInspectorVisible(),
          active: isInspectorVisible(),
          onClick: () => toggleInspector(),
        },
        {
          id: "btn-find",
          icon: "search",
          title: "Find keys, paths, or values (Ctrl+F)",
          ariaLabel: "Find",
          disabled: !hasDoc,
          onClick: () => openFindBar(),
        },
      ],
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
      leftItems.push({ text: "Ready", sepBefore: showMetrics });
    } else {
      let sepFirst = showMetrics;
      if (isDocDirty()) {
        leftItems.push({
          text: "● Modified",
          extraClass: "cj-sb-dirty",
          sepBefore: sepFirst,
        });
        sepFirst = true;
      }
      if (s.read_only) {
        leftItems.push({
          text: "Read-Only",
          extraClass: "cj-sb-ro",
          sepBefore: sepFirst,
        });
        sepFirst = true;
      }
      const encText = s.has_bom ? "UTF-8 BOM" : "UTF-8";
      leftItems.push({
        text: s.had_invalid_utf8 ? `${encText} · lossy UTF-8` : encText,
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
      if (s.depth_capped) flags.push(`Depth capped (max ${s.max_depth_seen})`);
      if (s.has_bidi_controls) flags.push("BiDi controls");
      if (Array.isArray(s.diagnostics) && s.diagnostics.length > 0 && !s.depth_capped) {
        flags.push(`${s.diagnostics.length} diagnostic${s.diagnostics.length === 1 ? "" : "s"}`);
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
          ? `${s.line_count.toLocaleString()} lines`
          : `${s.node_count.toLocaleString()} nodes`;
      rightItems.push({
        text: `${countText} · ${formatBytes(s.file_size)}`,
        mono: true,
      });
    }

    window.CaelUI.renderStandardStatusBar(barEl, {
      showMetrics,
      metricsText: state.lastMetricsText,
      leftItems,
      rightItems,
    });

    if (showMetrics && state.lastMetricsTitle) {
      const mEl = el("sb-metrics");
      if (mEl) mEl.title = state.lastMetricsTitle;
    }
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
      const children =
        info.child_count > 0 ? ` (${Number(info.child_count).toLocaleString()} items)` : "";
      typeEl.textContent = `${info.kind_label || "value"}${children}`;
    }
    if (sizeEl) sizeEl.textContent = formatBytes(info.byte_size);
    if (bidiEl) bidiEl.classList.toggle("hidden", !info.has_bidi);
    if (capEl) capEl.classList.toggle("hidden", !info.is_opaque_capped);
    if (previewEl) {
      previewEl.textContent = info.truncated
        ? `${info.preview}\n\n… (truncated for display)`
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
        addLabel.textContent = isObj ? "Add Object Property" : "Append Array Item";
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
        window.CaelUI.showToast(state.summary.read_only_reason || "Document is read-only.");
      }
      return;
    }
    if (state.summary.mode === "json" && state.summary.has_syntax_errors) {
      if (window.CaelUI) {
        window.CaelUI.showToast("Fix JSON syntax errors in Raw mode before editing.");
      }
      return;
    }
    if (row.is_opaque_capped) {
      if (window.CaelUI) {
        window.CaelUI.showToast("Depth-capped subtree cannot be edited inline.");
      }
      return;
    }
    if (state.rawDirtyLocal) {
      showEditError("Apply pending Raw editor changes before editing in the Tree.");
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
    wrap.className = mode === "key" ? "cj-inline-edit-wrap cj-inline-edit-key" : "cj-inline-edit-wrap";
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
      input.setAttribute("aria-label", "Edit object key");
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
      const initialJsonl = String(info.edit_value ?? "").replace(/\s*\r?\n\s*/g, " ").trim();
      const input = document.createElement("input");
      input.type = "text";
      input.className = "cj-inline-input cj-mono";
      input.value = initialJsonl;
      input.setAttribute("aria-label", "Edit JSONL line");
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
      typeSel.setAttribute("aria-label", "Value type");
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
      valInput.setAttribute("aria-label", "Edit value");
      const initialTextVal =
        info.kind === "string" || info.kind === "number" ? String(info.edit_value ?? "") : "";
      valInput.value = initialTextVal;

      const boolSel = document.createElement("select");
      boolSel.className = "cj-inline-select";
      boolSel.setAttribute("aria-label", "Boolean value");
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
      focusTarget = typeSel.value === "bool" ? boolSel : typeSel.value === "null" ? typeSel : valInput;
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
    bar.setAttribute("aria-label", "Insert item");

    const row = document.createElement("div");
    row.className = "cj-insert-bar-row";

    const title = document.createElement("span");
    title.id = "cj-insert-bar-title";
    title.className = "cj-insert-bar-title";

    const keyInput = document.createElement("input");
    keyInput.id = "cj-insert-key";
    keyInput.type = "text";
    keyInput.className = "cj-input cj-mono";
    keyInput.placeholder = "Key name";
    keyInput.autocomplete = "off";
    keyInput.spellcheck = false;
    keyInput.setAttribute("aria-label", "New property key");

    const typeSel = document.createElement("select");
    typeSel.id = "cj-insert-type";
    typeSel.className = "cj-select";
    typeSel.setAttribute("aria-label", "New item type");
    [
      ["string", "string"],
      ["number", "number"],
      ["bool", "boolean"],
      ["null", "null"],
      ["object", "object {}"],
      ["array", "array []"],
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
    valInput.placeholder = "Value";
    valInput.autocomplete = "off";
    valInput.spellcheck = false;
    valInput.setAttribute("aria-label", "New item value");

    const boolSel = document.createElement("select");
    boolSel.id = "cj-insert-bool";
    boolSel.className = "cj-select hidden";
    boolSel.setAttribute("aria-label", "Boolean value");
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
    submitBtn.textContent = "Insert";

    const cancelBtn = document.createElement("button");
    cancelBtn.id = "cj-insert-cancel";
    cancelBtn.type = "button";
    cancelBtn.className = "about-btn";
    cancelBtn.textContent = "Cancel";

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
        showEditError("Apply pending Raw editor changes before inserting.");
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

  function openInsertBar(target) {
    if (!target || !state.summary) return;
    if (state.rawDirtyLocal) {
      showEditError("Apply pending Raw editor changes before inserting.");
      return;
    }
    const bar = ensureInsertBarMounted();
    if (!bar) return;
    state.insertBarTarget = target;

    const title = el("cj-insert-bar-title");
    const keyInput = el("cj-insert-key");
    const typeSel = el("cj-insert-type");
    const valInput = el("cj-insert-val");
    const boolSel = el("cj-insert-bool");
    const err = el("cj-insert-bar-err");
    if (err) {
      err.textContent = "";
      err.classList.add("hidden");
    }

    if (target.mode === "jsonl_after") {
      if (title) title.textContent = `Insert line after [${target.lineIdx}]`;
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
    } else if (target.mode === "jsonl_append") {
      if (title) title.textContent = "Append JSONL line";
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
      if (title) {
        title.textContent = isObj
          ? `Insert into ${target.label || "object"}`
          : `Append to ${target.label || "array"}`;
      }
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
        valInput.placeholder = "Value";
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
    pop.setAttribute("aria-label", "Node actions");

    const isJsonl = state.summary.mode === "jsonl";
    const editable =
      !state.summary.read_only && (isJsonl || !state.summary.has_syntax_errors) && !row.is_opaque_capped;
    const items = [];

    if (isJsonl) {
      if (editable) {
        items.push({ label: "Edit Line", onClick: () => requestInlineEdit(row, "value") });
        items.push({
          label: "Insert Line Below…",
          onClick: () => openInsertBar({ mode: "jsonl_after", lineIdx: row.id }),
        });
        items.push({
          label: "Append Line…",
          onClick: () => openInsertBar({ mode: "jsonl_append" }),
        });
        items.push({
          label: "Delete Line",
          onClick: () => {
            if (state.rawDirtyLocal) {
              showEditError("Apply pending Raw editor changes before deleting.");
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
          label: row.kind === "object" ? "Insert Property…" : "Append Item…",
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
            row.parent_kind === "object" ? "Insert Sibling Property…" : "Append Sibling Item…",
          onClick: () =>
            openInsertBar({
              mode: "json",
              parentId: row.parent_id,
              parentKind: row.parent_kind,
              label: "parent",
            }),
        });
      }
      if (editable && row.kind !== "object" && row.kind !== "array") {
        items.push({ label: "Edit Value", onClick: () => requestInlineEdit(row, "value") });
      }
      if (editable && row.has_key) {
        items.push({ label: "Rename Key", onClick: () => requestInlineEdit(row, "key") });
      }
      if (editable && row.parent_id !== null && row.parent_id !== undefined) {
        items.push({
          label: "Delete Node",
          onClick: () => {
            if (state.rawDirtyLocal) {
              showEditError("Apply pending Raw editor changes before deleting.");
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
      label: "Copy Value",
      onClick: () =>
        postIpc("copy_item", {
          doc_version: state.docVersion,
          item_id: row.id,
          mode: "value",
        }),
    });
    items.push({
      label: "Copy JSONPath",
      onClick: () =>
        postIpc("copy_item", {
          doc_version: state.docVersion,
          item_id: row.id,
          mode: "json_path",
        }),
    });
    items.push({
      label: "Copy Pretty JSON",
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
        tw.setAttribute("aria-label", row.expanded ? "Collapse node" : "Expand node");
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
        b.textContent = "capped";
        div.appendChild(b);
      } else if (row.has_bidi) {
        const b = document.createElement("span");
        b.className = "cj-badge cj-badge-warn";
        b.textContent = "BiDi";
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
    const curGlobal =
      state.selectedRowIdx >= 0 ? state.selectedRowIdx : state.sliceOffset;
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
      cnt.textContent = el("find-input")?.value.trim() ? "0/0" : "";
      if (prevBtn) prevBtn.disabled = true;
      if (nextBtn) nextBtn.disabled = true;
      return;
    }
    const suffix = state.searchCountCapped
      ? ` of ${state.searchTotal.toLocaleString()}+`
      : state.searchTotal > total
        ? ` of ${state.searchTotal.toLocaleString()}`
        : "";
    cnt.textContent = `${state.searchHitIdx + 1}/${total}${suffix}`;
    if (prevBtn) prevBtn.disabled = false;
    if (nextBtn) nextBtn.disabled = false;
  }

  function jumpToSearchHit(delta) {
    if (state.searchHits.length === 0 || !state.summary) return;
    const len = state.searchHits.length;
    state.searchHitIdx = ((state.searchHitIdx + delta) % len + len) % len;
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
    setProgress(true, `Searching for “${query.trim()}”…`);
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
    }
    if (payload.theme_mode) {
      document.documentElement.setAttribute("data-theme-mode", payload.theme_mode);
      state.boot.theme_mode = payload.theme_mode;
    }
    if (typeof payload.color_theme === "string") {
      state.boot.color_theme = payload.color_theme;
    }
    if (typeof payload.theme_css === "string") {
      const styleEl = document.getElementById("cael-theme-css");
      if (styleEl) styleEl.textContent = payload.theme_css;
    }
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

  function openPreferences() {
    if (!window.CaelUI) return;
    const esc = window.CaelUI.escapeHtml;
    const themes = Array.isArray(state.boot.themes) ? state.boot.themes : [];
    const themeOptions = themes
      .map(
        (t) =>
          `<option value="${esc(t.id)}"${t.id === state.boot.color_theme ? " selected" : ""}>${esc(t.name)}${t.is_user ? " (User)" : ""}</option>`,
      )
      .join("");

    const categories = [
      {
        id: "appearance",
        label: "Appearance",
        html: `
          <div class="pop-row">
            <div class="pop-label">Theme Mode</div>
            <div class="seg-group three">
              <button type="button" class="seg-btn ${state.boot.theme_mode === "system" ? "active cael-active" : ""}" data-pref-mode="system">System</button>
              <button type="button" class="seg-btn ${state.boot.theme_mode === "light" ? "active cael-active" : ""}" data-pref-mode="light">Light</button>
              <button type="button" class="seg-btn ${state.boot.theme_mode === "dark" ? "active cael-active" : ""}" data-pref-mode="dark">Dark</button>
            </div>
          </div>
          <div class="pop-row">
            <label class="pop-label" for="pref-color-theme">Color Theme</label>
            <select class="pop-select" id="pref-color-theme">${themeOptions}</select>
          </div>
          <div class="pop-row">
            <label class="pop-check"><input type="checkbox" id="pref-boost-contrast"${state.boot.boost_contrast ? " checked" : ""}><span>Boost UI contrast (WCAG 2.1 AA)</span></label>
            <label class="pop-check"><input type="checkbox" id="pref-backdrop-blur"${state.boot.backdrop_blur ? " checked" : ""}><span>Enable modal backdrop blur</span></label>
            ${state.boot.is_windows ? `<label class="pop-check"><input type="checkbox" id="pref-titlebar-color"${state.boot.match_titlebar_color ? " checked" : ""}><span>Match window titlebar color</span></label>` : ""}
            ${state.boot.is_windows ? `<label class="pop-check"><input type="checkbox" id="pref-mica"${state.boot.mica_backdrop ? " checked" : ""}><span>Enable Windows Mica backdrop</span></label>` : ""}
          </div>
          <div class="pop-row">
            <label class="pop-label" for="pref-font-size">Viewer Font Size (${state.boot.font_size}px)</label>
            <input id="pref-font-size" type="range" min="10" max="24" step="1" value="${state.boot.font_size}">
          </div>
          <div class="pop-row">
            <label class="pop-label" for="pref-indent-size">Pretty JSON Indent (${state.boot.indent_size} spaces)</label>
            <input id="pref-indent-size" type="range" min="2" max="8" step="2" value="${state.boot.indent_size}">
          </div>
        `,
        onMount: (panel, ctx) => {
          panel.querySelectorAll("[data-pref-mode]").forEach((btn) => {
            btn.addEventListener("click", () => {
              const mode = btn.getAttribute("data-pref-mode");
              postIpc("set_theme_mode", { mode });
              state.boot.theme_mode = mode;
              ctx.rerender();
            });
          });
          panel.querySelector("#pref-color-theme")?.addEventListener("change", (e) => {
            postIpc("set_color_theme", { id: e.target.value });
          });
          panel.querySelector("#pref-boost-contrast")?.addEventListener("change", (e) => {
            postIpc("set_pref", { key: "boost_contrast", value: e.target.checked });
          });
          panel.querySelector("#pref-backdrop-blur")?.addEventListener("change", (e) => {
            postIpc("set_pref", { key: "backdrop_blur", value: e.target.checked });
          });
          panel.querySelector("#pref-titlebar-color")?.addEventListener("change", (e) => {
            postIpc("set_pref", { key: "match_titlebar_color", value: e.target.checked });
          });
          panel.querySelector("#pref-mica")?.addEventListener("change", (e) => {
            postIpc("set_pref", { key: "mica_backdrop", value: e.target.checked });
          });
          panel.querySelector("#pref-font-size")?.addEventListener("change", (e) => {
            postIpc("set_pref", { key: "font_size", value: Number(e.target.value) });
          });
          panel.querySelector("#pref-indent-size")?.addEventListener("change", (e) => {
            postIpc("set_pref", { key: "indent_size", value: Number(e.target.value) });
          });
        },
      },
      {
        id: "formatting",
        label: "Formatting",
        html: `
          <div class="pop-row">
            <label class="pop-label" for="pref-open-format">Open JSON As</label>
            <select class="pop-select" id="pref-open-format">
              <option value="pretty"${(state.boot.open_format || "pretty") === "pretty" ? " selected" : ""}>Pretty (Default)</option>
              <option value="original"${state.boot.open_format === "original" ? " selected" : ""}>Original</option>
              <option value="minified"${state.boot.open_format === "minified" ? " selected" : ""}>Minified</option>
            </select>
          </div>
          <div class="pop-row">
            <label class="pop-label" for="pref-save-format">Save JSON As</label>
            <select class="pop-select" id="pref-save-format">
              <option value="original"${(state.boot.save_format || "original") === "original" ? " selected" : ""}>Original (Default)</option>
              <option value="pretty"${state.boot.save_format === "pretty" ? " selected" : ""}>Pretty</option>
              <option value="minified"${state.boot.save_format === "minified" ? " selected" : ""}>Minified</option>
            </select>
          </div>
          <div class="pop-row">
            <p class="menu-caption">Applies to editable JSON files (≤ 25 MiB). Large, read-only, malformed, and JSONL files always open untouched. Clicking Pretty or Minify explicitly overrides the Save format for the current document until saved.</p>
          </div>
        `,
        onMount: (panel) => {
          panel.querySelector("#pref-open-format")?.addEventListener("change", (e) => {
            state.boot.open_format = e.target.value;
            postIpc("set_pref", { key: "open_format", value: e.target.value });
          });
          panel.querySelector("#pref-save-format")?.addEventListener("change", (e) => {
            state.boot.save_format = e.target.value;
            postIpc("set_pref", { key: "save_format", value: e.target.value });
          });
        },
      },
      {
        id: "performance",
        label: "Performance",
        html: `
          <div class="pop-row">
            <label class="pop-check"><input type="checkbox" id="pref-ram"${state.boot.show_memory_metrics ? " checked" : ""}><span>Show RAM usage in status bar (opt-in)</span></label>
            <label class="pop-check"><input type="checkbox" id="pref-gpu"${state.boot.gpu_acceleration ? " checked" : ""}><span>Enable GPU acceleration (applies on restart)</span></label>
          </div>
        `,
        onMount: (panel) => {
          panel.querySelector("#pref-ram")?.addEventListener("change", (e) => {
            postIpc("set_pref", { key: "show_memory_metrics", value: e.target.checked });
          });
          panel.querySelector("#pref-gpu")?.addEventListener("change", (e) => {
            postIpc("set_pref", { key: "gpu_acceleration", value: e.target.checked });
          });
        },
      },
      {
        id: "desktop",
        label: "Desktop",
        html: `
          <div class="pop-row">
            <div class="pop-label">File Associations (.json, .jsonl, .ndjson)</div>
            <div class="cj-copy-actions">
              <button class="about-btn" id="pref-register" type="button">Register Per-User</button>
              <button class="about-btn" id="pref-unregister" type="button">Unregister</button>
            </div>
          </div>
          <div class="pop-row">
            <div class="pop-label">Storage &amp; History</div>
            <div class="cj-copy-actions">
              <button class="about-btn" id="pref-open-config" type="button">Open Config Folder</button>
              <button class="about-btn" id="pref-clear-recent" type="button">Clear Recent Files</button>
            </div>
          </div>
        `,
        onMount: (panel) => {
          panel.querySelector("#pref-register")?.addEventListener("click", () => {
            postIpc("register_assoc");
          });
          panel.querySelector("#pref-unregister")?.addEventListener("click", () => {
            postIpc("unregister_assoc");
          });
          panel.querySelector("#pref-open-config")?.addEventListener("click", () => {
            postIpc("open_config_folder");
          });
          panel.querySelector("#pref-clear-recent")?.addEventListener("click", () => {
            postIpc("clear_recent_files");
          });
        },
      },
    ];

    window.CaelUI.openPrefsModal({ title: "Preferences", categories });
  }

  function openAbout() {
    if (!window.CaelUI) return;
    window.CaelUI.openAboutModal({
      name: state.boot.app_name || "CaelJSON",
      version: state.boot.version || "0.1.0",
      description: state.boot.description || "",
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
    const items = [
      {
        badge: "Cmd",
        mode: "commands",
        title: "New File",
        sub: "Ctrl+N",
        run: () => postIpc("new_document"),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Open File…",
        sub: "Ctrl+O",
        run: () => postIpc("open_dialog"),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Save",
        sub: "Ctrl+S",
        run: () => requestSave(false),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Save As…",
        sub: "Ctrl+Shift+S",
        run: () => requestSave(true),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Undo",
        sub: "Ctrl+Z",
        run: () => requestUndo(),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Redo",
        sub: "Ctrl+Y",
        run: () => requestRedo(),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Pretty JSON / Compact JSONL Lines",
        sub: "Edit",
        run: () => requestFormat(false),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Minify JSON",
        sub: "Edit",
        run: () => requestFormat(true),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Switch to Tree View",
        sub: "View",
        run: () => setViewMode("tree"),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Switch to Split View",
        sub: "View",
        run: () => setViewMode("split"),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Switch to Raw Editor View",
        sub: "View",
        run: () => setViewMode("raw"),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Reload File",
        sub: "Ctrl+R / F5",
        run: () => {
          if (state.summary) postIpc("reload", { doc_version: state.docVersion });
        },
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Find Keys, Paths, or Values",
        sub: "Ctrl+F",
        run: () => openFindBar(),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Toggle Inspector Panel",
        sub: "View",
        run: () => toggleInspector(),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Expand All",
        sub: "JSON mode",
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
        badge: "Cmd",
        mode: "commands",
        title: "Expand Shallow (2 levels)",
        sub: "JSON mode",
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
        badge: "Cmd",
        mode: "commands",
        title: "Collapse All",
        sub: "JSON mode",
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
        badge: "Cmd",
        mode: "commands",
        title: "Zoom In",
        sub: "Ctrl+=",
        run: () => setZoomPercent(getZoomPercent() + ZOOM_STEP),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Zoom Out",
        sub: "Ctrl+-",
        run: () => setZoomPercent(getZoomPercent() - ZOOM_STEP),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Reset Zoom (100%)",
        sub: "Ctrl+0",
        run: () => setZoomPercent(100),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Cycle Theme Mode (System / Light / Dark)",
        sub: "Ctrl+Shift+T",
        run: () => postIpc("cycle_theme_mode"),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Toggle Always on Top",
        sub: "Ctrl+Shift+P",
        run: () => postIpc("toggle_always_on_top"),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Copy File Path",
        sub: "Current file",
        run: () => {
          if (state.summary) postIpc("copy_file_path", { doc_version: state.docVersion });
        },
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: revealLabel(),
        sub: "Current file",
        run: () => postIpc("reveal_current_file"),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "Preferences…",
        sub: "Ctrl+,",
        run: () => openPreferences(),
      },
      {
        badge: "Cmd",
        mode: "commands",
        title: "About CaelJSON",
        sub: "Version & updates",
        run: () => openAbout(),
      },
    ];

    const themes = Array.isArray(state.boot.themes) ? state.boot.themes : [];
    themes.forEach((t) => {
      items.push({
        badge: "Theme",
        mode: "themes",
        title: t.name,
        sub: t.id,
        run: () => postIpc("set_color_theme", { id: t.id }),
      });
    });

    window.CaelUI.openCommandPalette({
      placeholder: "Type to search commands or themes…",
      hints: [
        { prefix: ">", label: "commands" },
        { prefix: "@", label: "themes" },
      ],
      getItems: () => items,
    });
  }

  function copyTextToClipboard(text, label) {
    const value = String(text ?? "");
    const notify = () => {
      if (window.CaelUI) window.CaelUI.showToast(`${label} copied`);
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
      if (window.CaelUI) window.CaelUI.showToast("Copy failed");
    }
    document.body.removeChild(ta);
  }

  // Public backend -> frontend event sink
  window.CaelJsonApp = {
    onLoading: (fileName) => {
      setProgress(true, `Indexing ${fileName || "file"}…`);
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
          `Loaded ${payload.summary.file_name} (${payload.summary.mode.toUpperCase()})`,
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
      copyTextToClipboard(payload.text, payload.label || "Value");
    },
    onThemeUpdated: (payload) => {
      applyThemePayload(payload);
    },
    onRecentFiles: (files) => {
      state.boot.recent_files = Array.isArray(files) ? files : [];
      renderRecentFiles();
    },
    onMemoryMetrics: (m) => {
      if (!m || !state.boot.show_memory_metrics) return;
      const text = `RAM ${formatBytes(m.total_bytes)}`;
      const title = `Host: ${formatBytes(m.app_bytes)} · WebView: ${formatBytes(m.webview_bytes)} (${m.webview_processes} procs)`;
      state.lastMetricsText = text;
      state.lastMetricsTitle = title;
      const memEl = el("sb-metrics");
      if (memEl) {
        memEl.textContent = text;
        memEl.title = title;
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
        showEditError("Apply pending Raw editor changes before editing in the Inspector.");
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
        showEditError("Apply pending Raw editor changes before editing in the Inspector.");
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
        kind === "bool"
          ? boolSel?.value || "true"
          : kind === "null"
            ? ""
            : valInput?.value || "";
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
        showEditError("Apply pending Raw editor changes before editing in the Inspector.");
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
        showEditError("Apply pending Raw editor changes before editing in the Inspector.");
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
        showEditError("Apply pending Raw editor changes before editing in the Inspector.");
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
        showEditError("Apply pending Raw editor changes before editing in the Inspector.");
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

  applyZoomVars();
  syncInspectorVisibility();
  syncDocumentTitle();
  renderRecentFiles();
  renderToolbar();
  updateStatusBar();
  wireDomEvents();
  syncMemoryPolling();
})();
