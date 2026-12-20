<script lang="ts">
  import type { Snippet } from "svelte";
  import { t } from "svelte-i18n";
  import { stepZoom, ZOOM_MAX, ZOOM_MIN } from "$lib/preview/zoom";
  import Icon from "../Icon.svelte";

  let {
    sidebarOpen = $bindable(false),
    zoom = $bindable(1),
    rotation = $bindable(0),
    currentPage = 1,
    totalPages = 0,
    canRotate = false,
    pagesPanelLabel,
    searchOpen = $bindable(false),
    searchQuery = $bindable(""),
    searchCount = "",
    searchDisabled = false,
    onPageJump,
    onCopy,
    onSearchInput,
    onSearchKeydown,
    onPrevMatch,
    onNextMatch,
    onCloseSearch,
    onPrint,
    onOpenExternal,
    info,
  }: {
    sidebarOpen?: boolean;
    zoom?: number;
    rotation?: number;
    currentPage?: number;
    totalPages?: number;
    canRotate?: boolean;
    pagesPanelLabel?: string;
    searchOpen?: boolean;
    searchQuery?: string;
    searchCount?: string;
    searchDisabled?: boolean;
    onPageJump: (page: number) => void;
    onCopy: () => void;
    onSearchInput: (query: string) => void;
    onSearchKeydown: (event: KeyboardEvent) => void;
    onPrevMatch: () => void;
    onNextMatch: () => void;
    onCloseSearch: () => void;
    onPrint: () => void;
    onOpenExternal: () => void;
    info?: Snippet;
  } = $props();

  const modKey = /mac/i.test(navigator.platform) ? "⌘" : "Ctrl";
  const zoomOutLabel = $derived($t("dialog.previewZoomOut", { values: { mod: modKey } }));
  const zoomInLabel = $derived($t("dialog.previewZoomIn", { values: { mod: modKey } }));
  const pagesLabel = $derived(pagesPanelLabel ?? $t("dialog.previewPagesPanel"));

  let pageField = $state("1");
  let pageInputEl = $state<HTMLInputElement | null>(null);
  let searchInputEl = $state<HTMLInputElement | null>(null);
  let moreWrapEl = $state<HTMLDivElement | null>(null);
  let menuOpen = $state(false);

  $effect(() => {
    if (document.activeElement !== pageInputEl) pageField = String(currentPage);
  });

  $effect(() => {
    if (!searchOpen) return;
    requestAnimationFrame(() => {
      searchInputEl?.focus();
      searchInputEl?.select();
    });
  });

  function selectPageInput() {
    requestAnimationFrame(() => pageInputEl?.select());
  }

  function commitPageField() {
    if (totalPages <= 0) return;
    const parsed = Number.parseInt(pageField, 10);
    if (!Number.isFinite(parsed)) {
      pageField = String(currentPage);
      return;
    }
    const target = Math.min(totalPages, Math.max(1, parsed));
    pageField = String(target);
    onPageJump(target);
  }

  function handlePageKeydown(event: KeyboardEvent) {
    if (event.key === "Enter") {
      event.preventDefault();
      commitPageField();
      pageInputEl?.blur();
    } else if (event.key === "Escape") {
      event.preventDefault();
      pageField = String(currentPage);
      pageInputEl?.blur();
    }
  }

  function rotateRight() {
    menuOpen = false;
    rotation = (rotation + 90) % 360;
  }

  function rotateLeft() {
    menuOpen = false;
    rotation = (rotation + 270) % 360;
  }

  function openSearch() {
    menuOpen = false;
    searchOpen = true;
  }

  function closeSearch() {
    searchOpen = false;
    onCloseSearch();
  }

  function toggleSearch() {
    if (searchOpen) closeSearch();
    else openSearch();
  }

  function handleSearchKeydown(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.preventDefault();
      closeSearch();
      return;
    }
    onSearchKeydown(event);
  }

  function printDoc() {
    menuOpen = false;
    onPrint();
  }

  function openExternal() {
    menuOpen = false;
    onOpenExternal();
  }
</script>

<svelte:window
  onpointerdown={(event) => {
    if (!menuOpen) return;
    if (moreWrapEl && !moreWrapEl.contains(event.target as Node)) menuOpen = false;
  }}
/>

<div class="doc-toolbar-root">
  <div class="doc-toolbar">
    <button
      type="button"
      class="icon-btn tiny"
      class:active={sidebarOpen}
      title={pagesLabel}
      aria-label={pagesLabel}
      onclick={() => (sidebarOpen = !sidebarOpen)}
    >
      <Icon name="list" size={15} />
    </button>
    <span class="tb-sep"></span>
    <button
      type="button"
      class="icon-btn tiny"
      title={zoomOutLabel}
      aria-label={zoomOutLabel}
      disabled={zoom <= ZOOM_MIN}
      onclick={() => (zoom = stepZoom(zoom, -1))}
    >
      <Icon name="zoom-out" size={15} />
    </button>
    <button
      type="button"
      class="icon-btn tiny"
      title={zoomInLabel}
      aria-label={zoomInLabel}
      disabled={zoom >= ZOOM_MAX}
      onclick={() => (zoom = stepZoom(zoom, 1))}
    >
      <Icon name="zoom-in" size={15} />
    </button>
    <button
      type="button"
      class="icon-btn tiny"
      title={$t("dialog.previewZoomFit")}
      aria-label={$t("dialog.previewZoomFit")}
      disabled={zoom === 1}
      onclick={() => (zoom = 1)}
    >
      <Icon name="fit-width" size={15} />
    </button>
    <span class="tb-sep"></span>
    <div class="page-box">
      <input
        class="page-input"
        type="text"
        inputmode="numeric"
        bind:value={pageField}
        bind:this={pageInputEl}
        disabled={totalPages === 0}
        aria-label={$t("dialog.previewPageOf", {
          values: { current: currentPage, total: totalPages },
        })}
        onfocus={selectPageInput}
        onclick={() => pageInputEl?.select()}
        onkeydown={handlePageKeydown}
        onblur={commitPageField}
      />
      <span class="page-total">
        {$t("dialog.previewPageOfInline", { values: { total: totalPages || "–" } })}
      </span>
    </div>
    <span class="tb-sep"></span>
    {#if canRotate}
      <button
        type="button"
        class="icon-btn tiny"
        title={$t("dialog.previewRotateCw")}
        aria-label={$t("dialog.previewRotateCw")}
        onclick={rotateRight}
      >
        <Icon name="rotate-cw" size={15} />
      </button>
    {/if}
    <button
      type="button"
      class="icon-btn tiny"
      title={$t("dialog.previewCopySelection")}
      aria-label={$t("dialog.previewCopySelection")}
      onmousedown={(event) => event.preventDefault()}
      onclick={onCopy}
    >
      <Icon name="copy" size={15} />
    </button>
    <button
      type="button"
      class="icon-btn tiny"
      class:active={searchOpen}
      title={$t("dialog.previewSearch")}
      aria-label={$t("dialog.previewSearch")}
      disabled={searchDisabled}
      onclick={toggleSearch}
    >
      <Icon name="search" size={15} />
    </button>
    <button
      type="button"
      class="icon-btn tiny"
      title={$t("dialog.previewPrint")}
      aria-label={$t("dialog.previewPrint")}
      onclick={printDoc}
    >
      <Icon name="printer" size={15} />
    </button>
    {#if info}
      <span class="tb-info">{@render info()}</span>
    {/if}
    <div class="more-wrap" bind:this={moreWrapEl}>
      <button
        type="button"
        class="icon-btn tiny"
        class:active={menuOpen}
        title={$t("dialog.previewMore")}
        aria-label={$t("dialog.previewMore")}
        aria-haspopup="menu"
        aria-expanded={menuOpen}
        onclick={(event) => {
          event.stopPropagation();
          menuOpen = !menuOpen;
        }}
      >
        <Icon name="more" size={15} />
      </button>
      {#if menuOpen}
        <div class="more-menu" role="menu">
          <button
            type="button"
            class="menu-item"
            role="menuitem"
            onclick={() => {
              menuOpen = false;
              zoom = 1;
            }}
          >
            <Icon name="fit-width" size={14} />
            <span>{$t("dialog.previewZoomFit")}</span>
          </button>
          {#if canRotate}
            <button type="button" class="menu-item" role="menuitem" onclick={rotateLeft}>
              <Icon name="rotate-ccw" size={14} />
              <span>{$t("dialog.previewRotateCcw")}</span>
            </button>
            <button type="button" class="menu-item" role="menuitem" onclick={rotateRight}>
              <Icon name="rotate-cw" size={14} />
              <span>{$t("dialog.previewRotateCw")}</span>
            </button>
          {/if}
          <button
            type="button"
            class="menu-item"
            role="menuitem"
            onclick={() => {
              if (!searchDisabled) openSearch();
            }}
          >
            <Icon name="search" size={14} />
            <span>{$t("dialog.previewSearch")}</span>
          </button>
          <button type="button" class="menu-item" role="menuitem" onclick={printDoc}>
            <Icon name="printer" size={14} />
            <span>{$t("dialog.previewPrint")}</span>
          </button>
          <button type="button" class="menu-item" role="menuitem" onclick={openExternal}>
            <Icon name="external" size={14} />
            <span>{$t("dialog.previewOpenExternal")}</span>
          </button>
        </div>
      {/if}
    </div>
  </div>

  {#if searchOpen}
    <div class="doc-search">
      <Icon name="search" size={14} />
      <input
        class="search-input"
        type="text"
        bind:this={searchInputEl}
        value={searchQuery}
        placeholder={$t("dialog.previewSearchPlaceholder")}
        aria-label={$t("dialog.previewSearchPlaceholder")}
        oninput={(event) => {
          searchQuery = (event.currentTarget as HTMLInputElement).value;
          onSearchInput(searchQuery);
        }}
        onkeydown={handleSearchKeydown}
      />
      <span class="search-count">{searchCount}</span>
      <button
        type="button"
        class="icon-btn tiny"
        title={$t("dialog.previewSearchPrev")}
        aria-label={$t("dialog.previewSearchPrev")}
        disabled={searchDisabled}
        onclick={onPrevMatch}
      >
        <Icon name="chevron-left" size={14} />
      </button>
      <button
        type="button"
        class="icon-btn tiny"
        title={$t("dialog.previewSearchNext")}
        aria-label={$t("dialog.previewSearchNext")}
        disabled={searchDisabled}
        onclick={onNextMatch}
      >
        <Icon name="chevron-right" size={14} />
      </button>
      <button
        type="button"
        class="icon-btn tiny"
        title={$t("common.close")}
        aria-label={$t("common.close")}
        onclick={closeSearch}
      >
        <Icon name="x" size={14} />
      </button>
    </div>
  {/if}
</div>

<style>
  .doc-toolbar-root {
    display: flex;
    flex: none;
    flex-direction: column;
  }

  .doc-toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px 1px;
    padding: 3px 4px;
    margin-bottom: 6px;
    background: var(--bg-elevated);
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }

  .tb-sep {
    flex: none;
    width: 1px;
    height: 16px;
    margin: 0 3px;
    background: var(--border);
  }

  .tb-info {
    margin-left: 6px;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 11px;
    color: var(--text-faint);
  }

  .page-box {
    display: flex;
    flex: none;
    align-items: center;
    gap: 4px;
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .page-input {
    width: 34px;
    height: 22px;
    padding: 0 4px;
    text-align: center;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--bg-panel);
    color: var(--text);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    outline: none;
  }

  .page-input:focus {
    border-color: var(--accent);
  }

  .page-input:disabled {
    opacity: 0.5;
  }

  .page-total {
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }

  .more-wrap {
    position: relative;
    flex: none;
    margin-left: auto;
  }

  .more-menu {
    position: absolute;
    top: calc(100% + 4px);
    right: 0;
    z-index: 20;
    display: flex;
    flex-direction: column;
    min-width: 176px;
    padding: 4px;
    background: var(--bg-panel);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    box-shadow: var(--shadow-lg);
  }

  .menu-item {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 28px;
    padding: 0 8px;
    border-radius: 5px;
    background: transparent;
    color: var(--text);
    font-size: 12px;
    text-align: left;
    white-space: nowrap;
  }

  .menu-item:hover {
    background: var(--bg-hover);
  }

  .doc-search {
    display: flex;
    flex: none;
    align-items: center;
    gap: 4px;
    padding: 3px 6px;
    margin-bottom: 6px;
    background: var(--bg-elevated);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    color: var(--text-muted);
  }

  .search-input {
    flex: 1;
    min-width: 0;
    height: 22px;
    padding: 0;
    border: none;
    background: transparent;
    color: var(--text);
    font-size: 12px;
    outline: none;
  }

  .search-count {
    flex: none;
    max-width: 110px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 11px;
    color: var(--text-faint);
    font-variant-numeric: tabular-nums;
  }
</style>
