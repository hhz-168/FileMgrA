<script lang="ts">
  import { t } from "svelte-i18n";
  import { api } from "$lib/api";
  import { translateError } from "$lib/i18n";
  import { app } from "$lib/state/app.svelte";
  import type { DirEntryInfo, PaneTab, SortKey } from "$lib/types";
  import { formatDate, formatSize } from "$lib/utils";
  import Icon from "./Icon.svelte";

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
  const IMAGE_EXTS = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];

  let viewport = $state<HTMLDivElement | null>(null);
  let scrollTop = $state(0);
  let viewportHeight = $state(500);
  let thumbs = $state<Record<string, string>>({});
  const thumbRequested = new Set<string>();
  let lastScrollKey = "";

  const entries = $derived.by(() => app.getDisplayEntries(tab));
  const totalHeight = $derived(entries.length * ROW_HEIGHT);
  const startIndex = $derived(Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - 6));
  const endIndex = $derived(
    Math.min(entries.length, Math.ceil((scrollTop + viewportHeight) / ROW_HEIGHT) + 6)
  );
  const visibleRows = $derived(entries.slice(startIndex, endIndex));

  $effect(() => {
    const el = viewport;
    if (!el) return;
    const update = () => {
      viewportHeight = el.clientHeight;
    };
    update();
    const observer = new ResizeObserver(update);
    observer.observe(el);
    return () => observer.disconnect();
  });

  $effect(() => {
    const key = `${tab.id}|${tab.path}|${tab.filter}|${tab.search?.id ?? ""}|${app.showHidden}`;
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
    const top = index * ROW_HEIGHT;
    const bottom = top + ROW_HEIGHT;
    if (top < el.scrollTop) {
      el.scrollTop = top;
    } else if (bottom > el.scrollTop + el.clientHeight) {
      el.scrollTop = bottom - el.clientHeight;
    }
  });

  // 對可見的圖片項目延遲載入縮圖
  $effect(() => {
    if (tab.search && tab.search.running && entries.length === 0) return;
    for (const entry of visibleRows) {
      if (
        !entry.isDir &&
        entry.extension &&
        IMAGE_EXTS.includes(entry.extension) &&
        !thumbs[entry.path] &&
        !thumbRequested.has(entry.path)
      ) {
        thumbRequested.add(entry.path);
        api
          .getThumbnail(entry.path, 64)
          .then((url) => {
            if (url) thumbs = { ...thumbs, [entry.path]: url };
          })
          .catch(() => {});
      }
    }
  });

  function handleScroll(event: Event) {
    scrollTop = (event.currentTarget as HTMLDivElement).scrollTop;
  }

  function handleRowClick(event: MouseEvent, entry: DirEntryInfo) {
    app.selectEntry(paneId, tab, entry, {
      ctrlKey: event.ctrlKey,
      metaKey: event.metaKey,
      shiftKey: event.shiftKey,
    });
  }

  function handleRowDoubleClick(entry: DirEntryInfo) {
    void app.openEntry(tab, entry);
  }

  function handleBlankClick(event: MouseEvent) {
    const target = event.target as HTMLElement;
    if (target.closest(".row") || target.closest(".list-header")) return;
    app.clearSelection(paneId, tab);
  }

  function handleBlankContextMenu(event: MouseEvent) {
    const target = event.target as HTMLElement;
    if (target.closest(".row") || target.closest(".list-header")) return;
    app.openBlankContextMenu(event, paneId, tab);
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    app.activatePane(paneId);
    if (event.key === "ArrowDown") {
      event.preventDefault();
      void app.moveFocus(paneId, tab, 1);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      void app.moveFocus(paneId, tab, -1);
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

  function sortHeader(key: SortKey, labelKey: string) {
    app.activatePane(paneId);
    app.toggleSort(tab, key);
  }
</script>

<div
  class="file-list"
  class:active={isActive}
  role="listbox"
  aria-label={$t("list.ariaLabel")}
  tabindex="0"
  onmousedown={() => app.activatePane(paneId)}
  onkeydown={handleKeydown}
  onclick={handleBlankClick}
  oncontextmenu={handleBlankContextMenu}
>
  <div class="list-header" role="presentation">
    <button type="button" class="th name-col" onclick={() => sortHeader("name", "list.name")}>
      <span>{$t("list.name")}</span>
      {#if tab.sortKey === "name"}
        <span class="sort-arrow">{tab.sortDir === "asc" ? "▲" : "▼"}</span>
      {/if}
    </button>
    <button type="button" class="th size-col" onclick={() => sortHeader("size", "list.size")}>
      <span>{$t("list.size")}</span>
      {#if tab.sortKey === "size"}
        <span class="sort-arrow">{tab.sortDir === "asc" ? "▲" : "▼"}</span>
      {/if}
    </button>
    <button type="button" class="th date-col" onclick={() => sortHeader("modified", "list.modified")}>
      <span>{$t("list.modified")}</span>
      {#if tab.sortKey === "modified"}
        <span class="sort-arrow">{tab.sortDir === "asc" ? "▲" : "▼"}</span>
      {/if}
    </button>
  </div>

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
    {:else}
      <div class="spacer" style="height: {totalHeight}px">
        {#each visibleRows as entry, index (entry.path)}
          {@const rowIndex = startIndex + index}
          <button
            type="button"
            class="row"
            class:selected={tab.selection.includes(entry.path)}
            class:focused={tab.focusPath === entry.path}
            role="option"
            aria-selected={tab.selection.includes(entry.path)}
            tabindex="-1"
            style="transform: translateY({rowIndex * ROW_HEIGHT}px)"
            onclick={(event) => handleRowClick(event, entry)}
            ondblclick={() => handleRowDoubleClick(entry)}
            oncontextmenu={(event) => app.openEntryContextMenu(event, paneId, tab, entry)}
          >
            <span class="name-cell">
              {#if entry.isDir}
                <span class="file-icon folder-icon"><Icon name="folder" size={17} /></span>
              {:else if thumbs[entry.path]}
                <img class="thumb" src={thumbs[entry.path]} alt="" draggable="false" />
              {:else}
                <span class="file-icon"><Icon name="file" size={16} /></span>
              {/if}
              <span class="entry-name" title={entry.name}>{entry.name}</span>
              {#if entry.isSymlink}
                <span class="badge symlink-badge" title={$t("list.symlink")}>
                  {$t("list.symlink")}
                </span>
              {/if}
            </span>
            <span class="size-cell">{entry.isDir ? "—" : formatSize(entry.size)}</span>
            <span class="date-cell">{formatDate(entry.modified, app.locale)}</span>
          </button>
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
    transition: background var(--transition-fast);
  }

  .row:hover {
    background: var(--bg-hover);
  }

  .row.selected {
    background: var(--bg-selected);
  }

  .file-list.active .row.selected {
    background: var(--bg-selected-strong);
  }

  .row.focused {
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent) 45%, transparent);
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
