<script lang="ts">
  import { onMount } from "svelte";
  import { t } from "svelte-i18n";
  import { api, toAppError } from "$lib/api";
  import { translateError } from "$lib/i18n";
  import { app } from "$lib/state/app.svelte";
  import type { AppError, PreviewData } from "$lib/types";
  import { formatSize, isPreviewableEntry } from "$lib/utils";
  import Icon from "./Icon.svelte";

  const previewEntry = $derived.by(() => {
    if (!app.autoPreview) return null;
    const pane = app.getActivePane();
    const tab = app.getActiveTabByPane(pane);
    if (!pane || !tab || tab.selection.length !== 1) return null;
    const entry = app.getDisplayEntries(tab).find((item) => item.path === tab.selection[0]);
    if (!entry || !isPreviewableEntry(entry)) return null;
    return entry;
  });

  const activePaneId = $derived(app.getActivePane()?.id ?? null);
  const previewPath = $derived(previewEntry?.path ?? null);
  const previewName = $derived(previewEntry?.name ?? "");
  const previewPaneId = $derived(activePaneId);

  const previewCache = new Map<string, PreviewData>();
  const PREVIEW_CACHE_MAX = 24;

  function cachePreview(key: string, value: PreviewData) {
    if (previewCache.has(key)) previewCache.delete(key);
    previewCache.set(key, value);
    while (previewCache.size > PREVIEW_CACHE_MAX) {
      const oldest = previewCache.keys().next().value;
      if (oldest === undefined) break;
      previewCache.delete(oldest);
    }
  }

  let dismissedPath = $state<string | null>(null);
  let side = $state<"left" | "right">("right");
  let leftOffset = $state(16);
  let resizeTick = $state(0);
  let data = $state<PreviewData | null>(null);
  let error = $state<AppError | null>(null);
  let loading = $state(false);
  let loadSeq = 0;

  const visible = $derived(
    previewPath !== null && previewPath !== dismissedPath && !app.dragActive
  );

  $effect(() => {
    if (previewPath === null && dismissedPath !== null) dismissedPath = null;
  });

  function computeSide() {
    if (!previewPaneId) return;
    const el = document.querySelector(`[data-pane-id="${previewPaneId}"]`);
    if (!el) return;
    const wrap = el.closest(".pane-grid-wrap");
    const rect = el.getBoundingClientRect();
    const wrapRect = wrap ? wrap.getBoundingClientRect() : { left: 0, width: window.innerWidth };
    const center = rect.left + rect.width / 2;
    const wrapCenter = wrapRect.left + wrapRect.width / 2;
    side = center > wrapCenter + 8 ? "left" : "right";
    // 出現在左側時靠視窗最左邊（相對 pane-grid-wrap 換算偏移）
    leftOffset = 16 - wrapRect.left;
  }

  $effect(() => {
    void previewPaneId;
    void previewPath;
    void app.layout;
    void app.sidebarOpen;
    void app.sidebarWidth;
    void resizeTick;
    computeSide();
  });

  $effect(() => {
    const path = previewPath;
    const mySeq = ++loadSeq;
    data = null;
    error = null;
    if (!path) {
      loading = false;
      return;
    }
    const cached = previewCache.get(path);
    if (cached) {
      previewCache.delete(path);
      previewCache.set(path, cached);
      data = cached;
      loading = false;
      return;
    }
    loading = true;
    const timer = setTimeout(() => {
      api
        .readPreview(path, 900)
        .then((result) => {
          if (mySeq !== loadSeq) return;
          cachePreview(path, result);
          data = result;
          loading = false;
        })
        .catch((err) => {
          if (mySeq !== loadSeq) return;
          error = toAppError(err);
          loading = false;
        });
    }, 60);
    return () => clearTimeout(timer);
  });

  function close() {
    if (previewPath !== null) dismissedPath = previewPath;
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.key !== "Escape") return;
    if (!visible) return;
    if (app.dialog || app.contextMenu || app.editingAddress || app.renaming) return;
    event.preventDefault();
    close();
  }

  onMount(() => {
    const onResize = () => {
      resizeTick += 1;
    };
    window.addEventListener("resize", onResize);
    window.addEventListener("keydown", handleKeydown);
    return () => {
      window.removeEventListener("resize", onResize);
      window.removeEventListener("keydown", handleKeydown);
    };
  });
</script>

{#if visible && previewPath}
  <aside
    class="preview-panel"
    class:left={side === "left"}
    class:right={side === "right"}
    style={side === "left" ? `left: ${leftOffset}px` : undefined}
    aria-label={$t("dialog.previewTitle")}
  >
    <header class="preview-head">
      <span class="preview-icon"><Icon name="eye" size={14} /></span>
      <span class="preview-title" title={previewPath}>{previewName}</span>
      <button
        type="button"
        class="icon-btn tiny"
        aria-label={$t("common.close")}
        title={$t("common.close")}
        onpointerdown={(event) => event.stopPropagation()}
        onclick={(event) => {
          event.stopPropagation();
          close();
        }}
      >
        <Icon name="x" size={13} />
      </button>
    </header>
    <div class="preview-body">
      {#if loading}
        <div class="preview-state">
          <span class="spinner"></span>
          <span>{$t("dialog.previewLoading")}</span>
        </div>
      {:else if error}
        <div class="preview-state error">
          {translateError(error, $t)}
        </div>
      {:else if data?.kind === "image"}
        <div class="preview-image-wrap">
          <img src={data.dataUrl} alt={previewName} draggable="false" />
        </div>
      {:else if data?.kind === "text"}
        <pre class="preview-text">{data.content}</pre>
      {:else}
        <div class="preview-state">{$t("dialog.previewUnsupported")}</div>
      {/if}
    </div>
    {#if data && (data.kind === "image" || data.kind === "text")}
      <footer class="preview-foot">
        {formatSize(data.size)}
        {#if data.truncated}
          <span>· {$t("dialog.previewTruncated")}</span>
        {/if}
      </footer>
    {/if}
  </aside>
{/if}

<style>
  .preview-panel {
    position: absolute;
    top: 16px;
    bottom: 16px;
    width: min(380px, 46%);
    z-index: 45;
    display: flex;
    flex-direction: column;
    background: var(--bg-panel);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-lg);
    overflow: hidden;
  }

  .preview-panel.left {
    left: 16px;
  }

  .preview-panel.right {
    right: 16px;
  }

  .preview-head {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 36px;
    padding: 0 6px 0 10px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-elevated);
    flex: none;
  }

  .preview-icon {
    display: inline-flex;
    color: var(--accent);
    flex: none;
  }

  .preview-title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text);
  }

  .preview-body {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: auto;
    padding: 10px;
    background: var(--bg-panel);
  }

  .preview-state {
    display: flex;
    flex: 1;
    align-items: center;
    justify-content: center;
    gap: 8px;
    min-height: 120px;
    color: var(--text-faint);
    font-size: 12.5px;
    text-align: center;
  }

  .preview-state.error {
    color: var(--danger);
  }

  .preview-image-wrap {
    flex: 1;
    min-height: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--bg-elevated);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    overflow: hidden;
  }

  .preview-image-wrap img {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
    display: block;
  }

  .preview-text {
    margin: 0;
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 10px 12px;
    background: var(--bg-elevated);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    font-family: var(--font-mono);
    font-size: 11.5px;
    line-height: 1.55;
    white-space: pre-wrap;
    word-break: break-word;
    user-select: text;
    color: var(--text);
  }

  .preview-foot {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 12px;
    border-top: 1px solid var(--border);
    color: var(--text-faint);
    font-size: 11px;
    flex: none;
  }
</style>
