<script lang="ts">
  import { onDestroy } from "svelte";
  import { t } from "svelte-i18n";
  import { api } from "$lib/api";
  import { translateError } from "$lib/i18n";
  import { app } from "$lib/state/app.svelte";
  import type { ColumnKey, DirEntryInfo, PaneTab } from "$lib/types";
  import { basename, dirname, formatDate, formatSize, isComputerPath, isNetworkPath } from "$lib/utils";
  import FileTypeIcon from "./FileTypeIcon.svelte";
  import Icon from "./Icon.svelte";
  import RenameInput from "./RenameInput.svelte";

  let {
    tab,
    paneId,
    isActive,
  }: {
    tab: PaneTab;
    paneId: string;
    isActive: boolean;
  } = $props();

  const isPhone = $derived(app.mode === "phone");
  const ROW_HEIGHT = $derived(app.mode === "phone" ? 48 : 32);
  const HEADER_HEIGHT = 28;
  const GRID_CELL_W = 104;
  const GRID_CELL_H = 108;
  // 圖示檢視右側固定保留的空白帶寬度，讓格子填滿畫面時仍有空白可右鍵（新增資料夾）
  const GRID_RIGHT_GUTTER = 36;
  const IMAGE_EXTS = [
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "heic", "heif", "tiff", "tif", "avif",
    "mp4", "mov", "m4v", "webm", "mkv", "avi", "mpg", "mpeg", "pdf",
  ];

  let rootEl = $state<HTMLDivElement | null>(null);
  let viewport = $state<HTMLDivElement | null>(null);
  let scrollTop = $state(0);
  let viewportHeight = $state(500);
  let viewportWidth = $state(500);
  let thumbs = $state<Record<string, string>>({});
  let suppressClick = false;
  let pendingDrag: { x: number; y: number; paths: string[]; sourcePaneId: string } | null = null;
  let pointerDragging = false;
  const thumbRequested = new Set<string>();
  let thumbTimer: ReturnType<typeof setTimeout> | null = null;
  let typeBuffer = "";
  let typeTimer: ReturnType<typeof setTimeout> | null = null;
  let lastScrollKey = "";

  const isGrid = $derived(app.viewMode === "grid");
  // 在「電腦」下搜尋時，列表內容是一般檔案而非磁碟
  const isComputer = $derived(isComputerPath(tab.path) && !tab.search);
  const entries = $derived.by(() => app.getDisplayEntries(tab));
  const selectedSet = $derived(new Set(tab.selection));
  const effectiveDropDir = $derived(app.dragHoverDir ?? app.externalDropDir);

  const columns = $derived(app.getDisplayColumns(tab));
  // 圖示檢視沒有欄位表頭，改以置頂排序列提供一致的排序操作（名稱、[目錄]、大小、修改時間、類型）
  const sortBarColumns = $derived.by(() => {
    const cols: ColumnKey[] = ["name"];
    if (tab.search) cols.push("dir");
    cols.push("size", "modified", "type");
    return cols;
  });
  const sortDirLabel = $derived(
    tab.sortDir === "asc" ? $t("list.sortAsc") : $t("list.sortDesc")
  );
  const widths = $derived(app.columnWidths);
  const gridTemplate = $derived(
    `${columns.map((col) => `${widths[col]}px`).join(" ")} minmax(0, 1fr)`
  );
  const totalColumnsWidth = $derived(columns.reduce((sum, col) => sum + widths[col], 0));
  // 資料列只佔實際欄寬，右側多出的空間留白，才能右鍵叫出空白選單（新增資料夾）
  const rowTemplate = $derived(columns.map((col) => `${widths[col]}px`).join(" "));
  const rowWidth = $derived(totalColumnsWidth + 12);

  const totalHeight = $derived(entries.length * ROW_HEIGHT);
  const startIndex = $derived(
    Math.max(0, Math.floor(Math.max(0, scrollTop - HEADER_HEIGHT) / ROW_HEIGHT) - 7)
  );
  const endIndex = $derived(
    Math.min(entries.length, Math.ceil((scrollTop + viewportHeight) / ROW_HEIGHT) + 7)
  );
  const visibleRows = $derived(entries.slice(startIndex, endIndex));

  const gridCols = $derived(
    Math.max(1, Math.floor(Math.max(viewportWidth, GRID_CELL_W) / GRID_CELL_W))
  );
  // 極窄窗格先顧及格子可用寬度，不強留空白帶
  const gridRightGutter = $derived(
    viewportWidth >= GRID_CELL_W + GRID_RIGHT_GUTTER ? GRID_RIGHT_GUTTER : 0
  );
  const gridCellWidth = $derived(
    viewportWidth > 0 ? (viewportWidth - gridRightGutter) / gridCols : GRID_CELL_W
  );
  const gridRowCount = $derived(Math.ceil(entries.length / gridCols));
  const gridTotalHeight = $derived(gridRowCount * GRID_CELL_H);
  const gridStartRow = $derived(Math.max(0, Math.floor(scrollTop / GRID_CELL_H) - 2));
  const gridEndRow = $derived(
    Math.min(gridRowCount, Math.ceil((scrollTop + viewportHeight) / GRID_CELL_H) + 2)
  );
  const gridStart = $derived(gridStartRow * gridCols);
  const gridEnd = $derived(Math.min(entries.length, gridEndRow * gridCols));
  const visibleGrid = $derived(entries.slice(gridStart, gridEnd));

  const thumbSize = $derived(isGrid ? 128 : 64);
  const renamingPath = $derived(
    app.renaming && app.renaming.tabId === tab.id ? app.renaming.path : null
  );

  function thumbUrl(entry: DirEntryInfo): string | undefined {
    return thumbs[`${entry.path}|${thumbSize}`];
  }

  function columnLabel(col: ColumnKey): string {
    switch (col) {
      case "dir":
        return $t("list.dir");
      case "size":
        return $t("list.size");
      case "modified":
        return $t("list.modified");
      case "type":
        return $t("list.type");
      default:
        return $t("list.name");
    }
  }

  function entryTypeLabel(entry: DirEntryInfo): string {
    if (entry.isDir) return isComputer ? $t("list.drive") : $t("list.folder");
    return entry.extension ? entry.extension.toUpperCase() : $t("list.file");
  }

  $effect(() => {
    const el = viewport;
    if (!el) return;
    const update = () => {
      viewportHeight = el.clientHeight;
      viewportWidth = el.clientWidth;
    };
    update();
    const observer = new ResizeObserver(update);
    observer.observe(el);
    return () => observer.disconnect();
  });

  $effect(() => {
    const key = `${tab.id}|${tab.path}|${tab.filter}|${tab.search?.id ?? ""}|${app.showHidden}|${app.viewMode}|${tab.sortKey}|${tab.sortDir}`;
    if (key !== lastScrollKey) {
      lastScrollKey = key;
      scrollTop = 0;
      if (viewport) viewport.scrollTop = 0;
    }
  });

  $effect(() => {
    const focus = tab.focusPath;
    if (!focus) return;
    const list = entries;
    const index = list.findIndex((entry) => entry.path === focus);
    if (index === -1) return;
    const el = viewport;
    if (!el) return;
    if (app.viewMode === "grid") {
      // 圖示檢視的置頂排序列（HEADER_HEIGHT）同樣會遮住可視範圍頂部
      const cols = gridCols;
      const top = HEADER_HEIGHT + Math.floor(index / cols) * GRID_CELL_H;
      const bottom = top + GRID_CELL_H;
      if (top < el.scrollTop + HEADER_HEIGHT) {
        el.scrollTop = Math.max(0, top - HEADER_HEIGHT);
      } else if (bottom > el.scrollTop + el.clientHeight) {
        el.scrollTop = bottom - el.clientHeight;
      }
    } else {
      // 列表模式的 sticky 表頭（HEADER_HEIGHT）佔據可視範圍頂部，列位置需加上表頭高度，
      // 否則焦點列會被滾到視窗外（只露出底部幾 px），看起來像只有捲動而沒有選取。
      const top = HEADER_HEIGHT + index * ROW_HEIGHT;
      const bottom = top + ROW_HEIGHT;
      if (top < el.scrollTop + HEADER_HEIGHT) {
        el.scrollTop = Math.max(0, top - HEADER_HEIGHT);
      } else if (bottom > el.scrollTop + el.clientHeight) {
        el.scrollTop = bottom - el.clientHeight;
      }
    }
  });

  // 只針對目前可視範圍內的圖片延遲載入縮圖；離開可視範圍即釋放
  $effect(() => {
    if (tab.search && tab.search.running && entries.length === 0) return;
    const size = thumbSize;
    const visible = isGrid ? visibleGrid : visibleRows;
    const keys = new Set<string>();
    const wanted: DirEntryInfo[] = [];
    for (const entry of visible) {
      if (!entry.isDir && entry.extension && IMAGE_EXTS.includes(entry.extension)) {
        const key = `${entry.path}|${size}`;
        keys.add(key);
        if (!thumbs[key]) wanted.push(entry);
      }
    }
    // 清掉已離開可視範圍的快取縮圖，避免大量圖片佔用記憶體
    const cached = Object.keys(thumbs);
    if (cached.some((key) => !keys.has(key))) {
      const next: Record<string, string> = {};
      for (const key of cached) {
        if (keys.has(key)) next[key] = thumbs[key];
      }
      thumbs = next;
      for (const key of [...thumbRequested]) {
        if (!keys.has(key)) thumbRequested.delete(key);
      }
    }
    if (thumbTimer) {
      clearTimeout(thumbTimer);
      thumbTimer = null;
    }
    if (wanted.length === 0) return;
    thumbTimer = setTimeout(() => {
      thumbTimer = null;
      for (const entry of wanted) {
        const key = `${entry.path}|${size}`;
        if (thumbs[key] || thumbRequested.has(key)) continue;
        thumbRequested.add(key);
        api
          .getThumbnail(entry.path, size)
          .then((url) => {
            if (!thumbRequested.has(key)) return;
            if (url) thumbs = { ...thumbs, [key]: url };
            else thumbRequested.delete(key);
          })
          .catch(() => {
            thumbRequested.delete(key);
          });
      }
    }, 70);
    return () => {
      if (thumbTimer) {
        clearTimeout(thumbTimer);
        thumbTimer = null;
      }
    };
  });

  function handleScroll(event: Event) {
    scrollTop = (event.currentTarget as HTMLDivElement).scrollTop;
  }

  function handleRowClick(event: MouseEvent, entry: DirEntryInfo) {
    if (isPhone) {
      app.selectEntry(paneId, tab, entry);
      void app.openEntry(tab, entry);
      return;
    }
    if (suppressClick) {
      suppressClick = false;
      return;
    }
    app.selectEntry(paneId, tab, entry, {
      ctrlKey: event.ctrlKey,
      metaKey: event.metaKey,
      shiftKey: event.shiftKey,
    });
  }

  function handleRowDoubleClick(entry: DirEntryInfo) {
    if (isPhone) return;
    void app.openEntry(tab, entry);
  }

  function isInteractiveTarget(target: HTMLElement): boolean {
    return Boolean(
      target.closest(".row") ||
        target.closest(".grid-cell") ||
        target.closest(".list-header") ||
        target.closest(".grid-sort-bar") ||
        target.closest(".col-resizer") ||
        target.closest(".rename-input")
    );
  }

  function handleBlankClick(event: MouseEvent) {
    if (suppressClick) {
      suppressClick = false;
      return;
    }
    const target = event.target as HTMLElement;
    if (isInteractiveTarget(target)) return;
    app.clearSelection(paneId, tab);
  }

  function handleBlankContextMenu(event: MouseEvent) {
    if (isPhone) {
      event.preventDefault();
      return;
    }
    const target = event.target as HTMLElement;
    if (isInteractiveTarget(target)) return;
    app.openBlankContextMenu(event, paneId, tab);
  }

  /// 避免點擊列時 DOM 焦點落在列元素上：虛擬滾動會移除離開可視範圍的列，
  /// 若焦點在該列上，列被移除後焦點會掉到 body，之後方向鍵就再也送不到清單。
  function handleListMousedown(event: MouseEvent) {
    app.activatePane(paneId);
    const target = event.target as HTMLElement;
    if (!target.closest(".row, .grid-cell")) return;
    if (target.closest("input, textarea, .rename-input")) return;
    event.preventDefault();
    rootEl?.focus({ preventScroll: true });
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    app.activatePane(paneId);
    // 焦點在清單內的按鈕（例如欄位排序）或輸入框時，Enter／Space／文字輸入交給該元件處理
    const fromControl =
      event.target instanceof HTMLElement &&
      Boolean(event.target.closest("button, input, textarea, select, .rename-input"));
    // 輸入字母／數字快速跳到以該前綴開頭的檔案（類似 Windows 檔案總管）
    if (!fromControl && event.key.length === 1 && event.key !== " ") {
      event.preventDefault();
      typeBuffer += event.key.toLowerCase();
      if (typeTimer) clearTimeout(typeTimer);
      typeTimer = setTimeout(() => {
        typeBuffer = "";
        typeTimer = null;
      }, 700);
      const list = entries;
      if (list.length === 0) return;
      // 連按同一字元時，改用單一字元在符合的項目之間循環（例如一直按 s 切換所有 s 開頭的檔案）
      const repeated =
        typeBuffer.length > 1 && [...typeBuffer].every((ch) => ch === typeBuffer[0]);
      const query = repeated ? typeBuffer[0] : typeBuffer;
      const focusedIndex = list.findIndex((item) => item.path === tab.focusPath);
      const current = focusedIndex >= 0 ? list[focusedIndex] : null;
      if (!repeated && current?.name.toLowerCase().startsWith(query)) return;
      let found = -1;
      for (let step = 1; step <= list.length; step++) {
        const index = (focusedIndex + step + list.length) % list.length;
        if (list[index].name.toLowerCase().startsWith(query)) {
          found = index;
          break;
        }
      }
      if (found !== -1) app.focusPath(paneId, tab, list[found].path);
      return;
    }
    if (isGrid && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
      event.preventDefault();
      void app.moveFocus(paneId, tab, event.key === "ArrowRight" ? 1 : -1);
    } else if (event.key === "ArrowDown") {
      event.preventDefault();
      void app.moveFocus(paneId, tab, isGrid ? gridCols : 1);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      void app.moveFocus(paneId, tab, isGrid ? -gridCols : -1);
    } else if (event.key === "Home") {
      event.preventDefault();
      app.focusEdge(paneId, tab, "start");
    } else if (event.key === "End") {
      event.preventDefault();
      app.focusEdge(paneId, tab, "end");
    } else if (event.key === "PageDown" || event.key === "PageUp") {
      event.preventDefault();
      const rowsPerPage = Math.max(
        1,
        Math.floor((viewportHeight - HEADER_HEIGHT) / (isGrid ? GRID_CELL_H : ROW_HEIGHT)) - 1
      );
      const step = isGrid ? gridCols * rowsPerPage : rowsPerPage;
      void app.moveFocus(paneId, tab, event.key === "PageDown" ? step : -step);
    } else if (event.key === "Enter") {
      if (fromControl) return;
      event.preventDefault();
      const entry = entries.find((item) => item.path === tab.focusPath);
      if (entry) void app.openEntry(tab, entry);
    } else if (event.key === "Backspace") {
      if (!tab.search) {
        event.preventDefault();
        app.goUp(tab);
      }
    } else if (event.key === " ") {
      if (fromControl) return;
      const entry = entries.find((item) => item.path === tab.focusPath);
      if (entry && !entry.isDir) {
        event.preventDefault();
        if (isPhone) void app.openEntry(tab, entry);
        else app.dialog = { type: "preview", path: entry.path, name: entry.name };
      }
    }
  }

  function sortHeader(key: ColumnKey) {
    app.activatePane(paneId);
    app.toggleSort(tab, key);
  }

  // ---------- 欄寬拖拉 ----------
  function startColumnResize(event: PointerEvent, key: ColumnKey) {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    const startX = event.clientX;
    const startWidth = app.columnWidths[key];
    let latest = startWidth;
    document.body.classList.add("resizing-col");
    const onMove = (ev: PointerEvent) => {
      latest = startWidth + (ev.clientX - startX);
      app.setColumnWidth(key, latest, false);
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      document.body.classList.remove("resizing-col");
      app.setColumnWidth(key, latest, true);
      app.saveSoon();
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  }

  /// 雙擊欄寬分隔線：自動展開欄寬以完整顯示目前清單內容（超過上限仍截斷）
  function autoFitColumn(key: ColumnKey) {
    const el = viewport;
    const ctx = document.createElement("canvas").getContext("2d");
    if (!el || !ctx) {
      app.resetColumnWidth(key);
      app.saveSoon();
      return;
    }
    const family = getComputedStyle(el).fontFamily || "system-ui, sans-serif";
    const fontSize = key === "name" ? 13 : 12.5;
    const measure = (text: string, font: string) => {
      ctx.font = font;
      return ctx.measureText(text).width;
    };
    const bodyFont = `${fontSize}px ${family}`;
    const headerFont = `600 11.5px ${family}`;
    let max = measure(columnLabel(key), headerFont) + 22;
    for (const entry of entries) {
      let text = "";
      switch (key) {
        case "name":
          text = entry.name;
          break;
        case "dir":
          text = dirname(entry.path);
          break;
        case "size":
          text = entry.isDir ? "—" : formatSize(entry.size);
          break;
        case "modified":
          text = formatDate(entry.modified, app.locale);
          break;
        case "type":
          text = entryTypeLabel(entry);
          break;
      }
      if (!text) continue;
      const width = measure(text, bodyFont);
      if (width > max) max = width;
    }
    // 名稱欄另外包含圖示與間距（icon 20 + gap 7 + 左右 padding 12 + 保留值）
    const padding = key === "name" ? 44 : 16;
    app.setColumnWidth(key, Math.ceil(max) + padding);
    app.saveSoon();
  }

  // ---------- 拖放（以 pointer 事件實作，跨平台不受 WebView 原生拖放限制） ----------
  function handleRowPointerDown(event: PointerEvent, entry: DirEntryInfo) {
    if (isPhone) return;
    if (event.button !== 0) return;
    // 「電腦」檢視中的磁碟不支援拖曳，避免拖動整個磁碟根目錄
    if (isComputer) return;
    const target = event.target as HTMLElement;
    if (target.closest(".rename-input")) return;
    const paths =
      selectedSet.has(entry.path) && tab.selection.length > 0
        ? [...tab.selection]
        : [entry.path];
    pendingDrag = { x: event.clientX, y: event.clientY, paths, sourcePaneId: paneId };
    pointerDragging = false;
    // 捕捉指標，讓游標拖出視窗邊界時仍能收到 pointermove 以啟動系統拖曳
    try {
      const captureEl = event.currentTarget as HTMLElement | null;
      captureEl?.setPointerCapture(event.pointerId);
    } catch {
      // ignore
    }
    window.addEventListener("pointermove", onWindowPointerMove);
    window.addEventListener("pointerup", onWindowPointerUp);
    window.addEventListener("pointercancel", onWindowPointerUp);
  }

  /// 拖出 App 視窗：改由系統原生拖曳接手（可拖放至 Finder／檔案總管）
  function startExternalDrag(paths: string[]) {
    pendingDrag = null;
    pointerDragging = false;
    removePointerDragListeners();
    document.body.classList.remove("dragging-files", "drag-over-terminal");
    suppressClick = true;
    setTimeout(() => {
      suppressClick = false;
    }, 0);
    if (app.blockIfOffline(paths[0])) return;
    void api.startDrag(paths).catch((err) => app.errorToast(err));
  }

  function onWindowPointerMove(event: PointerEvent) {
    if (!pendingDrag) return;
    if (!pointerDragging) {
      const dx = event.clientX - pendingDrag.x;
      const dy = event.clientY - pendingDrag.y;
      if (dx * dx + dy * dy < 25) return;
      const outsideWindow =
        event.clientX < 0 ||
        event.clientY < 0 ||
        event.clientX >= window.innerWidth ||
        event.clientY >= window.innerHeight;
      if (outsideWindow) {
        const drag = pendingDrag;
        app.activatePane(drag.sourcePaneId);
        startExternalDrag(drag.paths);
        return;
      }
      pointerDragging = true;
      document.body.classList.add("dragging-files");
      app.activatePane(pendingDrag.sourcePaneId);
      app.startPathDrag(pendingDrag.paths, pendingDrag.sourcePaneId);
      if (!selectedSet.has(pendingDrag.paths[0])) {
        tab.selection = [...pendingDrag.paths];
        tab.focusPath = pendingDrag.paths[0];
        tab.anchorPath = pendingDrag.paths[0];
      }
    }
    const element = document.elementFromPoint(event.clientX, event.clientY);
    const terminalHolder = element?.closest(
      "[data-terminal-drop-id]"
    ) as HTMLElement | null;
    const terminalId = terminalHolder?.dataset.terminalDropId ?? null;
    app.setDragHoverTerminal(terminalId);
    document.body.classList.toggle("drag-over-terminal", Boolean(terminalId));
    const holder = terminalId
      ? null
      : (element?.closest("[data-drop-dir]") as HTMLElement | null);
    app.setDragHover(holder?.dataset.dropDir ?? null);
    app.updateDragGhost(event.clientX, event.clientY, app.dragModeFor(event));
  }

  function removePointerDragListeners() {
    window.removeEventListener("pointermove", onWindowPointerMove);
    window.removeEventListener("pointerup", onWindowPointerUp);
    window.removeEventListener("pointercancel", onWindowPointerUp);
  }

  onDestroy(() => {
    removePointerDragListeners();
    if (thumbTimer) clearTimeout(thumbTimer);
    if (typeTimer) clearTimeout(typeTimer);
    document.body.classList.remove("dragging-files", "drag-over-terminal");
    if (pointerDragging) app.endPathDrag();
  });

  function onWindowPointerUp(event: PointerEvent) {
    const drag = pendingDrag;
    const wasDragging = pointerDragging;
    pendingDrag = null;
    pointerDragging = false;
    document.body.classList.remove("dragging-files", "drag-over-terminal");
    removePointerDragListeners();
    if (!drag || !wasDragging) {
      if (wasDragging) app.endPathDrag();
      return;
    }
    // 修飾鍵強制動作：Ctrl／Alt → 複製，Shift → 移動；未按則依後端判斷的預設（同磁碟移動、異磁碟複製）
    const forced = event.ctrlKey || event.altKey ? true : event.shiftKey ? false : null;
    const element = document.elementFromPoint(event.clientX, event.clientY);
    const terminalHolder = element?.closest(
      "[data-terminal-drop-id]"
    ) as HTMLElement | null;
    const terminalId = terminalHolder?.dataset.terminalDropId ?? "";
    const holder = terminalId
      ? null
      : (element?.closest("[data-drop-dir]") as HTMLElement | null);
    const targetDir = holder?.dataset.dropDir ?? "";
    suppressClick = true;
    setTimeout(() => {
      suppressClick = false;
    }, 0);
    if (terminalId) {
      app.dropPathsOnTerminal(terminalId);
    } else if (targetDir) {
      void app.dropPathsInto(targetDir, drag.sourcePaneId, forced);
    } else {
      app.endPathDrag();
    }
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div
  class="file-list"
  class:active={isActive}
  class:is-grid={isGrid}
  class:is-phone={isPhone}
  class:drop-root={effectiveDropDir === tab.path}
  bind:this={rootEl}
  role="listbox"
  aria-label={$t("list.ariaLabel")}
  tabindex="0"
  data-drop-dir={isPhone || isComputerPath(tab.path) ? undefined : tab.path}
  onmousedown={handleListMousedown}
  onkeydown={handleKeydown}
  onclick={handleBlankClick}
  oncontextmenu={handleBlankContextMenu}
>
  <div class="viewport" bind:this={viewport} onscroll={handleScroll}>
    <div
      class="scroll-inner"
      style={isGrid || entries.length === 0 ? undefined : `min-width: ${rowWidth}px`}
    >
      {#if isGrid}
        <div class="grid-sort-bar" role="group" aria-label={$t("list.sortBy")}>
          {#each sortBarColumns as col (col)}
            {@const active = tab.sortKey === col}
            <button
              type="button"
              class="sort-chip"
              class:active
              aria-pressed={active}
              title={active
                ? $t("list.sortFieldActiveTitle", {
                    values: { field: columnLabel(col), dir: sortDirLabel },
                  })
                : $t("list.sortFieldTitle", { values: { field: columnLabel(col) } })}
              onclick={() => sortHeader(col)}
            >
              <span class="sort-chip-label">{columnLabel(col)}</span>
              {#if active}
                <span class="sort-arrow" aria-hidden="true">{tab.sortDir === "asc" ? "▲" : "▼"}</span>
              {/if}
            </button>
          {/each}
          <span class="sort-bar-spacer"></span>
          <button
            type="button"
            class="sort-dir-btn"
            title={$t("list.toggleSortDir", { values: { dir: sortDirLabel } })}
            aria-label={$t("list.toggleSortDir", { values: { dir: sortDirLabel } })}
            onclick={() => {
              app.activatePane(paneId);
              app.toggleSortDirection(tab);
            }}
          >
            <Icon name={tab.sortDir === "asc" ? "arrow-up" : "arrow-down"} size={13} />
          </button>
        </div>
      {:else}
        <div class="list-header" style="grid-template-columns: {gridTemplate}">
          {#each columns as col (col)}
            <div class="hcell" class:right={col === "size"}>
              <button type="button" class="th" onclick={() => sortHeader(col)}>
                <span class="th-label">{columnLabel(col)}</span>
                {#if tab.sortKey === col}
                  <span class="sort-arrow">{tab.sortDir === "asc" ? "▲" : "▼"}</span>
                {/if}
              </button>
              <span
                class="col-resizer"
                role="separator"
                aria-orientation="vertical"
                aria-label={$t("toolbar.resizeColumnWidth")}
                title={$t("toolbar.resizeColumnWidth")}
                onpointerdown={(event) => startColumnResize(event, col)}
                ondblclick={(event) => {
                  event.preventDefault();
                  event.stopPropagation();
                  autoFitColumn(col);
                }}
              ></span>
            </div>
          {/each}
        </div>
      {/if}

      {#if tab.loading && !tab.listing}
        <div class="state">
          <span class="spinner"></span>
          <span>
            {#if isNetworkPath(tab.path)}
              {$t("list.connectingNetwork")}
            {:else if tab.pendingPath}
              {$t("list.loadingFolder", {
                values: { name: basename(tab.pendingPath) || tab.pendingPath },
              })}
            {:else}
              {$t("list.loading")}
            {/if}
          </span>
        </div>
      {:else if tab.error && !tab.listing}
        <div class="state error-state">
          <Icon name="alert" size={22} />
          <span>{translateError(tab.error, $t)}</span>
          <button
            type="button"
            class="btn"
            onclick={() => {
              tab.error = null;
              void app.reloadTab(tab);
            }}
          >
            {tab.error.code === "NETWORK_OFFLINE" || app.mode === "phone"
                ? $t("common.retry")
                : $t("common.refresh")}
          </button>
        </div>
      {:else if entries.length === 0}
        <div class="state">
          {#if tab.search}
            {#if tab.search.running}
              <span class="spinner"></span>
              <span>{$t("toolbar.searching")}</span>
            {:else if tab.search.error}
              <Icon name="search" size={22} />
              <span>{tab.search.error}</span>
            {:else}
              <Icon name="search" size={22} />
              <span>{$t("list.noResults")}</span>
            {/if}
          {:else if tab.filter.trim()}
            <Icon name="search" size={22} />
            <span>{$t("list.noMatches")}</span>
          {:else}
            <Icon name="folder-open" size={24} />
            <span>{$t("list.emptyFolder")}</span>
          {/if}
        </div>
      {:else if isGrid}
        <div class="spacer grid-spacer" style="height: {gridTotalHeight}px">
          {#each visibleGrid as entry, index (entry.path)}
            {@const itemIndex = gridStart + index}
            {@const col = itemIndex % gridCols}
            {@const row = Math.floor(itemIndex / gridCols)}
            <!-- svelte-ignore a11y_no_noninteractive_element_interactions, a11y_click_events_have_key_events -->
            <div
              class="grid-cell"
              class:selected={selectedSet.has(entry.path)}
              class:focused={tab.focusPath === entry.path}
              class:drop-target={entry.isDir && effectiveDropDir === entry.path}
              role="option"
              aria-selected={selectedSet.has(entry.path)}
              tabindex="-1"
              data-drop-dir={!isPhone && entry.isDir ? entry.path : undefined}
              style="width: {gridCellWidth}px; height: {GRID_CELL_H}px; transform: translate({col * gridCellWidth}px, {row * GRID_CELL_H}px)"
              onclick={(event) => handleRowClick(event, entry)}
              ondblclick={() => handleRowDoubleClick(entry)}
              oncontextmenu={(event) => app.openEntryContextMenu(event, paneId, tab, entry)}
              onpointerdown={(event) => handleRowPointerDown(event, entry)}
            >
              <span class="grid-icon">
                {#if entry.isDir}
                  {#if isComputer}
                    <span class="drive-icon"><Icon name="hard-drive" size={52} /></span>
                  {:else}
                    <span class="folder-icon grid-folder-icon"><Icon name="folder" size={56} /></span>
                  {/if}
                {:else if thumbUrl(entry)}
                  <img class="grid-thumb" src={thumbUrl(entry)} alt="" draggable="false" />
                {:else}
                  <span class="file-icon grid-file-icon">
                    <FileTypeIcon name={entry.name} extension={entry.extension} size={46} />
                  </span>
                {/if}
              </span>
              {#if renamingPath === entry.path}
                <RenameInput
                  name={entry.name}
                  onCommit={(value) => app.commitRename(tab, entry, value)}
                  onCancel={() => app.cancelRename()}
                  class="grid-rename"
                />
              {:else}
                <span class="grid-name" title={entry.name}>{entry.name}</span>
              {/if}
              {#if entry.isSymlink}
                <span class="badge symlink-badge grid-badge">{$t("list.symlink")}</span>
              {/if}
            </div>
          {/each}
        </div>
      {:else}
        <div class="spacer" style="height: {totalHeight}px">
          {#each visibleRows as entry, index (entry.path)}
            {@const rowIndex = startIndex + index}
            <!-- svelte-ignore a11y_no_noninteractive_element_interactions, a11y_click_events_have_key_events -->
            <div
              class="row"
              class:selected={selectedSet.has(entry.path)}
              class:focused={tab.focusPath === entry.path}
              class:drop-target={entry.isDir && effectiveDropDir === entry.path}
              role="option"
              aria-selected={selectedSet.has(entry.path)}
              tabindex="-1"
              data-drop-dir={!isPhone && entry.isDir ? entry.path : undefined}
              style="width: {isPhone ? "100%" : `${rowWidth}px`}; height: {ROW_HEIGHT}px; grid-template-columns: {isPhone ? "minmax(0, 1fr) 84px" : rowTemplate}; transform: translateY({rowIndex * ROW_HEIGHT}px)"
              onclick={(event) => handleRowClick(event, entry)}
              ondblclick={() => handleRowDoubleClick(entry)}
              oncontextmenu={(event) => app.openEntryContextMenu(event, paneId, tab, entry)}
              onpointerdown={(event) => handleRowPointerDown(event, entry)}
            >
              {#each columns as col (col)}
                {#if col === "name"}
                  <span class="name-cell">
                    {#if entry.isDir}
                      {#if isComputer}
                        <span class="file-icon drive-icon"><Icon name="hard-drive" size={16} /></span>
                      {:else}
                        <span class="file-icon folder-icon"><Icon name="folder" size={17} /></span>
                      {/if}
                    {:else if thumbUrl(entry)}
                      <img class="thumb" src={thumbUrl(entry)} alt="" draggable="false" />
                    {:else}
                      <span class="file-icon">
                        <FileTypeIcon name={entry.name} extension={entry.extension} size={16} />
                      </span>
                    {/if}
                    {#if renamingPath === entry.path}
                      <RenameInput
                        name={entry.name}
                        onCommit={(value) => app.commitRename(tab, entry, value)}
                        onCancel={() => app.cancelRename()}
                        class="entry-rename"
                      />
                    {:else}
                      <span class="entry-name" title={entry.name}>{entry.name}</span>
                    {/if}
                    {#if entry.isSymlink}
                      <span class="badge symlink-badge" title={$t("list.symlink")}>
                        {$t("list.symlink")}
                      </span>
                    {/if}
                  </span>
                {:else if col === "dir"}
                  <span class="dir-cell" title={dirname(entry.path)}>{dirname(entry.path)}</span>
                {:else if col === "size"}
                  <span class="size-cell">{entry.isDir && !isComputer ? "—" : formatSize(entry.size)}</span>
                {:else if col === "modified"}
                  <span class="date-cell">{formatDate(entry.modified, app.locale)}</span>
                {:else}
                  <span class="type-cell">{entryTypeLabel(entry)}</span>
                {/if}
              {/each}
            </div>
          {/each}
        </div>
      {/if}
    </div>
  </div>
</div>

<style>
  .file-list {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    min-width: 0;
    outline: none;
    container-type: inline-size;
    background: var(--bg-panel);
  }

  :global(body.dragging-files) {
    cursor: grabbing !important;
  }

  :global(body.dragging-files.drag-over-terminal),
  :global(body.dragging-files.drag-over-terminal *) {
    cursor: copy !important;
  }

  .file-list.drop-root {
    box-shadow: inset 0 0 0 2px color-mix(in srgb, var(--accent) 55%, transparent);
  }

  .viewport {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    overflow-x: auto;
    position: relative;
  }

  .file-list.is-grid .viewport {
    overflow-x: hidden;
  }

  .scroll-inner {
    position: relative;
    min-height: 100%;
    width: 100%;
  }

  .list-header {
    position: sticky;
    top: 0;
    z-index: 4;
    display: grid;
    align-items: center;
    height: 28px;
    padding: 0 6px;
    background: var(--bg-panel);
    border-bottom: 1px solid var(--border);
    font-size: 11.5px;
    font-weight: 600;
    color: var(--text-faint);
    letter-spacing: 0.01em;
  }

  .hcell {
    position: relative;
    display: flex;
    align-items: center;
    min-width: 0;
    height: 100%;
    padding: 0 4px;
  }

  .th {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 22px;
    padding: 0 4px;
    border-radius: 5px;
    color: inherit;
    font: inherit;
    text-align: left;
    min-width: 0;
    flex: 1;
  }

  .hcell.right .th {
    justify-content: flex-end;
  }

  .th-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .th:hover {
    background: var(--bg-hover);
    color: var(--text-muted);
  }

  .sort-arrow {
    font-size: 8px;
    color: var(--accent);
    flex: none;
  }

  /* 圖示檢視的置頂排序列：外觀對齊清單表頭，捲動時固定在上方 */
  .grid-sort-bar {
    position: sticky;
    top: 0;
    z-index: 4;
    display: flex;
    align-items: center;
    gap: 2px;
    height: 28px;
    padding: 0 6px;
    background: var(--bg-panel);
    border-bottom: 1px solid var(--border);
    font-size: 11.5px;
    font-weight: 600;
    color: var(--text-faint);
    letter-spacing: 0.01em;
  }

  .sort-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 22px;
    min-width: 0;
    padding: 0 6px;
    border-radius: 5px;
    color: inherit;
    font: inherit;
    white-space: nowrap;
    transition:
      background var(--transition-fast),
      color var(--transition-fast);
  }

  .sort-chip:hover {
    background: var(--bg-hover);
    color: var(--text-muted);
  }

  .sort-chip.active {
    background: var(--accent-soft);
    color: var(--text);
  }

  .sort-chip-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sort-bar-spacer {
    flex: 1 1 auto;
    min-width: 0;
  }

  .sort-dir-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    flex: none;
    border-radius: 5px;
    color: var(--text-faint);
    transition:
      background var(--transition-fast),
      color var(--transition-fast);
  }

  .sort-dir-btn:hover {
    background: var(--bg-hover);
    color: var(--text-muted);
  }

  @container (max-width: 260px) {
    .grid-sort-bar {
      gap: 0;
      padding: 0 4px;
    }

    .sort-chip {
      gap: 2px;
      padding: 0 4px;
    }
  }

  .col-resizer {
    position: absolute;
    top: 0;
    right: -4px;
    width: 9px;
    height: 100%;
    cursor: col-resize;
    touch-action: none;
    z-index: 5;
  }

  .col-resizer::after {
    content: "";
    position: absolute;
    top: 5px;
    bottom: 5px;
    left: 3px;
    width: 2px;
    border-radius: 2px;
    background: transparent;
    transition: background var(--transition-fast);
  }

  .col-resizer:hover::after,
  .col-resizer:active::after {
    background: color-mix(in srgb, var(--accent) 60%, transparent);
  }

  .spacer {
    position: relative;
    width: 100%;
  }

  .row {
    position: absolute;
    top: 0;
    left: 0;
    display: grid;
    align-items: center;
    height: 32px;
    padding: 0 6px;
    border-radius: 0;
    color: var(--text);
    font-size: 13px;
    text-align: left;
    cursor: default;
  }

  .row:hover {
    background: var(--bg-hover);
  }

  :global(:root[data-effects="on"]) .row,
  :global(:root[data-effects="on"]) .grid-cell {
    transition: background var(--transition-fast);
  }

  .row.selected,
  .grid-cell.selected {
    background: var(--bg-selected);
  }

  .file-list.active .row.selected,
  .file-list.active .grid-cell.selected {
    background: var(--bg-selected-strong);
  }

  .row.focused,
  .grid-cell.focused {
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent) 45%, transparent);
  }

  .row.drop-target,
  .grid-cell.drop-target {
    background: var(--accent-soft);
    box-shadow: inset 0 0 0 1.5px var(--accent);
  }

  .name-cell {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    padding: 0 6px;
    overflow: hidden;
  }

  .file-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 18px;
    height: 18px;
    flex: none;
    color: var(--text-muted);
  }

  .folder-icon {
    color: #e2a43b;
  }

  .drive-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: var(--text-muted);
  }
  .folder-icon :global(svg) {
    fill: currentColor;
    stroke: color-mix(in srgb, #c1821f 70%, transparent);
  }

  .thumb {
    width: 20px;
    height: 20px;
    border-radius: 4px;
    object-fit: cover;
    flex: none;
    border: 1px solid var(--border);
    background: var(--bg-elevated);
  }

  .entry-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
  }

  :global(.entry-rename) {
    flex: 1;
    min-width: 0;
  }

  .symlink-badge {
    flex: none;
    font-size: 10px;
    line-height: 14px;
    padding: 0 5px;
  }

  .dir-cell {
    padding: 0 6px;
    color: var(--text-muted);
    font-size: 12.5px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .size-cell {
    padding: 0 6px;
    text-align: right;
    color: var(--text-muted);
    font-size: 12.5px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .date-cell {
    padding: 0 6px;
    color: var(--text-muted);
    font-size: 12.5px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .type-cell {
    padding: 0 6px;
    color: var(--text-muted);
    font-size: 12.5px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .grid-cell {
    position: absolute;
    top: 0;
    left: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: flex-start;
    gap: 5px;
    padding: 8px 6px 4px;
    color: var(--text);
    font-size: 12px;
    cursor: default;
    border-radius: 8px;
  }

  .grid-cell:hover {
    background: var(--bg-hover);
  }

  .grid-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 64px;
    height: 64px;
    flex: none;
    color: var(--text-muted);
  }

  .grid-folder-icon :global(svg) {
    fill: currentColor;
    /* 圖示檢視的 folder 用實色細描邊、關掉主題光暈，避免大尺寸下邊緣發糊 */
    stroke: #b97a1a;
    stroke-width: 1.1;
    filter: none;
    shape-rendering: geometricPrecision;
  }

  .grid-file-icon {
    width: 56px;
    height: 56px;
  }

  .grid-thumb {
    width: 64px;
    height: 64px;
    border-radius: 6px;
    object-fit: cover;
    border: 1px solid var(--border);
    background: var(--bg-elevated);
  }

  .grid-name {
    width: 100%;
    overflow: hidden;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    line-height: 1.3;
    text-align: center;
    word-break: break-all;
  }

  :global(.grid-rename) {
    height: 22px;
    font-size: 12px;
    text-align: center;
  }

  .grid-badge {
    position: absolute;
    top: 6px;
    right: 8px;
    font-size: 9px;
    line-height: 13px;
    padding: 0 4px;
  }

  .state {
    position: sticky;
    left: 0;
    width: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    min-height: 220px;
    padding: 40px 16px;
    color: var(--text-faint);
    font-size: 13px;
    text-align: center;
  }

  .error-state {
    color: var(--danger);
    gap: 12px;
  }
  .file-list.is-phone .entry-name {
    font-size: 15px;
  }
  .file-list.is-phone .size-cell {
    font-size: 13px;
  }
  .file-list.is-phone .thumb {
    width: 36px;
    height: 36px;
  }
</style>
