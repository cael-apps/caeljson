(() => {
  "use strict";

  const BASE_ROW_HEIGHT = 26;
  const OVERSCAN_ROWS = 18;
  const SLICE_LIMIT = 180;
  const MIN_ZOOM_PERCENT = 50;
  const MAX_ZOOM_PERCENT = 250;
  const ZOOM_STEP = 10;

  const boot = window.__BOOT__ || {};
  const state = {
    boot,
    docVersion: 0,
    summary: null,
    rows: [],
    sliceOffset: 0,
    selectedItemId: null,
    selectedRowIdx: -1,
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
  };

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
    document.title = fileName ? `${appName} - ${fileName}` : appName;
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

  function openToolbarMenu(kind, anchorId, focusFirst = true) {
    if (!window.CaelUI) return;
    const hasDoc = Boolean(state.summary);
    const isJson = hasDoc && state.summary.mode === "json";
    const hasSelection = hasDoc && state.selectedItemId !== null;
    const recent = Array.isArray(state.boot.recent_files) ? state.boot.recent_files : [];
    const mode = state.boot.theme_mode || "system";

    if (kind === "file") {
      const items = [
        {
          label: "Open File…",
          shortcut: "Ctrl+O",
          shortcutAria: "Control+O",
          onClick: () => postIpc("open_dialog"),
        },
        {
          label: "Reload",
          shortcut: "Ctrl+R",
          shortcutAria: "Control+R",
          disabled: !hasDoc,
          onClick: () => {
            if (state.summary) postIpc("reload", { doc_version: state.docVersion });
          },
        },
        {
          label: revealLabel(),
          disabled: !hasDoc,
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
      window.CaelUI.openMenuPopover({
        kind,
        anchorId,
        ariaLabel: "Edit menu",
        focusFirst,
        items: [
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
      const encText = s.has_bom ? "UTF-8 BOM" : "UTF-8";
      leftItems.push({
        text: s.had_invalid_utf8 ? `${encText} · lossy UTF-8` : encText,
        sepBefore: showMetrics,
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
    const empty = el("inspector-empty");
    const content = el("inspector-content");
    const badge = el("inspector-kind");
    if (empty) empty.classList.remove("hidden");
    if (content) content.classList.add("hidden");
    if (badge) badge.classList.add("hidden");
    const sel = el("sb-selection");
    if (sel) sel.textContent = "";
  }

  function renderInspector(info) {
    if (!info || info.doc_version !== state.docVersion) return;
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
      div.addEventListener("dblclick", () => {
        if (row.expandable) {
          postIpc("toggle_expand", {
            doc_version: state.docVersion,
            node_id: row.id,
            offset: state.sliceOffset,
            limit: SLICE_LIMIT,
          });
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
        title: "Open File…",
        sub: "Ctrl+O",
        run: () => postIpc("open_dialog"),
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
      state.docVersion = payload.doc_version;
      state.summary = payload.summary;
      state.rows = Array.isArray(payload.rows) ? payload.rows : [];
      state.sliceOffset = Number(payload.offset) || 0;
      state.lastSliceReqOffset = state.sliceOffset;
      state.selectedItemId = null;
      state.selectedRowIdx = -1;
      state.searchQueryId = 0;
      state.searchHits = [];
      state.searchHitIdx = -1;
      state.searchTotal = 0;
      state.searchCountCapped = false;
      updateFindStatus();
      clearInspector();

      if (Array.isArray(payload.recent_files)) {
        state.boot.recent_files = payload.recent_files;
        renderRecentFiles();
      }

      const empty = el("empty-state");
      const vp = el("viewport");
      if (empty) empty.classList.add("hidden");
      if (vp) {
        vp.classList.remove("hidden");
        vp.scrollTop = 0;
      }

      syncDocumentTitle();
      renderToolbar();
      updateStatusBar();
      renderViewport();

      if (payload.summary.diagnostics && payload.summary.diagnostics.length > 0) {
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
    el("diagnostic-banner-close")?.addEventListener("click", () => hideBanner());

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

    if (window.CaelUI) {
      window.CaelUI.wireGlobalShortcuts({
        onOpen: () => postIpc("open_dialog"),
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
        onEscape: () => {
          if (window.CaelUI.getActivePopover()) {
            window.CaelUI.closeMenuPopover(true);
            return true;
          }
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
