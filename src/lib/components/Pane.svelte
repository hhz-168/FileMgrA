<script lang="ts">
  import { onDestroy } from "svelte";
  import { t } from "svelte-i18n";
  import { translateError } from "$lib/i18n";
  import { app, modKeyLabel, searchRootLabel, titleForTab } from "$lib/state/app.svelte";
  import type { Pane } from "$lib/types";
  import {
    COMPUTER_PATH,
    basename,
    isComputerPath,
    isNetworkPath,
    isWindowsOs,
    splitPath,
    windowsDriveLetter,
  } from "$lib/utils";
  import FileList from "./FileList.svelte";
  import Icon from "./Icon.svelte";

  let {
    pane,
    index,
    isActive,
  }: {
    pane: Pane;
    index: number;
    isActive: boolean;
  } = $props();

  let addressInput = $state<HTMLInputElement | null>(null);
  let filterHint = $state(false);
  let dragOverTabId = $state<string | null>(null);
  let suppressTabClick = false;
  let pendingTabDrag: { x: number; y: number; tabId: string } | null = null;
  let draggingTabId: string | null = null;
  let loadingVisible = $state(false);
  const isPhone = $derived(app.mode === "phone");
  let uploadInput = $state<HTMLInputElement | null>(null);
  let uploadLabel = $state("");
  let uploading = $state(false);
  async function handlePhoneUpload(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    const files = [...(input.files ?? [])];
    input.value = "";
    if (files.length === 0 || uploading) return;
    uploading = true;
    try {
      await app.uploadPhoneFiles(files, (_name, loaded, total) => {
        uploadLabel = total > 0 ? `${Math.round((loaded / total) * 100)}%` : "";
      });
    } finally {
      uploading = false;
      uploadLabel = "";
    }
  }
  let loadingTimer: ReturnType<typeof setTimeout> | null = null;
  const newFolderShortcut = `${modKeyLabel()}Shift+N`;
  const tab = $derived(app.getActiveTabByPane(pane));
  // 載入中先顯示目標路徑，讓使用者知道正在切換到哪裡
  const displayPath = $derived(tab ? (tab.pendingPath ?? tab.path) : "");
  const loadingName = $derived.by(() => {
    const target = tab?.pendingPath ?? tab?.path ?? "";
    return basename(target) || target;
  });
  // 本地快速目錄不閃 loading，超過 140ms 才顯示遮罩
  $effect(() => {
    const loading = tab?.loading ?? false;
    if (!loading) {
      loadingVisible = false;
      if (loadingTimer) {
        clearTimeout(loadingTimer);
        loadingTimer = null;
      }
      return;
    }
    loadingTimer = setTimeout(() => {
      loadingTimer = null;
      loadingVisible = true;
    }, 140);
    return () => {
      if (loadingTimer) {
        clearTimeout(loadingTimer);
        loadingTimer = null;
      }
    };
  });
  // Windows 路徑列最前面加上「電腦」，磁碟根目錄顯示磁碟區名稱（例如「Windows (C:)」）
  const crumbs = $derived.by(() => {
    const targetPath = displayPath;
    if (app.mode === "phone") {
      const segments = [{ name: app.phoneRootName || $t("phone.sharedFolder"), path: "" }];
      let current = "";
      for (const part of targetPath.split("/").filter(Boolean)) {
        current = current ? `${current}/${part}` : part;
        segments.push({ name: part, path: current });
      }
      return segments;
    }
    if (!targetPath) return [];
    if (isComputerPath(targetPath)) {
      return [{ name: $t("sidebar.computer"), path: COMPUTER_PATH }];
    }
    const segments = splitPath(targetPath);
    if (isWindowsOs() && segments.length > 0 && windowsDriveLetter(segments[0].path)) {
      const driveName = app.driveLabelForRootPath(segments[0].path);
      const named = segments.map((segment, index) =>
        index === 0 && driveName ? { ...segment, name: driveName } : segment
      );
      return [{ name: $t("sidebar.computer"), path: COMPUTER_PATH }, ...named];
    }
    return segments;
  });

  function removeTabDragListeners() {
    window.removeEventListener("pointermove", onTabPointerMove);
    window.removeEventListener("pointerup", onTabPointerUp);
    window.removeEventListener("pointercancel", onTabPointerUp);
  }

  onDestroy(() => {
    removeTabDragListeners();
    if (draggingTabId) app.endTabDrag();
  });

  function startTabPointerDrag(event: PointerEvent, tabId: string) {
    if (event.button !== 0) return;
    const target = event.target as HTMLElement;
    if (target.closest(".tab-close")) return;
    pendingTabDrag = { x: event.clientX, y: event.clientY, tabId };
    draggingTabId = null;
    dragOverTabId = null;
    window.addEventListener("pointermove", onTabPointerMove);
    window.addEventListener("pointerup", onTabPointerUp);
    window.addEventListener("pointercancel", onTabPointerUp);
  }

  function onTabPointerMove(event: PointerEvent) {
    if (!pendingTabDrag) return;
    if (!draggingTabId) {
      const dx = event.clientX - pendingTabDrag.x;
      const dy = event.clientY - pendingTabDrag.y;
      if (dx * dx + dy * dy < 36) return;
      draggingTabId = pendingTabDrag.tabId;
      app.startTabDrag(pane.id, pendingTabDrag.tabId);
    }
    const element = document.elementFromPoint(event.clientX, event.clientY);
    const tabEl = element?.closest(".pane-tab") as HTMLElement | null;
    const overId = tabEl?.dataset.tabId ?? null;
    const overPaneId = tabEl?.closest("[data-pane-id]")?.getAttribute("data-pane-id");
    dragOverTabId =
      overId && overId !== pendingTabDrag.tabId && overPaneId === pane.id ? overId : null;
  }

  function onTabPointerUp() {
    const drag = pendingTabDrag;
    const dragging = draggingTabId;
    const overId = dragOverTabId;
    pendingTabDrag = null;
    draggingTabId = null;
    dragOverTabId = null;
    removeTabDragListeners();
    if (!drag || !dragging) return;
    app.endTabDrag();
    suppressTabClick = true;
    setTimeout(() => {
      suppressTabClick = false;
    }, 0);
    if (overId && overId !== drag.tabId) {
      app.reorderTab(pane.id, drag.tabId, overId);
    }
  }

  $effect(() => {
    if (app.editingAddress && app.editingPaneId === pane.id && addressInput) {
      addressInput.focus();
      addressInput.select();
    }
  });

  function submitAddress(event: SubmitEvent) {
    event.preventDefault();
    app.submitAddress();
  }

  function handleAddressKeydown(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      app.setEditingAddress(false);
    } else if (event.key === "Enter") {
      event.preventDefault();
      app.submitAddress();
    }
  }

  function clearFilter() {
    if (!tab) return;
    app.setFilter(tab, "");
  }

  function handleFilterKeydown(event: KeyboardEvent) {
    if (!tab) return;
    if (event.key === "Enter") {
      event.preventDefault();
      const input = event.currentTarget as HTMLInputElement;
      if (app.mode === "phone") {
        input.blur();
        return;
      }
      const value = input.value;
      void app.startSearch(tab, value || tab.filter);
      input.blur();
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      if (tab.search) {
        void app.clearSearch(tab);
      }
      app.setFilter(tab, "");
      (event.currentTarget as HTMLInputElement).blur();
    }
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div
  class="pane"
  class:active={isActive}
  role="region"
  aria-label={$t("toolbar.paneLabel", { values: { index: index + 1 } })}
  data-pane-index={index}
  data-pane-id={pane.id}
  data-drop-dir={tab && !isComputerPath(tab.path) ? tab.path : undefined}
  onmousedown={() => app.activatePane(pane.id)}
>
  {#if !isPhone}
  <div class="pane-tabs" role="tablist">
    {#each pane.tabs as tabItem (tabItem.id)}
      <div
        class="pane-tab"
        class:active={tabItem.id === pane.activeTabId}
        class:drag-over={dragOverTabId === tabItem.id}
        role="tab"
        tabindex="0"
        data-tab-id={tabItem.id}
        data-pane-id={pane.id}
        aria-selected={tabItem.id === pane.activeTabId}
        title={tabItem.search ? tabItem.search.root : tabItem.path}
        onpointerdown={(event) => startTabPointerDrag(event, tabItem.id)}
        onclick={() => {
          if (suppressTabClick) {
            suppressTabClick = false;
            return;
          }
          void app.setActiveTab(pane.id, tabItem.id);
        }}
        onkeydown={(event) => {
          if (event.target !== event.currentTarget) return;
          if (event.key === "Enter" || event.key === " ") {
            event.preventDefault();
            void app.setActiveTab(pane.id, tabItem.id);
          }
        }}
        onauxclick={(event) => {
          if (event.button === 1) app.closeTab(pane.id, tabItem.id);
        }}
      >
        <Icon name={tabItem.search ? "search" : "folder"} size={13} />
        <span class="tab-title">{titleForTab(tabItem)}</span>
        {#if pane.tabs.length > 1}
          <button
            type="button"
            class="tab-close"
            aria-label={$t("toolbar.closeTab")}
            title={$t("toolbar.closeTab")}
            onclick={(event) => {
              event.stopPropagation();
              app.closeTab(pane.id, tabItem.id);
            }}
          >
            <Icon name="x" size={11} />
          </button>
        {/if}
      </div>
    {/each}
    <button
      type="button"
      class="icon-btn tiny tab-add"
      title={$t("toolbar.newTab")}
      aria-label={$t("toolbar.newTab")}
      onclick={() => void app.newTab(pane.id)}
    >
      <Icon name="plus" size={14} />
    </button>
    <span class="pane-index">{index + 1}</span>
  </div>
  {/if}

  {#if tab}
    <div class="pane-toolbar">
      <button
        type="button"
        class="icon-btn"
        title={$t("toolbar.back")}
        aria-label={$t("toolbar.back")}
        disabled={tab.historyIndex <= 0}
        onclick={() => void app.goHistory(tab, -1)}
      >
        <Icon name="arrow-left" size={16} />
      </button>
      <button
        type="button"
        class="icon-btn"
        title={$t("toolbar.forward")}
        aria-label={$t("toolbar.forward")}
        disabled={tab.historyIndex >= tab.history.length - 1}
        onclick={() => void app.goHistory(tab, 1)}
      >
        <Icon name="arrow-right" size={16} />
      </button>
      <button
        type="button"
        class="icon-btn"
        title={$t("toolbar.up")}
        aria-label={$t("toolbar.up")}
        disabled={isPhone
          ? tab.listing?.parent === null || tab.listing?.parent === undefined
          : !tab.listing?.parent &&
            !(isWindowsOs() && windowsDriveLetter(tab.path))}
        onclick={() => app.goUp(tab)}
      >
        <Icon name="arrow-up" size={16} />
      </button>
      <button
        type="button"
        class="icon-btn"
        title={$t("toolbar.refresh")}
        aria-label={$t("toolbar.refresh")}
        onclick={() => void app.refreshTab(tab)}
      >
        <Icon name="refresh" size={15} />
      </button>
      {#if isPhone}
        <button
          type="button"
          class="icon-btn phone-upload-btn"
          title={$t("phone.upload")}
          aria-label={$t("phone.upload")}
          disabled={uploading}
          onclick={() => uploadInput?.click()}
        >
          <Icon name="upload" size={16} />
          {#if uploadLabel}<span class="upload-percent">{uploadLabel}</span>{/if}
        </button>
        <input
          bind:this={uploadInput}
          type="file"
          multiple
          hidden
          onchange={handlePhoneUpload}
        />
        <button
          type="button"
          class="icon-btn"
          title={app.viewMode === "list" ? $t("phone.viewGrid") : $t("phone.viewList")}
          aria-label={app.viewMode === "list" ? $t("phone.viewGrid") : $t("phone.viewList")}
          onclick={() => app.setViewMode(app.viewMode === "list" ? "grid" : "list")}
        >
          <Icon name={app.viewMode === "list" ? "grid" : "list"} size={16} />
        </button>
      {:else}
      <!-- 圖示檢視可能被項目填滿而沒有空白可右鍵，改由工具列提供常駐的新增資料夾入口 -->
      <button
        type="button"
        class="icon-btn new-folder-btn"
        title={$t("toolbar.newFolderTitle", {
          values: { shortcut: newFolderShortcut },
        })}
        aria-label={$t("toolbar.newFolder")}
        disabled={isComputerPath(tab.path)}
        onclick={() => void app.newFolder(pane.id)}
      >
        <Icon name="folder-plus" size={16} />
      </button>
      {/if}

      {#if app.editingAddress && app.editingPaneId === pane.id}
        <form class="address-form" onsubmit={submitAddress}>
          <input
            bind:this={addressInput}
            class="address-input"
            type="text"
            bind:value={app.addressDraft}
            placeholder={$t("toolbar.addressPlaceholder")}
            spellcheck="false"
            autocomplete="off"
            aria-label={$t("toolbar.addressPlaceholder")}
            onkeydown={handleAddressKeydown}
            onblur={() => {
              // 延遲一下，避免點選路徑片段時被視為失焦
              setTimeout(() => {
                if (document.activeElement !== addressInput) app.setEditingAddress(false);
              }, 120);
            }}
          />
        </form>
      {:else}
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div
          class="address-bar"
          title={isComputerPath(displayPath) ? $t("sidebar.computer") : displayPath}
          ondblclick={(event) => {
            if (isPhone) return;
            const target = event.target as HTMLElement;
            if (target.closest("button")) return;
            event.preventDefault();
            if (!isActive) app.activatePane(pane.id);
            app.startEditAddress(pane.id);
          }}
        >
          <div class="breadcrumbs">
            {#each crumbs as segment, segIndex (segment.path + segIndex)}
              {#if segIndex > 0}
                <span class="crumb-sep">/</span>
              {/if}
              <button
                type="button"
                class="crumb"
                onclick={(event) => {
                  event.stopPropagation();
                  if (!isActive) app.activatePane(pane.id);
                  if (segment.path !== displayPath) void app.navigate(tab, segment.path);
                }}
              >
                {segment.name}
              </button>
            {/each}
          </div>
          {#if !isPhone}
          <button
            type="button"
            class="icon-btn tiny"
            title={$t("toolbar.editAddress")}
            aria-label={$t("toolbar.editAddress")}
            onclick={(event) => {
              event.stopPropagation();
              app.activatePane(pane.id);
              app.startEditAddress(pane.id);
            }}
          >
            <Icon name="edit" size={13} />
          </button>
          {/if}
        </div>
      {/if}

      <div
        class="filter-wrap"
        onfocusin={() => (filterHint = true)}
        onfocusout={(event) => {
          const next = event.relatedTarget as Node | null;
          if (!next || !(event.currentTarget as HTMLElement).contains(next)) {
            filterHint = false;
          }
        }}
      >
        <div class="filter-box">
          <Icon name="search" size={13} />
          <input
            class="filter-input"
            type="text"
            placeholder={$t("toolbar.filterPlaceholder")}
            value={tab.filter}
            spellcheck="false"
            autocomplete="off"
            aria-label={$t("toolbar.advancedSearchTitle")}
            oninput={(event) => app.setFilter(tab, event.currentTarget.value)}
            onkeydown={handleFilterKeydown}
          />
          {#if !isPhone && tab.filter.trim() && !tab.search?.running}
            <button
              type="button"
              class="filter-go"
              title={$t("toolbar.advancedSearchTitle")}
              aria-label={$t("toolbar.advancedSearchTitle")}
              onmousedown={(event) => event.preventDefault()}
              onclick={() => void app.startSearch(tab, tab.filter)}
            >
              ⏎
            </button>
          {/if}
          {#if tab.filter}
            <button
              type="button"
              class="icon-btn tiny"
              title={$t("common.close")}
              aria-label={$t("common.close")}
              onclick={clearFilter}
            >
              <Icon name="x" size={12} />
            </button>
          {/if}
        </div>
        {#if filterHint}
          <div class="filter-hint" role="tooltip">
            {#if tab.search}
              <span class="hint-row">{$t("toolbar.filterHintSearch")}</span>
            {:else}
              <span class="hint-row">{$t("toolbar.filterHintLocal")}</span>
              <span class="hint-row hint-accent">{$t("toolbar.filterHintEnter")}</span>
            {/if}
          </div>
        {/if}
      </div>
    </div>

    {#if tab.search}
      <div class="banner search-banner">
        <Icon name="search" size={14} />
        <span class="banner-text">
          {$t("toolbar.searchBanner", {
            values: { root: searchRootLabel(tab.search.root), query: tab.search.query },
          })}
          {#if tab.search.running}
            · {$t("toolbar.searching")}
          {:else if tab.search.error}
            · <span class="search-error">{tab.search.error}</span>
          {:else}
            · {$t("toolbar.searchCount", { values: { total: tab.search.total } })}
          {/if}
        </span>
        {#if tab.search.running}
          <button type="button" class="mini-btn" onclick={() => void app.stopSearch(tab)}>
            <Icon name="stop" size={11} />
            {$t("toolbar.stopSearch")}
          </button>
        {/if}
        <button
          type="button"
          class="icon-btn tiny"
          title={$t("toolbar.clearSearch")}
          aria-label={$t("toolbar.clearSearch")}
          onclick={() => void app.clearSearch(tab)}
        >
          <Icon name="x" size={13} />
        </button>
      </div>
    {/if}

    {#if tab.error && tab.listing}
      <div
        class="banner"
        class:error-banner={tab.error.code !== "NETWORK_OFFLINE"}
        class:warn-banner={tab.error.code === "NETWORK_OFFLINE"}
        role="alert"
      >
        <Icon name="alert" size={14} />
        <span class="banner-text">
          {translateError(tab.error, $t)}{#if tab.error.code === "NETWORK_OFFLINE"} — {$t("list.staleContent")}{/if}
        </span>
        {#if tab.error.code === "NETWORK_OFFLINE"}
          <button
            type="button"
            class="mini-btn"
            disabled={tab.loading}
            onclick={() => void app.reloadTab(tab)}
          >
            {$t("common.retry")}
          </button>
        {/if}
        <button
          type="button"
          class="icon-btn tiny"
          aria-label={$t("common.close")}
          onclick={() => (tab.error = null)}
        >
          <Icon name="x" size={13} />
        </button>
      </div>
    {:else if tab.loading && tab.listing && (isNetworkPath(tab.path) || isNetworkPath(tab.pendingNetworkPath ?? ""))}
      <div class="banner net-banner">
        <span class="spinner"></span>
        <span class="banner-text">{$t("list.connectingNetwork")}</span>
      </div>
    {/if}

    {#if tab.listing?.truncated}
      <div class="banner warn-banner">
        <Icon name="alert" size={14} />
        <span class="banner-text">{$t("list.truncated")}</span>
      </div>
    {/if}

    <div class="file-area">
      <FileList {tab} paneId={pane.id} {isActive} />
      {#if loadingVisible && tab.listing}
        <div class="loading-overlay" role="status" aria-live="polite">
          <div class="loading-card">
            <span class="spinner"></span>
            <span class="loading-text">
              {$t("list.loadingFolder", { values: { name: loadingName } })}
            </span>
          </div>
        </div>
      {/if}
    </div>
  {:else}
    <div class="empty-pane">{$t("common.loading")}</div>
  {/if}
</div>

<style>
  .pane {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    background: var(--bg-panel);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    overflow: hidden;
    box-shadow: var(--shadow-sm);
    transition:
      border-color var(--transition-fast),
      box-shadow var(--transition-fast);
  }

  .pane.active {
    border-color: color-mix(in srgb, var(--accent) 55%, var(--border));
    box-shadow:
      0 0 0 1px color-mix(in srgb, var(--accent) 28%, transparent),
      var(--shadow-sm);
  }

  .pane-tabs {
    display: flex;
    align-items: center;
    gap: 2px;
    height: 32px;
    padding: 0 4px 0 6px;
    background: var(--bg-elevated);
    border-bottom: 1px solid var(--border);
    overflow-x: auto;
    overflow-y: hidden;
    flex: none;
    scrollbar-width: none;
  }
  .pane-tabs::-webkit-scrollbar {
    display: none;
  }

  .pane-tab {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    cursor: pointer;
    height: 25px;
    padding: 0 6px 0 8px;
    border-radius: 6px;
    color: var(--text-muted);
    font-size: 12px;
    max-width: 180px;
    flex: 0 1 auto;
    min-width: 46px;
    transition:
      background var(--transition-fast),
      color var(--transition-fast);
  }

  .pane-tab:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .pane-tab.active {
    background: var(--bg-panel);
    color: var(--text);
    box-shadow: var(--shadow-sm);
    font-weight: 550;
  }

  .pane-tab.drag-over {
    box-shadow: inset 2px 0 0 var(--accent);
    background: var(--accent-soft);
    color: var(--accent);
  }

  .tab-title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
  }

  .tab-close {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 17px;
    height: 17px;
    border-radius: 4px;
    flex: none;
    color: var(--text-faint);
    cursor: pointer;
  }

  .tab-close:hover {
    background: var(--bg-active);
    color: var(--text);
  }

  .tab-add {
    flex: none;
  }

  .pane-index {
    margin-left: auto;
    padding: 0 6px;
    font-size: 10.5px;
    font-weight: 700;
    color: var(--text-faint);
    flex: none;
  }

  .pane-toolbar {
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 5px 6px;
    background: var(--bg-panel);
    border-bottom: 1px solid var(--border);
    flex: none;
    min-width: 0;
  }

  .address-form {
    flex: 1;
    min-width: 60px;
    margin: 0 3px;
  }

  .address-input {
    width: 100%;
    height: 28px;
    padding: 0 9px;
    border: 1px solid var(--accent);
    border-radius: var(--radius-sm);
    background: var(--bg-panel);
    color: var(--text);
    font-size: 12.5px;
    outline: none;
    box-shadow: 0 0 0 3px var(--accent-soft);
  }

  .address-bar {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 2px;
    min-width: 50px;
    height: 28px;
    margin: 0 3px;
    padding: 0 3px 0 8px;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    overflow: hidden;
  }

  .breadcrumbs {
    display: flex;
    align-items: center;
    flex: 1;
    min-width: 0;
    overflow: hidden;
    height: 100%;
  }

  .crumb {
    max-width: 130px;
    padding: 2px 5px;
    border-radius: 4px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12.5px;
    color: var(--text-muted);
    flex: 0 1 auto;
    min-width: 16px;
  }

  .crumb:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .crumb:last-child {
    color: var(--text);
    font-weight: 550;
  }

  .crumb-sep {
    color: var(--text-faint);
    font-size: 11px;
    flex: none;
    padding: 0 1px;
  }

  .filter-wrap {
    position: relative;
    flex: 0 1 170px;
    min-width: 70px;
    width: 170px;
    height: 28px;
    margin-left: 3px;
  }

  .filter-box {
    display: flex;
    align-items: center;
    gap: 4px;
    width: 100%;
    height: 28px;
    padding: 0 4px 0 7px;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    color: var(--text-faint);
    transition:
      border-color var(--transition-fast),
      background var(--transition-fast);
  }

  .filter-box:focus-within {
    background: var(--bg-panel);
    border-color: var(--accent);
    box-shadow: 0 0 0 3px var(--accent-soft);
  }

  .filter-go {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 20px;
    height: 20px;
    flex: none;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--bg-panel);
    color: var(--text-muted);
    font-size: 12px;
    line-height: 1;
    cursor: pointer;
    transition:
      color var(--transition-fast),
      border-color var(--transition-fast),
      background var(--transition-fast);
  }

  .filter-go:hover {
    color: var(--accent);
    border-color: var(--accent);
    background: var(--accent-soft);
  }

  .filter-hint {
    position: absolute;
    top: calc(100% + 5px);
    right: 0;
    z-index: 30;
    display: flex;
    flex-direction: column;
    gap: 3px;
    width: max-content;
    max-width: 320px;
    padding: 7px 9px;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    box-shadow: var(--shadow-md);
    color: var(--text-muted);
    font-size: 11.5px;
    line-height: 1.45;
    white-space: normal;
    pointer-events: none;
  }

  .hint-row {
    display: block;
  }

  .hint-accent {
    color: var(--accent);
    font-weight: 550;
  }

  .filter-input {
    flex: 1;
    min-width: 0;
    height: 100%;
    border: none;
    background: transparent;
    outline: none;
    color: var(--text);
    font-size: 12.5px;
  }

  .filter-input::placeholder {
    color: var(--text-faint);
  }

  .icon-btn.tiny {
    width: 24px;
    height: 24px;
    border-radius: 5px;
  }

  .file-area {
    position: relative;
    display: flex;
    flex: 1;
    min-height: 0;
    flex-direction: column;
  }

  .loading-overlay {
    position: absolute;
    inset: 0;
    z-index: 12;
    display: flex;
    align-items: center;
    justify-content: center;
    background: color-mix(in srgb, var(--bg-panel) 88%, transparent);
  }

  :global(:root[data-effects="on"]) .loading-overlay {
    background: color-mix(in srgb, var(--bg-panel) 72%, transparent);
    backdrop-filter: blur(1.5px);
  }

  .loading-card {
    display: flex;
    align-items: center;
    gap: 9px;
    max-width: min(360px, 85%);
    padding: 10px 14px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--bg-elevated);
    box-shadow: var(--shadow-md);
    color: var(--text-muted);
    font-size: 12.5px;
  }

  .loading-text {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .banner {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 5px 10px;
    font-size: 12px;
    border-bottom: 1px solid var(--border);
    flex: none;
  }

  .banner-text {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .search-banner {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .error-banner {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .warn-banner {
    background: var(--warning-soft);
    color: var(--warning);
  }

  .net-banner {
    background: var(--bg-elevated);
    color: var(--text-muted);
  }

  .net-banner .spinner {
    width: 12px;
    height: 12px;
    border-width: 1.5px;
  }

  .mini-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 22px;
    padding: 0 8px;
    border: 1px solid currentColor;
    border-radius: 5px;
    color: inherit;
    font-size: 11.5px;
    flex: none;
  }

  .mini-btn:hover {
    background: color-mix(in srgb, currentColor 12%, transparent);
  }

  .empty-pane {
    padding: 40px;
    text-align: center;
    color: var(--text-faint);
  }
  .phone-upload-btn {
    width: auto;
    padding: 0 8px;
    gap: 4px;
  }
  .upload-percent {
    font-size: 11px;
    color: var(--text-muted);
  }
</style>
