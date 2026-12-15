<script lang="ts">
  import { onMount, tick } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { openPath as openWithDefaultApp } from "@tauri-apps/plugin-opener";

  type DirEntryInfo = {
    name: string;
    path: string;
    isDir: boolean;
    isSymlink: boolean;
    isHidden: boolean;
    size: number;
    modified: number | null;
    extension: string | null;
  };

  type DirListing = {
    path: string;
    parent: string | null;
    entries: DirEntryInfo[];
  };

  let listing = $state<DirListing | null>(null);
  let address = $state("");
  let loading = $state(false);
  let error = $state<string | null>(null);
  let selectedPath = $state<string | null>(null);
  let showHidden = $state(false);
  let listEl = $state<HTMLDivElement | null>(null);

  let loadToken = 0;

  const visibleEntries = $derived(
    listing?.entries.filter((entry) => showHidden || !entry.isHidden) ?? []
  );
  const dirCount = $derived(visibleEntries.filter((entry) => entry.isDir).length);

  const dateFormatter = new Intl.DateTimeFormat(undefined, {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });

  function formatSize(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`;
    const units = ["KB", "MB", "GB", "TB"];
    let value = bytes / 1024;
    let unit = 0;
    while (value >= 1024 && unit < units.length - 1) {
      value /= 1024;
      unit += 1;
    }
    return `${value.toFixed(value >= 10 ? 0 : 1)} ${units[unit]}`;
  }

  function formatDate(ms: number | null): string {
    return ms == null ? "—" : dateFormatter.format(new Date(ms));
  }

  async function loadDir(path: string) {
    const token = ++loadToken;
    loading = true;
    error = null;
    try {
      const result = await invoke<DirListing>("list_dir", { path });
      if (token !== loadToken) return;
      listing = result;
      address = result.path;
      selectedPath = null;
      await tick();
      if (token === loadToken) listEl?.focus();
    } catch (err) {
      if (token !== loadToken) return;
      error = String(err);
    } finally {
      if (token === loadToken) loading = false;
    }
  }

  async function goHome() {
    try {
      const home = await invoke<string>("home_dir");
      await loadDir(home);
    } catch (err) {
      error = String(err);
    }
  }

  function goUp() {
    if (listing?.parent) void loadDir(listing.parent);
  }

  function refresh() {
    if (listing) void loadDir(listing.path);
  }

  function submitAddress(event: SubmitEvent) {
    event.preventDefault();
    const path = address.trim();
    if (path) void loadDir(path);
  }

  async function openEntry(entry: DirEntryInfo) {
    if (entry.isDir) {
      await loadDir(entry.path);
      return;
    }
    try {
      await openWithDefaultApp(entry.path);
    } catch (err) {
      error = `無法開啟 ${entry.name}：${err}`;
    }
  }

  async function moveSelection(delta: number) {
    if (visibleEntries.length === 0) return;
    const currentIndex = visibleEntries.findIndex((entry) => entry.path === selectedPath);
    let nextIndex = currentIndex === -1 ? (delta > 0 ? 0 : visibleEntries.length - 1) : currentIndex + delta;
    nextIndex = Math.max(0, Math.min(visibleEntries.length - 1, nextIndex));
    selectedPath = visibleEntries[nextIndex].path;
    await tick();
    listEl
      ?.querySelector<HTMLElement>(".row.selected")
      ?.scrollIntoView({ block: "nearest" });
  }

  function onListKeydown(event: KeyboardEvent) {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      void moveSelection(1);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      void moveSelection(-1);
    } else if (event.key === "Enter") {
      const entry = visibleEntries.find((item) => item.path === selectedPath);
      if (entry) {
        event.preventDefault();
        void openEntry(entry);
      }
    } else if (event.key === "Backspace") {
      if (listing?.parent) {
        event.preventDefault();
        goUp();
      }
    }
  }

  onMount(() => {
    void goHome();
  });
</script>

<div class="app">
  <header class="toolbar">
    <button
      type="button"
      class="icon-btn"
      onclick={goUp}
      disabled={!listing?.parent}
      title="上一層 (Backspace)"
      aria-label="上一層"
    >
      <svg viewBox="0 0 24 24" aria-hidden="true">
        <path d="M12 19V5M5 12l7-7 7 7" />
      </svg>
    </button>
    <button type="button" class="icon-btn" onclick={goHome} title="首頁" aria-label="首頁">
      <svg viewBox="0 0 24 24" aria-hidden="true">
        <path d="M3 10.5 12 3l9 7.5V21a1 1 0 0 1-1 1h-5v-7H9v7H4a1 1 0 0 1-1-1z" />
      </svg>
    </button>
    <button
      type="button"
      class="icon-btn"
      onclick={refresh}
      disabled={!listing}
      title="重新整理"
      aria-label="重新整理"
    >
      <svg viewBox="0 0 24 24" aria-hidden="true">
        <path d="M21 12a9 9 0 1 1-2.64-6.36M21 3v6h-6" />
      </svg>
    </button>

    <form class="address-form" onsubmit={submitAddress}>
      <input
        class="address-input"
        type="text"
        bind:value={address}
        spellcheck="false"
        autocomplete="off"
        aria-label="路徑"
        placeholder="輸入路徑後按 Enter"
      />
    </form>

    <button
      type="button"
      class="toggle-btn"
      class:active={showHidden}
      aria-pressed={showHidden}
      onclick={() => (showHidden = !showHidden)}
      title="顯示隱藏檔案"
    >
      顯示隱藏
    </button>
  </header>

  {#if error}
    <div class="banner" role="alert">{error}</div>
  {/if}

  <div
    class="list-area"
    bind:this={listEl}
    tabindex="0"
    role="listbox"
    aria-label="檔案列表"
    onkeydown={onListKeydown}
  >
    <div class="row header">
      <span>名稱</span>
      <span class="size">大小</span>
      <span class="date">修改時間</span>
    </div>

    {#if !listing && loading}
      <div class="state">載入中…</div>
    {:else if !listing && !error}
      <div class="state">沒有資料</div>
    {:else if listing && visibleEntries.length === 0}
      <div class="state">這個資料夾是空的</div>
    {:else}
      {#each visibleEntries as entry (entry.path)}
        <button
          type="button"
          class="row"
          class:selected={entry.path === selectedPath}
          class:dim={entry.isHidden}
          role="option"
          aria-selected={entry.path === selectedPath}
          tabindex="-1"
          onclick={() => (selectedPath = entry.path)}
          ondblclick={() => void openEntry(entry)}
        >
          <span class="name">
            {#if entry.isDir}
              <svg class="entry-icon folder" viewBox="0 0 24 24" aria-hidden="true">
                <path
                  d="M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"
                />
              </svg>
            {:else}
              <svg class="entry-icon file" viewBox="0 0 24 24" aria-hidden="true">
                <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" />
                <path d="M14 2v6h6" />
              </svg>
            {/if}
            <span class="entry-name" title={entry.name}>{entry.name}</span>
            {#if entry.isSymlink}
              <span class="badge" title="符號連結">連結</span>
            {/if}
          </span>
          <span class="size">{entry.isDir ? "—" : formatSize(entry.size)}</span>
          <span class="date">{formatDate(entry.modified)}</span>
        </button>
      {/each}
    {/if}
  </div>

  <footer class="statusbar">
    <span>
      {#if listing}
        {dirCount} 個資料夾、{visibleEntries.length - dirCount} 個檔案
      {:else}
        就緒
      {/if}
    </span>
    {#if loading}
      <span class="loading">載入中…</span>
    {/if}
  </footer>
</div>

<style>
  :global(*) {
    box-sizing: border-box;
  }

  :global(html),
  :global(body) {
    height: 100%;
    margin: 0;
  }

  :global(body) {
    font-family:
      system-ui,
      -apple-system,
      "Segoe UI",
      "Noto Sans TC",
      "Microsoft JhengHei",
      sans-serif;
    font-size: 14px;
    color: var(--text);
    background: var(--bg);
    -webkit-font-smoothing: antialiased;
    user-select: none;
  }

  .app {
    --bg: #ffffff;
    --bg-elevated: #f6f7f9;
    --bg-hover: #eef1f6;
    --bg-selected: #dbe7ff;
    --border: #e2e6ec;
    --text: #1c2430;
    --text-muted: #6b7686;
    --accent: #2f6fec;
    --banner-bg: #fdecec;
    --banner-text: #a42727;

    display: flex;
    flex-direction: column;
    height: 100vh;
    background: var(--bg);
    color: var(--text);
  }

  @media (prefers-color-scheme: dark) {
    .app {
      --bg: #1b1f26;
      --bg-elevated: #232833;
      --bg-hover: #2a303c;
      --bg-selected: #2b4370;
      --border: #323a47;
      --text: #e6eaf0;
      --text-muted: #94a0b2;
      --accent: #6d9bff;
      --banner-bg: #3a2224;
      --banner-text: #ff9d9d;
    }
  }

  .toolbar {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 8px 10px;
    background: var(--bg-elevated);
    border-bottom: 1px solid var(--border);
  }

  .icon-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 32px;
    padding: 0;
    border: 1px solid transparent;
    border-radius: 7px;
    background: transparent;
    color: var(--text);
    cursor: pointer;
  }

  .icon-btn svg {
    width: 18px;
    height: 18px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.8;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .icon-btn:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .icon-btn:disabled {
    opacity: 0.35;
    cursor: default;
  }

  .address-form {
    flex: 1;
    min-width: 0;
  }

  .address-input {
    width: 100%;
    height: 32px;
    padding: 0 10px;
    border: 1px solid var(--border);
    border-radius: 7px;
    background: var(--bg);
    color: var(--text);
    font: inherit;
    outline: none;
    user-select: text;
  }

  .address-input:focus {
    border-color: var(--accent);
  }

  .toggle-btn {
    height: 32px;
    padding: 0 10px;
    border: 1px solid var(--border);
    border-radius: 7px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    cursor: pointer;
    white-space: nowrap;
  }

  .toggle-btn:hover {
    background: var(--bg-hover);
  }

  .toggle-btn.active {
    color: var(--accent);
    border-color: var(--accent);
  }

  .banner {
    padding: 8px 12px;
    background: var(--banner-bg);
    color: var(--banner-text);
    font-size: 13px;
    border-bottom: 1px solid var(--border);
    user-select: text;
  }

  .list-area {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    outline: none;
  }

  .row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 110px 160px;
    align-items: center;
    gap: 12px;
    width: 100%;
    padding: 0 14px;
    height: 34px;
    border: none;
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: default;
  }

  .row.header {
    position: sticky;
    top: 0;
    z-index: 1;
    height: 30px;
    background: var(--bg);
    border-bottom: 1px solid var(--border);
    color: var(--text-muted);
    font-size: 12px;
  }

  button.row:hover {
    background: var(--bg-hover);
  }

  button.row.selected {
    background: var(--bg-selected);
  }

  button.row.dim {
    opacity: 0.55;
  }

  .name {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .entry-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .entry-icon {
    flex: none;
    width: 18px;
    height: 18px;
  }

  .entry-icon.folder {
    fill: #e8a93a;
  }

  .entry-icon.file {
    fill: none;
    stroke: var(--text-muted);
    stroke-width: 1.6;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .badge {
    flex: none;
    padding: 0 5px;
    border: 1px solid var(--border);
    border-radius: 4px;
    color: var(--text-muted);
    font-size: 11px;
    line-height: 16px;
  }

  .size,
  .date {
    color: var(--text-muted);
    font-size: 13px;
    white-space: nowrap;
  }

  .size {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .state {
    padding: 48px 16px;
    text-align: center;
    color: var(--text-muted);
  }

  .statusbar {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 5px 12px;
    background: var(--bg-elevated);
    border-top: 1px solid var(--border);
    color: var(--text-muted);
    font-size: 12px;
  }

  .loading {
    color: var(--accent);
  }
</style>
