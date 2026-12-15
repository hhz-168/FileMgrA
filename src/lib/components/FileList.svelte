<script lang="ts">
  import { onDestroy } from "svelte";
  import { t } from "svelte-i18n";
  import { api } from "$lib/api";
  import { translateError } from "$lib/i18n";
  import { app } from "$lib/state/app.svelte";
  import type { DirEntryInfo, PaneTab, SortKey } from "$lib/types";
  import { formatDate, formatSize } from "$lib/utils";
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

  const ROW_HEIGHT = 32;
  const GRID_CELL_W = 104;
  const GRID_CELL_H = 108;
  const IMAGE_EXTS = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];

  let viewport = $state<HTMLDivElement | null>(null);
  let scrollTop = $state(0);
  let viewportHeight = $state(500);
  let viewportWidth = $state(500);
  let thumbs = $state<Record<string, string>>({});
  let suppressClick = false;
  let pendingDrag: { x: number; y: number; paths: string[]; sourcePaneId: string } | null = null;
  let pointerDragging = false;
  const thumbRequested = new Set<string>();
  let lastScrollKey = "";

  const isGrid = $derived(app.viewMode === "grid");
  const entries = $derived.by(() => app.getDisplayEntries(tab));
  const effectiveDropDir = $derived(app.dragHoverDir ?? app.externalDropDir);

  const totalHeight = $derived(entries.length * ROW_HEIGHT);
  const startIndex = $derived(Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - 6));
  const endIndex = $derived(
    Math.min(entries.length, Math.ceil((scrollTop + viewportHeight) / ROW_HEIGHT) + 6)
  );
  const visibleRows = $derived(entries.slice(startIndex, endIndex));

  const gridCols = $derived(
    Math.max(1, Math.floor(Math.max(viewportWidth, GRID_CELL_W) / GRID_CELL_W))
  );
  const gridCellWidth = $derived(viewportWidth > 0 ? viewportWidth / gridCols : GRID_CELL_W);
  const gridRowCount = $derived(Math.ceil(entries.length / gridCols));
  const gridTotalHeight = $derived(gridRowCount * GRID_CELL_H);
  const gridStartRow = $derived(Math.max(0, Math.floor(scrollTop / GRID_CELL_H) - 2));
  const gridEndRow = $derived(
    Math.min(gridRowCount, Math.ceil((scrollTop + viewportHeight) / GRID_CELL_H) + 2)
  );
  const gridStart = $derived(gridStartRow * gridCols);
  const gridEnd = $derived(Math.min(entries.length, gridEndRow * gridCols));
  const visibleGrid = $derived(entries.slice(gridStart, gridEnd));

  const thumbSize = $derived(isGrid ? 160 : 64);
  const renamingPath = $derived(
    app.renaming && app.renaming.tabId === tab.id ? app.renaming.path : null
  );

  function thumbUrl(entry: DirEntryInfo): string | undefined {
    return thumbs[`${entry.path}|${thumbSize}`];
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
    const key = `${tab.id}|${tab.path}|${tab.filter}|${tab.search?.id ?? ""}|${app.showHidden}|${app.viewMode}`;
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
      const cols = gridCols;
      const top = Math.floor(index / cols) * GRID_CELL_H;
      const bottom = top + GRID_CELL_H;
      if (top < el.scrollTop) {
        el.scrollTop = top;
      } else if (bottom > el.scrollTop + el.clientHeight) {
        el.scrollTop = bottom - el.clientHeight;
      }
    } else {
      const top = index * ROW_HEIGHT;
      const bottom = top + ROW_HEIGHT;
      if (top < el.scrollTop) {
        el.scrollTop = top;
      } else if (bottom > el.scrollTop + el.clientHeight) {
        el.scrollTop = bottom - el.clientHeight;
      }
    }
  });

  // 對可見的圖片項目延遲載入縮圖
  $effect(() => {
    if (tab.search && tab.search.running && entries.length === 0) return;
    const size = thumbSize;
    const visible = isGrid ? visibleGrid : visibleRows;
    for (const entry of visible) {
      if (!entry.isDir && entry.extension && IMAGE_EXTS.includes(entry.extension)) {
        const key = `${entry.path}|${size}`;
        if (!thumbs[key] && !thumbRequested.has(key)) {
          thumbRequested.add(key);
          api
            .getThumbnail(entry.path, size)
            .then((url) => {
              if (url) thumbs = { ...thumbs, [key]: url };
            })
            .catch(() => {});
        }
      }
    }
  });

  function handleScroll(event: Event) {
    scrollTop = (event.currentTarget as HTMLDivElement).scrollTop;
  }

  function handleRowClick(event: MouseEvent, entry: DirEntryInfo) {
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
    void app.openEntry(tab, entry);
  }

  function isInteractiveTarget(target: HTMLElement): boolean {
    return Boolean(
      target.closest(".row") ||
        target.closest(".grid-cell") ||
        target.closest(".list-header") ||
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
    const target = event.target as HTMLElement;
    if (isInteractiveTarget(target)) return;
    app.openBlankContextMenu(event, paneId, tab);
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    app.activatePane(paneId);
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
    } else if (event.key === "Enter") {
      event.preventDefault();
      const entry = entries.find((item) => item.path === tab.focusPath);
      if (entry) void app.openEntry(tab, entry);
    } else if (event.key === "Backspace") {
      if (!tab.search) {
        event.preventDefault();
        app.goUp(tab);
      }
    } else if (event.key === " ") {
      const entry = entries.find((item) => item.path === tab.focusPath);
      if (entry && !entry.isDir) {
        event.preventDefault();
        app.dialog = { type: "preview", path: entry.path, name: entry.name };
      }
    }
  }

  function sortHeader(key: SortKey) {
    app.activatePane(paneId);
    app.toggleSort(tab, key);
  }

  // ---------- 拖放（以 pointer 事件實作，跨平台不受 WebView 原生拖放限制） ----------
  function handleRowPointerDown(event: PointerEvent, entry: DirEntryInfo) {
    if (event.button !== 0) return;
    const target = event.target as HTMLElement;
    if (target.closest(".rename-input")) return;
    const paths =
      tab.selection.includes(entry.path) && tab.selection.length > 0
        ? [...tab.selection]
        : [entry.path];
    pendingDrag = { x: event.clientX, y: event.clientY, paths, sourcePaneId: paneId };
    pointerDragging = false;
    window.addEventListener("pointermove", onWindowPointerMove);
    window.addEventListener("pointerup", onWindowPointerUp);
    window.addEventListener("pointercancel", onWindowPointerUp);
  }

  function onWindowPointerMove(event: PointerEvent) {
    if (!pendingDrag) return;
    if (!pointerDragging) {
      const dx = event.clientX - pendingDrag.x;
      const dy = event.clientY - pendingDrag.y;
      if (dx * dx + dy * dy < 25) return;
      pointerDragging = true;
      document.body.classList.add("dragging-files");
      app.activatePane(pendingDrag.sourcePaneId);
      app.startPathDrag(pendingDrag.paths, pendingDrag.sourcePaneId);
      if (!tab.selection.includes(pendingDrag.paths[0])) {
        tab.selection = [...pendingDrag.paths];
        tab.focusPath = pendingDrag.paths[0];
        tab.anchorPath = pendingDrag.paths[0];
      }
    }
    const copy = event.altKey || event.ctrlKey;
    app.updateDragGhost(event.clientX, event.clientY, copy);
    const element = document.elementFromPoint(event.clientX, event.clientY);
    const holder = element?.closest("[data-drop-dir]") as HTMLElement | null;
    app.dragHoverDir = holder?.dataset.dropDir ?? null;
  }

  function removePointerDragListeners() {
    window.removeEventListener("pointermove", onWindowPointerMove);
    window.removeEventListener("pointerup", onWindowPointerUp);
    window.removeEventListener("pointercancel", onWindowPointerUp);
  }

  onDestroy(() => {
    removePointerDragListeners();
    document.body.classList.remove("dragging-files");
    if (pointerDragging) app.endPathDrag();
  });

  function onWindowPointerUp(event: PointerEvent) {
    const drag = pendingDrag;
    const wasDragging = pointerDragging;
    pendingDrag = null;
    pointerDragging = false;
    document.body.classList.remove("dragging-files");
    removePointerDragListeners();
    if (!drag || !wasDragging) {
      if (wasDragging) app.endPathDrag();
      return;
    }
    const copy = event.altKey || event.ctrlKey;
    const element = document.elementFromPoint(event.clientX, event.clientY);
    const holder = element?.closest("[data-drop-dir]") as HTMLElement | null;
    const targetDir = holder?.dataset.dropDir ?? "";
    suppressClick = true;
    setTimeout(() => {
      suppressClick = false;
    }, 0);
    if (targetDir) {
      void app.dropPathsInto(targetDir, drag.sourcePaneId, copy);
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
  class:drop-root={effectiveDropDir === tab.path}
  role="listbox"
  aria-label={$t("list.ariaLabel")}
  tabindex="0"
  data-drop-dir={tab.path}
  onmousedown={() => app.activatePane(paneId)}
  onkeydown={handleKeydown}
  onclick={handleBlankClick}
  oncontextmenu={handleBlankContextMenu}
>
  {#if !isGrid}
    <div class="list-header" role="presentation">
      <button type="button" class="th name-col" onclick={() => sortHeader("name")}>
        <span>{$t("list.name")}</span>
        {#if tab.sortKey === "name"}
          <span class="sort-arrow">{tab.sortDir === "asc" ? "▲" : "▼"}</span>
        {/if}
      </button>
      <button type="button" class="th size-col" onclick={() => sortHeader("size")}>
        <span>{$t("list.size")}</span>
        {#if tab.sortKey === "size"}
          <span class="sort-arrow">{tab.sortDir === "asc" ? "▲" : "▼"}</span>
        {/if}
      </button>
      <button type="button" class="th date-col" onclick={() => sortHeader("modified")}>
        <span>{$t("list.modified")}</span>
        {#if tab.sortKey === "modified"}
          <span class="sort-arrow">{tab.sortDir === "asc" ? "▲" : "▼"}</span>
        {/if}
      </button>
    </div>
  {/if}

  <div class="viewport" bind:this={viewport} onscroll={handleScroll}>
    {#if tab.loading && !tab.listing}
      <div class="state">
        <span class="spinner"></span>
        <span>{$t("list.loading")}</span>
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
          {$t("common.refresh")}
        </button>
      </div>
    {:else if entries.length === 0}
      <div class="state">
        {#if tab.search}
          {#if tab.search.running}
            <span class="spinner"></span>
            <span>{$t("toolbar.searching")}</span>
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
            class:selected={tab.selection.includes(entry.path)}
            class:focused={tab.focusPath === entry.path}
            class:drop-target={entry.isDir && effectiveDropDir === entry.path}
            role="option"
            aria-selected={tab.selection.includes(entry.path)}
            tabindex="-1"
            data-drop-dir={entry.isDir ? entry.path : undefined}
            style="width: {gridCellWidth}px; height: {GRID_CELL_H}px; transform: translate({col * gridCellWidth}px, {row * GRID_CELL_H}px)"
            onclick={(event) => handleRowClick(event, entry)}
            ondblclick={() => handleRowDoubleClick(entry)}
            oncontextmenu={(event) => app.openEntryContextMenu(event, paneId, tab, entry)}
            onpointerdown={(event) => handleRowPointerDown(event, entry)}
          >
            <span class="grid-icon">
              {#if entry.isDir}
                <span class="folder-icon grid-folder-icon"><Icon name="folder" size={38} /></span>
              {:else if thumbUrl(entry)}
                <img class="grid-thumb" src={thumbUrl(entry)} alt="" draggable="false" />
              {:else}
                <span class="file-icon grid-file-icon"><Icon name="file" size={34} /></span>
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
            class:selected={tab.selection.includes(entry.path)}
            class:focused={tab.focusPath === entry.path}
            class:drop-target={entry.isDir && effectiveDropDir === entry.path}
            role="option"
            aria-selected={tab.selection.includes(entry.path)}
            tabindex="-1"
            data-drop-dir={entry.isDir ? entry.path : undefined}
            style="transform: translateY({rowIndex * ROW_HEIGHT}px)"
            onclick={(event) => handleRowClick(event, entry)}
            ondblclick={() => handleRowDoubleClick(entry)}
            oncontextmenu={(event) => app.openEntryContextMenu(event, paneId, tab, entry)}
            onpointerdown={(event) => handleRowPointerDown(event, entry)}
          >
            <span class="name-cell">
              {#if entry.isDir}
                <span class="file-icon folder-icon"><Icon name="folder" size={17} /></span>
              {:else if thumbUrl(entry)}
                <img class="thumb" src={thumbUrl(entry)} alt="" draggable="false" />
              {:else}
                <span class="file-icon"><Icon name="file" size={16} /></span>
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
            <span class="size-cell">{entry.isDir ? "—" : formatSize(entry.size)}</span>
            <span class="date-cell">{formatDate(entry.modified, app.locale)}</span>
          </div>
        {/each}
      </div>
    {/if}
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

  .file-list.drop-root {
    box-shadow: inset 0 0 0 2px color-mix(in srgb, var(--accent) 55%, transparent);
  }

  .list-header {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 96px 142px;
    align-items: center;
    height: 28px;
    flex: none;
    padding: 0 6px;
    background: var(--bg-panel);
    border-bottom: 1px solid var(--border);
    font-size: 11.5px;
    font-weight: 600;
    color: var(--text-faint);
    letter-spacing: 0.01em;
  }

  .th {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 22px;
    padding: 0 6px;
    border-radius: 5px;
    color: inherit;
    font: inherit;
    text-align: left;
    min-width: 0;
  }

  .th:hover {
    background: var(--bg-hover);
    color: var(--text-muted);
  }

  .th.size-col {
    justify-content: flex-end;
  }

  .sort-arrow {
    font-size: 8px;
    color: var(--accent);
  }

  .viewport {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    overflow-x: hidden;
    position: relative;
  }

  .spacer {
    position: relative;
    width: 100%;
  }

  .row {
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
    display: grid;
    grid-template-columns: minmax(0, 1fr) 96px 142px;
    align-items: center;
    height: 32px;
    padding: 0 6px;
    border-radius: 0;
    color: var(--text);
    font-size: 13px;
    text-align: left;
    cursor: default;
    transition: background var(--transition-fast);
  }

  .row:hover {
    background: var(--bg-hover);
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
    transition: background var(--transition-fast);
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
    stroke: color-mix(in srgb, #c1821f 70%, transparent);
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
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    height: 100%;
    min-height: 180px;
    padding: 32px 16px;
    color: var(--text-faint);
    font-size: 13px;
    text-align: center;
  }

  .error-state {
    color: var(--danger);
    gap: 12px;
  }

  @container (max-width: 380px) {
    .list-header,
    .row {
      grid-template-columns: minmax(0, 1fr) 74px;
    }
    .date-col,
    .date-cell {
      display: none;
    }
  }

  @container (max-width: 240px) {
    .list-header,
    .row {
      grid-template-columns: minmax(0, 1fr);
    }
    .size-col,
    .size-cell {
      display: none;
    }
  }
</style>
